/*!
 * ClickHouse driver, over its HTTP interface (`ureq`, TLS through rustls on ring).
 *
 * TLS mode prefer is plain, as the HTTP port doesn't offer TLS; through an SSH tunnel the certificate isn't checked.
 * No transactions, and a table's key isn't unique, so rows aren't edited in the grid: `apply` takes inserts only.
 *
 * The integration tests need a server and are ignored by default:
 *
 * ```sh
 * docker run -d --rm --name kagi-clickhouse -p 18123:8123 \
 *     -e CLICKHOUSE_USER=app -e CLICKHOUSE_PASSWORD=secret clickhouse/clickhouse-server:25.8
 * KAGI_TEST_CLICKHOUSE=clickhouse://app:secret@127.0.0.1:18123 \
 *     cargo test -p kagi-drivers clickhouse -- --ignored
 * ```
 */

mod catalog;
mod http;
#[cfg(test)]
mod tests;
mod values;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use kagi_core::{
    Activity, BrowseRequest, Canceller, Catalog, ColumnValue, ConnectionProfile, Dialect, Driver,
    EditTarget, Engine, Error, Kill, Phase, QueryRequest, Result, ResultSet, RowChange, SchemaKey,
    Session, TableStructure, Value,
};

use self::http::{Answer, Http, Statement};

/// Opens ClickHouse sessions.
pub struct ClickhouseDriver;

impl Driver for ClickhouseDriver {
    fn engine(&self) -> Engine {
        Engine::Clickhouse
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        crate::rustls_ready();
        let mut session = ClickhouseSession {
            http: Arc::new(Http::new(profile, password)?),
            running: Arc::new(Mutex::new(None)),
            read_only: false,
        };
        // Nothing is sent until a statement: ask something, so a wrong address or password says so now.
        session.server_version_text().map_err(|error| match error {
            Error::Query(message) => Error::Connection(message),
            other => other,
        })?;
        Ok(Box::new(session))
    }
}

/// A connection to a ClickHouse server: stateless HTTP.
pub struct ClickhouseSession {
    http: Arc<Http>,
    running: Arc<Mutex<Option<String>>>,
    read_only: bool,
}

impl ClickhouseSession {
    fn send(
        &mut self,
        sql: &str,
        params: Vec<(String, String)>,
        mut settings: Vec<(&'static str, String)>,
        data: Option<String>,
    ) -> Result<Answer> {
        if self.read_only {
            // 2, not 1: reads, with settings still allowed.
            settings.push(("readonly", "2".into()));
        }
        let query_id = self.http.query_id();
        *self.running.lock().map_err(|_| poisoned())? = Some(query_id.clone());
        let answer = self.http.send(Statement {
            sql,
            params,
            settings,
            data,
            query_id,
        });
        *self.running.lock().map_err(|_| poisoned())? = None;
        answer
    }

    fn rows(&mut self, sql: &str, params: Vec<(String, String)>) -> Result<Vec<Vec<Value>>> {
        Ok(result(self.send(sql, params, Vec::new(), None)?, None).rows)
    }

    fn server_version_text(&mut self) -> Result<String> {
        let rows = self.rows("SELECT version()", Vec::new())?;
        match rows.first().and_then(|row| row.first()) {
            Some(Value::Text(version)) => Ok(version.clone()),
            _ => Err(Error::Connection(
                "The server didn't say its version".into(),
            )),
        }
    }

    /// Runs one of the browser's statements: its parameters are `p1`, `p2`….
    fn browse_sql(&mut self, (sql, params): (String, Vec<String>)) -> Result<ResultSet> {
        let params = params
            .into_iter()
            .enumerate()
            .map(|(ix, value)| (format!("p{}", ix + 1), value))
            .collect();
        Ok(result(self.send(&sql, params, Vec::new(), None)?, None))
    }
}

impl Session for ClickhouseSession {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(Stop {
            http: self.http.clone(),
            running: self.running.clone(),
        })
    }

    fn catalog(&mut self) -> Result<Catalog> {
        self.read_catalog()
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        let namespace = match namespace {
            Some(namespace) => namespace.to_owned(),
            None => self
                .http
                .database
                .clone()
                .unwrap_or_else(|| "default".to_owned()),
        };
        self.read_structure(&namespace, table)
    }

    /// `ClickHouse` has no foreign keys.
    fn foreign_keys(&mut self, _namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        Ok(Some(Vec::new()))
    }

    fn server_version(&mut self) -> Option<String> {
        self.server_version_text().ok()
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        let settings = match request.row_limit {
            // One more than asked, to tell a cut result; the server may finish its block, so the rest are cut here.
            Some(limit) => vec![
                ("max_result_rows", (limit + 1).to_string()),
                ("result_overflow_mode", "break".into()),
            ],
            None => Vec::new(),
        };
        let answer = self.send(&request.text, Vec::new(), settings, None)?;
        Ok(result(answer, request.row_limit))
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let sql = request
            .select_sql(Dialect::Clickhouse)
            .map_err(Error::Query)?;
        self.browse_sql(sql)
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let sql = request
            .count_sql(Dialect::Clickhouse)
            .map_err(Error::Query)?;
        match self
            .browse_sql(sql)?
            .rows
            .first()
            .and_then(|row| row.first())
        {
            Some(Value::Int(n)) => u64::try_from(*n).map_err(|_| unexpected_count()),
            Some(Value::Text(n)) => n.parse().map_err(|_| unexpected_count()),
            _ => Err(unexpected_count()),
        }
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let mut inserted: Vec<&[ColumnValue]> = Vec::new();
        for change in changes {
            match change {
                RowChange::Insert { values } => inserted.push(values),
                RowChange::Update { .. } | RowChange::Delete { .. } => {
                    return Err(Error::Query(
                        "ClickHouse rows can't be changed here: its key isn't unique and it \
                         has no transactions. Run ALTER TABLE … UPDATE or DELETE in a query tab."
                            .into(),
                    ));
                }
            }
        }
        let Some(first) = inserted.first() else {
            return Ok(0);
        };
        // One INSERT a set of columns.
        if inserted.iter().any(|values| !same_columns(values, first)) {
            return Err(Error::Query("New rows must fill the same columns".into()));
        }
        let dialect = Dialect::Clickhouse;
        let columns: Vec<String> = first
            .iter()
            .map(|value| dialect.quote(&value.column))
            .collect();
        let sql = format!(
            "INSERT INTO {} ({}) FORMAT TabSeparated",
            dialect.qualified(target.namespace.as_deref(), &target.table),
            columns.join(", ")
        );
        let data: String = inserted
            .iter()
            .map(|values| {
                let cells: Vec<String> = values
                    .iter()
                    .map(|value| tsv(value.value.as_deref()))
                    .collect();
                cells.join("\t") + "\n"
            })
            .collect();
        self.send(&sql, Vec::new(), Vec::new(), Some(data))?;
        Ok(inserted.len() as u64)
    }

    fn activity(&mut self) -> Result<Option<Vec<Activity>>> {
        let rows = self.rows(
            "SELECT query_id, user, current_database, toString(address), elapsed, query, \
             is_cancelled FROM system.processes ORDER BY elapsed DESC",
            Vec::new(),
        )?;
        let text = |row: &[Value], ix: usize| match row.get(ix) {
            Some(Value::Text(text)) => text.clone(),
            _ => String::new(),
        };
        Ok(Some(
            rows.iter()
                .map(|row| {
                    let id = text(row, 0);
                    let cancelled = row.get(6) == Some(&Value::Int(1));
                    Activity {
                        own: self.http.is_own(&id),
                        user: text(row, 1),
                        database: text(row, 2),
                        client: text(row, 3),
                        state: if cancelled { "cancelling" } else { "running" }.into(),
                        phase: Phase::Running,
                        running: match row.get(4) {
                            Some(Value::Float(seconds)) if *seconds >= 0.0 => {
                                Some(Duration::from_secs_f64(*seconds))
                            }
                            _ => None,
                        },
                        query: text(row, 5),
                        id,
                    }
                })
                .collect(),
        ))
    }

    fn kill(&mut self, id: &str, _kill: Kill) -> Result<()> {
        kill_query(&self.http, id)
    }

    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        self.read_only = read_only;
        Ok(())
    }
}

struct Stop {
    http: Arc<Http>,
    running: Arc<Mutex<Option<String>>>,
}

impl Canceller for Stop {
    fn cancel(&self) -> Result<()> {
        let running = self.running.lock().map_err(|_| poisoned())?.clone();
        match running {
            Some(id) => kill_query(&self.http, &id),
            None => Ok(()),
        }
    }
}

fn kill_query(http: &Http, id: &str) -> Result<()> {
    http.send(Statement {
        sql: "KILL QUERY WHERE query_id = {id:String} ASYNC",
        params: vec![("id".into(), id.to_owned())],
        settings: Vec::new(),
        data: None,
        query_id: http.query_id(),
    })
    .map(drop)
}

fn result(answer: Answer, limit: Option<usize>) -> ResultSet {
    let truncated = limit.is_some_and(|limit| answer.rows.len() > limit);
    let types = answer.types;
    let rows: Vec<Vec<Value>> = answer
        .rows
        .into_iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|row| {
            row.into_iter()
                .enumerate()
                .map(|(ix, cell)| {
                    let ty = types.get(ix).map_or("", String::as_str);
                    values::decode(ty, cell)
                })
                .collect()
        })
        .collect();
    ResultSet {
        columns: answer.columns,
        rows,
        truncated,
        rows_affected: answer.written,
        ..ResultSet::default()
    }
}

fn same_columns(a: &[ColumnValue], b: &[ColumnValue]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.column == b.column)
}

/// `\N` for NULL, else backslashes, tabs and line breaks escaped.
fn tsv(value: Option<&str>) -> String {
    let Some(text) = value else {
        return "\\N".into();
    };
    let mut cell = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => cell.push_str("\\\\"),
            '\t' => cell.push_str("\\t"),
            '\n' => cell.push_str("\\n"),
            '\r' => cell.push_str("\\r"),
            '\0' => cell.push_str("\\0"),
            c => cell.push(c),
        }
    }
    cell
}

fn unexpected_count() -> Error {
    Error::Query("The server's row count isn't a number".into())
}

fn poisoned() -> Error {
    Error::Query("A statement of this session failed while it held the session".into())
}
