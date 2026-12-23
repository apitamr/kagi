//! A session's transaction: whether one is open, read from the statements run, and when manual mode opens one.

use serde::{Deserialize, Serialize};

use crate::sql::{
    guard::{Word, statements},
    safety::changes_data,
};
use crate::{Engine, Error, QueryRequest, Result, Session};

/// Why a structure change waits for the open transaction.
pub const IN_TRANSACTION: &str = "A transaction is open: commit or roll it back first, as this \
     database can't change a table's structure inside it.";

/// When a connection's changes are committed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommitMode {
    /// Each statement commits as it runs, unless the user opened a transaction with `BEGIN`.
    #[default]
    Auto,
    /// A change opens a transaction that stays open until Commit or Rollback.
    Manual,
}

impl CommitMode {
    /// Every mode, in the order the form lists them.
    pub const ALL: [Self; 2] = [Self::Auto, Self::Manual];

    /// Its name in `connections.toml`, and the form's value.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
        }
    }

    /// The mode with key `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == key)
    }

    /// What the form calls it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto-commit",
            Self::Manual => "Manual commit",
        }
    }

    #[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference.
    pub(crate) fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
}

/// The statements that open and end a transaction, as an engine writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransactionSql {
    /// Opens one.
    pub begin: &'static str,
    /// Commits it.
    pub commit: &'static str,
    /// Rolls it back.
    pub rollback: &'static str,
    /// Its savepoint, so a failed change undoes only itself; DuckDB has none.
    pub savepoint: Option<SavepointSql>,
}

/// The statements that mark a point inside a transaction and go back to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavepointSql {
    /// Marks it.
    pub set: &'static str,
    /// Lets it go once the change worked; SQL Server's need none.
    pub release: Option<&'static str>,
    /// Undoes what ran since it was marked.
    pub undo: &'static str,
}

impl Engine {
    /// Whether its sessions take `BEGIN`, `COMMIT` and `ROLLBACK`, and so a manual commit mode.
    #[must_use]
    pub const fn has_transactions(self) -> bool {
        self.transaction_sql().is_some()
    }

    /// Its statements for a transaction, where it has them.
    #[must_use]
    pub const fn transaction_sql(self) -> Option<TransactionSql> {
        let begin = match self {
            Self::Postgres | Self::Sqlite | Self::Turso => "BEGIN",
            Self::Mysql | Self::Mariadb => "START TRANSACTION",
            Self::Duckdb | Self::Sqlserver => "BEGIN TRANSACTION",
            Self::Redis
            | Self::Mongo
            | Self::Clickhouse
            | Self::Trino
            | Self::S3
            | Self::Mqtt
            | Self::Nats
            | Self::Rabbitmq
            | Self::Kafka
            | Self::Elastic => return None,
        };
        let savepoint = match self {
            Self::Sqlserver => Some(SavepointSql {
                set: "SAVE TRANSACTION kagi_change",
                release: None,
                undo: "ROLLBACK TRANSACTION kagi_change",
            }),
            Self::Duckdb => None,
            _ => Some(SavepointSql {
                set: "SAVEPOINT kagi_change",
                release: Some("RELEASE SAVEPOINT kagi_change"),
                undo: "ROLLBACK TO SAVEPOINT kagi_change",
            }),
        };
        Some(TransactionSql {
            begin,
            commit: "COMMIT",
            rollback: "ROLLBACK",
            savepoint,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Effect {
    Opens,
    Ends,
}

const MYSQL_COMMITS: [&str; 7] = [
    "create", "alter", "drop", "rename", "truncate", "grant", "revoke",
];

/// How a change runs given the session's transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// On its own, committed as it runs.
    Own,
    /// It opens a transaction first and leaves it open (manual commit).
    Opens(TransactionSql),
    /// Inside the one open.
    Inside(TransactionSql),
}

impl Scope {
    /**
     * What wraps a structure change's statements here: nothing, the transaction it opens, or a savepoint.
     *
     * # Errors
     * [`Error::Query`] ([`IN_TRANSACTION`]) inside a transaction when the change can't be undone there.
     */
    pub fn alter_wrap(self, undoable: bool) -> Result<Option<Wrap>> {
        match self {
            Self::Own => Ok(None),
            Self::Opens(sql) => Ok(Some(Wrap {
                mark: sql.begin,
                keep: None,
                undo: sql.rollback,
            })),
            Self::Inside(sql) => sql
                .savepoint
                .filter(|_| undoable)
                .map(|savepoint| {
                    Some(Wrap {
                        mark: savepoint.set,
                        keep: savepoint.release,
                        undo: savepoint.undo,
                    })
                })
                .ok_or_else(|| Error::Query(IN_TRANSACTION.into())),
        }
    }
}

/// The statements around a change: its mark, what keeps it, and what undoes it when one fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wrap {
    /// Runs first.
    pub mark: &'static str,
    /// Runs after them all; none to leave it as it is.
    pub keep: Option<&'static str>,
    /// Runs when one fails, or keeping does.
    pub undo: &'static str,
}

/**
 * Runs `statements` on `session` in turn, inside `wrap` if any.
 *
 * # Errors
 * The failing statement's error, once `wrap`'s undo ran.
 */
pub fn run_wrapped(
    session: &mut (impl Session + ?Sized),
    wrap: Option<Wrap>,
    statements: &[String],
) -> Result<()> {
    let mut run = |sql: &str| session.execute(&QueryRequest::quiet(sql)).map(drop);
    let Some(wrap) = wrap else {
        return statements.iter().try_for_each(|statement| run(statement));
    };
    run(wrap.mark)?;
    let ran = statements
        .iter()
        .try_for_each(|statement| run(statement))
        .and_then(|()| wrap.keep.map_or(Ok(()), &mut run));
    if ran.is_err() {
        // The statement's error is the one worth showing.
        let _ = run(wrap.undo);
    }
    ran
}

/// Whether a session's transaction is open, followed through what it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transaction {
    engine: Engine,
    mode: CommitMode,
    open: bool,
}

impl Transaction {
    /// None open yet, on `engine` in `mode`.
    #[must_use]
    pub const fn new(engine: Engine, mode: CommitMode) -> Self {
        Self {
            engine,
            mode,
            open: false,
        }
    }

    /// The engine it follows.
    #[must_use]
    pub const fn engine(&self) -> Engine {
        self.engine
    }

    /// The commit mode it follows.
    #[must_use]
    pub const fn mode(&self) -> CommitMode {
        self.mode
    }

    /// Follows `mode` from now on; what is open stays open.
    pub fn set_mode(&mut self, engine: Engine, mode: CommitMode) {
        self.engine = engine;
        self.mode = mode;
    }

    /// Whether a transaction is open, so nothing since its start is committed.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Records that one is open, or not, as the session said or after a commit, rollback or loss.
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /**
     * The statement to run before `text` in manual mode, when none is open and `text` changes something;
     * not for a statement that opens or ends one itself.
     */
    #[must_use]
    pub fn begin_before(&self, text: &str) -> Option<&'static str> {
        let sql = self.engine.transaction_sql()?;
        let opens = self.mode == CommitMode::Manual
            && !self.open
            && changes_data(self.engine, text)
            && (!self.may_affect(text)
                || statements(text)
                    .iter()
                    .all(|words| self.effect(words).is_none()));
        opens.then_some(sql.begin)
    }

    /**
     * Follows `text` having run: `began` when [`Self::begin_before`]'s statement ran first, `ok` when it
     * succeeded (a failed statement leaves the transaction as it was).
     */
    pub fn ran(&mut self, text: &str, began: bool, ok: bool) {
        if began {
            self.open = true;
        }
        if !ok || !self.engine.has_transactions() || !self.may_affect(text) {
            return;
        }
        for words in statements(text) {
            match self.effect(&words) {
                Some(Effect::Opens) => self.open = true,
                Some(Effect::Ends) => self.open = false,
                None => {}
            }
        }
    }

    /// How a change runs now: `undoable` when its statements can be undone together.
    #[must_use]
    pub fn scope(self, undoable: bool) -> Scope {
        match self.engine.transaction_sql() {
            Some(sql) if self.open => Scope::Inside(sql),
            Some(sql) if self.mode == CommitMode::Manual && undoable => Scope::Opens(sql),
            _ => Scope::Own,
        }
    }

    /// A cheap test first, so reads and writes aren't split into words for nothing.
    fn may_affect(self, text: &str) -> bool {
        const CONTROL: [&str; 5] = ["begin", "start", "commit", "end", "rollback"];
        let mysql = matches!(self.engine, Engine::Mysql | Engine::Mariadb);
        let has = |word: &str| {
            text.as_bytes()
                .windows(word.len())
                .any(|window| window.eq_ignore_ascii_case(word.as_bytes()))
        };
        CONTROL.iter().any(|word| has(word)) || (mysql && MYSQL_COMMITS.iter().any(|w| has(w)))
    }

    fn effect(self, words: &[Word<'_>]) -> Option<Effect> {
        let first = words.first()?;
        let second = words.get(1);
        let next_is = |options: &[&str]| second.is_some_and(|w| options.iter().any(|o| w.is(o)));
        if first.is("begin") {
            /*
             * T-SQL's BEGIN alone starts a block (`BEGIN … END`, `BEGIN
             * TRY`); elsewhere a block is only in a CREATE's body.
             */
            let opens = if self.engine == Engine::Sqlserver {
                next_is(&["tran", "transaction", "distributed"])
            } else {
                second.is_none()
                    || next_is(&[
                        "transaction",
                        "tran",
                        "work",
                        "deferred",
                        "immediate",
                        "exclusive",
                        "isolation",
                        "read",
                        "not",
                    ])
            };
            return opens.then_some(Effect::Opens);
        }
        if first.is("start") && next_is(&["transaction"]) {
            return Some(Effect::Opens);
        }
        if first.is("commit") || (first.is("end") && self.engine != Engine::Sqlserver) {
            return Some(Effect::Ends);
        }
        if first.is("rollback") {
            /*
             * `ROLLBACK TO [SAVEPOINT] x` keeps it open; so does T-SQL's
             * `ROLLBACK TRAN name`, which may name a savepoint, but that
             * can't be told from the text, so it counts as ending it.
             */
            let to = words.iter().any(|w| w.is("to"));
            return (!to).then_some(Effect::Ends);
        }
        /*
         * MySQL's and MariaDB's DDL and account statements commit what is
         * open on their own (a temporary table's don't).
         */
        let mysql = matches!(self.engine, Engine::Mysql | Engine::Mariadb);
        let temporary = second.is_some_and(|w| w.is("temporary"));
        (mysql && !temporary && MYSQL_COMMITS.iter().any(|verb| first.is(verb)))
            .then_some(Effect::Ends)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manual(engine: Engine) -> Transaction {
        Transaction::new(engine, CommitMode::Manual)
    }

    #[test]
    fn manual_mode_opens_one_before_a_change_only() {
        let mut tx = manual(Engine::Postgres);
        assert_eq!(tx.begin_before("SELECT 1"), None);
        assert_eq!(tx.begin_before("UPDATE t SET a = 1"), Some("BEGIN"));
        tx.ran("UPDATE t SET a = 1", true, true);
        assert!(tx.is_open());
        assert_eq!(tx.begin_before("DELETE FROM t"), None, "one is open");
        tx.ran("COMMIT", false, true);
        assert!(!tx.is_open());
        assert_eq!(tx.begin_before("BEGIN; UPDATE t SET a = 1"), None);
        assert_eq!(
            Transaction::new(Engine::Postgres, CommitMode::Auto).begin_before("DELETE FROM t"),
            None
        );
        assert_eq!(manual(Engine::Redis).begin_before("SET a 1"), None);
        assert_eq!(
            manual(Engine::Sqlserver).begin_before("DELETE FROM t"),
            Some("BEGIN TRANSACTION")
        );
    }

    #[test]
    fn a_typed_begin_and_its_end_are_followed() {
        let mut tx = Transaction::new(Engine::Sqlite, CommitMode::Auto);
        for (text, open) in [
            ("begin immediate", true),
            ("savepoint a", true),
            ("ROLLBACK TO SAVEPOINT a", true),
            ("end", false),
            ("Start Transaction", true),
            ("rollback", false),
            ("BEGIN; INSERT INTO t VALUES (1); COMMIT", false),
            ("BEGIN; INSERT INTO t VALUES (1)", true),
        ] {
            tx.ran(text, false, true);
            assert_eq!(tx.is_open(), open, "{text}");
        }
        tx.ran("COMMIT", false, false);
        assert!(tx.is_open());
        tx.set_open(false);
        tx.ran(
            "CREATE TRIGGER x AFTER INSERT ON t BEGIN UPDATE t SET a = 1; END",
            false,
            true,
        );
        assert!(!tx.is_open());
    }

    #[test]
    fn t_sql_blocks_are_not_transactions() {
        let mut tx = Transaction::new(Engine::Sqlserver, CommitMode::Auto);
        tx.ran("BEGIN TRY SELECT 1 END TRY", false, true);
        assert!(!tx.is_open());
        tx.ran("BEGIN TRAN", false, true);
        assert!(tx.is_open());
        tx.ran("COMMIT TRAN", false, true);
        assert!(!tx.is_open());
    }

    #[test]
    fn mysql_ddl_commits_what_is_open() {
        let mut tx = manual(Engine::Mysql);
        assert_eq!(tx.begin_before("CREATE TABLE t (a int)"), None);
        assert_eq!(
            tx.begin_before("INSERT INTO t VALUES (1)"),
            Some("START TRANSACTION")
        );
        tx.ran("INSERT INTO t VALUES (1)", true, true);
        tx.ran("CREATE TEMPORARY TABLE x (a int)", false, true);
        assert!(tx.is_open());
        tx.ran("ALTER TABLE t ADD b int", false, true);
        assert!(!tx.is_open());
        let mut tx = manual(Engine::Postgres);
        tx.ran("CREATE TABLE t (a int)", true, true);
        assert!(tx.is_open());
    }

    #[test]
    fn a_change_runs_on_its_own_opens_one_or_joins_the_open_one() {
        let mut tx = Transaction::new(Engine::Postgres, CommitMode::Auto);
        assert_eq!(tx.scope(true), Scope::Own);
        assert_eq!(tx.scope(true).alter_wrap(true), Ok(None));
        tx.set_mode(Engine::Postgres, CommitMode::Manual);
        let Scope::Opens(sql) = tx.scope(true) else {
            panic!("manual commit opens one");
        };
        assert_eq!(sql.begin, "BEGIN");
        assert_eq!(tx.scope(false), Scope::Own, "MySQL-like DDL commits anyway");
        tx.set_open(true);
        let wrap = tx.scope(true).alter_wrap(true).unwrap().unwrap();
        assert_eq!(wrap.mark, "SAVEPOINT kagi_change");
        assert!(tx.scope(false).alter_wrap(false).is_err());
        let duckdb = Transaction {
            open: true,
            ..Transaction::new(Engine::Duckdb, CommitMode::Auto)
        };
        assert!(duckdb.scope(true).alter_wrap(true).is_err());
        assert_eq!(
            Transaction::new(Engine::Redis, CommitMode::Manual).scope(true),
            Scope::Own
        );
    }

    #[derive(Default)]
    struct Recorder(Vec<String>);

    impl Session for Recorder {
        fn canceller(&self) -> std::sync::Arc<dyn crate::Canceller> {
            unimplemented!()
        }
        fn catalog(&mut self) -> Result<crate::Catalog> {
            unimplemented!()
        }
        fn structure(&mut self, _: Option<&str>, _: &str) -> Result<crate::TableStructure> {
            unimplemented!()
        }
        fn execute(&mut self, request: &QueryRequest) -> Result<crate::ResultSet> {
            self.0.push(request.text.clone());
            if request.text == "bad" {
                return Err(Error::Query("no".into()));
            }
            Ok(crate::ResultSet::default())
        }
        fn browse(&mut self, _: &crate::BrowseRequest) -> Result<crate::ResultSet> {
            unimplemented!()
        }
        fn count(&mut self, _: &crate::BrowseRequest) -> Result<u64> {
            unimplemented!()
        }
        fn apply(&mut self, _: &crate::EditTarget, _: &[crate::RowChange]) -> Result<u64> {
            unimplemented!()
        }
    }

    #[test]
    fn wrapped_statements_are_kept_or_undone_together() {
        let wrap = Some(Wrap {
            mark: "BEGIN",
            keep: Some("COMMIT"),
            undo: "ROLLBACK",
        });
        let statements = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let mut session = Recorder::default();
        run_wrapped(&mut session, wrap, &statements(&["a", "b"])).unwrap();
        assert_eq!(session.0, ["BEGIN", "a", "b", "COMMIT"]);
        let mut session = Recorder::default();
        let failed = run_wrapped(&mut session, wrap, &statements(&["a", "bad", "c"]));
        assert_eq!(
            failed,
            Err(Error::Query("no".into())),
            "the statement's error"
        );
        assert_eq!(session.0, ["BEGIN", "a", "bad", "ROLLBACK"]);
        let mut session = Recorder::default();
        assert!(run_wrapped(&mut session, None, &statements(&["bad", "c"])).is_err());
        assert_eq!(session.0, ["bad"]);
    }

    #[test]
    fn commit_modes_have_keys() {
        assert_eq!(CommitMode::from_key("manual"), Some(CommitMode::Manual));
        assert_eq!(CommitMode::default(), CommitMode::Auto);
        assert!(Engine::Duckdb.has_transactions());
        assert!(!Engine::Mongo.has_transactions());
    }
}
