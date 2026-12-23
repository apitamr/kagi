/*!
 * Stopping a running command: each carries a `comment` naming it, so a cancel finds it with
 * `$currentOp` and ends it with `killOp`.
 */

use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicU64, Ordering},
};

use bson::{Bson, doc};
use kagi_core::{Canceller, Error, Result};
use mongodb::sync::Client;

/// Which command runs now, by the comment it carries.
#[derive(Clone, Default)]
pub struct Running {
    tag: Arc<Mutex<Option<String>>>,
    next: Arc<AtomicU64>,
}

impl Running {
    /// Marks a command as running and returns the comment it must carry, until the guard drops.
    pub fn start(&self) -> (String, RunningGuard) {
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        let tag = format!("kagi:{}:{n}", std::process::id());
        *self.tag.lock().unwrap_or_else(PoisonError::into_inner) = Some(tag.clone());
        (
            tag,
            RunningGuard {
                tag: self.tag.clone(),
            },
        )
    }

    fn current(&self) -> Option<String> {
        self.tag
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Clears the running command when dropped.
pub struct RunningGuard {
    tag: Arc<Mutex<Option<String>>>,
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        *self.tag.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Ends the running command on the server.
pub struct MongoCanceller {
    pub client: Client,
    pub running: Running,
}

impl Canceller for MongoCanceller {
    fn cancel(&self) -> Result<()> {
        let Some(tag) = self.running.current() else {
            return Ok(());
        };
        let admin = self.client.database("admin");
        let found = admin
            .aggregate([
                doc! { "$currentOp": { "allUsers": true } },
                doc! { "$match": { "command.comment": &tag } },
                doc! { "$project": { "opid": 1 } },
            ])
            .run()
            .map_err(stop_error)?;
        for op in found {
            let op = op.map_err(stop_error)?;
            if let Some(opid) = op.get("opid").filter(|id| !matches!(id, Bson::Null)) {
                admin
                    .run_command(doc! { "killOp": 1, "op": opid.clone() })
                    .run()
                    .map_err(stop_error)?;
            }
        }
        Ok(())
    }
}

fn stop_error(error: mongodb::error::Error) -> Error {
    Error::Connection(format!("Could not stop the command: {error}"))
}
