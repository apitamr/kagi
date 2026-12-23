/*!
 * SQLite driver, on `rusqlite` with SQLite compiled in.
 *
 * The profile's host is the database file. Connecting never creates a file, so
 * a typo in the form cannot leave an empty database behind. One statement per
 * [`Session::execute`] call. A file on an SSH server is `remote`'s.
 */

mod remote;

use std::{path::Path, sync::Arc};

use crate::shared::sqlite_catalog;

use kagi_core::{
    BrowseRequest, Canceller, Catalog, Column, ConnectionProfile, DbObject, Dialect, Driver,
    EditTarget, Engine, Error, QueryRequest, Result, ResultSet, RowChange, SchemaKey, Session,
    TableStructure, Value, stale_row,
};
use rusqlite::{
    Connection, InterruptHandle, OpenFlags,
    types::{Value as SqlValue, ValueRef},
};

pub(crate) use remote::{RemoteSqlite, copy_file};

/// Opens SQLite database files.
pub struct SqliteDriver;

impl Driver for SqliteDriver {
    fn engine(&self) -> Engine {
        Engine::Sqlite
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        _password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        let path = crate::home_path(&profile.host);
        Ok(Box::new(SqliteSession::open(&path, &profile.host)?))
    }
}

/// An open database file.
pub struct SqliteSession {
    connection: Connection,
}

impl SqliteSession {
    /**
     * Opens an existing database file; errors name it as `shown_as` (the path
     * the user typed).
     *
     * # Errors
     * [`Error::Connection`] if the file is missing, unreadable or not a SQLite
     * database.
     */
    pub fn open(path: &Path, shown_as: &str) -> Result<Self> {
        if !path.exists() {
            return Err(Error::Connection(format!("{shown_as} does not exist")));
        }
        let failed = |error| Error::Connection(format!("{shown_as}: {}", sqlite_reason(&error)));
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connection = Connection::open_with_flags(path, flags).map_err(failed)?;
        /*
         * SQLite reads the header lazily; touch the schema so a file that is
         * not a database fails here instead of on the first query.
         */
        connection
            .query_row("PRAGMA schema_version", [], |_| Ok(()))
            .map_err(failed)?;
        Ok(Self { connection })
    }
}

impl crate::shared::sqlite_catalog::Rows for Connection {
    fn rows(&mut self, sql: &str, params: &[&str]) -> Result<Vec<Vec<Value>>> {
        let mut statement = self.prepare(sql).map_err(query_error)?;
        let width = statement.column_count();
        let mut rows = statement
            .query(rusqlite::params_from_iter(params))
            .map_err(query_error)?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().map_err(query_error)? {
            let cells = (0..width)
                .map(|ix| row.get_ref(ix).map(value))
                .collect::<rusqlite::Result<_>>()
                .map_err(query_error)?;
            found.push(cells);
        }
        Ok(found)
    }
}

struct SqliteCanceller(InterruptHandle);

impl Canceller for SqliteCanceller {
    fn cancel(&self) -> Result<()> {
        self.0.interrupt();
        Ok(())
    }
}

impl Session for SqliteSession {
    fn definition(&mut self, object: &DbObject) -> Result<String> {
        sqlite_catalog::definition(&mut self.connection, object)
    }

    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        let sql = if read_only {
            "PRAGMA query_only = ON"
        } else {
            "PRAGMA query_only = OFF"
        };
        self.execute(&QueryRequest::quiet(sql)).map(drop)
    }
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(SqliteCanceller(self.connection.get_interrupt_handle()))
    }

    fn server_version(&mut self) -> Option<String> {
        self.connection
            .query_row("SELECT sqlite_version()", [], |row| row.get(0))
            .ok()
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        sqlite_catalog::structure(&mut self.connection, namespace.unwrap_or("main"), table)
    }

    fn foreign_keys(&mut self, namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        sqlite_catalog::namespace_keys(&mut self.connection, namespace).map(Some)
    }

    fn catalog(&mut self) -> Result<Catalog> {
        sqlite_catalog::catalog(&mut self.connection)
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        let mut statement = self
            .connection
            .prepare(&request.text)
            .map_err(query_error)?;
        if statement.column_count() == 0 {
            /*
             * `changes()` keeps the count of the last INSERT/UPDATE/DELETE
             * across other statements (DDL, BEGIN), so measure this one.
             */
            let before = self.connection.total_changes();
            statement.execute([]).map_err(query_error)?;
            return Ok(ResultSet {
                rows_affected: Some(self.connection.total_changes() - before),
                ..ResultSet::default()
            });
        }
        read_rows(&mut statement, &[], request.row_limit)
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let (sql, params) = request.select_sql(Dialect::Sqlite).map_err(Error::Query)?;
        let mut statement = self.connection.prepare(&sql).map_err(query_error)?;
        read_rows(&mut statement, &params, Some(request.limit))
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let (sql, params) = request.count_sql(Dialect::Sqlite).map_err(Error::Query)?;
        let count: i64 = self
            .connection
            .query_row(&sql, rusqlite::params_from_iter(params.iter()), |row| {
                row.get(0)
            })
            .map_err(query_error)?;
        Ok(u64::try_from(count).unwrap_or_default())
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let transaction = self.connection.transaction().map_err(query_error)?;
        // Dropping the transaction on an error rolls everything back.
        let written = write_changes(&transaction, target, changes)?;
        transaction.commit().map_err(query_error)?;
        Ok(written)
    }

    fn apply_in_transaction(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let savepoint = self.connection.savepoint().map_err(query_error)?;
        // Dropping the savepoint on an error rolls back to it.
        let written = write_changes(&savepoint, target, changes)?;
        savepoint.commit().map_err(query_error)?;
        Ok(written)
    }

    fn in_transaction(&self) -> Option<bool> {
        Some(!self.connection.is_autocommit())
    }
}

fn write_changes(
    connection: &Connection,
    target: &EditTarget,
    changes: &[RowChange],
) -> Result<u64> {
    let mut written = 0;
    for change in changes {
        let (sql, params) = change.sql(target, Dialect::Sqlite, |_, _| "?".into());
        // Bytes stay bytes: a BLOB holding text is written as a BLOB.
        let params = params.into_iter().map(|cv| match cv.value {
            None => SqlValue::Null,
            Some(text) if cv.binary => SqlValue::Blob(text.into_bytes()),
            Some(text) => SqlValue::Text(text),
        });
        let rows = connection
            .execute(&sql, rusqlite::params_from_iter(params))
            .map_err(query_error)? as u64;
        if change.targets_one_row() && rows != 1 {
            return Err(stale_row(rows));
        }
        written += rows;
    }
    Ok(written)
}

fn read_rows(
    statement: &mut rusqlite::Statement<'_>,
    params: &[String],
    row_limit: Option<usize>,
) -> Result<ResultSet> {
    let mut result = ResultSet {
        columns: statement
            .columns()
            .iter()
            .map(|column| Column {
                name: column.name().to_owned(),
                data_type: column.decl_type().map(str::to_owned),
            })
            .collect(),
        ..ResultSet::default()
    };
    let width = result.columns.len();
    let mut rows = statement
        .query(rusqlite::params_from_iter(params.iter()))
        .map_err(query_error)?;
    while let Some(row) = rows.next().map_err(query_error)? {
        if row_limit.is_some_and(|limit| result.rows.len() >= limit) {
            result.truncated = true;
            break;
        }
        let cells = (0..width)
            .map(|ix| row.get_ref(ix).map(value))
            .collect::<rusqlite::Result<_>>()
            .map_err(query_error)?;
        result.rows.push(cells);
    }
    Ok(result)
}

/**
 * Text that is not valid UTF-8 is kept with replacement characters rather than
 * failing the whole result.
 */
fn value(cell: ValueRef<'_>) -> Value {
    match cell {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(int) => Value::Int(int),
        ValueRef::Real(float) => Value::Float(float),
        ValueRef::Text(text) => Value::Text(String::from_utf8_lossy(text).into_owned()),
        ValueRef::Blob(bytes) => Value::Bytes(bytes.to_vec()),
    }
}

/// SQLite's short reason, without the path some messages repeat.
fn sqlite_reason(error: &rusqlite::Error) -> String {
    match error {
        rusqlite::Error::SqliteFailure(code, _) => code.to_string(),
        error => error.to_string(),
    }
}

fn query_error(error: rusqlite::Error) -> Error {
    match error {
        rusqlite::Error::MultipleStatement => Error::Query("Run one statement at a time".into()),
        error => Error::Query(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use kagi_core::{ConnectionId, TableKind};

    use super::*;

    fn database() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shop.db");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, score REAL, avatar BLOB);
                 INSERT INTO users (name, score, avatar) VALUES ('ana', 1.5, x'00ff'), ('bo', NULL, NULL), ('cy', 3, NULL);
                 CREATE VIEW names AS SELECT name FROM users;",
            )
            .unwrap();
        (dir, path)
    }

    fn profile(path: &Path) -> ConnectionProfile {
        ConnectionProfile {
            group: None,
            id: ConnectionId("t".into()),
            name: "test".into(),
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
        }
    }

    #[test]
    fn a_view_s_definition_reads_as_written() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let view = DbObject::View {
            namespace: "main".into(),
            name: "names".into(),
        };
        assert_eq!(
            session.definition(&view).unwrap(),
            "CREATE VIEW names AS SELECT name FROM users;"
        );
        let gone = DbObject::View {
            namespace: "main".into(),
            name: "nope".into(),
        };
        assert!(session.definition(&gone).is_err());
    }

    #[test]
    fn read_only_refuses_writes_until_turned_off() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        session.set_read_only(true).unwrap();
        let insert = query("INSERT INTO users (name) VALUES ('dee')", None);
        assert!(session.execute(&insert).is_err(), "the engine refuses it");
        assert!(session.execute(&query("SELECT * FROM users", None)).is_ok());
        session.set_read_only(false).unwrap();
        assert!(session.execute(&insert).is_ok());
    }

    #[test]
    fn explain_reads_the_query_plan() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let sql = kagi_core::explain_sql(
            kagi_core::Dialect::Sqlite,
            "SELECT name FROM users WHERE id = 2 ORDER BY score",
        )
        .unwrap();
        let answer = session.execute(&query(&sql, Some(1000))).unwrap();
        let plan = kagi_core::read_plan(kagi_core::Dialect::Sqlite, &answer).unwrap();
        assert!(plan[0].label.starts_with("SEARCH users"), "{plan:?}");
    }

    #[test]
    fn a_running_statement_can_be_cancelled_from_another_thread() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let canceller = session.canceller();
        // Nothing runs yet: cancelling now must not hit the next statement.
        canceller.cancel().unwrap();
        assert!(session.execute(&query("SELECT 1", None)).is_ok());

        let stopper = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            canceller.cancel().unwrap();
        });
        let endless = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) \
                       SELECT count(*) FROM n";
        let Err(Error::Query(message)) = session.execute(&query(endless, None)) else {
            panic!("an interrupted statement fails");
        };
        assert!(message.contains("interrupt"), "{message}");
        stopper.join().unwrap();
        assert!(
            session.execute(&query("SELECT 1", None)).is_ok(),
            "the session works after a cancel"
        );
    }

    fn query(text: &str, row_limit: Option<usize>) -> QueryRequest {
        QueryRequest {
            text: text.into(),
            row_limit,
        }
    }

    #[test]
    fn missing_file_is_a_connection_error_and_is_not_created() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("typo.db");
        let Err(Error::Connection(message)) = SqliteDriver.connect(&profile(&path), None) else {
            panic!("a missing file must not connect");
        };
        assert_eq!(message, format!("{} does not exist", path.display()));
        assert!(!path.exists());
    }

    #[test]
    fn non_database_file_is_a_connection_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        std::fs::write(&path, "just some text, definitely not a database header").unwrap();
        let Err(Error::Connection(message)) = SqliteDriver.connect(&profile(&path), None) else {
            panic!("a text file must not connect");
        };
        assert!(message.ends_with(": file is not a database"), "{message}");
    }

    #[test]
    fn catalog_lists_tables_views_and_columns() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let catalog = session.catalog().unwrap();
        let function = |name: &str| catalog.functions.iter().find(|f| f.name == name);
        assert_eq!(function("random").map(|f| f.args.as_str()), Some("()"));
        assert!(function("glob").is_some(), "SQLite's own, past Kagi's list");

        assert_eq!(catalog.namespaces.len(), 1);
        assert_eq!(catalog.namespaces[0].name, "main");
        assert_eq!(catalog.table_count(), 2);
        let users = catalog.table("main", "users").unwrap();
        assert_eq!(users.kind, TableKind::Table);
        let columns: Vec<_> = users
            .columns
            .iter()
            .map(|c| {
                (
                    c.name.as_str(),
                    c.data_type.as_str(),
                    c.nullable,
                    c.primary_key,
                )
            })
            .collect();
        assert_eq!(
            columns,
            [
                // The rowid: never NULL, though SQLite says it may be.
                ("id", "INTEGER", false, true),
                ("name", "TEXT", false, false),
                ("score", "REAL", true, false),
                ("avatar", "BLOB", true, false),
            ]
        );
        assert_eq!(
            catalog.table("main", "names").unwrap().kind,
            TableKind::View
        );
    }

    #[test]
    fn select_maps_every_storage_class() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let result = session
            .execute(&query(
                "SELECT id, name, score, avatar FROM users ORDER BY id",
                None,
            ))
            .unwrap();
        assert_eq!(result.columns[1].name, "name");
        assert_eq!(result.columns[1].data_type.as_deref(), Some("TEXT"));
        assert_eq!(
            result.rows[0],
            [
                Value::Int(1),
                Value::Text("ana".into()),
                Value::Float(1.5),
                Value::Bytes(vec![0, 255]),
            ]
        );
        assert_eq!(result.rows[1][2], Value::Null);
        assert!(!result.truncated);
        assert_eq!(result.rows_affected, None);
    }

    #[test]
    fn row_limit_truncates_only_when_rows_remain() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let limited = session
            .execute(&query("SELECT * FROM users", Some(2)))
            .unwrap();
        assert_eq!(limited.rows.len(), 2);
        assert!(limited.truncated);

        let exact = session
            .execute(&query("SELECT * FROM users", Some(3)))
            .unwrap();
        assert_eq!(exact.rows.len(), 3);
        assert!(!exact.truncated);

        let empty = session
            .execute(&query("SELECT * FROM users WHERE 0", Some(0)))
            .unwrap();
        assert_eq!(empty.rows, Vec::<Vec<Value>>::new());
        assert!(!empty.truncated);
    }

    #[test]
    fn writes_report_rows_affected() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let result = session
            .execute(&query(
                "UPDATE users SET score = 0 WHERE score IS NULL",
                None,
            ))
            .unwrap();
        assert_eq!(result.rows_affected, Some(1));
        assert_eq!(result.columns, []);
    }

    #[test]
    fn statements_that_change_nothing_report_zero_not_the_last_count() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let update = session
            .execute(&query("UPDATE users SET score = 1", None))
            .unwrap();
        assert_eq!(update.rows_affected, Some(3));
        let ddl = session.execute(&query("CREATE TABLE t (x)", None)).unwrap();
        assert_eq!(ddl.rows_affected, Some(0));
    }

    #[test]
    fn a_broken_view_does_not_fail_the_catalog() {
        let (_dir, path) = database();
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE gone (x); CREATE VIEW stale AS SELECT x FROM gone; DROP TABLE gone;",
            )
            .unwrap();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let catalog = session.catalog().unwrap();
        let stale = catalog.table("main", "stale").unwrap();
        assert_eq!(stale.columns, []);
        assert_eq!(catalog.table("main", "users").unwrap().columns.len(), 4);
    }

    #[test]
    fn only_the_reserved_sqlite_prefix_is_hidden() {
        let (_dir, path) = database();
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE sqlite3_meta (x); CREATE TABLE SQLiteUsers (x); CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT);")
            .unwrap();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let catalog = session.catalog().unwrap();
        assert!(catalog.table("main", "sqlite3_meta").is_some());
        assert!(catalog.table("main", "SQLiteUsers").is_some());
        // AUTOINCREMENT creates the internal sqlite_sequence table.
        assert!(catalog.table("main", "sqlite_sequence").is_none());
    }

    #[test]
    fn bad_sql_and_multiple_statements_are_query_errors() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        assert!(matches!(
            session.execute(&query("SELEC nope", None)),
            Err(Error::Query(_))
        ));
        assert_eq!(
            session.execute(&query("SELECT 1; SELECT 2", None)),
            Err(Error::Query("Run one statement at a time".into()))
        );
    }

    #[test]
    fn quoting_survives_awkward_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("q.db");
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE \"we\"\"ird name\" (\"col \"\"x\"\"\" TEXT);")
            .unwrap();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let catalog = session.catalog().unwrap();
        let table = catalog.table("main", "we\"ird name").unwrap();
        assert_eq!(table.columns[0].name, "col \"x\"");
    }

    fn users_target(session: &mut Box<dyn Session>) -> EditTarget {
        let catalog = session.catalog().unwrap();
        let table = catalog.table("main", "users").unwrap();
        let result = session
            .execute(&query("SELECT * FROM users ORDER BY id", None))
            .unwrap();
        EditTarget::for_result(Some("main"), table, &result).unwrap()
    }

    fn value(column: &str, text: Option<&str>) -> kagi_core::ColumnValue {
        kagi_core::ColumnValue {
            column: column.into(),
            data_type: String::new(),
            value: text.map(str::to_owned),
            binary: false,
        }
    }

    #[test]
    fn blobs_holding_text_show_as_text_and_save_as_blobs() {
        use kagi_core::Changeset;
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        session
            .execute(&query(
                "CREATE TABLE files (path BLOB PRIMARY KEY, size INTEGER); \
                 ",
                None,
            ))
            .unwrap();
        session
            .execute(&query(
                "INSERT INTO files VALUES (CAST('/Users/me/a.toml' AS BLOB), 1)",
                None,
            ))
            .unwrap();
        let loaded = session
            .execute(&query("SELECT * FROM files", None))
            .unwrap();
        assert_eq!(
            loaded.rows[0][0].cell_text().as_deref(),
            Some("/Users/me/a.toml"),
            "shown as the text, not hex"
        );
        let catalog = session.catalog().unwrap();
        let table = catalog.table("main", "files").unwrap();
        let target = EditTarget::for_result(Some("main"), table, &loaded).unwrap();

        let mut changes = Changeset::new(1);
        changes
            .set_cell(
                0,
                0,
                Some("/Users/me/b.toml".into()),
                loaded.rows[0].first(),
            )
            .unwrap();
        changes
            .set_cell(0, 1, Some("2".into()), loaded.rows[0].get(1))
            .unwrap();
        let statements = changes.changes(&target, &loaded).unwrap();
        assert_eq!(session.apply(&target, &statements).unwrap(), 1);

        let stored = session
            .execute(&query(
                "SELECT typeof(path), CAST(path AS TEXT), size FROM files",
                None,
            ))
            .unwrap();
        assert_eq!(
            stored.rows[0],
            [
                Value::Text("blob".into()),
                Value::Text("/Users/me/b.toml".into()),
                Value::Int(2),
            ],
            "still a BLOB, found by its BLOB key"
        );
    }

    #[test]
    fn apply_saves_updates_deletes_and_inserts_together() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let target = users_target(&mut session);
        let written = session
            .apply(
                &target,
                &[
                    RowChange::Delete {
                        key: vec![value("id", Some("2"))],
                    },
                    RowChange::Update {
                        key: vec![value("id", Some("1"))],
                        set: vec![value("name", Some("anna")), value("score", None)],
                    },
                    RowChange::Insert {
                        values: vec![value("name", Some("dee")), value("score", Some("2.5"))],
                    },
                ],
            )
            .unwrap();
        assert_eq!(written, 3);
        let rows = session
            .execute(&query(
                "SELECT id, name, score FROM users ORDER BY id",
                None,
            ))
            .unwrap()
            .rows;
        assert_eq!(
            rows,
            [
                vec![Value::Int(1), Value::Text("anna".into()), Value::Null],
                vec![Value::Int(3), Value::Text("cy".into()), Value::Float(3.0)],
                vec![Value::Int(4), Value::Text("dee".into()), Value::Float(2.5)],
            ],
            "text parameters take the columns' types"
        );
    }

    #[test]
    fn apply_saves_nothing_when_a_row_went_away() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let target = users_target(&mut session);
        let result = session.apply(
            &target,
            &[
                RowChange::Update {
                    key: vec![value("id", Some("1"))],
                    set: vec![value("name", Some("anna"))],
                },
                RowChange::Delete {
                    key: vec![value("id", Some("99"))],
                },
            ],
        );
        let Err(Error::Query(message)) = result else {
            panic!("a missing row must fail the whole apply");
        };
        assert!(message.contains("Nothing was saved"), "{message}");
        let name = &session
            .execute(&query("SELECT name FROM users WHERE id = 1", None))
            .unwrap()
            .rows[0][0];
        assert_eq!(
            name,
            &Value::Text("ana".into()),
            "the update before it was rolled back"
        );
    }

    #[test]
    fn edits_join_an_open_transaction_and_undo_only_themselves() {
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let target = users_target(&mut session);
        assert_eq!(session.in_transaction(), Some(false));
        session.execute(&query("BEGIN", None)).unwrap();
        session
            .execute(&query("DELETE FROM users WHERE id = 3", None))
            .unwrap();
        assert_eq!(session.in_transaction(), Some(true));
        let rename = RowChange::Update {
            key: vec![value("id", Some("1"))],
            set: vec![value("name", Some("anna"))],
        };
        let gone = RowChange::Delete {
            key: vec![value("id", Some("99"))],
        };
        assert!(
            session
                .apply_in_transaction(&target, &[rename.clone(), gone])
                .is_err()
        );
        assert_eq!(session.in_transaction(), Some(true), "still open");
        assert_eq!(session.apply_in_transaction(&target, &[rename]).unwrap(), 1);
        let names = |session: &mut Box<dyn Session>| {
            session
                .execute(&query("SELECT name FROM users ORDER BY id", None))
                .unwrap()
                .rows
        };
        assert_eq!(
            names(&mut session),
            [
                vec![Value::Text("anna".into())],
                vec![Value::Text("bo".into())]
            ]
        );
        session.execute(&query("ROLLBACK", None)).unwrap();
        assert_eq!(session.in_transaction(), Some(false));
        assert_eq!(names(&mut session).len(), 3, "all of it rolled back");
    }

    fn browse_users(session: &mut Box<dyn Session>) -> kagi_core::BrowseRequest {
        let catalog = session.catalog().unwrap();
        kagi_core::BrowseRequest {
            namespace: Some("main".into()),
            table: catalog.table("main", "users").unwrap().clone(),
            sort: Vec::new(),
            filters: Vec::new(),
            offset: 0,
            limit: 2,
        }
    }

    fn names(result: &ResultSet) -> Vec<Value> {
        result.rows.iter().map(|row| row[1].clone()).collect()
    }

    #[test]
    fn browse_pages_sorts_and_filters_on_the_database() {
        use kagi_core::{CompareOp, Direction, Filter};
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let text = |s: &str| Value::Text(s.into());

        let mut request = browse_users(&mut session);
        let first = session.browse(&request).unwrap();
        assert_eq!(names(&first), [text("ana"), text("bo")], "by primary key");
        assert!(first.truncated, "a third row follows");
        request.offset = 2;
        let last = session.browse(&request).unwrap();
        assert_eq!(names(&last), [text("cy")]);
        assert!(!last.truncated);
        assert_eq!(session.count(&request).unwrap(), 3, "count ignores paging");

        request.offset = 0;
        request.sort = vec![("name".into(), Direction::Descending)];
        assert_eq!(
            names(&session.browse(&request).unwrap()),
            [text("cy"), text("bo")]
        );

        request.sort.clear();
        request.filters = vec![vec![("name".into(), Filter::Contains("A".into()))]];
        assert_eq!(
            names(&session.browse(&request).unwrap()),
            [text("ana")],
            "contains ignores case"
        );
        request.filters = vec![vec![(
            "score".into(),
            Filter::Compare(CompareOp::Ge, "2".into()),
        )]];
        assert_eq!(
            names(&session.browse(&request).unwrap()),
            [text("cy")],
            "the text value compares as a number"
        );
        request.filters = vec![vec![("score".into(), Filter::IsNull)]];
        assert_eq!(names(&session.browse(&request).unwrap()), [text("bo")]);
        assert_eq!(session.count(&request).unwrap(), 1);
        request.filters = vec![vec![("name".into(), Filter::Contains("%".into()))]];
        assert_eq!(
            session.count(&request).unwrap(),
            0,
            "% is matched literally"
        );

        request.filters = vec![vec![("name".into(), Filter::StartsWith("A".into()))]];
        assert_eq!(names(&session.browse(&request).unwrap()), [text("ana")]);
        request.filters = vec![vec![("name".into(), Filter::NotContains("a".into()))]];
        assert_eq!(
            names(&session.browse(&request).unwrap()),
            [text("bo"), text("cy")]
        );
        request.filters = vec![vec![(
            "score".into(),
            Filter::Between("-1000".into(), "1000".into()),
        )]];
        assert_eq!(session.count(&request).unwrap(), 2, "NULL is in no range");
        request.filters = vec![vec![("score".into(), Filter::IsTrue)]];
        assert!(session.count(&request).is_ok(), "SQLite reads IS TRUE");
        let starts = ("name".to_owned(), Filter::StartsWith("a".into()));
        let ends = ("name".to_owned(), Filter::EndsWith("y".into()));
        request.filters = vec![vec![starts.clone(), ends.clone()]];
        assert_eq!(session.count(&request).unwrap(), 0, "both must hold");
        request.filters = vec![vec![starts.clone()], vec![ends]];
        assert_eq!(
            names(&session.browse(&request).unwrap()),
            [text("ana"), text("cy")],
            "or one of them"
        );
        request.filters = vec![
            vec![
                ("score".into(), Filter::IsNull),
                ("name".into(), Filter::StartsWith("b".into())),
            ],
            vec![starts],
        ];
        assert_eq!(
            names(&session.browse(&request).unwrap()),
            [text("ana"), text("bo")],
            "AND binds tighter than OR"
        );

        request.filters = vec![vec![("gone".into(), Filter::IsNull)]];
        assert!(matches!(session.browse(&request), Err(Error::Query(_))));
    }

    #[test]
    fn alter_changes_the_structure_all_or_nothing() {
        use kagi_core::{AlterTarget, NewColumn, StructureChange, alter_statements};
        let (_dir, path) = database();
        let mut session = SqliteDriver.connect(&profile(&path), None).unwrap();
        let columns = session.structure(Some("main"), "users").unwrap().columns;
        let target = AlterTarget {
            namespace: Some("main"),
            table: "users",
            columns: &columns,
        };
        let plan = |changes: &[StructureChange]| {
            alter_statements(Dialect::Sqlite, &target, changes).unwrap()
        };
        let add = StructureChange::AddColumn(NewColumn {
            name: "age".into(),
            data_type: "INTEGER".into(),
            nullable: false,
            default: Some("0".into()),
        });
        let index = StructureChange::AddIndex {
            name: "users_age".into(),
            columns: vec!["age".into()],
            unique: false,
        };
        let rename = StructureChange::RenameColumn {
            from: "score".into(),
            to: "points".into(),
        };
        session.alter(&plan(&[add, index, rename])).unwrap();
        let structure = session.structure(Some("main"), "users").unwrap();
        let names: Vec<&str> = structure.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "name", "points", "avatar", "age"]);
        assert!(structure.indexes.iter().any(|i| i.name == "users_age"));

        let failing = plan(&[
            StructureChange::DropIndex("users_age".into()),
            StructureChange::DropColumn("nope".into()),
        ]);
        assert!(matches!(session.alter(&failing), Err(Error::Query(_))));
        let structure = session.structure(Some("main"), "users").unwrap();
        assert!(
            structure.indexes.iter().any(|i| i.name == "users_age"),
            "rolled back"
        );
        session
            .alter(&plan(&[StructureChange::DropIndex("users_age".into())]))
            .unwrap();
    }
}
