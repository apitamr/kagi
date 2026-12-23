//! Running a dump or restore (see `kagi_core::tool_run`), stopped when asked, a half dump removed.

use std::{
    io::{BufRead as _, BufReader, Read as _},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use kagi_core::{
    ConnectionProfile, DumpJob, DumpScope, Engine, Error, QueryRequest, RestoreFormat, Result,
    ToolRefusal, ToolReport, ToolRun, ToolTask, auth_retry, restore_counts, task_run,
};

use crate::{Target, Tunnel};

/// An app opened from the Finder gets a short `PATH` that leaves these out.
const TOOL_FOLDERS: [&str; 7] = [
    "/opt/homebrew/bin",
    "/opt/homebrew/opt/libpq/bin",
    "/opt/homebrew/opt/mysql-client/bin",
    "/usr/local/bin",
    "/usr/local/opt/libpq/bin",
    "/Applications/Postgres.app/Contents/Versions/latest/bin",
    "/usr/bin",
];
/// Set once at start by [`use_downloaded_tools`].
static DOWNLOADED: OnceLock<PathBuf> = OnceLock::new();

/// Lines of the tool's output kept to say why it failed.
const KEPT_LINES: usize = 12;

/**
 * Dumps `profile`'s database to `path`, or restores it from there: [`run_task`] for the whole database.
 *
 * # Errors
 * As [`run_task`]'s.
 */
pub fn run_tool(
    profile: &ConnectionProfile,
    password: Option<&str>,
    job: DumpJob,
    path: &Path,
    on_line: &mut dyn FnMut(String),
    cancel: &AtomicBool,
) -> Result<()> {
    let task = ToolTask {
        job,
        scope: DumpScope::Database,
        replace: false,
    };
    run_task(profile, password, &task, path, on_line, cancel).map(|_| ())
}

/**
 * Runs `task` on `profile`'s database with the file at `path`, telling `on_line` what the tool says.
 * Returns what the tool reported beyond its lines: a MongoDB restore's counts.
 *
 * # Errors
 * [`Error::Cancelled`] when stopped, [`Error::Query`] when the tool fails, [`Error::ToolMissing`] when it isn't installed.
 */
pub fn run_task(
    profile: &ConnectionProfile,
    password: Option<&str>,
    task: &ToolTask,
    path: &Path,
    on_line: &mut dyn FnMut(String),
    cancel: &AtomicBool,
) -> Result<ToolReport> {
    let mut report = ToolReport::default();
    let mut said = |line: String| {
        if let Some(counts) = restore_counts(&line) {
            report.restored = Some(counts);
        }
        on_line(line);
    };
    run(profile, password, task, path, &mut said, cancel)?;
    Ok(report)
}

fn run(
    profile: &ConnectionProfile,
    password: Option<&str>,
    task: &ToolTask,
    path: &Path,
    on_line: &mut dyn FnMut(String),
    cancel: &AtomicBool,
) -> Result<()> {
    let job = task.job;
    #[cfg(feature = "sqlite")]
    if let (Some(server), DumpJob::Dump) = (profile.file_server(), job) {
        let program = crate::programs::ssh::SSH;
        return crate::sqlite::copy_file(program, server, &profile.host, path, on_line, cancel);
    }
    // Through its SSH tunnel, as connecting does; kept open until done.
    let tunnel = match &profile.ssh {
        Some(ssh) if !profile.engine.is_file_based() => {
            let target = match profile.socket() {
                Some(socket) => Target::Socket(socket.file()),
                None => Target::Tcp(
                    profile.host.clone(),
                    profile.effective_port().unwrap_or_default(),
                ),
            };
            Some(Tunnel::open(ssh, &target)?)
        }
        _ => None,
    };
    let via = tunnel
        .as_ref()
        .map(|tunnel| SocketAddr::from(([127, 0, 0, 1], tunnel.local_port())));
    let format =
        if job == DumpJob::Restore && profile.engine == Engine::Postgres && !is_custom_dump(path) {
            RestoreFormat::PlainSql
        } else {
            RestoreFormat::Custom
        };
    let plan = task_run(profile, password, task, path, via, format)?;
    match plan {
        ToolRun::Statements(statements) => {
            let mut session = crate::connect(profile, password)?;
            for statement in statements {
                if cancel.load(Ordering::Relaxed) {
                    return Err(Error::Cancelled);
                }
                on_line(statement.clone());
                session.execute(&QueryRequest::quiet(&statement))?;
            }
            Ok(())
        }
        // It removes a file of its own it didn't finish, and only that.
        ToolRun::Written { schema_sql } => crate::programs::written_dump::write(
            profile, password, schema_sql, path, on_line, cancel,
        ),
        ToolRun::Replay => {
            crate::programs::written_dump::replay(profile, password, path, on_line, cancel)
        }
        ToolRun::Program {
            program,
            mut args,
            env,
            stdin,
            config,
        } => {
            // Removed when the run ends, however it ends.
            let config = config
                .map(|text| PrivateFile::write(program, &text))
                .transpose()?;
            if let Some(config) = &config {
                args.push(format!("--config={}", config.0.display()));
            }
            let mut outcome = run_program(program, &args, &env, stdin.as_deref(), on_line, cancel);
            /*
             * MongoDB's tools take one authentication database: refused,
             * the other the driver tries is (`kagi_core::auth_retry`).
             */
            let refused = matches!(&outcome, Err(Error::Query(m))
                if ToolRefusal::of(m) == Some(ToolRefusal::SignIn));
            let retry = refused.then(|| auth_retry(profile, &args)).flatten();
            if let Some((retried, database)) = retry {
                on_line(format!(
                    "Signing in was refused: trying the authentication database {database}"
                ));
                let again = run_program(program, &retried, &env, stdin.as_deref(), on_line, cancel);
                /*
                 * A seed list's record naming another one refuses the
                 * second outright: the first refusal says more.
                 */
                let clashed = matches!(&again, Err(Error::Query(m))
                    if ToolRefusal::of(m) == Some(ToolRefusal::AuthSourceClash));
                if !clashed {
                    outcome = again;
                }
            }
            if outcome.is_err() && job == DumpJob::Dump {
                // No half dump left behind to be taken for a whole one.
                std::fs::remove_file(path).ok();
            }
            outcome
        }
    }
}

/// Whether `path` is `pg_dump`'s custom format (it starts `PGDMP`).
fn is_custom_dump(path: &Path) -> bool {
    let mut head = [0; 5];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok_and(|()| &head == b"PGDMP")
}

/// A file only this user reads, removed when dropped: a tool's config holding a password.
struct PrivateFile(PathBuf);

impl PrivateFile {
    fn write(program: &str, text: &str) -> Result<Self> {
        use std::io::Write as _;
        let path = std::env::temp_dir().join(format!(
            "kagi-{program}-{}-{}.yaml",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let failed = |error: std::io::Error| {
            Error::Query(format!("Could not write {program}'s config: {error}"))
        };
        let mut handle = options.open(&path).map_err(failed)?;
        // Owned at once, so a failed write still removes it.
        let file = Self(path);
        handle.write_all(text.as_bytes()).map_err(failed)?;
        Ok(file)
    }
}

impl Drop for PrivateFile {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

fn run_program(
    program: &'static str,
    args: &[String],
    env: &[(String, String)],
    stdin: Option<&str>,
    on_line: &mut dyn FnMut(String),
    cancel: &AtomicBool,
) -> Result<()> {
    let found = find(program).ok_or_else(|| Error::ToolMissing {
        program: program.to_owned(),
    })?;
    let input = match stdin {
        Some(file) => Stdio::from(
            std::fs::File::open(file)
                .map_err(|error| Error::Query(format!("Could not read {file}: {error}")))?,
        ),
        None => Stdio::null(),
    };
    let mut child = crate::background_command(&found)
        .args(args)
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| Error::Query(format!("Could not start {program}: {error}")))?;
    let (lines, said) = mpsc::channel::<String>();
    let readers: Vec<_> = [
        child
            .stdout
            .take()
            .map(|out| Box::new(out) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|err| Box::new(err) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    .map(|output| {
        let lines = lines.clone();
        thread::spawn(move || {
            for line in BufReader::new(output)
                .lines()
                .map_while(std::io::Result::ok)
            {
                if lines.send(line).is_err() {
                    break;
                }
            }
        })
    })
    .collect();
    drop(lines);
    let mut last: Vec<String> = Vec::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            child.kill().ok();
            child.wait().ok();
            return Err(Error::Cancelled);
        }
        match said.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                if last.len() == KEPT_LINES {
                    last.remove(0);
                }
                last.push(line.clone());
                on_line(line);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // Both outputs closed: the program is ending.
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    for reader in readers {
        reader.join().ok();
    }
    let status = child
        .wait()
        .map_err(|error| Error::Query(format!("{program} failed: {error}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Query(format!(
            "{program} failed ({status}): {}",
            last.join("\n")
        )))
    }
}

/// Looks for programs in `folder` too, after the installed ones; set once, a later call is ignored.
pub fn use_downloaded_tools(folder: PathBuf) {
    DOWNLOADED.set(folder).ok();
}

fn find(program: &str) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        format!("{program}.exe")
    } else {
        program.to_owned()
    };
    std::env::var_os("PATH")
        .map_or_default(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .into_iter()
        .chain(TOOL_FOLDERS.iter().map(PathBuf::from))
        .chain(DOWNLOADED.get().cloned())
        .map(|folder| folder.join(&name))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_custom_dump_is_told_by_its_first_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let custom = dir.path().join("a.dump");
        std::fs::write(&custom, b"PGDMP\x01\x0e").unwrap();
        let plain = dir.path().join("a.sql");
        std::fs::write(&plain, "CREATE TABLE t ();").unwrap();
        assert!(is_custom_dump(&custom));
        assert!(!is_custom_dump(&plain));
        assert!(!is_custom_dump(&dir.path().join("missing")));
    }

    #[cfg(unix)]
    #[test]
    fn a_program_s_lines_arrive_and_its_failure_says_why() {
        let mut seen = Vec::new();
        let ok = run_program(
            "sh",
            &["-c".into(), "echo one; echo two >&2".into()],
            &[],
            None,
            &mut |line| seen.push(line),
            &AtomicBool::new(false),
        );
        assert_eq!(ok, Ok(()));
        seen.sort();
        assert_eq!(seen, ["one", "two"]);

        let failed = run_program(
            "sh",
            &["-c".into(), "echo nope >&2; exit 3".into()],
            &[],
            None,
            &mut |_| {},
            &AtomicBool::new(false),
        );
        assert!(matches!(failed, Err(Error::Query(why)) if why.contains("nope")));

        let stopped = run_program(
            "sh",
            &["-c".into(), "sleep 30".into()],
            &[],
            None,
            &mut |_| {},
            &AtomicBool::new(true),
        );
        assert_eq!(stopped, Err(Error::Cancelled));
        assert!(find("no-such-tool-here").is_none());
    }
}
