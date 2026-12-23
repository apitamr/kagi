//! One `sqlite3` running on the SSH server, told statements and answering a block for each.

use std::{
    hash::{BuildHasher as _, Hasher as _},
    io::{BufRead as _, BufReader, BufWriter, Read, Write as _},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, channel},
    },
    thread,
    time::{Duration, Instant},
};

use kagi_core::{Error, Result, SshTunnel, Value};

use super::text;
use crate::programs::ssh;

/// The oldest with `trusted_schema`.
const OLDEST: (u32, u32) = (3, 31);
/// How long a closed shell may take to leave before ssh is stopped.
pub(super) const LEAVES_WITHIN: Duration = Duration::from_secs(2);

/*
 * `$1` is the file, `$2` the mark ending each answer. A missing file is refused: sqlite3 would
 * make it; so is one that is no database (or empty, a new one), as newer ones run it as a script
 * of SQL. PATH: a command over ssh gets no login shell's, and a system's own sqlite3 can be older
 * than the one installed beside it.
 */
const FIND: &str = r#"PATH=/usr/local/bin:/opt/homebrew/bin:$PATH
case $1 in "~/"*) f=$HOME/${1#"~/"} ;; /*) f=$1 ;; *) f=./$1 ;; esac
if [ ! -e "$f" ]; then echo "kagi no-file"; echo "$2"; exit; fi
if [ ! -r "$f" ]; then echo "kagi no-access"; echo "$2"; exit; fi
if [ -s "$f" ] && [ "$(head -c 15 "$f" | tr -d '\0')" != "SQLite format 3" ]; then
echo "kagi no-database"; echo "$2"; exit; fi
if ! command -v sqlite3 >/dev/null; then echo "kagi no-program"; echo "$2"; exit; fi
"#;
/// Run after [`FIND`]: the program, reading statements from here on.
const START: &str = r#"echo "kagi $$ $(sqlite3 -version)"; echo "$2"
exec sqlite3 -batch -init /dev/null "$f""#;

/// What a new shell is set to, so it goes on as the one before it.
#[derive(Clone)]
pub(super) struct Settings {
    pub read_only: bool,
    /// The pragmas that change what a write does, as the user left them.
    pub pragmas: [(&'static str, bool); 3],
    /// The attached files: the name each goes by, and a statement to attach it again.
    pub attached: Vec<(String, String)>,
}

impl Default for Settings {
    /// As the SQLite built into Kagi has them: foreign keys hold.
    fn default() -> Self {
        Self {
            read_only: false,
            pragmas: [
                ("foreign_keys", true),
                ("ignore_check_constraints", false),
                ("recursive_triggers", false),
            ],
            attached: Vec::new(),
        }
    }
}

/// Where the file is and how to get there.
pub(super) struct Dial {
    /// The `ssh` to run.
    pub program: String,
    pub server: SshTunnel,
    /// The file, as the server names it.
    pub path: String,
    /// Ends each answer, and starts a cell [`text::whole`] wrote.
    pub mark: String,
}

impl Dial {
    pub fn new(program: &str, server: &SshTunnel, path: &str) -> Self {
        Self {
            program: program.to_owned(),
            server: server.clone(),
            path: path.to_owned(),
            mark: format!("kagi-{:016x}", random()),
        }
    }

    /// Runs `script` on the server once [`FIND`] has set `$f` to the file.
    pub fn run(&self, script: &str) -> Result<(Child, ChildStdin, ChildStdout, ChildStderr)> {
        let command = format!(
            "exec sh -c {} kagi {} {}",
            sh_quoted(&format!("{FIND}{script}")),
            sh_quoted(&self.path),
            self.mark
        );
        let mut child = crate::background_command(&self.program)
            .args(ssh::command_arguments(&self.server, command))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                Error::Connection(format!("Could not start {}: {error}", self.program))
            })?;
        match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
            (Some(stdin), Some(stdout), Some(stderr)) => Ok((child, stdin, stdout, stderr)),
            _ => Err(Error::Connection("ssh has no input or output".into())),
        }
    }

    /// What [`FIND`] refused the file for, by its `word`.
    pub fn refusal(&self, word: &str) -> Option<Error> {
        let host = &self.server.host;
        let problem = match word {
            "no-file" => format!("{} does not exist on {host}", self.path),
            "no-access" => format!("{} can't be read by the user on {host}", self.path),
            "no-database" => format!("{}: file is not a database", self.path),
            "no-program" => {
                format!("{host} has no sqlite3 program: install it there to open its files")
            }
            _ => return None,
        };
        Some(Error::Connection(problem))
    }
}

/// Why a shell gave no answer: it left, having said this on stderr.
pub(super) struct Left(pub String);

/// What a statement gave: its rows, the first their names (none without a row), or its error.
pub(super) type Answer = Result<Vec<Vec<Value>>>;

/// A shell's process, for stopping it from another thread.
#[derive(Clone)]
pub(super) struct Process {
    /// Its id on the server.
    pub pid: u32,
    child: Arc<Mutex<Child>>,
}

impl Process {
    fn child(&self) -> MutexGuard<'_, Child> {
        self.child.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stops ssh here, whatever becomes of the shell.
    pub fn kill(&self) {
        self.child().kill().ok();
    }
}

pub(super) struct Shell {
    // `None` only while dropping, when closing it tells the shell to leave.
    stdin: Option<BufWriter<ChildStdin>>,
    out: Receiver<Block>,
    err: Receiver<Block>,
    mark: String,
    pub process: Process,
    pub version: String,
}

/// What came before a mark, or before the end.
pub(super) enum Block {
    Marked(Vec<u8>),
    End(Vec<u8>),
}

impl Shell {
    /**
     * Signs in and opens the file.
     *
     * # Errors
     * [`Error::Connection`] when ssh can't sign in, the file or `sqlite3` isn't there, or it
     * isn't a database.
     */
    pub fn open(dial: &Dial, settings: &Settings) -> Result<Self> {
        let (child, stdin, stdout, stderr) = dial.run(START)?;
        let mut shell = Self {
            stdin: Some(BufWriter::new(stdin)),
            out: blocks(stdout, &dial.mark),
            err: blocks(stderr, &dial.mark),
            mark: dial.mark.clone(),
            process: Process {
                pid: 0,
                child: Arc::new(Mutex::new(child)),
            },
            version: String::new(),
        };
        shell.greet(dial)?;
        shell.set_up(dial, settings)?;
        Ok(shell)
    }

    /// Waits for the start script's line, past whatever the server's profile prints.
    fn greet(&mut self, dial: &Dial) -> Result<()> {
        let said = match self.out.recv_timeout(ssh::READY_WITHIN) {
            Ok(Block::Marked(said)) => said,
            Ok(Block::End(_)) | Err(RecvTimeoutError::Disconnected) => {
                return Err(ssh::refused(&dial.server.host, &self.last_words()));
            }
            Err(RecvTimeoutError::Timeout) => {
                self.process.kill();
                return Err(Error::Connection(format!(
                    "{} did not answer within {} seconds",
                    dial.server.host,
                    ssh::READY_WITHIN.as_secs()
                )));
            }
        };
        let said = String::from_utf8_lossy(&said);
        let mut words = said.lines().last().unwrap_or_default().split(' ').skip(1);
        let first = words.next().unwrap_or_default();
        if let Some(refusal) = dial.refusal(first) {
            return Err(refusal);
        }
        let version = words.next().unwrap_or_default().to_owned();
        if let (Ok(pid), true) = (first.parse(), new_enough(&version)) {
            self.process.pid = pid;
            self.version = version;
            return Ok(());
        }
        let (major, minor) = OLDEST;
        Err(Error::Connection(format!(
            "{} has sqlite3 {version}; Kagi needs {major}.{minor} or newer",
            dial.server.host
        )))
    }

    fn set_up(&mut self, dial: &Dial, settings: &Settings) -> Result<()> {
        let failed = |message: String| Error::Connection(format!("{}: {message}", dial.path));
        // Reading the schema shows a file that is no database.
        let mut statements = vec![
            decimals_sql(),
            // A view or trigger in the file could otherwise run programs there through `edit()`.
            "PRAGMA trusted_schema = OFF".into(),
            "PRAGMA schema_version".into(),
        ];
        statements.extend(
            settings
                .pragmas
                .iter()
                .chain([&("query_only", settings.read_only)])
                .map(|(name, on)| format!("PRAGMA {name} = {}", u8::from(*on))),
        );
        let needed = statements.len() - 1;
        statements.extend(settings.attached.iter().map(|(_, sql)| sql.clone()));
        let sent = self
            .send(".explain off\n.headers on\n.mode quote\n.timeout 5000\n")
            .and_then(|()| self.ask(&statements));
        let answers = sent.map_err(|Left(said)| {
            text::error(&said).map_or_else(|| ssh::refused(&dial.server.host, &said), failed)
        })?;
        let mut answers = answers.into_iter();
        let decimals = answers.next().and_then(Result::ok).unwrap_or_default();
        // An attached file gone since is missed by the statement that names it, not by all.
        for answer in answers.take(needed) {
            answer.map_err(|error| failed(error.to_string()))?;
        }
        if !are_exact(&decimals) {
            return Err(Error::Connection(format!(
                "{} has sqlite3 {}, which writes some decimal numbers wrong on its processor: \
                 install a newer one there",
                dial.server.host, self.version
            )));
        }
        Ok(())
    }

    /// The answers to `statements`, each [`text::prepared`]; one that fails doesn't stop the next.
    pub fn ask(&mut self, statements: &[String]) -> Result<Vec<Answer>, Left> {
        for statement in statements {
            self.send(statement)?;
            self.end_statement()?;
        }
        self.flush()?;
        statements.iter().map(|_| self.answer()).collect()
    }

    /**
     * Runs `statements` as one, in a shell of its own: the first to fail ends the shell, so none
     * after it runs. `.bail` counts errors from the shell's start, so only a new one can do it.
     */
    pub fn run_all(&mut self, statements: impl Iterator<Item = String>) -> Result<Answer, Left> {
        self.send(".bail on\n.headers off\n")?;
        for statement in statements {
            self.send(&statement)?;
            self.send("\n;\n")?;
        }
        self.end_statement()?;
        self.flush()?;
        self.answer()
    }

    /// Closes a statement (after a line comment too) and marks where both its outputs end.
    fn end_statement(&mut self) -> Result<(), Left> {
        let mark = &self.mark;
        let end = format!("\n;\n.print {mark}\n.output stderr\n.print {mark}\n.output stdout\n");
        self.send(&end)
    }

    fn answer(&mut self) -> Result<Answer, Left> {
        let Ok(Block::Marked(out)) = self.out.recv() else {
            return Err(Left(self.last_words()));
        };
        let said = match self.err.recv() {
            Ok(Block::Marked(said)) => said,
            Ok(Block::End(said)) => {
                return Err(Left(String::from_utf8_lossy(&said).into_owned()));
            }
            Err(_) => return Err(Left(String::new())),
        };
        if let Some(message) = text::error(&String::from_utf8_lossy(&said)) {
            return Ok(Err(Error::Query(message)));
        }
        Ok(text::rows(&out, &self.mark)
            .ok_or_else(|| Error::Query("sqlite3 answered in a form Kagi can't read".into())))
    }

    fn send(&mut self, text: &str) -> Result<(), Left> {
        self.write(|stdin| stdin.write_all(text.as_bytes()))
    }

    fn flush(&mut self) -> Result<(), Left> {
        self.write(BufWriter::flush)
    }

    fn write(
        &mut self,
        write: impl FnOnce(&mut BufWriter<ChildStdin>) -> std::io::Result<()>,
    ) -> Result<(), Left> {
        match self.stdin.as_mut().map(write) {
            Some(Ok(())) => Ok(()),
            _ => Err(Left(self.last_words())),
        }
    }

    /// What a shell that is leaving said on stderr, past the marks.
    fn last_words(&mut self) -> String {
        let mut said = Vec::new();
        while let Ok(block) = self.err.recv_timeout(LEAVES_WITHIN) {
            match block {
                Block::Marked(text) => said.extend(text),
                Block::End(text) => {
                    said.extend(text);
                    break;
                }
            }
        }
        String::from_utf8_lossy(&said).into_owned()
    }
}

impl Drop for Shell {
    /// The shell leaves when its input ends, rolling back what is open; ssh with it.
    fn drop(&mut self) {
        if let Some(stdin) = self.stdin.take() {
            // Not flushed: a half-sent statement must not run.
            drop(stdin.into_parts());
        }
        let deadline = Instant::now() + LEAVES_WITHIN;
        let mut child = self.process.child();
        while matches!(child.try_wait(), Ok(None)) {
            if Instant::now() >= deadline {
                child.kill().ok();
                child.wait().ok();
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Hundredths and sevenths: old versions print some wrong where C has no wider float (Apple silicon).
fn decimals() -> impl Iterator<Item = (u32, u32)> {
    (1..=100).map(|n| (n * 7919 + 13, if n % 2 == 0 { 100 } else { 7 }))
}

fn decimals_sql() -> String {
    let all: Vec<String> = decimals().map(|(n, by)| format!("{n}/{by}.0")).collect();
    format!("SELECT {}", all.join(", "))
}

fn are_exact(answer: &[Vec<Value>]) -> bool {
    answer.get(1).is_some_and(|row| {
        row.iter()
            .cloned()
            .eq(decimals().map(|(n, by)| Value::Float(f64::from(n) / f64::from(by))))
    })
}

/// Reads `from` on a thread of its own, so neither side ever waits for the other to read.
pub(super) fn blocks(from: impl Read + Send + 'static, mark: &str) -> Receiver<Block> {
    let (sender, receiver) = channel();
    let mark = format!("{mark}\n").into_bytes();
    thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut block = Vec::new();
        loop {
            let line = block.len();
            match from.read_until(b'\n', &mut block) {
                Ok(0) | Err(_) => {
                    let _ = sender.send(Block::End(block));
                    return;
                }
                Ok(_) if block[line..] == *mark => {
                    block.truncate(line);
                    if sender
                        .send(Block::Marked(std::mem::take(&mut block)))
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(_) => {}
            }
        }
    });
    receiver
}

/// `text` as one word for the server's shell.
fn sh_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Unguessable enough that no cell holds the mark: the standard library's seeded hasher.
fn random() -> u64 {
    std::hash::RandomState::new().build_hasher().finish()
}

fn new_enough(version: &str) -> bool {
    let mut parts = version.split('.').map(|part| part.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= OLDEST
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(new_enough("3.31.0"));
        assert!(new_enough("3.100.1"));
        assert!(new_enough("4.0"));
        assert!(!new_enough("3.7.17"));
        assert!(!new_enough("3.30.1"));
        assert!(!new_enough(""));
    }

    #[test]
    fn a_decimal_off_by_its_last_bit_is_noticed() {
        let mut row: Vec<Value> = decimals()
            .map(|(n, by)| Value::Float(f64::from(n) / f64::from(by)))
            .collect();
        assert!(are_exact(&[Vec::new(), row.clone()]));
        if let Some(Value::Float(last)) = row.last_mut() {
            *last = last.next_up();
        }
        assert!(!are_exact(&[Vec::new(), row]));
        assert!(!are_exact(&[]));
    }

    #[test]
    fn a_path_stays_one_word() {
        assert_eq!(sh_quoted("a b's $x"), r"'a b'\''s $x'");
    }
}
