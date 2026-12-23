use std::sync::Arc;

use crate::{
    Activity, AlterPlan, BrowseRequest, Catalog, ConnectionProfile, Databases, DbObject,
    DocumentChange, EditTarget, Engine, Error, Files, Kill, QueryRequest, Result, ResultSet,
    RowChange, SchemaKey, TableStructure, Wrap, run_wrapped,
};
/**
 * A database engine. Methods block, so callers run them on a background
 * executor.
 */
pub trait Driver: Send + Sync {
    /// The engine this driver speaks.
    fn engine(&self) -> Engine;

    /**
     * Opens a session for `profile`; the password comes separately, as
     * profiles never hold secrets.
     *
     * # Errors
     * [`crate::Error::Connection`] if the server can't be reached or rejects the credentials.
     */
    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>>;

    /**
     * [`Self::connect`], with a second secret where the engine takes one (Kafka's Schema Registry).
     *
     * # Errors
     * As [`Self::connect`].
     */
    fn connect_secrets(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
        _registry_secret: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        self.connect(profile, password)
    }
}

/**
 * Stops the statement running on a session, from another thread: the
 * session itself is busy (and locked) while its statement runs.
 */
pub trait Canceller: Send + Sync {
    /**
     * Asks the database to stop the running statement, which then fails
     * with the database's own error; the caller reports
     * [`Error::Cancelled`]. Does nothing when none is running.
     *
     * # Errors
     * [`Error::Connection`] if the request could not be sent.
     */
    fn cancel(&self) -> Result<()>;
}

/// Counts the rows a session receives on its own (a broker's messages), read without its lock.
pub trait Arrivals: Send + Sync {
    /// How many have arrived since the session opened.
    fn count(&self) -> u64;

    /// Whether arrivals add to table `table` of `namespace`, so its tab follows them.
    fn reach(&self, _namespace: Option<&str>, _table: &str) -> bool {
        true
    }
}

/// An open connection. Dropping it closes the connection.
pub trait Session: Send {
    /**
     * What stops this session's running statement from another thread.
     * Taken before the session is shared, since a cancel must not wait for
     * the statement it stops.
     */
    fn canceller(&self) -> Arc<dyn Canceller>;

    /// What moves its files to and from the disk, taken like [`Self::canceller`]; `None` where it keeps none.
    fn files(&self) -> Option<Arc<dyn Files>> {
        None
    }

    /// What counts the rows it receives on its own, taken like [`Self::canceller`].
    fn arrivals(&self) -> Option<Arc<dyn Arrivals>> {
        None
    }

    /**
     * Introspects namespaces, tables and columns.
     *
     * # Errors
     * [`crate::Error::Query`] if introspection fails.
     */
    fn catalog(&mut self) -> Result<Catalog>;

    /**
     * The columns, indexes and foreign keys of `namespace.table` (`None`: the default namespace).
     *
     * # Errors
     * [`crate::Error::Query`] if introspection fails.
     */
    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure>;

    /**
     * Every foreign key in `namespace`, read at once; `None` where only [`Self::structure`] reads them.
     *
     * # Errors
     * [`crate::Error::Query`] if introspection fails.
     */
    fn foreign_keys(&mut self, _namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        Ok(None)
    }

    /// The server's version as it reports it (`16.6`); `None` when it can't be read.
    fn server_version(&mut self) -> Option<String> {
        None
    }

    /// The [`crate::DatabaseType`] name of the server when it isn't the engine's own (`CockroachDB`).
    fn database_type(&self) -> Option<&'static str> {
        None
    }

    /**
     * The server's databases and the one this session is on; `None` where the engine has no such level.
     *
     * # Errors
     * [`crate::Error::Query`] if the list cannot be read.
     */
    fn databases(&mut self) -> Result<Option<Databases>> {
        Ok(None)
    }

    /**
     * The SQL that would create `object` as it is now.
     *
     * # Errors
     * [`crate::Error::Query`] if it cannot be read or is gone, or the engine has no such objects.
     */
    fn definition(&mut self, object: &DbObject) -> Result<String> {
        let _ = object;
        Err(Error::Query("This database has no such objects.".into()))
    }

    /**
     * Runs one statement and collects its rows.
     *
     * # Errors
     * [`crate::Error::Query`] if the server rejects the statement.
     */
    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet>;

    /**
     * Reads one page of a table, sorted and filtered by the database; `truncated` says whether another follows.
     *
     * # Errors
     * [`crate::Error::Query`] if the server rejects the query.
     */
    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet>;

    /**
     * Counts the table's rows that pass `request`'s filters.
     *
     * # Errors
     * As for [`Self::browse`].
     */
    fn count(&mut self, request: &BrowseRequest) -> Result<u64>;

    /**
     * Saves `changes` to `target` in one transaction, all or none; returns the rows written.
     *
     * # Errors
     * [`crate::Error::Query`] if a statement fails or a change doesn't touch exactly one row ([`stale_row`]).
     */
    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64>;

    /**
     * Saves edits to `target`'s documents (MongoDB's); returns the documents written.
     *
     * # Errors
     * [`crate::Error::Query`] if a value isn't Extended JSON, a write fails, or a document changed ([`stale_row`]).
     */
    fn apply_documents(
        &mut self,
        _target: &EditTarget,
        _changes: &[DocumentChange],
    ) -> Result<u64> {
        Err(Error::Query("These rows aren't documents".into()))
    }

    /**
     * Saves `changes` inside the transaction open on this session, leaving
     * it open: under a savepoint where the engine has them, so a failure
     * undoes only these.
     *
     * # Errors
     * As for [`Self::apply`]; refused by default, so an engine without it never commits what the user left open.
     */
    fn apply_in_transaction(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let _ = (target, changes);
        Err(Error::Query(
            "This database can't save inside a transaction: commit or roll it back first.".into(),
        ))
    }

    /// Whether a transaction is open, where the session knows; `None` where only the statements run tell.
    fn in_transaction(&self) -> Option<bool> {
        None
    }

    /**
     * The server's sessions and what each runs; `None` where the engine has no such list.
     *
     * # Errors
     * [`crate::Error::Query`] if the list can't be read.
     */
    fn activity(&mut self) -> Result<Option<Vec<Activity>>> {
        Ok(None)
    }

    /**
     * Stops session `id` of [`Self::activity`]: its statement, or the whole session.
     *
     * # Errors
     * [`crate::Error::Query`] if the server refuses or the engine can't stop that much.
     */
    fn kill(&mut self, _id: &str, _kill: Kill) -> Result<()> {
        Err(Error::Query(
            "This database has no sessions to stop.".into(),
        ))
    }

    /**
     * Puts the session in or out of the engine's own read-only mode; does nothing where it has none.
     *
     * # Errors
     * [`crate::Error::Query`] if the server refuses the setting.
     */
    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        let _ = read_only;
        Ok(())
    }

    /**
     * Runs `plan`'s statements in turn, in one transaction when the engine has transactional DDL.
     *
     * # Errors
     * [`crate::Error::Query`] with the failing statement's error.
     */
    fn alter(&mut self, plan: &AlterPlan) -> Result<()> {
        // A refused COMMIT (a locked SQLite file) is rolled back too.
        let wrap = plan.transactional.then_some(Wrap {
            mark: "BEGIN",
            keep: Some("COMMIT"),
            undo: "ROLLBACK",
        });
        run_wrapped(self, wrap, &plan.statements)
    }
}

/// The error for an update or delete that matched `matched` rows instead of one.
#[must_use]
pub fn stale_row(matched: u64) -> Error {
    Error::Query(format!(
        "{} Nothing was saved; run the query again.",
        row_changed(matched)
    ))
}

/// [`stale_row`]'s first sentence, for a save that says what it kept after it.
#[must_use]
pub fn row_changed(matched: u64) -> String {
    format!("A row changed or was removed since it was loaded ({matched} rows matched its key).")
}
