/*!
 * MongoDB's database tools, downloaded by Kagi where none are installed: checked against
 * MongoDB's checksum and signature and unpacked into the data folder's `tools`. Asked for, never
 * on its own.
 */

use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use kagi_core::{
    Cpu, Durability, Error, MONGO_APPLE_TEAM, MONGO_TOOLS_FEED, PartFile, Result, ToolBuild,
    ToolSigning, ToolSystem, tool_in_archive, verify_tool_signature,
};

use crate::platform::{
    http::{self, Hashing},
    storage,
};

const FOLDER: &str = "mongodb-database-tools";
const VERSION_FILE: &str = "VERSION";
/// The most the feed may be: it lists every release.
const FEED_CAP: u64 = 16 << 20;
const SAY_EVERY: u64 = 256 << 10;

/// What a download says as it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A step, for the log.
    Line(String),
    /// Bytes downloaded so far, of the whole where the server said.
    Bytes(u64, Option<u64>),
}

/// Where the downloaded tools are (or would go).
pub fn folder() -> Result<PathBuf> {
    storage::tools_path().map(|tools| tools.join(FOLDER))
}

/// Tells dumps to look in the downloaded tools' folder; at start.
pub fn register() {
    if let Ok(folder) = folder() {
        kagi_drivers::use_downloaded_tools(folder);
    }
}

/// The version downloaded, `None` when there are none.
pub fn version() -> Option<String> {
    let text = std::fs::read_to_string(folder().ok()?.join(VERSION_FILE)).ok()?;
    Some(text.trim().to_owned()).filter(|v| !v.is_empty())
}

/// Removes the downloaded tools.
pub fn remove() -> Result<()> {
    let folder = folder()?;
    match std::fs::remove_dir_all(&folder) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Error::Storage(format!(
            "{} could not be removed: {error}",
            folder.display()
        ))),
        _ => Ok(()),
    }
}

/**
 * Downloads the newest tools for this machine and puts them in place; stops when `cancel`
 * turns true. Returns the version. Blocks.
 */
pub fn download(say: &mut dyn FnMut(Step), cancel: &AtomicBool) -> Result<String> {
    download_into(&storage::tools_path()?, say, cancel)
}

fn download_into(tools: &Path, say: &mut dyn FnMut(Step), cancel: &AtomicBool) -> Result<String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let cpu = Cpu::current().ok_or_else(|| {
        Error::Update("MongoDB publishes no database tools for this processor".into())
    })?;
    let agent = http::agent(http::Timeouts {
        connect: Duration::from_secs(15),
        answer: Duration::from_secs(30),
        body: Duration::from_mins(30),
    });
    say(Step::Line(
        "Looking up MongoDB's newest database tools".into(),
    ));
    let feed = agent
        .get(MONGO_TOOLS_FEED)
        .call()
        .and_then(|mut answer| {
            answer
                .body_mut()
                .with_config()
                .limit(FEED_CAP)
                .read_to_string()
        })
        .map_err(|error| Error::Update(format!("MongoDB's list of downloads: {error}")))?;
    let build = kagi_core::pick_tool_build(&feed, &system(), cpu)?;
    std::fs::create_dir_all(tools).map_err(|error| written(tools, &error))?;
    let archive = tools.join(build.file_name());
    fetch(&agent, &build, &archive, say, cancel)?;
    if let Err(error) = signed_by_mongodb(&agent, &build, &archive) {
        std::fs::remove_file(&archive).ok();
        return Err(error);
    }
    say(Step::Line(
        "Checked against MongoDB's checksum and signature; unpacking".into(),
    ));
    let unpacked = unpack(&build, &archive, tools);
    std::fs::remove_file(&archive).ok();
    unpacked?;
    say(Step::Line(format!(
        "MongoDB's database tools {} are installed for Kagi",
        build.version
    )));
    Ok(build.version)
}

const SIGNATURE_CAP: u64 = 64 << 10;

/// A macOS build's programs are checked once out instead ([`code_signed`]).
fn signed_by_mongodb(agent: &ureq::Agent, build: &ToolBuild, archive: &Path) -> Result<()> {
    let ToolSigning::Pgp(url) = &build.signing else {
        return Ok(());
    };
    let signature = agent
        .get(url)
        .call()
        .and_then(|mut answer| {
            answer
                .body_mut()
                .with_config()
                .limit(SIGNATURE_CAP)
                .read_to_string()
        })
        .map_err(|error| Error::Update(format!("MongoDB's signature for the tools: {error}")))?;
    let bytes = std::fs::read(archive).map_err(|error| written(archive, &error))?;
    verify_tool_signature(&bytes, &signature)
}

fn code_signed(program: &Path) -> Result<()> {
    let requirement =
        format!("=anchor apple generic and certificate leaf[subject.OU] = \"{MONGO_APPLE_TEAM}\"");
    let checked = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "-R"])
        .arg(requirement)
        .arg(program)
        .output()
        .map_err(|error| Error::Update(format!("codesign didn't run: {error}")))?;
    if checked.status.success() {
        Ok(())
    } else {
        Err(Error::Update(format!(
            "{} isn't signed by MongoDB, so it wasn't used: {}",
            program.display(),
            String::from_utf8_lossy(&checked.stderr).trim()
        )))
    }
}

fn system() -> ToolSystem {
    if cfg!(target_os = "macos") {
        ToolSystem::Mac
    } else if cfg!(target_os = "windows") {
        ToolSystem::Windows
    } else {
        ToolSystem::Linux(std::fs::read_to_string("/etc/os-release").unwrap_or_default())
    }
}

/// Put at `path` only once whole and matching its hash.
fn fetch(
    agent: &ureq::Agent,
    build: &ToolBuild,
    path: &Path,
    say: &mut dyn FnMut(Step),
    cancel: &AtomicBool,
) -> Result<()> {
    let failed = |error: &dyn std::fmt::Display| {
        Error::Update(format!("{} didn't download: {error}", build.file_name()))
    };
    let mut answer = agent.get(&build.url).call().map_err(|e| failed(&e))?;
    let size = answer.body().content_length();
    say(Step::Line(format!(
        "Downloading MongoDB's database tools {}{}",
        build.version,
        size.map_or_default(|bytes| format!(" ({})", kagi_core::size_text(bytes)))
    )));
    say(Step::Bytes(0, size));
    let file = PartFile::create(path).map_err(|error| written(path, &error))?;
    let mut out = Hashing::new(file);
    let mut body = answer.body_mut().as_reader();
    let mut buffer = vec![0; 64 << 10];
    let (mut got, mut said) = (0_u64, 0_u64);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let read = body.read(&mut buffer).map_err(|e| failed(&e))?;
        let Some(chunk) = buffer.get(..read).filter(|c| !c.is_empty()) else {
            break;
        };
        out.write_all(chunk)
            .map_err(|error| written(path, &error))?;
        got += chunk.len() as u64;
        if got - said >= SAY_EVERY {
            said = got;
            say(Step::Bytes(got, size));
        }
    }
    let (file, matches) = out.finish(&build.sha256);
    if matches {
        file.commit(Durability::Cache)
            .map_err(|error| written(path, &error))
    } else {
        Err(Error::Update(format!(
            "{} doesn't match the checksum MongoDB gives; it wasn't used.",
            build.file_name()
        )))
    }
}

/// Replaces what was there only once all are out.
fn unpack(build: &ToolBuild, archive: &Path, tools: &Path) -> Result<()> {
    let staging = tools.join(format!(".{FOLDER}-new"));
    std::fs::remove_dir_all(&staging).ok();
    // Whatever fails, nothing half unpacked is left behind.
    let unpacked = unpack_into(build, archive, &staging)
        .and_then(|()| {
            if build.signing != ToolSigning::AppleTeam {
                return Ok(());
            }
            kagi_core::MONGO_TOOLS
                .iter()
                .try_for_each(|program| code_signed(&staging.join(program)))
        })
        .and_then(|()| {
            let version_file = staging.join(VERSION_FILE);
            std::fs::write(&version_file, &build.version)
                .map_err(|error| written(&version_file, &error))
        });
    if let Err(error) = unpacked {
        std::fs::remove_dir_all(&staging).ok();
        return Err(error);
    }
    swap_in(
        &staging,
        &tools.join(FOLDER),
        &tools.join(format!(".{FOLDER}-old")),
    )
}

/// The tools there before are kept at `aside` until the new ones are in, then put back on failure.
fn swap_in(staging: &Path, folder: &Path, aside: &Path) -> Result<()> {
    std::fs::remove_dir_all(aside).ok();
    let had = folder.exists();
    if had {
        std::fs::rename(folder, aside).map_err(|error| written(folder, &error))?;
    }
    if let Err(error) = std::fs::rename(staging, folder) {
        if had {
            std::fs::rename(aside, folder).ok();
        }
        std::fs::remove_dir_all(staging).ok();
        return Err(written(folder, &error));
    }
    std::fs::remove_dir_all(aside).ok();
    Ok(())
}

fn unpack_into(build: &ToolBuild, archive: &Path, staging: &Path) -> Result<()> {
    std::fs::create_dir_all(staging).map_err(|error| written(staging, &error))?;
    let file = File::open(archive).map_err(|error| written(archive, &error))?;
    let unreadable =
        |error: &dyn std::fmt::Display| Error::Update(format!("{}: {error}", build.file_name()));
    let mut taken = Vec::new();
    let mut take = |name: &str, entry: &mut dyn Read| -> Result<()> {
        let Some(program) = tool_in_archive(name) else {
            return Ok(());
        };
        let file_name = Path::new(&name.replace('\\', "/"))
            .file_name()
            .map_or_default(std::ffi::OsStr::to_os_string);
        let target = staging.join(file_name);
        let mut out = PartFile::create(&target).map_err(|error| written(&target, &error))?;
        std::io::copy(entry, &mut out).map_err(|error| written(&target, &error))?;
        out.executable()
            .and_then(|()| out.commit(Durability::Cache))
            .map_err(|error| written(&target, &error))?;
        taken.push(program);
        Ok(())
    };
    if build.is_tarball() {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
        for entry in tar.entries().map_err(|e| unreadable(&e))? {
            let mut entry = entry.map_err(|e| unreadable(&e))?;
            let name = entry.path().map_err(|e| unreadable(&e))?;
            let name = name.to_string_lossy().into_owned();
            take(&name, &mut entry)?;
        }
    } else {
        let mut zip = zip::ZipArchive::new(file).map_err(|e| unreadable(&e))?;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).map_err(|e| unreadable(&e))?;
            let name = entry.name().map_err(|e| unreadable(&e))?.into_owned();
            take(&name, &mut entry)?;
        }
    }
    match kagi_core::MONGO_TOOLS
        .into_iter()
        .find(|program| !taken.contains(program))
    {
        Some(program) => Err(Error::Update(format!(
            "{} holds no {program}",
            build.file_name()
        ))),
        None => Ok(()),
    }
}

fn written(path: &Path, error: &std::io::Error) -> Error {
    Error::Storage(format!("{} could not be written: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default)]
    struct Lines(Vec<String>, u64);

    impl Lines {
        fn say(&mut self) -> impl FnMut(Step) + '_ {
            |progress| match progress {
                Step::Line(line) => self.0.push(line),
                Step::Bytes(got, _) => {
                    assert!(got >= self.1, "progress only grows");
                    self.1 = got;
                }
            }
        }
    }

    #[test]
    #[ignore = "downloads about 80 MB from mongodb.org: KAGI_TEST_MONGO_TOOLS_DOWNLOAD=1"]
    fn downloads_checks_and_unpacks_the_tools() {
        assert!(std::env::var_os("KAGI_TEST_MONGO_TOOLS_DOWNLOAD").is_some());
        let tools = tempfile::tempdir().unwrap();
        let mut lines = Lines::default();
        let done = download_into(tools.path(), &mut lines.say(), &AtomicBool::new(false));
        let version = done.unwrap_or_else(|error| panic!("{error}: {lines:#?}"));
        let folder = tools.path().join(FOLDER);
        assert_eq!(
            std::fs::read_to_string(folder.join(VERSION_FILE)).unwrap(),
            version
        );
        let ran = std::process::Command::new(folder.join("mongodump"))
            .arg("--version")
            .output()
            .unwrap();
        assert!(ran.status.success());
        assert!(String::from_utf8_lossy(&ran.stdout).contains(&version));
        assert!(folder.join("mongorestore").is_file());
        assert!(lines.1 > 50 << 20, "the bytes were told: {lines:?}");
        let left: Vec<_> = std::fs::read_dir(tools.path()).unwrap().collect();
        assert_eq!(left.len(), 1, "the archive and staging are gone");
    }

    #[test]
    #[ignore = "downloads about 50 MB from mongodb.org: KAGI_TEST_MONGO_TOOLS_DOWNLOAD=1"]
    fn a_linux_build_is_checked_by_mongodbs_signature() {
        assert!(std::env::var_os("KAGI_TEST_MONGO_TOOLS_DOWNLOAD").is_some());
        let agent = http::agent(http::Timeouts {
            connect: Duration::from_secs(15),
            answer: Duration::from_secs(30),
            body: Duration::from_mins(10),
        });
        let feed = agent
            .get(MONGO_TOOLS_FEED)
            .call()
            .unwrap()
            .body_mut()
            .with_config()
            .limit(FEED_CAP)
            .read_to_string()
            .unwrap();
        let ubuntu = ToolSystem::Linux("ID=ubuntu\nVERSION_ID=24.04\n".into());
        let build = kagi_core::pick_tool_build(&feed, &ubuntu, Cpu::X86_64).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let archive = folder.path().join(build.file_name());
        fetch(
            &agent,
            &build,
            &archive,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        signed_by_mongodb(&agent, &build, &archive).expect("MongoDB's signature");
        let mut bytes = std::fs::read(&archive).unwrap();
        bytes[1000] ^= 1;
        std::fs::write(&archive, bytes).unwrap();
        assert!(signed_by_mongodb(&agent, &build, &archive).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_program_not_signed_by_mongodb_is_refused() {
        assert!(
            code_signed(Path::new("/bin/ls")).is_err(),
            "Apple's, not MongoDB's"
        );
    }

    #[test]
    fn new_tools_replace_the_old_and_a_failed_swap_keeps_them() {
        let tools = tempfile::tempdir().unwrap();
        let (staging, folder, aside) = (
            tools.path().join("new"),
            tools.path().join("tools"),
            tools.path().join("old"),
        );
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(VERSION_FILE), "1").unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join(VERSION_FILE), "2").unwrap();
        swap_in(&staging, &folder, &aside).unwrap();
        assert_eq!(
            std::fs::read_to_string(folder.join(VERSION_FILE)).unwrap(),
            "2"
        );
        assert!(!aside.exists() && !staging.exists());
        assert!(swap_in(&staging, &folder, &aside).is_err());
        assert_eq!(
            std::fs::read_to_string(folder.join(VERSION_FILE)).unwrap(),
            "2"
        );
    }

    #[test]
    fn a_cancelled_download_stops_before_writing_anything() {
        let tools = tempfile::tempdir().unwrap();
        let mut lines = Lines::default();
        let stopped = download_into(tools.path(), &mut lines.say(), &AtomicBool::new(true));
        assert!(matches!(stopped, Err(Error::Cancelled)));
        assert!(!tools.path().join(FOLDER).exists());
    }
}
