//! A copy of a file on an SSH server, for a dump or a backup.

use std::{
    io::{BufRead as _, BufReader, Read},
    path::Path,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use kagi_core::{Durability, Error, PartFile, Result, SshTunnel};

use super::{
    shell::{Block, Dial, LEAVES_WITHIN, blocks},
    text,
};
use crate::programs::ssh;

/*
 * `VACUUM INTO` a private folder there, as the file itself can change while it is read, then
 * sent; the folder goes however it ends (a stop here closes its output).
 */
const COPY: &str = r#"trap 'exit 1' HUP INT TERM PIPE
d=$(mktemp -d) || exit 1
trap 'rm -rf "$d"' EXIT
sqlite3 -batch -init /dev/null "$f" ".timeout 5000" "VACUUM INTO '$d/copy'" >&2 || exit 1
echo "kagi copied"; echo "$2"
cat "$d/copy" || exit 1
exit 0"#;

/**
 * Copies the database at `path` on `server` to the local file `to`, whole or not at all, running
 * `program` as ssh.
 *
 * # Errors
 * [`Error::Cancelled`] once `cancel` is set, [`Error::Connection`] when ssh can't sign in or the
 * file isn't there, [`Error::Query`] when it can't be copied or written here.
 */
pub(crate) fn copy_file(
    program: &str,
    server: &SshTunnel,
    path: &str,
    to: &Path,
    on_line: &mut dyn FnMut(String),
    cancel: &AtomicBool,
) -> Result<()> {
    let dial = Dial::new(program, server, path);
    on_line(format!("Copying {path} on {}", server.host));
    let (child, stdin, stdout, stderr) = dial.run(COPY)?;
    drop(stdin);
    let said = blocks(stderr, &dial.mark);
    let child = Mutex::new(child);
    let kill = || {
        let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
        child.kill().ok();
    };
    let done = AtomicBool::new(false);
    let received = thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    return kill();
                }
                thread::sleep(Duration::from_millis(100));
            }
        });
        let received = receive(stdout, &dial, to, on_line);
        done.store(true, Ordering::Relaxed);
        received
    });
    if received.is_err() {
        kill();
    }
    let ended = child
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .wait();
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    match received? {
        // Only a whole copy ends well: `cat` and the connection both did.
        Some(part) if ended.is_ok_and(|status| status.success()) => {
            part.commit(Durability::Durable).map_err(|e| unwritten(&e))
        }
        _ => {
            let said = match said.recv_timeout(LEAVES_WITHIN) {
                Ok(Block::Marked(said) | Block::End(said)) => said,
                Err(_) => Vec::new(),
            };
            Err(failure(server, &String::from_utf8_lossy(&said)))
        }
    }
}

/// The copy as it arrives, past what the server's profile prints; `None` when it never began.
fn receive(
    from: impl Read,
    dial: &Dial,
    to: &Path,
    on_line: &mut dyn FnMut(String),
) -> Result<Option<PartFile>> {
    let mut from = BufReader::new(from);
    let mark = format!("{}\n", dial.mark);
    let (mut line, mut last) = (Vec::new(), Vec::new());
    loop {
        line.clear();
        if !matches!(from.read_until(b'\n', &mut line), Ok(1..)) {
            return Ok(None);
        }
        if line == mark.as_bytes() {
            break;
        }
        std::mem::swap(&mut line, &mut last);
    }
    let last = String::from_utf8_lossy(&last);
    if let Some(refusal) = dial.refusal(last.trim_end().trim_start_matches("kagi ")) {
        return Err(refusal);
    }
    on_line(format!("Receiving it into {}", to.display()));
    let mut part = PartFile::create(to).map_err(|error| unwritten(&error))?;
    std::io::copy(&mut from, &mut part).map_err(|error| unwritten(&error))?;
    Ok(Some(part))
}

fn unwritten(error: &std::io::Error) -> Error {
    Error::Query(format!("Could not write the file: {error}"))
}

fn failure(server: &SshTunnel, said: &str) -> Error {
    match text::error(said) {
        Some(why) => Error::Query(why),
        None => ssh::refused(&server.host, said),
    }
}
