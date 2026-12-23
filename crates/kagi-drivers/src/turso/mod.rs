/*!
 * Turso and other libSQL servers: SQLite over HTTP through the Hrana protocol (`hrana.rs`).
 *
 * Limits: no read-only mode (the server refuses `PRAGMA query_only`); Stop drops the stream, but not while a save commits;
 * each answer comes whole, so a query's rows are limited in its SQL where it can be wrapped (`crate::shared::limit`).
 *
 * The integration tests (`tests.rs`) need a libSQL server:
 *
 * ```sh
 * docker run -d --name kagi-libsql -p 58080:8080 ghcr.io/tursodatabase/libsql-server:latest
 * KAGI_TEST_TURSO='libsql://127.0.0.1:58080?tls=0' cargo test -p kagi-drivers turso -- --ignored
 * ```
 *
 * Through the sandbox's SSH server (`make sandbox`), reaching the libSQL server by its name there:
 *
 * ```sh
 * KAGI_TEST_TURSO_SSH=kagi@127.0.0.1:52222 KAGI_TEST_TURSO_SSH_KEY=$PWD/target/sandbox/ssh/id_ed25519 \
 *     KAGI_TEST_TURSO_BEHIND='libsql://turso:8080?tls=0' \
 *     cargo test -p kagi-drivers turso::tests::runs_through -- --ignored
 * ```
 */

mod hrana;
#[cfg(test)]
mod tests;
mod vector;

use std::sync::Arc;

use kagi_core::{
    BrowseRequest, Canceller, Catalog, ConnectionProfile, DbObject, Dialect, Driver, EditTarget,
    Engine, Error, QueryRequest, Result, ResultSet, RowChange, SchemaKey, Session, TableStructure,
    Value, stale_row,
};
use serde_json::{Value as Json, json};

use self::hrana::Link;
use crate::shared::{
    limit::limited_query,
    sqlite_catalog::{self, Rows},
};

/// Connects to libSQL servers.
pub struct TursoDriver;

impl Driver for TursoDriver {
    fn engine(&self) -> Engine {
        Engine::Turso
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        crate::rustls_ready();
        let link = Arc::new(Link::new(profile, password)?);
        let session = TursoSession { link };
        // Nothing is sent before: a wrong address or token shows here.
        session
            .run("SELECT 1", Vec::new())
            .map_err(|error| match error {
                Error::Query(message) => Error::Connection(message),
                other => other,
            })?;
        Link::keep_alive(Arc::downgrade(&session.link));
        Ok(Box::new(session))
    }
}

/// A connection to a libSQL server.
pub struct TursoSession {
    link: Arc<Link>,
}

impl Drop for TursoSession {
    fn drop(&mut self) {
        // Closing waits for a request still out, so not where it's dropped.
        let link = Arc::clone(&self.link);
        std::thread::spawn(move || link.close());
    }
}

impl TursoSession {
    fn one(&self, request: Json, stoppable: bool) -> Result<Json> {
        self.link
            .pipeline(vec![request], stoppable)?
            .pop()
            .ok_or_else(|| Error::Query("The server answered nothing".into()))?
    }

    fn run(&self, sql: &str, args: Vec<Json>) -> Result<Json> {
        let mut response = self.one(hrana::execute(sql, args), true)?;
        Ok(response.get_mut("result").map_or_default(Json::take))
    }

    /// One batch after `open`, each step only if the one before succeeded, then `keep` when all hit their row, else `undo`.
    fn write(
        &self,
        target: &EditTarget,
        changes: &[RowChange],
        open: &str,
        keep: &[&str],
        undo: &[&str],
    ) -> Result<u64> {
        let mut steps = vec![json!({"stmt": {"sql": open}})];
        for (ix, change) in changes.iter().enumerate() {
            let (sql, params) = change.sql(target, Dialect::Sqlite, |_, cv| {
                vector::placeholder(&cv.data_type).into()
            });
            // Bytes stay bytes: a BLOB holding text is written as a BLOB.
            let args: Vec<Json> = params
                .into_iter()
                .map(|cv| match cv.value {
                    None => hrana::null_arg(),
                    Some(text) if cv.binary => hrana::blob_arg(text.as_bytes()),
                    Some(text) => hrana::text_arg(&text),
                })
                .collect();
            steps.push(json!({
                "condition": {"type": "ok", "step": ix},
                "stmt": {"sql": sql, "args": args},
            }));
        }
        let batch = self.one(json!({"type": "batch", "batch": {"steps": steps}}), true)?;
        let statements = |sqls: &[&str]| {
            sqls.iter()
                .map(|sql| hrana::execute(sql, Vec::new()))
                .collect()
        };
        let written = match written(&batch, changes) {
            Ok(written) => written,
            // Nothing was opened when its first step failed.
            Err(error) if !opened(&batch) => return Err(error),
            Err(error) => {
                let _ = self.link.pipeline(statements(undo), false);
                return Err(error);
            }
        };
        // Once sent, the end is waited for: a stop couldn't say whether it took.
        let ended = self.link.pipeline(statements(keep), false)?;
        if let Some(error) = ended.into_iter().find_map(Result::err) {
            // A refused COMMIT (a locked database) leaves nothing open.
            let _ = self.link.pipeline(statements(undo), false);
            return Err(error);
        }
        Ok(written)
    }
}

/// Whether the server couldn't read a statement, rather than that running it failed.
fn unparsed(message: &str) -> bool {
    message.starts_with("SQL string could not be parsed") || message.contains("syntax error")
}

/// Whether a save's batch opened its transaction or savepoint: its first step succeeded.
fn opened(batch: &Json) -> bool {
    batch
        .pointer("/result/step_results/0")
        .is_some_and(|step| !step.is_null())
}

/// Step 0 opened it; change `ix` is step `ix + 1`.
fn written(batch: &Json, changes: &[RowChange]) -> Result<u64> {
    let step = |name: &str, ix: usize| {
        batch
            .pointer(&format!("/result/{name}/{ix}"))
            .filter(|step| !step.is_null())
    };
    if let Some(error) = step("step_errors", 0) {
        return Err(hrana::statement_error(Some(error)));
    }
    let mut total = 0;
    for (ix, change) in changes.iter().enumerate() {
        if let Some(error) = step("step_errors", ix + 1) {
            return Err(hrana::statement_error(Some(error)));
        }
        let Some(done) = step("step_results", ix + 1) else {
            return Err(Error::Query("The save stopped partway".into()));
        };
        let rows = hrana::affected(done);
        if change.targets_one_row() && rows != 1 {
            return Err(stale_row(rows));
        }
        total += rows;
    }
    Ok(total)
}

impl Rows for TursoSession {
    fn rows(&mut self, sql: &str, params: &[&str]) -> Result<Vec<Vec<Value>>> {
        Ok(hrana::result_set(&self.run(sql, hrana::text_args(params))?, None).rows)
    }
}

impl Session for TursoSession {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::clone(&self.link) as Arc<dyn Canceller>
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

    fn server_version(&mut self) -> Option<String> {
        let rows = self.rows("SELECT sqlite_version()", &[]).ok()?;
        match rows.first()?.first()? {
            Value::Text(version) => Some(format!("libSQL (SQLite {version})")),
            _ => None,
        }
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        // The whole answer comes at once: limit it in the SQL where it can be.
        if let Some(limited) = request
            .row_limit
            .and_then(|limit| limited_query(&request.text, limit))
        {
            // Only a wrapping the server can't read is tried without; the statement's own errors are its answer.
            match self.run(&limited, Vec::new()) {
                Ok(result) => return Ok(hrana::result_set(&result, request.row_limit)),
                Err(Error::Query(message)) if unparsed(&message) => {}
                Err(error) => return Err(error),
            }
        }
        let result = self.run(&request.text, Vec::new())?;
        Ok(hrana::result_set(&result, request.row_limit))
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let (sql, params) = request.select_sql(Dialect::Sqlite).map_err(Error::Query)?;
        let result = self.run(&sql, hrana::text_args(&params))?;
        Ok(hrana::result_set(&result, Some(request.limit)))
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let (sql, params) = request.count_sql(Dialect::Sqlite).map_err(Error::Query)?;
        let rows = hrana::result_set(&self.run(&sql, hrana::text_args(&params))?, None).rows;
        Ok(match rows.first().and_then(|row| row.first()) {
            Some(Value::Int(count)) => u64::try_from(*count).unwrap_or_default(),
            _ => 0,
        })
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        self.write(target, changes, "BEGIN", &["COMMIT"], &["ROLLBACK"])
    }

    fn apply_in_transaction(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        self.write(
            target,
            changes,
            "SAVEPOINT kagi_change",
            &["RELEASE SAVEPOINT kagi_change"],
            &[
                "ROLLBACK TO SAVEPOINT kagi_change",
                "RELEASE SAVEPOINT kagi_change",
            ],
        )
    }

    fn in_transaction(&self) -> Option<bool> {
        Some(self.link.in_transaction())
    }
}
