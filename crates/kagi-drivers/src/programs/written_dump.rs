/*!
 * Writing a dump through a session (`kagi_core::written`) and restoring one (`replay`), so no client tool is needed.
 * Rows are written as they are read, a page at a time, so a large table never sits in memory whole.
 * A dump that doesn't finish leaves no file behind.
 */

use std::{
    fs::File,
    io::{BufWriter, Write as _},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use kagi_core::{
    ConnectionProfile, DbObject, Dialect, Error, Namespace, QueryRequest, Result, RoutineKind,
    Session, TableKind, Value, sqlite_dump,
    written::{self, Generated},
};

const WATCH_EVERY: Duration = Duration::from_millis(100);

/**
 * Dumps `profile`'s database to `path`; `on_line` hears each table as it goes.
 *
 * # Errors
 * [`Error::Cancelled`] when stopped; the session's errors; [`Error::Query`] when the file can't be written.
 */
pub(crate) fn write(
    profile: &ConnectionProfile,
    password: Option<&str>,
    schema_sql: &str,
    path: &Path,
    on_line: &mut dyn FnMut(String),
    cancel: &AtomicBool,
) -> Result<()> {
    let dialect = Dialect::of(profile.engine)
        .ok_or_else(|| Error::Query(format!("{} has no SQL to dump", profile.engine.label())))?;
    let mut session = crate::connect(profile, password)?;
    let canceller = session.canceller();
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        // Stop reaches the query running, not only the next page.
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    canceller.cancel().ok();
                    return;
                }
                thread::sleep(WATCH_EVERY);
            }
        });
        let outcome = dump(
            &mut *session,
            dialect,
            profile,
            schema_sql,
            path,
            on_line,
            cancel,
        );
        done.store(true, Ordering::Relaxed);
        outcome
    })
}

fn dump(
    session: &mut dyn Session,
    dialect: Dialect,
    profile: &ConnectionProfile,
    schema_sql: &str,
    path: &Path,
    on_line: &mut dyn FnMut(String),
    cancel: &AtomicBool,
) -> Result<()> {
    let stopped = |outcome: Error| {
        if cancel.load(Ordering::Relaxed) {
            Error::Cancelled
        } else {
            outcome
        }
    };
    // SQLite's (a libSQL server's) schema is its own statements.
    let source = if dialect == Dialect::Sqlite {
        Source::Sqlite(sqlite_dump::Schema::from_rows(
            &query(session, schema_sql).map_err(stopped)?,
        ))
    } else {
        Source::Plan(Plan::read(session, dialect, schema_sql).map_err(stopped)?)
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let file = File::create(path).map_err(|error| cannot_write(path, &error))?;
    let dump = Dump {
        session,
        dialect,
        out: BufWriter::new(file),
        path,
        cancel,
    };
    let outcome = match &source {
        Source::Plan(plan) => dump.write(profile, plan, on_line),
        Source::Sqlite(schema) => dump.write_sqlite(profile, schema, on_line),
    }
    .map_err(stopped);
    if outcome.is_err() {
        // No half dump left behind to be taken for a whole one.
        std::fs::remove_file(path).ok();
    }
    outcome
}

/**
 * Restores the dump at `path` into `profile`'s database, a statement at a time, until `cancel` turns true.
 *
 * # Errors
 * [`Error::Cancelled`] when stopped; [`Error::Query`] naming the statement that failed, or an unreadable file.
 */
pub(crate) fn replay(
    profile: &ConnectionProfile,
    password: Option<&str>,
    path: &Path,
    on_line: &mut dyn FnMut(String),
    cancel: &AtomicBool,
) -> Result<()> {
    let dialect = Dialect::of(profile.engine)
        .ok_or_else(|| Error::Query(format!("{} has no SQL to restore", profile.engine.label())))?;
    let file = File::open(path)
        .map_err(|error| Error::Query(format!("Could not read {}: {error}", path.display())))?;
    let mut session = crate::connect(profile, password)?;
    let canceller = session.canceller();
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    canceller.cancel().ok();
                    return;
                }
                thread::sleep(WATCH_EVERY);
            }
        });
        let outcome = run_file(&mut *session, dialect, file, path, on_line, cancel);
        done.store(true, Ordering::Relaxed);
        outcome
    })
}

fn run_file(
    session: &mut dyn Session,
    dialect: Dialect,
    file: File,
    path: &Path,
    on_line: &mut dyn FnMut(String),
    cancel: &AtomicBool,
) -> Result<()> {
    use std::io::BufRead as _;
    // Only for a grant on the database itself, which SQLite has none of.
    let database = query(session, written::DATABASE_SQL)
        .ok()
        .and_then(|rows| first_text(&rows))
        .unwrap_or_default();
    let mut reader = written::StatementReader::default();
    let mut lines = std::io::BufReader::new(file);
    let mut line = String::new();
    let mut ran = 0_usize;
    let mut last_said = String::new();
    loop {
        line.clear();
        let read = lines
            .read_line(&mut line)
            .map_err(|error| Error::Query(format!("Could not read {}: {error}", path.display())))?;
        let statements = if read == 0 {
            std::mem::take(&mut reader).finish().into_iter().collect()
        } else {
            reader.push(&line)
        };
        for statement in statements {
            let mut runs = written::database_grants(&statement, dialect, &database);
            if written::runs_anything(&statement) {
                runs.push(statement);
            }
            for sql in runs {
                if cancel.load(Ordering::Relaxed) {
                    return Err(Error::Cancelled);
                }
                ran += 1;
                let said = first_words(&sql);
                if said != last_said {
                    on_line(said.clone());
                    last_said = said;
                }
                session
                    .execute(&QueryRequest {
                        text: sql.clone(),
                        row_limit: None,
                    })
                    .map_err(|error| match error {
                        Error::Cancelled => Error::Cancelled,
                        _ if cancel.load(Ordering::Relaxed) => Error::Cancelled,
                        error => Error::Query(format!(
                            "Statement {ran} failed: {error}\n{}",
                            first_words(&sql)
                        )),
                    })?;
            }
        }
        if read == 0 {
            return Ok(());
        }
    }
}

/// What a statement does, for the progress: its first line, an `INSERT`'s up to its table.
fn first_words(sql: &str) -> String {
    let line = sql
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("--"))
        .unwrap_or_default();
    let line = line.split(" VALUES").next().unwrap_or(line);
    line.chars().take(120).collect()
}

enum Source {
    /// A `CockroachDB` dump's plan.
    Plan(Plan),
    /// SQLite's schema, as a libSQL server keeps it.
    Sqlite(sqlite_dump::Schema),
}

struct Plan {
    before: Vec<String>,
    after: Vec<String>,
    snapshot: String,
    namespaces: Vec<Namespace>,
    generated: Vec<((String, String), Generated)>,
    sequences: Vec<String>,
    /// The roles and their memberships, first of all.
    roles: Vec<String>,
    /// The grants, last of all.
    grants: Vec<String>,
}

impl Plan {
    fn read(session: &mut dyn Session, dialect: Dialect, schema_sql: &str) -> Result<Self> {
        let snapshot = first_text(&query(session, written::SNAPSHOT_SQL)?)
            .ok_or_else(|| Error::Query("The server gave no snapshot to read at".into()))?;
        let namespaces = session.catalog()?.namespaces;
        let columns = Columns::read(session, dialect, &namespaces)?;
        let mut sequences = columns.restarts;
        sequences.extend(sequence_restarts(session, dialect, &columns.made)?);
        let (before, after) = schema(session, schema_sql, &namespaces, &columns.made)?;
        let (roles, grants) = access(session, dialect, &namespaces)?;
        Ok(Self {
            before,
            after,
            snapshot,
            namespaces,
            generated: columns.generated,
            sequences,
            roles,
            grants,
        })
    }
}

struct Columns {
    generated: Vec<((String, String), Generated)>,
    /// The sequences identity columns made (`schema.name`).
    made: Vec<String>,
    restarts: Vec<String>,
}

impl Columns {
    fn read(session: &mut dyn Session, dialect: Dialect, namespaces: &[Namespace]) -> Result<Self> {
        let mut columns = Self {
            generated: Vec::new(),
            made: Vec::new(),
            restarts: Vec::new(),
        };
        for namespace in namespaces {
            for table in namespace
                .tables
                .iter()
                .filter(|t| t.kind == TableKind::Table)
            {
                let generated = Generated::from_rows(&query(
                    session,
                    &Generated::sql(dialect, &namespace.name, &table.name),
                )?);
                for (column, _) in &generated.identity {
                    let sql = written::identity_sequence_sql(
                        dialect,
                        &namespace.name,
                        &table.name,
                        column,
                    );
                    let Some(sequence) = first_text(&query(session, &sql)?) else {
                        continue;
                    };
                    let (schema, name) = sequence.split_once('.').unwrap_or(("", &sequence));
                    let last = written::last_value_sql(dialect, schema, name);
                    if let Some(last) = first_text(&query(session, &last)?) {
                        // The restored table makes its own: found by column.
                        let by_column = format!(
                            "pg_get_serial_sequence({}, {})",
                            dialect.string_literal(
                                &dialect.qualified(Some(&namespace.name), &table.name)
                            ),
                            dialect.string_literal(column)
                        );
                        columns
                            .restarts
                            .extend(written::restart_sql(&by_column, &last, "1"));
                    }
                    columns.made.push(sequence);
                }
                columns
                    .generated
                    .push(((namespace.name.clone(), table.name.clone()), generated));
            }
        }
        Ok(columns)
    }
}

/// The statements setting the sequences but `made` back where they were.
fn sequence_restarts(
    session: &mut dyn Session,
    dialect: Dialect,
    made: &[String],
) -> Result<Vec<String>> {
    let mut restarts = Vec::new();
    for row in query(session, written::SEQUENCES_SQL)? {
        let [Value::Text(schema), Value::Text(name), Value::Text(minimum)] = row.as_slice() else {
            continue;
        };
        if made.contains(&format!("{schema}.{name}")) {
            continue;
        }
        let last = query(session, &written::last_value_sql(dialect, schema, name))?;
        if let Some(last) = first_text(&last) {
            let sequence = dialect.string_literal(&dialect.qualified(Some(schema), name));
            restarts.extend(written::restart_sql(&sequence, &last, minimum));
        }
    }
    Ok(restarts)
}

/// Statements before the rows and after them (what checks them), none naming the database.
fn schema(
    session: &mut dyn Session,
    schema_sql: &str,
    namespaces: &[Namespace],
    made: &[String],
) -> Result<(Vec<String>, Vec<String>)> {
    let database = first_text(&query(session, written::DATABASE_SQL)?).unwrap_or_default();
    let mut before = Vec::new();
    for sql in written::SCHEMAS_SQL {
        before.extend(
            statements(session, sql)?
                .iter()
                .map(|s| written::schema_statement(s)),
        );
    }
    let (tables, after) = written::split_schema(statements(session, schema_sql)?, made);
    before.extend(
        tables
            .iter()
            .map(|s| written::without_database(s, &database)),
    );
    /*
     * After the tables and views, which their bodies may use, and each
     * after the routines it calls.
     */
    let mut routines = Vec::new();
    for namespace in namespaces {
        for routine in &namespace.routines {
            let definition = session.definition(&DbObject::Routine {
                namespace: namespace.name.clone(),
                routine: routine.clone(),
            })?;
            let statement =
                written::schema_statement(&written::without_database(&definition, &database));
            routines.push((namespace.name.clone(), routine.name.clone(), statement));
        }
    }
    before.extend(written::in_dependency_order(routines));
    Ok((before, after))
}

fn access(
    session: &mut dyn Session,
    dialect: Dialect,
    namespaces: &[Namespace],
) -> Result<(Vec<String>, Vec<String>)> {
    let roles = written::role_statements(dialect, &query(session, written::ROLES_SQL)?);
    let procedures: Vec<(String, String)> = namespaces
        .iter()
        .flat_map(|ns| {
            ns.routines
                .iter()
                .filter(|r| r.kind == RoutineKind::Procedure)
                .map(|r| (ns.name.clone(), r.name.clone()))
        })
        .collect();
    let grants =
        written::grant_statements(dialect, &query(session, written::GRANTS_SQL)?, &procedures);
    Ok((roles, grants))
}

struct Dump<'a> {
    session: &'a mut dyn Session,
    dialect: Dialect,
    out: BufWriter<File>,
    path: &'a Path,
    cancel: &'a AtomicBool,
}

impl Dump<'_> {
    fn write(
        mut self,
        profile: &ConnectionProfile,
        plan: &Plan,
        on_line: &mut dyn FnMut(String),
    ) -> Result<()> {
        self.put(&format!(
            "-- {} dump of {}, written by Kagi: restore it with Kagi, or as plain SQL.",
            profile.type_label(),
            profile.database.as_deref().unwrap_or(&profile.name)
        ))?;
        for statement in plan.roles.iter().chain(&plan.before) {
            self.put(statement)?;
        }
        for namespace in &plan.namespaces {
            for table in namespace
                .tables
                .iter()
                .filter(|t| t.kind == TableKind::Table)
            {
                on_line(format!("{}.{}", namespace.name, table.name));
                let columns = plan
                    .generated
                    .iter()
                    .find(|((ns, name), _)| *ns == namespace.name && *name == table.name)
                    .map_or_default(|(_, columns)| columns.clone());
                self.table(&namespace.name, table, &columns, &plan.snapshot)?;
            }
        }
        for statement in plan.sequences.iter().chain(&plan.after).chain(&plan.grants) {
            self.put(statement)?;
        }
        self.out
            .flush()
            .map_err(|error| cannot_write(self.path, &error))
    }

    /// `table`'s rows, its `ALWAYS` identity columns open while they go in.
    fn table(
        &mut self,
        namespace: &str,
        table: &kagi_core::TableDef,
        columns: &Generated,
        snapshot: &str,
    ) -> Result<()> {
        let inserted = columns.inserted(table);
        for statement in columns.identity_sql(self.dialect, namespace, &table.name, true) {
            self.put(&statement)?;
        }
        let mut offset = 0;
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let Some(sql) =
                written::page_sql(self.dialect, Some(namespace), &inserted, snapshot, offset)
            else {
                break;
            };
            let rows = query(self.session, &sql)?;
            if let Some(insert) =
                written::insert_sql(self.dialect, Some(namespace), &inserted, &rows)
            {
                self.put(&insert)?;
            }
            if rows.len() < written::PAGE_ROWS {
                break;
            }
            offset += rows.len();
        }
        for statement in columns.identity_sql(self.dialect, namespace, &table.name, false) {
            self.put(&statement)?;
        }
        Ok(())
    }

    /// The tables, their rows read in one transaction so they agree, then the rest.
    fn write_sqlite(
        mut self,
        profile: &ConnectionProfile,
        schema: &sqlite_dump::Schema,
        on_line: &mut dyn FnMut(String),
    ) -> Result<()> {
        self.put(&format!(
            "-- {} dump of {}, written by Kagi: restore it with Kagi, or as plain SQL.",
            profile.type_label(),
            profile.name
        ))?;
        query(self.session, "BEGIN")?;
        let outcome = self.sqlite_tables(schema, on_line);
        // Only read: nothing to keep.
        let _ = query(self.session, "ROLLBACK");
        outcome?;
        for statement in &schema.after {
            self.put(statement)?;
        }
        self.out
            .flush()
            .map_err(|error| cannot_write(self.path, &error))
    }

    fn sqlite_tables(
        &mut self,
        schema: &sqlite_dump::Schema,
        on_line: &mut dyn FnMut(String),
    ) -> Result<()> {
        for (name, create) in &schema.tables {
            on_line(name.clone());
            self.put(create)?;
            let columns: Vec<String> = query(self.session, &sqlite_dump::columns_sql(name))?
                .into_iter()
                .filter_map(|row| match row.into_iter().next() {
                    Some(Value::Text(column)) => Some(column),
                    _ => None,
                })
                .collect();
            if columns.is_empty() {
                continue;
            }
            let mut offset = 0;
            loop {
                if self.cancel.load(Ordering::Relaxed) {
                    return Err(Error::Cancelled);
                }
                let rows = query(self.session, &sqlite_dump::page_sql(name, &columns, offset))?;
                if let Some(insert) = sqlite_dump::insert_sql(name, &columns, &rows) {
                    self.put(&insert)?;
                }
                if rows.len() < sqlite_dump::PAGE_ROWS {
                    break;
                }
                offset += rows.len();
            }
        }
        Ok(())
    }

    fn put(&mut self, text: &str) -> Result<()> {
        writeln!(self.out, "{text}\n").map_err(|error| cannot_write(self.path, &error))
    }
}

fn statements(session: &mut dyn Session, sql: &str) -> Result<Vec<String>> {
    Ok(query(session, sql)?
        .into_iter()
        .filter_map(|row| match row.into_iter().next() {
            Some(Value::Text(text)) => Some(text),
            _ => None,
        })
        .collect())
}

fn query(session: &mut dyn Session, sql: &str) -> Result<Vec<Vec<Value>>> {
    Ok(session
        .execute(&QueryRequest {
            text: sql.into(),
            row_limit: None,
        })?
        .rows)
}

fn first_text(rows: &[Vec<Value>]) -> Option<String> {
    match rows.first()?.first()? {
        Value::Text(text) => Some(text.clone()),
        Value::Int(n) => Some(n.to_string()),
        _ => None,
    }
}

fn cannot_write(path: &Path, error: &std::io::Error) -> Error {
    Error::Query(format!("Could not write {}: {error}", path.display()))
}
