/*!
 * A SQLite file on an SSH server, through the `sqlite3` program there: it runs beside the file, so
 * SQLite's locks hold, and nothing is copied.
 *
 * A query runs in two round trips: a temporary view of it gives its columns and their declared
 * types, which then let text holding a NUL character, cut there by the program, arrive as hex.
 *
 * Limits: what isn't a query (a `PRAGMA`, `RETURNING`) keeps the program's cut and has no types;
 * Stop ends the program, so the next call opens it again with its attached files but without an
 * open transaction or temporary tables; the program's own functions (`writefile`) are refused.
 *
 * The tests run this machine's `sqlite3` through a stand-in for ssh. Those over real ssh need the
 * sandbox's server (`make sandbox`):
 *
 * ```sh
 * KAGI_TEST_SQLITE_SSH=kagi@127.0.0.1:52222 KAGI_TEST_SQLITE_SSH_KEY=$PWD/target/sandbox/ssh/id_ed25519 \
 *     cargo test -p kagi-drivers sqlite::remote -- --ignored
 * ```
 */

mod copy;
mod shell;
#[cfg(all(test, unix))]
mod tests;
mod text;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kagi_core::{
    BrowseRequest, Canceller, Catalog, Column, ColumnValue, DbObject, Dialect, EditTarget, Error,
    QueryRequest, Result, ResultSet, RowChange, SchemaKey, Session, SshTunnel, TableStructure,
    Value, fill_placeholders, stale_row,
};

pub(crate) use self::copy::copy_file;
use self::{
    shell::{Answer, Dial, Left, Process, Settings, Shell},
    text::{bare, blob_literal, numbered, prepared, text_literal},
};
use crate::{
    programs::ssh,
    shared::{
        limit::{first_word, wrapped},
        sqlite_catalog::{self, Found, Rows},
    },
};

/// Saves up to this many changes go one at a time, a round trip each; larger ones all at once.
const ONE_AT_A_TIME: usize = 16;
/// The statements that change what the file holds, by their first word, and can run in a transaction.
const CHANGES: [&str; 9] = [
    "insert", "update", "delete", "replace", "with", "create", "drop", "alter", "reindex",
];
/// The limit of a query asked for whole: more rows than would ever be held.
const ANY_ROWS: usize = u32::MAX as usize;

/// An open SQLite file on an SSH server.
pub(crate) struct RemoteSqlite {
    stop: Arc<Stop>,
    /// `None` once stopped or gone, until the next call opens it again.
    shell: Option<Shell>,
    version: String,
    settings: Settings,
    in_transaction: bool,
}

/// Stops what the shell runs, from another thread.
struct Stop {
    dial: Dial,
    now: Mutex<Now>,
}

#[derive(Default)]
struct Now {
    /// Something that can be stopped has begun, if only by opening a shell.
    begun: bool,
    /// The shell running it.
    running: Option<Process>,
    /// It was told to stop, so it leaves: SIGINT ends a `sqlite3` reading from a pipe.
    stopped: bool,
}

impl Stop {
    /// Whether what follows can be stopped, from here on.
    fn begin(&self, stoppable: bool) {
        *self.now() = Now {
            begun: stoppable,
            ..Now::default()
        };
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Canceller for Stop {
    fn cancel(&self) -> Result<()> {
        // Held until sent: the run can't end meanwhile and leave the signal to the next.
        let mut now = self.now();
        now.stopped = now.begun;
        let Some(process) = now.running.clone() else {
            return Ok(());
        };
        let kill = ssh::command_arguments(&self.dial.server, format!("kill -INT {}", process.pid));
        let sent = crate::background_command(&self.dial.program)
            .args(kill)
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|output| output.status.success());
        if !sent {
            // The server can't be told, but nothing it does is kept: a commit is sent only after its answer.
            process.kill();
        }
        Ok(())
    }
}

impl RemoteSqlite {
    /**
     * Opens the file at `path` on `server`, running `program` as ssh.
     *
     * # Errors
     * [`Error::Connection`] when ssh can't sign in, the file or `sqlite3` isn't there, or it
     * isn't a database.
     */
    pub(crate) fn connect(program: &str, server: &SshTunnel, path: &str) -> Result<Self> {
        let dial = Dial::new(program, server, path);
        let shell = Shell::open(&dial, &Settings::default())?;
        Ok(Self {
            version: shell.version.clone(),
            shell: Some(shell),
            stop: Arc::new(Stop {
                dial,
                now: Mutex::default(),
            }),
            settings: Settings::default(),
            in_transaction: false,
        })
    }

    /**
     * What `call` gives on `shell`, which Stop reaches meanwhile, and whether it was stopped.
     *
     * # Errors
     * When it was stopped since [`Stop::begin`], before anything was sent.
     */
    fn watched<T>(
        &self,
        shell: &mut Shell,
        call: impl FnOnce(&mut Shell) -> Result<T, Left>,
    ) -> Result<(Result<T, Left>, bool)> {
        {
            let mut now = self.stop.now();
            if now.stopped {
                *now = Now::default();
                return Err(interrupted());
            }
            now.running = now.begun.then(|| shell.process.clone());
        }
        let result = call(shell);
        let mut now = self.stop.now();
        now.running = None;
        // Still begun, so a stop before what follows is heard ([`Self::still_open`]).
        let stopped = std::mem::take(&mut now.stopped);
        drop(now);
        Ok((result, stopped))
    }

    fn ask<const N: usize>(
        &mut self,
        statements: [String; N],
        stoppable: bool,
    ) -> Result<[Answer; N]> {
        self.ask_all(&statements, stoppable)?
            .try_into()
            .map_err(|_| Error::Query("sqlite3 answered too little".into()))
    }

    fn ask_all(&mut self, statements: &[String], stoppable: bool) -> Result<Vec<Answer>> {
        let statements = statements
            .iter()
            .map(|sql| Ok(prepared(sql)?.unwrap_or_default()))
            .collect::<Result<Vec<_>>>()?;
        self.stop.begin(stoppable);
        let mut shell = match self.shell.take() {
            Some(shell) => shell,
            None => Shell::open(&self.stop.dial, &self.settings)
                .map_err(|error| Error::Lost(error.to_string()))?,
        };
        let (result, stopped) = match self.watched(&mut shell, |s| s.ask(&statements)) {
            Ok(watched) => watched,
            Err(error) => {
                self.shell = Some(shell);
                return Err(error);
            }
        };
        if !stopped && result.is_ok() {
            self.shell = Some(shell);
        } else if std::mem::take(&mut self.in_transaction) && stopped {
            // Answered or not, the transaction went with the shell.
            return Err(interrupted());
        }
        result.map_err(|left| gone(&left, stopped))
    }

    fn one(&mut self, sql: String) -> Answer {
        let [answer] = self.ask([sql], true)?;
        answer
    }

    /// Runs statements that must not be cut short: a commit or its undoing.
    fn finish<const N: usize>(&mut self, statements: [&str; N]) -> Result<()> {
        self.ask(statements.map(str::to_owned), false)?
            .into_iter()
            .try_for_each(|answer| answer.map(drop))
    }

    /// The columns `body`, a query, gives and their declared types.
    fn columns_of(&mut self, body: &str) -> Result<Vec<Column>> {
        // Making even a temporary view is a write: read-only is let go for it alone.
        let statements = [
            "PRAGMA query_only = 0".to_owned(),
            format!("CREATE TEMP VIEW kagi_columns AS {body}"),
            "SELECT name, type FROM pragma_table_info('kagi_columns')".to_owned(),
            "DROP VIEW IF EXISTS temp.kagi_columns".to_owned(),
            format!("PRAGMA query_only = {}", u8::from(self.settings.read_only)),
        ];
        let [_, made, columns, _, guarded] = self.ask(statements, true)?;
        guarded?;
        made?;
        let mut columns: Vec<Column> = columns?
            .iter()
            .skip(1)
            .map(|row| Column {
                name: sqlite_catalog::text(row.first()),
                data_type: Some(sqlite_catalog::text(row.get(1))).filter(|t| !t.is_empty()),
            })
            .collect();
        // In a view, a second `id` is called `id:1`.
        let all: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
        for column in &mut columns {
            if let Some((name, number)) = column.name.rsplit_once(':')
                && number.parse::<u32>().is_ok()
                && all.iter().any(|other| other == name)
            {
                column.name = name.to_owned();
            }
        }
        Ok(columns)
    }

    /// A query cut to `limit` rows on the server, `None` where it can't be.
    fn limited(&mut self, body: &str, limit: Option<usize>) -> Result<Option<ResultSet>> {
        if !matches!(first_word(body).as_str(), "select" | "with" | "values") {
            return Ok(None);
        }
        let columns = match self.columns_of(body) {
            Ok(columns) => columns,
            Err(Error::Query(message)) if message.contains("parameters are not allowed") => {
                return Err(Error::Query("A parameter has no value".into()));
            }
            // Its own errors come from running it as written.
            Err(Error::Query(_)) => return self.still_open().map(|()| None),
            Err(error) => return Err(error),
        };
        self.still_open()?;
        let names: Vec<String> = (0..columns.len()).map(|ix| format!("c{ix}")).collect();
        let cells: Vec<String> = names
            .iter()
            .map(|name| format!("{} AS {name}", text::whole(name, &self.stop.dial.mark)))
            .collect();
        let limit = limit.unwrap_or(ANY_ROWS);
        // A limit inside and out keeps SQLite from merging the two, which would work each cell out again.
        let query = format!(
            "WITH kagi_rows({}) AS ({}) SELECT {} FROM kagi_rows LIMIT {}",
            names.join(", "),
            wrapped(body, limit),
            cells.join(", "),
            limit.saturating_add(1)
        );
        let mut result = result_set(self.one(query)?, Some(limit));
        result.columns = columns;
        Ok(Some(result))
    }

    /**
     * Runs a change in a transaction of its own, whose commit is sent only once it answered: cut
     * short by a lost connection or a stop, wherever it was, nothing of it is kept.
     */
    fn change(&mut self, sql: &str) -> Result<ResultSet> {
        let sql = ["BEGIN".into(), total(), sql.to_owned(), total()];
        let [begun, before, answer, after] = self.ask(sql, true)?;
        self.still_open()?;
        begun?;
        // One that failed too: `OR FAIL` keeps the rows before, as it does without a transaction.
        let kept = self.finish(["COMMIT"]);
        if kept.is_err() && self.shell.is_some() {
            let _ = self.finish(["ROLLBACK"]);
        }
        let rows = answer?;
        kept?;
        Ok(affected(rows, &before?, &after?))
    }

    /**
     * Whether a transaction is open, which nothing but trying to open one tells. A statement can
     * end it: `COMMIT`, or an error that rolls back. A lost shell has none, and says so next time.
     */
    fn look_for_transaction(&mut self) {
        let Ok([begun]) = self.ask(["BEGIN".into()], false) else {
            return;
        };
        self.in_transaction = matches!(
            begun,
            Err(Error::Query(message)) if message.contains("within a transaction")
        );
        if !self.in_transaction {
            let _ = self.finish(["ROLLBACK"]);
        }
    }

    /// Keeps what a `PRAGMA` may have set for the next shell.
    fn note_settings(&mut self) {
        let [a, b, c] = self
            .settings
            .pragmas
            .map(|(name, _)| format!("PRAGMA {name}"));
        let asked = [a, b, c, "PRAGMA query_only".into()];
        if let Ok(answers) = self.ask(asked, false) {
            let settings = &mut self.settings;
            let kept = settings.pragmas.iter_mut().map(|(_, on)| on);
            for (on, answer) in kept.chain([&mut settings.read_only]).zip(answers) {
                *on = answer.map_or(*on, |rows| number(&rows) != 0);
            }
        }
    }

    /// Keeps the files attached after `sql`, an `ATTACH` or `DETACH`, for the next shell.
    fn note_attached(&mut self, sql: &str) {
        let listed =
            "SELECT name, file FROM pragma_database_list WHERE name NOT IN ('main', 'temp')";
        let Ok([Ok(rows)]) = self.ask([listed.to_owned()], false) else {
            return;
        };
        let listed: Vec<[String; 2]> = rows
            .iter()
            .skip(1)
            .map(|row| [0, 1].map(|ix| sqlite_catalog::text(row.get(ix))))
            .collect();
        let attached = &mut self.settings.attached;
        attached.retain(|(name, _)| listed.iter().any(|[other, _]| other == name));
        for [name, file] in listed {
            if attached.iter().all(|(known, _)| *known != name) {
                let sql = attach_again(&name, &file, sql.contains("mode=ro"));
                attached.push((name, sql));
            }
        }
    }

    /// `changes` one at a time between `open` and `keep`, stopping at the first that fails, then `undo`.
    fn write<const N: usize>(
        &mut self,
        target: &EditTarget,
        changes: &[RowChange],
        open: &str,
        keep: &str,
        undo: [&str; N],
    ) -> Result<u64> {
        self.one(open.to_owned())?;
        let written = changes.iter().try_fold(0, |written, change| {
            self.still_open()?;
            let sql = [change_sql(target, change), "SELECT changes()".into()];
            let [answer, rows] = self.ask(sql, true)?;
            answer?;
            let rows = number(&rows?);
            hit(change, rows)?;
            Ok(written + rows)
        });
        let kept = written.and_then(|written| {
            self.still_open()?;
            self.finish([keep]).map(|()| written)
        });
        // With the shell gone, so is all it had not committed.
        if kept.is_err() && self.shell.is_some() {
            let _ = self.finish(undo);
        }
        kept
    }

    /// Refuses to go on once stopped: the next call's shell would be a new one, outside a save's transaction.
    fn still_open(&self) -> Result<()> {
        if self.shell.is_some() && !self.stop.now().stopped {
            Ok(())
        } else {
            Err(interrupted())
        }
    }

    /// `changes` sent at once through a second shell, which leaves at the first that fails.
    fn write_at_once(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        self.stop.begin(true);
        let mut shell = Shell::open(&self.stop.dial, &self.settings)?;
        let mut statements = vec!["BEGIN".to_owned()];
        for change in changes {
            statements.extend(prepared(&change_sql(target, change))?);
            statements.push("SELECT changes()".into());
        }
        let (counts, stopped) = self.watched(&mut shell, |s| s.run_all(statements.into_iter()))?;
        if stopped {
            return Err(interrupted());
        }
        // It left at what failed, a change or the commit, as told to.
        let failed = |left: Left| match text::error(&left.0) {
            Some(why) => Error::Query(why),
            None => gone(&left, false),
        };
        let counts = counts.map_err(failed)??;
        if counts.len() != changes.len() {
            return Err(Error::Query("The save stopped partway".into()));
        }
        let mut written = 0;
        for (change, count) in changes.iter().zip(&counts) {
            let rows = cell_number(count.first());
            hit(change, rows)?;
            written += rows;
        }
        shell
            .ask(&["COMMIT".into()])
            .map_err(failed)?
            .pop()
            .unwrap_or_else(no_answer)?;
        Ok(written)
    }
}

/// Attaches `file` (none: in memory) as `name`, but never makes it: gone since, it stays gone.
fn attach_again(name: &str, file: &str, read_only: bool) -> String {
    let from = if file.is_empty() {
        ":memory:".to_owned()
    } else {
        let path = file
            .replace('%', "%25")
            .replace('?', "%3f")
            .replace('#', "%23");
        format!("file:{path}?mode={}", if read_only { "ro" } else { "rw" })
    };
    format!(
        "ATTACH {} AS {}",
        text_literal(&from),
        Dialect::Sqlite.quote(name)
    )
}

fn total() -> String {
    "SELECT total_changes()".into()
}

/// A statement's rows, or without any how many it changed.
fn affected(rows: Vec<Vec<Value>>, before: &[Vec<Value>], after: &[Vec<Value>]) -> ResultSet {
    if rows.is_empty() {
        return ResultSet {
            rows_affected: Some(number(after).saturating_sub(number(before))),
            ..ResultSet::default()
        };
    }
    result_set(rows, None)
}

fn interrupted() -> Error {
    Error::Query("interrupted".into())
}

/// Why a shell left without answering: stopped, or lost with what it said last.
fn gone(Left(said): &Left, stopped: bool) -> Error {
    if stopped {
        return interrupted();
    }
    Error::lost(
        text::error(said)
            .or_else(|| said.lines().last().map(str::to_owned))
            .unwrap_or_else(|| "ssh ended".into()),
    )
}

fn no_answer() -> Answer {
    Err(Error::Query("sqlite3 answered nothing".into()))
}

fn hit(change: &RowChange, rows: u64) -> Result<()> {
    if change.targets_one_row() && rows != 1 {
        return Err(stale_row(rows));
    }
    Ok(())
}

fn change_sql(target: &EditTarget, change: &RowChange) -> String {
    let (sql, params) = change.sql(target, Dialect::Sqlite, |_, _| "?".into());
    let literal = |cv: ColumnValue| match cv.value {
        None => "NULL".to_owned(),
        // Bytes stay bytes: a BLOB holding text is written as a BLOB.
        Some(text) if cv.binary => blob_literal(text.as_bytes()),
        Some(text) => text_literal(&text),
    };
    fill_placeholders(&sql, &params.into_iter().map(literal).collect::<Vec<_>>())
}

fn filled(sql: &str, params: &[String]) -> String {
    let literals: Vec<String> = params.iter().map(|text| text_literal(text)).collect();
    fill_placeholders(sql, &literals)
}

/// `rows`, the first their names, cut to `limit`.
fn result_set(rows: Vec<Vec<Value>>, limit: Option<usize>) -> ResultSet {
    let mut rows = rows.into_iter();
    let names = rows.next().unwrap_or_default();
    let mut result = ResultSet {
        columns: names
            .into_iter()
            .map(|name| Column {
                name: sqlite_catalog::text(Some(&name)),
                data_type: None,
            })
            .collect(),
        rows: rows.collect(),
        ..ResultSet::default()
    };
    if let Some(limit) = limit {
        cut(&mut result, limit);
    }
    result
}

fn cut(result: &mut ResultSet, limit: usize) {
    if result.rows.len() > limit {
        result.rows.truncate(limit);
        result.truncated = true;
    }
}

/// The lone number of an answer, under its name.
fn number(rows: &[Vec<Value>]) -> u64 {
    cell_number(rows.get(1).and_then(|row| row.first()))
}

fn cell_number(cell: Option<&Value>) -> u64 {
    u64::try_from(sqlite_catalog::int(cell)).unwrap_or_default()
}

impl Rows for RemoteSqlite {
    fn rows(&mut self, sql: &str, params: &[&str]) -> Result<Vec<Vec<Value>>> {
        Ok(unnamed(self.one(numbered(sql, params)?)?))
    }

    fn rows_of(&mut self, queries: &[(&str, &[&str])]) -> Result<Vec<Found>> {
        let statements: Vec<String> = queries
            .iter()
            .map(|(sql, params)| numbered(sql, params))
            .collect::<Result<_>>()?;
        let answers = self.ask_all(&statements, true)?;
        Ok(answers
            .into_iter()
            .map(|answer| answer.map(unnamed))
            .collect())
    }
}

/// An answer without the names above its rows.
fn unnamed(rows: Vec<Vec<Value>>) -> Vec<Vec<Value>> {
    rows.into_iter().skip(1).collect()
}

impl Session for RemoteSqlite {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::clone(&self.stop) as Arc<dyn Canceller>
    }

    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        // First, so a shell opened again has it even if this one is gone.
        self.settings.read_only = read_only;
        self.one(format!("PRAGMA query_only = {}", u8::from(read_only)))
            .map(drop)
    }

    fn server_version(&mut self) -> Option<String> {
        Some(self.version.clone())
    }

    fn catalog(&mut self) -> Result<Catalog> {
        sqlite_catalog::catalog(self)
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        sqlite_catalog::structure(self, namespace.unwrap_or("main"), table)
    }

    fn foreign_keys(&mut self, namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        sqlite_catalog::namespace_keys(self, namespace).map(Some)
    }

    fn definition(&mut self, object: &DbObject) -> Result<String> {
        sqlite_catalog::definition(self, object)
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        if prepared(&request.text)?.is_none() {
            return Ok(ResultSet {
                rows_affected: Some(0),
                ..ResultSet::default()
            });
        }
        let sql = bare(&request.text)?;
        if let Some(result) = self.limited(&sql, request.row_limit)? {
            return Ok(result);
        }
        let first = first_word(&sql);
        let first = first.as_str();
        let mut result = if CHANGES.contains(&first) && !self.in_transaction {
            self.change(&request.text)?
        } else {
            // The end of a transaction isn't cut short.
            let stoppable = !matches!(first, "commit" | "end" | "release" | "rollback");
            let asked = [total(), request.text.clone(), total()];
            let [before, answer, after] = self.ask(asked, stoppable)?;
            self.still_open()?;
            // Nothing else opens or ends one.
            if self.in_transaction || matches!(first, "begin" | "savepoint") {
                self.look_for_transaction();
            }
            match first {
                "pragma" => self.note_settings(),
                "attach" | "detach" => self.note_attached(&sql),
                _ => {}
            }
            affected(answer?, &before?, &after?)
        };
        if let Some(limit) = request.row_limit {
            cut(&mut result, limit);
        }
        Ok(result)
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let (sql, params) = request.select_sql(Dialect::Sqlite).map_err(Error::Query)?;
        let sql = filled(&sql, &params);
        match self.limited(&sql, Some(request.limit))? {
            Some(page) => Ok(page),
            None => Ok(result_set(self.one(sql)?, Some(request.limit))),
        }
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let (sql, params) = request.count_sql(Dialect::Sqlite).map_err(Error::Query)?;
        Ok(number(&self.one(filled(&sql, &params))?))
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        // Another shell doesn't have this one's attached files.
        let here = target.namespace.as_deref().is_none_or(|ns| ns == "main");
        if here && changes.len() > ONE_AT_A_TIME {
            return self.write_at_once(target, changes);
        }
        self.write(target, changes, "BEGIN", "COMMIT", ["ROLLBACK"])
    }

    fn apply_in_transaction(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let written = self.write(
            target,
            changes,
            "SAVEPOINT kagi_change",
            "RELEASE kagi_change",
            ["ROLLBACK TO kagi_change", "RELEASE kagi_change"],
        );
        // A change that fails can roll the whole transaction back.
        if written.is_err() && self.shell.is_some() {
            self.look_for_transaction();
        }
        written
    }

    fn in_transaction(&self) -> Option<bool> {
        Some(self.in_transaction)
    }
}
