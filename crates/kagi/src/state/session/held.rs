//! The driver's session behind a [`LiveSession`](super::LiveSession), closed off the UI thread.

use std::{
    ops::Deref,
    sync::{Arc, Mutex},
};

use kagi_core::{
    BrowseRequest, Canceller, Catalog, EditTarget, Error, QueryRequest, Result, ResultSet,
    RowChange, Session, TableStructure,
};

/// The open session every clone of a `LiveSession` shares.
pub(super) struct Held(Mutex<Box<dyn Session>>);

impl Held {
    pub(super) fn new(session: Box<dyn Session>) -> Self {
        Self(Mutex::new(session))
    }
}

impl Deref for Held {
    type Target = Mutex<Box<dyn Session>>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for Held {
    /**
     * Closing a connection can wait on the network: PostgreSQL's client
     * waits for its server to hang up, an SSH tunnel for ssh to exit,
     * SQL Server's runtime for its tasks. The last reference often goes on
     * the UI thread (a disconnect, a closed window), which would freeze;
     * a thread of its own waits instead.
     */
    fn drop(&mut self) {
        let held = match self.0.get_mut() {
            Ok(session) => session,
            Err(poisoned) => poisoned.into_inner(),
        };
        let session = std::mem::replace(held, Box::new(Closed));
        // Should no thread start, the session closes here after all.
        let _ = std::thread::Builder::new()
            .name("kagi-close-session".into())
            .spawn(move || drop(session));
    }
}

/**
 * What a session leaves behind once closed: every call says so, and
 * nothing opens it again (the error isn't a lost connection).
 */
struct Closed;

const CLOSED: &str = "This connection is closed";

fn closed<T>() -> Result<T> {
    Err(Error::Connection(CLOSED.into()))
}

impl Canceller for Closed {
    fn cancel(&self) -> Result<()> {
        Ok(())
    }
}

impl Session for Closed {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(Closed)
    }

    fn catalog(&mut self) -> Result<Catalog> {
        closed()
    }

    fn structure(&mut self, _: Option<&str>, _: &str) -> Result<TableStructure> {
        closed()
    }

    fn execute(&mut self, _: &QueryRequest) -> Result<ResultSet> {
        closed()
    }

    fn browse(&mut self, _: &BrowseRequest) -> Result<ResultSet> {
        closed()
    }

    fn count(&mut self, _: &BrowseRequest) -> Result<u64> {
        closed()
    }

    fn apply(&mut self, _: &EditTarget, _: &[RowChange]) -> Result<u64> {
        closed()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::mpsc,
        thread::{self, ThreadId},
    };

    use super::*;

    struct Watched(mpsc::Sender<ThreadId>);

    impl Drop for Watched {
        fn drop(&mut self) {
            let _ = self.0.send(thread::current().id());
        }
    }

    impl Session for Watched {
        fn canceller(&self) -> Arc<dyn Canceller> {
            Arc::new(Closed)
        }
        fn catalog(&mut self) -> Result<Catalog> {
            closed()
        }
        fn structure(&mut self, _: Option<&str>, _: &str) -> Result<TableStructure> {
            closed()
        }
        fn execute(&mut self, _: &QueryRequest) -> Result<ResultSet> {
            closed()
        }
        fn browse(&mut self, _: &BrowseRequest) -> Result<ResultSet> {
            closed()
        }
        fn count(&mut self, _: &BrowseRequest) -> Result<u64> {
            closed()
        }
        fn apply(&mut self, _: &EditTarget, _: &[RowChange]) -> Result<u64> {
            closed()
        }
    }

    #[test]
    fn the_session_closes_on_another_thread() {
        let (sender, closed_on) = mpsc::channel();
        drop(Held::new(Box::new(Watched(sender))));
        let thread = closed_on
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("it was dropped");
        assert_ne!(thread, thread::current().id());
    }
}
