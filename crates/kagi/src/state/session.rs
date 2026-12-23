//! An open database session shared with background threads.

mod guarded_files;
mod held;
#[cfg(test)]
pub(crate) mod testing;

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError, atomic::AtomicBool},
    time::{Duration, Instant},
};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
use gpui::{App, Task};
use kagi_core::{
    Activity, AlterPlan, Arrivals, BrowseRequest, Canceller, Catalog, CommitMode, Databases,
    DbObject, Dialect, DocumentChange, EditTarget, Engine, Error, Files, Kill, Planner,
    QueryRequest, Result, ResultSet, RowChange, SafeMode, SchemaKey, Scope, Session,
    TableStructure, ToolReport, ToolTask, Transaction, TransactionSql, changes_data, run_wrapped,
};

/// One [`LiveSession::run`] or [`LiveSession::apply`], so that it and no other call can be stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RunId(u64);

#[derive(Default)]
struct Runs {
    last: u64,
    /// The run holding the session, and whether a cancel was sent for it.
    running: Option<(RunId, bool)>,
    /**
     * Runs waiting for the session; `true` once cancelled, so they are
     * skipped when their turn comes.
     */
    waiting: HashMap<RunId, bool>,
}

/// Opens the connection again, as it was first opened (through its SSH tunnel, with its password).
pub type Reopen = Arc<dyn Fn() -> Result<Box<dyn Session>> + Send + Sync>;

/**
 * Runs a dump or restore task on the session's database: the task, the file, each line the tool
 * says, and a switch that stops it.
 */
pub type ToolRunner = Arc<
    dyn Fn(&ToolTask, &Path, &mut dyn FnMut(String), &AtomicBool) -> Result<ToolReport>
        + Send
        + Sync,
>;

/**
 * A session that runs its work on the background executor, one call at a
 * time, so the UI thread never waits on the database.
 *
 * Every tab of a connection shares it, so a cancel must name its run:
 * stopping whatever holds the session would stop another tab's save.
 *
 * A connection that drops (a sleeping laptop, a restarted server) is
 * opened again by the call that finds it gone: a read is then tried once
 * more, while a statement or a save is not run twice but reported, to be
 * run again. Failing that, the next call tries again.
 */
#[derive(Clone)]
pub struct LiveSession {
    session: Arc<held::Held>,
    /**
     * Stops the running statement without waiting for the lock it holds;
     * replaced with the session's when it is opened again.
     */
    canceller: Arc<Mutex<Arc<dyn Canceller>>>,
    /// Moves files without the lock (object storage); replaced as the canceller is.
    files: Arc<Mutex<Option<Arc<dyn Files>>>>,
    /// Counts the rows a broker receives on its own; replaced as the canceller is.
    arrivals: Arc<Mutex<Option<Arc<dyn Arrivals>>>>,
    runs: Arc<Mutex<Runs>>,
    /// Shared by the clones, so an edit reaches every tab.
    safety: Arc<Mutex<(Engine, SafeMode)>>,
    transaction: Arc<Mutex<Transaction>>,
    reopen: Option<Reopen>,
    tools: Option<ToolRunner>,
    /// The server's type where it isn't its engine's own; see [`LiveSession::server`].
    database_type: Option<&'static str>,
    /// Told each time the connection was opened again: a transaction left open went with the old.
    reopened: Arc<Mutex<Vec<UnboundedSender<()>>>>,
}

/// Why a change was refused on a read-only connection.
pub const READ_ONLY: &str = "This connection is read-only: its safe mode refuses changes. \
     Edit the connection to change that (Advanced).";

const REOPENED: &str = "The connection had dropped and is open again. \
     Check whether it went through, then run it again.";

/// Whether a call that found the connection gone is tried again: reads are, changes aren't.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Again {
    Yes,
    No,
}

impl LiveSession {
    /// Wraps an open session, its safe mode off, not opened again if it drops.
    pub fn new(session: Box<dyn Session>) -> Self {
        Self {
            canceller: Arc::new(Mutex::new(session.canceller())),
            files: Arc::new(Mutex::new(session.files())),
            arrivals: Arc::new(Mutex::new(session.arrivals())),
            database_type: session.database_type(),
            session: Arc::new(held::Held::new(session)),
            runs: Arc::default(),
            safety: Arc::new(Mutex::new((Engine::Sqlite, SafeMode::Off))),
            transaction: Arc::new(Mutex::new(Transaction::new(
                Engine::Sqlite,
                CommitMode::Auto,
            ))),
            reopen: None,
            tools: None,
            reopened: Arc::default(),
        }
    }

    /// The session, opened again with `reopen` when it drops.
    #[must_use]
    pub fn reopening(mut self, reopen: Reopen) -> Self {
        self.reopen = Some(reopen);
        self
    }

    /// The session, dumped and restored with `tools`.
    #[must_use]
    pub fn with_tools(mut self, tools: ToolRunner) -> Self {
        self.tools = Some(tools);
        self
    }

    /// The server behind `dialect`: one speaking it with ways of its own, else the dialect's own.
    pub fn server(&self, dialect: Dialect) -> Planner {
        self.database_type
            .and_then(Planner::of_type)
            .unwrap_or(Planner::Dialect(dialect))
    }

    /// Whether a save on `engine`'s session is all or nothing.
    pub fn saves_whole(&self, engine: Engine) -> bool {
        engine.saves_whole() && self.has_transactions()
    }

    /// Whether the server has transactions: `CrateDB` takes `BEGIN` and does nothing.
    pub fn has_transactions(&self) -> bool {
        self.database_type
            .and_then(Planner::of_type)
            .is_none_or(Planner::has_transactions)
    }

    /// What `engine`'s session reaches, as the user knows it.
    pub fn type_label(&self, engine: Engine) -> &'static str {
        kagi_core::type_label(engine, self.database_type)
    }

    /// What moves its files, where it keeps files; writes are refused while read-only.
    pub fn files(&self) -> Option<Arc<dyn Files>> {
        let inner = lock_quiet(&self.files).clone()?;
        Some(Arc::new(guarded_files::GuardedFiles {
            inner,
            safety: self.safety.clone(),
        }))
    }

    /// How many rows it has received on its own; `None` unless it is a broker.
    pub fn arrivals(&self) -> Option<u64> {
        lock_quiet(&self.arrivals).as_ref().map(|a| a.count())
    }

    /// [`Self::arrivals`] where they add to table `table` of `namespace`, else `None`.
    pub fn arrivals_for(&self, namespace: Option<&str>, table: &str) -> Option<u64> {
        lock_quiet(&self.arrivals)
            .as_ref()
            .filter(|a| a.reach(namespace, table))
            .map(|a| a.count())
    }

    /// How to dump or restore its database, if it can be here.
    pub fn tools(&self) -> Option<ToolRunner> {
        self.tools.clone()
    }

    /// A receiver told each time the connection is opened again.
    pub fn watch_reopens(&self) -> UnboundedReceiver<()> {
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        lock_quiet(&self.reopened).push(sender);
        receiver
    }

    /// One a driver's panic left in any state is opened again first.
    fn hold(&self) -> Result<MutexGuard<'_, Box<dyn Session>>> {
        match self.session.lock() {
            Ok(session) => Ok(session),
            Err(poisoned) => {
                self.session.clear_poison();
                let mut session = poisoned.into_inner();
                self.reopen_in(&mut session, "The connection failed earlier.")?;
                Ok(session)
            }
        }
    }

    /// Replaces the held session with a newly opened one, after it went away for `why`.
    fn reopen_in(&self, session: &mut Box<dyn Session>, why: &str) -> Result<()> {
        let Some(reopen) = &self.reopen else {
            return Err(Error::Lost(format!("{why} Connect it again.")));
        };
        let failed = |error: Error| {
            Error::Lost(format!(
                "{why} Opening it again failed: {error}. The next run tries again."
            ))
        };
        let mut fresh = reopen().map_err(failed)?;
        if self.refuses_changes() {
            // Not used until it refuses writes as the old one did.
            fresh.set_read_only(true).map_err(failed)?;
        }
        *lock_quiet(&self.canceller) = fresh.canceller();
        *lock_quiet(&self.files) = fresh.files();
        *lock_quiet(&self.arrivals) = fresh.arrivals();
        *session = fresh;
        // What was open went with the old connection.
        lock_quiet(&self.transaction).set_open(false);
        lock_quiet(&self.reopened).retain(|sender| sender.unbounded_send(()).is_ok());
        Ok(())
    }

    /// When the connection has gone, opens it again and runs `call` once more if it is a read.
    fn call<T>(
        &self,
        session: &mut Box<dyn Session>,
        again: Again,
        call: impl Fn(&mut dyn Session) -> Result<T>,
    ) -> Result<T> {
        match call(&mut **session) {
            Err(Error::Lost(why)) => {
                self.reopen_in(session, &why)?;
                match again {
                    Again::Yes => call(&mut **session),
                    Again::No => Err(Error::Lost(REOPENED.into())),
                }
            }
            result => result,
        }
    }

    fn on_session<T>(
        &self,
        again: Again,
        call: impl Fn(&mut dyn Session) -> Result<T>,
    ) -> Result<T> {
        let mut session = self.hold()?;
        self.call(&mut session, again, call)
    }

    fn read<T: Send + 'static>(
        &self,
        cx: &App,
        call: impl Fn(&mut dyn Session) -> Result<T> + Send + 'static,
    ) -> Task<Result<T>> {
        let this = self.clone();
        cx.background_executor()
            .spawn(async move { this.on_session(Again::Yes, call) })
    }

    /**
     * Sets the safe mode of the connection, on `engine`; read-only also puts the session in the
     * engine's own read-only mode, so a write the app doesn't recognise still fails.
     */
    pub fn set_safe_mode(&self, engine: Engine, mode: SafeMode, cx: &App) {
        let read_only = mode == SafeMode::ReadOnly;
        let was = std::mem::replace(&mut *lock_quiet(&self.safety), (engine, mode));
        if (was.1 == SafeMode::ReadOnly) == read_only {
            return;
        }
        let session = self.session.clone();
        cx.background_executor()
            .spawn(async move {
                /*
                 * The app's own check still refuses what it recognises; a
                 * session opened again later is set as it opens.
                 */
                if let Ok(mut session) = session.lock() {
                    let _ = session.set_read_only(read_only);
                }
            })
            .detach();
    }

    /// The connection's engine, as its safe mode was set.
    pub fn engine(&self) -> Engine {
        lock_quiet(&self.safety).0
    }

    /// The connection's safe mode.
    pub fn safe_mode(&self) -> SafeMode {
        lock_quiet(&self.safety).1
    }

    /// Whether running `text` may change data or the schema.
    pub fn changes(&self, text: &str) -> bool {
        changes_data(lock_quiet(&self.safety).0, text)
    }

    /// Whether the connection refuses every change: it is read-only.
    pub fn refuses_changes(&self) -> bool {
        lock_quiet(&self.safety).1 == SafeMode::ReadOnly
    }

    /// Whether running `text` is refused: it changes data on a read-only connection.
    pub fn refuses(&self, text: &str) -> bool {
        self.refuses_changes() && self.changes(text)
    }

    fn refusal(&self) -> Result<()> {
        if self.refuses_changes() {
            Err(Error::Query(READ_ONLY.into()))
        } else {
            Ok(())
        }
    }

    /**
     * Runs `request` and returns its rows with how long the database took.
     * The id stops it with [`Self::cancel`].
     */
    pub fn run(
        &self,
        request: QueryRequest,
        cx: &App,
    ) -> (RunId, Task<Result<(ResultSet, Duration)>>) {
        let id = self.enlist();
        /*
         * Made here and moved in, so a task dropped before it ever runs
         * still leaves.
         */
        let left = Leaves(self.runs.clone(), id);
        let this = self.clone();
        let task = cx.background_executor().spawn(async move {
            let _left = left;
            // Read here, off the UI thread: a script can be long.
            if this.refuses(&request.text) {
                return Err(Error::Query(READ_ONLY.into()));
            }
            let mut session = this.take_turn(id)?;
            let started = Instant::now();
            /*
             * Manual commit: a change opens a transaction first. Read from
             * a copy, so a long script isn't parsed under the lock the
             * title bar reads.
             */
            let begin = lock_quiet(&this.transaction).begin_before(&request.text);
            let result = begin
                .map_or(Ok(()), |sql| {
                    this.call(&mut session, Again::No, |s| {
                        s.execute(&QueryRequest::quiet(sql)).map(drop)
                    })
                })
                .and_then(|()| {
                    let result = this.call(&mut session, Again::No, |s| s.execute(&request));
                    this.follow(&**session, |transaction| {
                        transaction.ran(&request.text, begin.is_some(), result.is_ok());
                    });
                    result
                });
            let result = this.finish_turn(result);
            Ok((result?, started.elapsed()))
        });
        (id, task)
    }

    fn enlist(&self) -> RunId {
        let mut runs = lock_runs(&self.runs);
        runs.last += 1;
        let id = RunId(runs.last);
        runs.waiting.insert(id, false);
        id
    }

    /// Refused when it was cancelled while it waited.
    fn take_turn(&self, id: RunId) -> Result<MutexGuard<'_, Box<dyn Session>>> {
        let session = self.hold();
        let mut runs = lock_runs(&self.runs);
        if runs.waiting.remove(&id) == Some(true) {
            return Err(Error::Cancelled);
        }
        if session.is_ok() {
            runs.running = Some((id, false));
        }
        session
    }

    /**
     * Ends the running run, with `result` as [`Error::Cancelled`] when a
     * cancel was sent for it, however the database words it (a translated
     * message, SQLite's "interrupted"). Called while the session is still
     * held, so a cancel sent for this run can't land on the next call.
     */
    fn finish_turn<T>(&self, result: Result<T>) -> Result<T> {
        let cancelled = lock_runs(&self.runs)
            .running
            .take()
            .is_some_and(|(_, sent)| sent);
        match result {
            Err(_) if cancelled => Err(Error::Cancelled),
            result => result,
        }
    }

    /**
     * Stops run `id`: its statement if it is running, or it is skipped if it still waits. It then
     * fails with [`Error::Cancelled`]. Does nothing once it has finished.
     */
    pub fn cancel(&self, id: RunId, cx: &App) -> Task<Result<()>> {
        let this = self.clone();
        cx.background_executor()
            .spawn(async move { this.cancel_blocking(id) })
    }

    /// The run holding the session now.
    #[cfg(test)]
    pub fn running(&self) -> Option<RunId> {
        lock_runs(&self.runs).running.map(|(id, _)| id)
    }

    /// [`Self::cancel`] on the calling thread; it may wait on the network.
    pub fn cancel_blocking(&self, id: RunId) -> Result<()> {
        /*
         * Held while the request is sent: the run can't hand the session to
         * the next call meanwhile, so the request finds its own statement.
         */
        let mut runs = lock_runs(&self.runs);
        match &mut runs.running {
            Some((running, sent)) if *running == id => {
                let canceller = lock_quiet(&self.canceller).clone();
                canceller.cancel()?;
                *sent = true;
            }
            _ => {
                if let Some(cancelled) = runs.waiting.get_mut(&id) {
                    *cancelled = true;
                }
            }
        }
        Ok(())
    }

    /// Reads a page of a table, with how long the database took.
    pub fn browse(&self, request: BrowseRequest, cx: &App) -> Task<Result<(ResultSet, Duration)>> {
        self.read(cx, move |session| {
            let started = Instant::now();
            let result = session.browse(&request)?;
            Ok((result, started.elapsed()))
        })
    }

    /// [`Self::browse`] on the calling thread, which must not be the UI's.
    pub fn browse_blocking(&self, request: &BrowseRequest) -> Result<ResultSet> {
        self.on_session(Again::Yes, |s| s.browse(request))
    }

    /// Runs `statements` in turn on the calling thread, which must not be the UI's.
    pub fn run_blocking(&self, statements: &[String]) -> Result<()> {
        self.on_session(Again::No, |session| {
            for statement in statements {
                session.execute(&QueryRequest::quiet(statement))?;
            }
            Ok(())
        })
    }

    /// Counts the rows of a table that pass `request`'s filters.
    pub fn count(&self, request: BrowseRequest, cx: &App) -> Task<Result<u64>> {
        self.read(cx, move |session| session.count(&request))
    }

    /**
     * Saves `changes` to `target` in one transaction; the rows written.
     * The id stops it with [`Self::cancel`].
     */
    pub fn apply(
        &self,
        target: EditTarget,
        changes: Vec<RowChange>,
        cx: &App,
    ) -> (RunId, Task<Result<u64>>) {
        let id = self.enlist();
        let left = Leaves(self.runs.clone(), id);
        let this = self.clone();
        let task = cx.background_executor().spawn(async move {
            let _left = left;
            this.refusal()?;
            let mut session = this.take_turn(id)?;
            let saved = this.save(&mut session, &target, &changes);
            this.finish_turn(saved)
        });
        (id, task)
    }

    /**
     * Saves edits to `target`'s documents (see [`Session::apply_documents`]): MongoDB's, which
     * keeps no transaction of Kagi's, so none is opened or joined.
     */
    pub fn apply_documents(
        &self,
        target: EditTarget,
        changes: Vec<DocumentChange>,
        cx: &App,
    ) -> Task<Result<u64>> {
        let id = self.enlist();
        let left = Leaves(self.runs.clone(), id);
        let this = self.clone();
        cx.background_executor().spawn(async move {
            let _left = left;
            this.refusal()?;
            let mut session = this.take_turn(id)?;
            let saved = this.call(&mut session, Again::No, |s| {
                s.apply_documents(&target, &changes)
            });
            this.finish_turn(saved)
        })
    }

    fn save(
        &self,
        session: &mut Box<dyn Session>,
        target: &EditTarget,
        changes: &[RowChange],
    ) -> Result<u64> {
        /*
         * Bound first: the lock taken in a `match`'s scrutinee would be
         * held through its arms, which lock it again.
         */
        let scope = lock_quiet(&self.transaction).scope(true);
        let sql = match scope {
            Scope::Own => {
                return self.call(session, Again::No, |s| s.apply(target, changes));
            }
            Scope::Opens(sql) => {
                self.call(session, Again::No, |s| {
                    s.execute(&QueryRequest::quiet(sql.begin)).map(drop)
                })?;
                lock_quiet(&self.transaction).set_open(true);
                sql
            }
            Scope::Inside(sql) => sql,
        };
        let saved = self.call(session, Again::No, |s| {
            s.apply_in_transaction(target, changes)
        });
        self.follow(&**session, |transaction| {
            // Without savepoints (DuckDB) a failure rolled it all back.
            if saved.is_err() && sql.savepoint.is_none() {
                transaction.set_open(false);
            }
        });
        saved
    }

    /**
     * The connection's commit mode, on `engine`; always auto on a server where nothing would wait
     * for Commit.
     */
    pub fn set_commit_mode(&self, engine: Engine, mode: CommitMode) {
        let mode = if Planner::manual_commit_on(engine, self.database_type) {
            mode
        } else {
            CommitMode::Auto
        };
        lock_quiet(&self.transaction).set_mode(engine, mode);
    }

    /// Whether a transaction is open.
    pub fn transaction_open(&self) -> bool {
        lock_quiet(&self.transaction).is_open()
    }

    /// Whether the connection runs in manual commit mode.
    pub fn manual_commit(&self) -> bool {
        lock_quiet(&self.transaction).mode() == CommitMode::Manual
    }

    /// Commits the open transaction.
    pub fn commit(&self, cx: &App) -> Task<Result<()>> {
        self.end_transaction(|sql| sql.commit, cx)
    }

    /// Rolls the open transaction back.
    pub fn rollback(&self, cx: &App) -> Task<Result<()>> {
        self.end_transaction(|sql| sql.rollback, cx)
    }

    fn end_transaction(
        &self,
        statement: fn(TransactionSql) -> &'static str,
        cx: &App,
    ) -> Task<Result<()>> {
        let this = self.clone();
        cx.background_executor().spawn(async move {
            let engine = lock_quiet(&this.transaction).engine();
            let Some(sql) = engine.transaction_sql() else {
                return Ok(());
            };
            let mut session = this.hold()?;
            let ended = this.call(&mut session, Again::No, |s| {
                s.execute(&QueryRequest::quiet(statement(sql))).map(drop)
            });
            this.follow(&**session, |transaction| {
                if ended.is_ok() {
                    transaction.set_open(false);
                }
            });
            ended
        })
    }

    /// What `session` knows wins over `change`, which is made on a copy, outside the lock.
    fn follow(&self, session: &dyn Session, change: impl FnOnce(&mut Transaction)) {
        let mut transaction = *lock_quiet(&self.transaction);
        change(&mut transaction);
        let open = session
            .in_transaction()
            .unwrap_or_else(|| transaction.is_open());
        lock_quiet(&self.transaction).set_open(open);
    }

    /// Reads `namespace.table`'s columns, indexes and foreign keys.
    pub fn structure(
        &self,
        namespace: Option<String>,
        table: String,
        cx: &App,
    ) -> Task<Result<TableStructure>> {
        self.read(cx, move |session| {
            session.structure(namespace.as_deref(), &table)
        })
    }

    /**
     * Changes a table's structure: `plan`'s statements, all or nothing
     * where the engine allows (see `Session::alter`). Inside an open
     * transaction they run under a savepoint; in manual commit mode they
     * open one, so they wait for Commit like any change. An engine whose
     * DDL commits (MySQL) or that has no savepoints (DuckDB) refuses while
     * one is open, as it would commit or lose it.
     */
    pub fn alter(&self, plan: AlterPlan, cx: &App) -> Task<Result<()>> {
        let this = self.clone();
        cx.background_executor().spawn(async move {
            this.refusal()?;
            let mut session = this.hold()?;
            let scope = lock_quiet(&this.transaction).scope(plan.transactional);
            let wrap = scope.alter_wrap(plan.transactional)?;
            if scope == Scope::Own {
                return this.call(&mut session, Again::No, |s| s.alter(&plan));
            }
            let altered = this.call(&mut session, Again::No, |s| {
                run_wrapped(s, wrap, &plan.statements)
            });
            if matches!(scope, Scope::Opens(_)) {
                lock_quiet(&this.transaction).set_open(altered.is_ok());
            }
            altered
        })
    }

    /**
     * Every foreign key the tables of `namespace` declare; `None` where the engine reads them a
     * table at a time (see [`Self::structures`]).
     */
    pub fn foreign_keys(
        &self,
        namespace: String,
        cx: &App,
    ) -> Task<Result<Option<Vec<SchemaKey>>>> {
        self.read(cx, move |session| session.foreign_keys(&namespace))
    }

    /**
     * Reads the structure of each of `tables` in `namespace`, in order;
     * the lock is taken per table, so other work goes in between.
     */
    pub fn structures(
        &self,
        namespace: Option<String>,
        tables: Vec<String>,
        cx: &App,
    ) -> Task<Vec<Result<TableStructure>>> {
        let this = self.clone();
        cx.background_executor().spawn(async move {
            tables
                .iter()
                .map(|table| {
                    this.on_session(Again::Yes, |s| s.structure(namespace.as_deref(), table))
                })
                .collect()
        })
    }

    /// Reads the schema again.
    pub fn catalog(&self, cx: &App) -> Task<Result<Catalog>> {
        self.read(cx, |session| session.catalog())
    }

    /// Reads the server's databases again (see [`Session::databases`]).
    pub fn databases(&self, cx: &App) -> Task<Result<Option<Databases>>> {
        self.read(cx, |session| session.databases())
    }

    /// The server's sessions and what each runs.
    pub fn activity(&self, cx: &App) -> Task<Result<Option<Vec<Activity>>>> {
        self.read(cx, |session| session.activity())
    }

    /// Stops session `id` of the server: its statement, or all of it.
    pub fn kill(&self, id: String, kill: Kill, cx: &App) -> Task<Result<()>> {
        let this = self.clone();
        cx.background_executor()
            .spawn(async move { this.on_session(Again::No, |s| s.kill(&id, kill)) })
    }

    /**
     * A second connection, for work that mustn't wait behind this one's (the Activity tab); this
     * one itself when it can't be opened again.
     */
    pub fn side(&self, cx: &App) -> Task<Result<Self>> {
        let Some(reopen) = self.reopen.clone() else {
            return Task::ready(Ok(self.clone()));
        };
        let safety = *lock_quiet(&self.safety);
        cx.background_executor().spawn(async move {
            let mut opened = reopen()?;
            if safety.1 == SafeMode::ReadOnly {
                opened.set_read_only(true)?;
            }
            let side = Self::new(opened).reopening(reopen);
            *lock_quiet(&side.safety) = safety;
            Ok(side)
        })
    }

    /// Whether the connection can be opened again.
    pub fn can_reopen(&self) -> bool {
        self.reopen.is_some()
    }

    /// Reads the SQL that would create `object`.
    pub fn definition(&self, object: DbObject, cx: &App) -> Task<Result<String>> {
        self.read(cx, move |session| session.definition(&object))
    }
}

/**
 * Takes a run off the waiting list however its call ends, refused or
 * dropped unpolled with its task, so the list never keeps it.
 */
struct Leaves(Arc<Mutex<Runs>>, RunId);

impl Drop for Leaves {
    fn drop(&mut self) {
        lock_runs(&self.0).waiting.remove(&self.1);
    }
}

fn lock_runs(runs: &Mutex<Runs>) -> MutexGuard<'_, Runs> {
    lock_quiet(runs)
}

/// A lock over plain values, which a panic can't leave half-written.
fn lock_quiet<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use kagi_core::{ConnectionId, ConnectionProfile, Engine, Value};
    use kagi_drivers::driver_for;

    use super::*;

    /// Counts far past what finishes before the test stops it.
    const ENDLESS: &str =
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n";

    fn open(dir: &std::path::Path) -> LiveSession {
        LiveSession::new(sqlite(dir))
    }

    fn sqlite(dir: &std::path::Path) -> Box<dyn Session> {
        let path = dir.join("a.db");
        if !path.exists() {
            std::fs::write(&path, b"").unwrap();
        }
        let profile = ConnectionProfile {
            group: None,
            id: ConnectionId("s".into()),
            name: "s".into(),
            engine: Engine::Sqlite,
            host: path.to_string_lossy().into_owned(),
            port: None,
            database: None,
            username: None,
            password: None,
            color: None,
            srv: false,
            ssh: None,
            tls: kagi_core::TlsOptions::default(),
            safe_mode: kagi_core::SafeMode::Off,
            commit: kagi_core::CommitMode::Auto,
            via: None,
            database_type: None,
            object_store: None,
            mqtt: None,
            nats: None,
            kafka: None,
        };
        let driver = driver_for(Engine::Sqlite).unwrap();
        driver.connect(&profile, None).unwrap()
    }

    struct Fake {
        dropped: bool,
        database_type: Option<&'static str>,
    }

    const DROPPED: Fake = Fake {
        dropped: true,
        database_type: None,
    };

    impl Session for Fake {
        fn database_type(&self) -> Option<&'static str> {
            self.database_type
        }
        fn canceller(&self) -> Arc<dyn Canceller> {
            Arc::new(super::testing::NoCancel)
        }
        fn set_read_only(&mut self, _: bool) -> Result<()> {
            Err(Error::Query("no".into()))
        }
        fn catalog(&mut self) -> Result<Catalog> {
            if self.dropped {
                Err(lost())
            } else {
                Ok(Catalog::default())
            }
        }
        fn structure(&mut self, _: Option<&str>, _: &str) -> Result<TableStructure> {
            Err(lost())
        }
        fn execute(&mut self, _: &QueryRequest) -> Result<ResultSet> {
            Err(lost())
        }
        fn browse(&mut self, _: &BrowseRequest) -> Result<ResultSet> {
            Err(lost())
        }
        fn count(&mut self, _: &BrowseRequest) -> Result<u64> {
            Err(lost())
        }
        fn apply(&mut self, _: &EditTarget, _: &[RowChange]) -> Result<u64> {
            Err(lost())
        }
    }

    fn lost() -> Error {
        Error::Lost("The connection to the server was lost.".into())
    }

    fn dropped(reopen: Reopen) -> LiveSession {
        LiveSession::new(Box::new(DROPPED)).reopening(reopen)
    }

    #[gpui::test]
    async fn a_dropped_connection_opens_again_reads_retried_runs_reported(cx: &mut TestAppContext) {
        use futures::StreamExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        let reopen: Reopen = Arc::new(move || Ok(sqlite(&path)));
        let session = dropped(reopen.clone());
        let mut reopens = session.watch_reopens();
        assert!(cx.update(|cx| session.catalog(cx)).await.is_ok());
        assert_eq!(reopens.next().await, Some(()), "the window is told");

        let session = dropped(reopen);
        let (_, run) = cx.update(|cx| session.run(query("SELECT 1"), cx));
        assert_eq!(run.await.map(|_| ()), Err(Error::Lost(REOPENED.into())));
        let (_, run) = cx.update(|cx| session.run(query("SELECT 1"), cx));
        assert!(run.await.is_ok());
    }

    #[test]
    fn a_server_without_transactions_saves_in_parts_and_never_waits_for_commit() {
        let crate_db = LiveSession::new(Box::new(Fake {
            dropped: false,
            database_type: Some(kagi_core::CRATEDB),
        }));
        assert!(!crate_db.saves_whole(Engine::Postgres));
        crate_db.set_commit_mode(Engine::Postgres, CommitMode::Manual);
        assert!(!crate_db.manual_commit());

        let postgres = LiveSession::new(Box::new(Fake {
            dropped: false,
            database_type: None,
        }));
        assert!(postgres.saves_whole(Engine::Postgres));
        assert!(!postgres.saves_whole(Engine::S3));
        postgres.set_commit_mode(Engine::Postgres, CommitMode::Manual);
        assert!(postgres.manual_commit());

        let doris = LiveSession::new(Box::new(Fake {
            dropped: false,
            database_type: Some(kagi_core::DORIS),
        }));
        assert!(doris.saves_whole(Engine::Mysql), "it has transactions");
        doris.set_commit_mode(Engine::Mysql, CommitMode::Manual);
        assert!(!doris.manual_commit(), "but not after START TRANSACTION");
    }

    #[gpui::test]
    async fn a_read_only_connection_opens_again_only_read_only(cx: &mut TestAppContext) {
        let session = dropped(Arc::new(|| {
            Ok(Box::new(Fake {
                dropped: false,
                database_type: None,
            }))
        }));
        *lock_quiet(&session.safety) = (Engine::Postgres, SafeMode::ReadOnly);
        let error = cx.update(|cx| session.catalog(cx)).await.unwrap_err();
        assert!(matches!(error, Error::Lost(_)), "{error}");
    }

    #[gpui::test]
    async fn a_connection_that_wont_open_again_tries_on_the_next_call(cx: &mut TestAppContext) {
        let session = dropped(Arc::new(|| Err(Error::Connection("refused".into()))));
        let error = cx.update(|cx| session.catalog(cx)).await.unwrap_err();
        assert!(
            error.to_string().contains("The next run tries again"),
            "{error}"
        );
        let session = LiveSession::new(Box::new(DROPPED));
        assert_eq!(
            cx.update(|cx| session.catalog(cx)).await.unwrap_err(),
            Error::Lost("The connection to the server was lost. Connect it again.".into())
        );
    }

    fn query(text: &str) -> QueryRequest {
        QueryRequest {
            text: text.into(),
            row_limit: None,
        }
    }

    #[gpui::test]
    async fn a_cancel_stops_its_own_run_and_skips_a_waiting_one(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let session = open(dir.path());
        let (running, first) = cx.update(|cx| session.run(query(ENDLESS), cx));
        let (waiting, second) = cx.update(|cx| session.run(query("SELECT 1"), cx));
        session.cancel_blocking(waiting).unwrap();
        /*
         * The test executor runs the first on this thread, so the cancel
         * comes from another one.
         */
        let stopper = {
            let session = session.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                session.cancel_blocking(running).unwrap();
            })
        };
        assert_eq!(first.await.map(|_| ()), Err(Error::Cancelled));
        stopper.join().unwrap();
        assert_eq!(second.await.map(|_| ()), Err(Error::Cancelled));

        session.cancel_blocking(running).unwrap();
        let (_, third) = cx.update(|cx| session.run(query("SELECT 1"), cx));
        assert!(third.await.is_ok());
    }

    #[gpui::test]
    async fn a_cancel_for_one_run_leaves_other_calls_alone(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let session = open(dir.path());
        let (id, run) = cx.update(|cx| session.run(query("SELECT 1"), cx));
        assert!(run.await.is_ok());
        let catalog = cx.update(|cx| session.catalog(cx));
        session.cancel_blocking(id).unwrap();
        assert!(catalog.await.is_ok());
    }

    struct Endless(Arc<AtomicBool>);

    struct Raise(Arc<AtomicBool>);

    impl Canceller for Raise {
        fn cancel(&self) -> Result<()> {
            self.0.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
    }

    impl Session for Endless {
        fn canceller(&self) -> Arc<dyn Canceller> {
            Arc::new(Raise(self.0.clone()))
        }
        fn catalog(&mut self) -> Result<Catalog> {
            Ok(Catalog::default())
        }
        fn structure(&mut self, _: Option<&str>, _: &str) -> Result<TableStructure> {
            Err(lost())
        }
        fn execute(&mut self, _: &QueryRequest) -> Result<ResultSet> {
            Err(lost())
        }
        fn browse(&mut self, _: &BrowseRequest) -> Result<ResultSet> {
            Err(lost())
        }
        fn count(&mut self, _: &BrowseRequest) -> Result<u64> {
            Err(lost())
        }
        fn apply(&mut self, _: &EditTarget, _: &[RowChange]) -> Result<u64> {
            while !self.0.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(Error::Query("gave up".into()))
        }
    }

    #[gpui::test]
    async fn a_save_is_stopped_by_its_own_id(cx: &mut TestAppContext) {
        let session = LiveSession::new(Box::new(Endless(Arc::default())));
        let target = EditTarget {
            namespace: None,
            table: "t".into(),
            columns: Vec::new(),
        };
        let (running, first) = cx.update(|cx| session.apply(target.clone(), Vec::new(), cx));
        let (waiting, second) = cx.update(|cx| session.apply(target, Vec::new(), cx));
        session.cancel_blocking(waiting).unwrap();
        let stopper = {
            let session = session.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                session.cancel_blocking(running).unwrap();
            })
        };
        assert_eq!(first.await, Err(Error::Cancelled));
        stopper.join().unwrap();
        assert_eq!(second.await, Err(Error::Cancelled), "skipped");
    }

    async fn numbers(session: &LiveSession, cx: &mut TestAppContext) -> Vec<Vec<Value>> {
        let (_, run) = cx.update(|cx| session.run(query("SELECT n FROM t ORDER BY id"), cx));
        run.await.unwrap().0.rows
    }

    fn set_one(n: &str) -> Vec<RowChange> {
        let value = |column: &str, text: &str| kagi_core::ColumnValue {
            column: column.into(),
            data_type: "INTEGER".into(),
            value: Some(text.into()),
            binary: false,
        };
        vec![RowChange::Update {
            key: vec![value("id", "1")],
            set: vec![value("n", n)],
        }]
    }

    #[gpui::test]
    async fn manual_commit_keeps_changes_open_until_committed(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let setup = open(dir.path());
        for sql in [
            "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER)",
            "INSERT INTO t VALUES (1, 1), (2, 2)",
        ] {
            let (_, run) = cx.update(|cx| setup.run(query(sql), cx));
            run.await.unwrap();
        }
        drop(setup);
        let session = open(dir.path());
        session.set_commit_mode(Engine::Sqlite, CommitMode::Manual);
        let (_, run) = cx.update(|cx| session.run(query("SELECT n FROM t"), cx));
        run.await.unwrap();
        assert!(!session.transaction_open(), "reading opens nothing");

        let (_, run) = cx.update(|cx| session.run(query("UPDATE t SET n = 20 WHERE id = 2"), cx));
        run.await.unwrap();
        assert!(session.transaction_open());
        let catalog = cx.update(|cx| session.catalog(cx)).await.unwrap();
        let (result, _) = {
            let (_, run) = cx.update(|cx| session.run(query("SELECT * FROM t"), cx));
            run.await.unwrap()
        };
        let target =
            EditTarget::for_result(Some("main"), catalog.table("main", "t").unwrap(), &result)
                .unwrap();
        let saved = cx.update(|cx| session.apply(target.clone(), set_one("10"), cx).1);
        assert_eq!(saved.await.unwrap(), 1);
        assert!(session.transaction_open(), "still open after a save");
        let plan = AlterPlan {
            statements: vec!["ALTER TABLE t ADD m INTEGER".into()],
            transactional: true,
        };
        cx.update(|cx| session.alter(plan, cx)).await.unwrap();
        let bad = AlterPlan {
            statements: vec!["ALTER TABLE t ADD k INTEGER".into(), "nonsense".into()],
            transactional: true,
        };
        assert!(cx.update(|cx| session.alter(bad, cx)).await.is_err());
        assert!(
            session.transaction_open(),
            "a failed change undoes only itself"
        );

        cx.update(|cx| session.rollback(cx)).await.unwrap();
        assert!(!session.transaction_open());
        assert_eq!(
            numbers(&session, cx).await,
            [[Value::Int(1)], [Value::Int(2)]],
            "the update and the save rolled back"
        );
        let catalog = cx.update(|cx| session.catalog(cx)).await.unwrap();
        let columns = &catalog.table("main", "t").unwrap().columns;
        assert_eq!(columns.len(), 2, "the new column rolled back too");

        let plan = AlterPlan {
            statements: vec!["ALTER TABLE t ADD m INTEGER".into()],
            transactional: true,
        };
        cx.update(|cx| session.alter(plan, cx)).await.unwrap();
        assert!(session.transaction_open());
        cx.update(|cx| session.rollback(cx)).await.unwrap();

        let saved = cx.update(|cx| session.apply(target, set_one("10"), cx).1);
        saved.await.unwrap();
        assert!(session.transaction_open(), "a save opens one too");
        cx.update(|cx| session.commit(cx)).await.unwrap();
        assert!(!session.transaction_open());
        assert_eq!(
            numbers(&open(dir.path()), cx).await,
            [[Value::Int(10)], [Value::Int(2)]]
        );
    }

    #[gpui::test]
    async fn a_typed_begin_is_followed_in_auto_commit(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let session = open(dir.path());
        for (sql, open) in [
            ("CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER)", false),
            ("BEGIN", true),
            ("INSERT INTO t VALUES (1, 1)", true),
            ("COMMIT", false),
            ("INSERT INTO t VALUES (2, 2)", false),
        ] {
            let (_, run) = cx.update(|cx| session.run(query(sql), cx));
            run.await.unwrap();
            assert_eq!(session.transaction_open(), open, "{sql}");
        }
    }
}
