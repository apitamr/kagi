/*!
 * Trino driver, and Presto's, over their HTTP client protocol.
 *
 * The integration tests need a server and are ignored by default; the
 * sandbox's (`make sandbox`) is Trino 476 with its memory catalog seeded:
 *
 * ```sh
 * KAGI_TEST_TRINO=trino://trino@127.0.0.1:58088/memory \
 *     cargo test -p kagi-drivers trino -- --ignored
 * ```
 *
 * They pass against Presto too (`KAGI_TEST_TRINO=presto://u@127.0.0.1:58089/memory`, seeded without `NOT NULL`s).
 * Presto differs where the driver minds: `OFFSET` only where the session allows it, nested values as JSON text.
 */

mod catalog;
mod http;
#[cfg(test)]
mod tests;
mod values;

use std::{sync::Arc, time::Duration};

use kagi_core::{
    Activity, BrowseRequest, Canceller, Catalog, ColumnValue, ConnectionProfile, Databases,
    DbObject, Dialect, Driver, EditTarget, Engine, Error, Kill, PRESTO, Phase, QueryRequest,
    Result, ResultSet, RowChange, SchemaKey, Session, TableStructure, Value, fill_placeholders,
};

use self::{
    catalog::text,
    http::{Answer, Flavor, Http, Place},
};

/// Opens Trino and Presto sessions.
pub struct TrinoDriver;

impl Driver for TrinoDriver {
    fn engine(&self) -> Engine {
        Engine::Trino
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        crate::rustls_ready();
        let flavor = if profile.database_type.as_deref() == Some(PRESTO) {
            Flavor::Presto
        } else {
            Flavor::Trino
        };
        let (catalog, schema) = match profile.database.as_deref().map(str::trim) {
            Some(database) if !database.is_empty() => match database.split_once('/') {
                Some((catalog, schema)) => (Some(catalog), Some(schema).filter(|s| !s.is_empty())),
                None => (Some(database), None),
            },
            _ => (None, None),
        };
        let mut session = TrinoSession {
            http: Arc::new(Http::new(profile, password, flavor)?),
            place: Place {
                catalog: catalog.map(str::to_owned),
                schema: schema.map(str::to_owned),
            },
        };
        // Nothing is sent until a statement: ask for the catalogs, so a wrong address or password says so now.
        let catalogs = session.catalogs().map_err(|error| match error {
            Error::Query(message) => Error::Connection(message),
            other => other,
        })?;
        if session.place.catalog.is_none() {
            session.place.catalog = catalogs.into_iter().find(|name| name != "system");
        }
        Ok(Box::new(session))
    }
}

/// A session on a Trino server: stateless HTTP, so only where its statements run.
pub struct TrinoSession {
    http: Arc<Http>,
    place: Place,
}

impl TrinoSession {
    fn run(&mut self, sql: &str, limit: Option<usize>) -> Result<Answer> {
        let answer = self.http.run(sql, &self.place, limit)?;
        if let Some(catalog) = &answer.moved.catalog {
            self.place.catalog = Some(catalog.clone());
        }
        if let Some(schema) = &answer.moved.schema {
            self.place.schema = Some(schema.clone());
        }
        Ok(answer)
    }

    fn rows(&mut self, sql: &str) -> Result<Vec<Vec<Value>>> {
        Ok(result(self.run(sql, None)?, None).rows)
    }

    fn catalogs(&mut self) -> Result<Vec<String>> {
        Ok(self
            .rows("SHOW CATALOGS")?
            .iter()
            .map(|row| text(row, 0))
            .collect())
    }

    fn browse_sql(&mut self, (sql, params): (String, Vec<String>)) -> Result<ResultSet> {
        let literals: Vec<String> = params
            .iter()
            .map(|value| Dialect::Trino.string_literal(value))
            .collect();
        Ok(result(
            self.run(&fill_placeholders(&sql, &literals), None)?,
            None,
        ))
    }
}

impl Session for TrinoSession {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(Stop {
            http: self.http.clone(),
        })
    }

    fn catalog(&mut self) -> Result<Catalog> {
        self.read_catalog()
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        let schema = namespace
            .map(str::to_owned)
            .or_else(|| self.place.schema.clone())
            .unwrap_or_default();
        self.read_structure(&schema, table)
    }

    /// Trino's tables have no foreign keys.
    fn foreign_keys(&mut self, _namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        Ok(Some(Vec::new()))
    }

    fn server_version(&mut self) -> Option<String> {
        let rows = self.rows("SELECT version()").ok()?;
        match rows.first()?.first()? {
            Value::Text(version) => Some(version.clone()),
            _ => None,
        }
    }

    fn database_type(&self) -> Option<&'static str> {
        (self.http.flavor == Flavor::Presto).then_some(PRESTO)
    }

    fn databases(&mut self) -> Result<Option<Databases>> {
        let Some(current) = self.place.catalog.clone() else {
            return Ok(None);
        };
        Ok(Some(Databases {
            current,
            names: self.catalogs()?,
        }))
    }

    fn definition(&mut self, object: &DbObject) -> Result<String> {
        let DbObject::View { namespace, name } = object else {
            return Err(Error::Query(format!(
                "{} has only views to show the definition of",
                self.http.flavor.label()
            )));
        };
        let Some(catalog) = self.place.catalog.clone() else {
            return Err(Error::Query(
                "This connection has no catalog to look for the view in".into(),
            ));
        };
        let view = format!(
            "{}.{}",
            Dialect::Trino.quote(&catalog),
            Dialect::Trino.qualified(Some(namespace), name)
        );
        let rows = self.rows(&format!("SHOW CREATE VIEW {view}"))?;
        rows.first()
            .map(|row| text(row, 0))
            .filter(|sql| !sql.is_empty())
            .ok_or_else(|| Error::Query(format!("The view {name} isn't in catalog {catalog}")))
    }

    fn activity(&mut self) -> Result<Option<Vec<Activity>>> {
        let rows = self.rows(
            "SELECT query_id, \"user\", source, state, query, \
             date_diff('millisecond', created, now()) \
             FROM system.runtime.queries \
             WHERE state NOT IN ('FINISHED', 'FAILED') ORDER BY created",
        )?;
        Ok(Some(
            rows.iter()
                .map(|row| {
                    let id = text(row, 0);
                    let state = text(row, 3);
                    Activity {
                        own: text(row, 2) == self.http.source,
                        user: text(row, 1),
                        database: String::new(),
                        client: text(row, 2),
                        /*
                         * Waiting its turn or for the cluster, which a
                         * cancel ends.
                         */
                        phase: if matches!(
                            state.as_str(),
                            "QUEUED" | "WAITING_FOR_RESOURCES" | "WAITING_FOR_PREREQUISITES"
                        ) {
                            Phase::Blocked
                        } else {
                            Phase::Running
                        },
                        state: state.to_lowercase(),
                        running: match row.get(5) {
                            Some(Value::Int(ms)) => {
                                u64::try_from(*ms).ok().map(Duration::from_millis)
                            }
                            _ => None,
                        },
                        query: text(row, 4),
                        id,
                    }
                })
                .collect(),
        ))
    }

    /**
     * Stops a query: Trino has no sessions of its own to close, and a
     * query already ended is stopped without complaint.
     */
    fn kill(&mut self, id: &str, kill: Kill) -> Result<()> {
        if kill == Kill::Session {
            return Err(Error::Query(format!(
                "{} stops queries only: it has no sessions to close",
                self.http.flavor.label()
            )));
        }
        self.run(
            &format!(
                "CALL system.runtime.kill_query(query_id => {}, message => 'Stopped from Kagi')",
                Dialect::Trino.string_literal(id)
            ),
            None,
        )
        .map(drop)
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        let answer = self.run(&request.text, request.row_limit)?;
        Ok(result(answer, request.row_limit))
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let sql = request.select_sql(Dialect::Trino).map_err(Error::Query)?;
        self.browse_sql(sql)
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let sql = request.count_sql(Dialect::Trino).map_err(Error::Query)?;
        match self
            .browse_sql(sql)?
            .rows
            .first()
            .and_then(|row| row.first())
        {
            Some(Value::Int(n)) => u64::try_from(*n).map_err(|_| unexpected_count()),
            _ => Err(unexpected_count()),
        }
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let mut inserted: Vec<&[ColumnValue]> = Vec::new();
        for change in changes {
            match change {
                RowChange::Insert { values } => inserted.push(values),
                _ => {
                    return Err(Error::Query(
                        "Trino rows can't be changed here: its tables have no keys. Run \
                         UPDATE or DELETE in a query tab, where the table's connector allows \
                         them."
                            .into(),
                    ));
                }
            }
        }
        let Some(first) = inserted.first() else {
            return Ok(0);
        };
        // One INSERT, so the rows go in together.
        if inserted.iter().any(|values| !same_columns(values, first)) {
            return Err(Error::Query("New rows must fill the same columns".into()));
        }
        let columns: Vec<String> = first
            .iter()
            .map(|value| Dialect::Trino.quote(&value.column))
            .collect();
        let rows: Vec<String> = inserted
            .iter()
            .map(|values| {
                let cells: Vec<String> = values.iter().map(literal).collect();
                format!("({})", cells.join(", "))
            })
            .collect();
        let sql = format!(
            "INSERT INTO {} ({}) VALUES {}",
            Dialect::Trino.qualified(target.namespace.as_deref(), &target.table),
            columns.join(", "),
            rows.join(", ")
        );
        self.run(&sql, None)?;
        Ok(inserted.len() as u64)
    }
}

struct Stop {
    http: Arc<Http>,
}

impl Canceller for Stop {
    fn cancel(&self) -> Result<()> {
        self.http.stop()
    }
}

fn result(answer: Answer, limit: Option<usize>) -> ResultSet {
    let truncated = answer.truncated || limit.is_some_and(|limit| answer.rows.len() > limit);
    let types: Vec<&str> = answer
        .columns
        .iter()
        .map(|column| column.data_type.as_deref().unwrap_or(""))
        .collect();
    let rows = answer
        .rows
        .into_iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|row| {
            row.into_iter()
                .enumerate()
                .map(|(ix, cell)| values::decode(types.get(ix).copied().unwrap_or(""), cell))
                .collect()
        })
        .collect();
    ResultSet {
        columns: answer.columns,
        rows,
        truncated,
        rows_affected: answer.updated,
        ..ResultSet::default()
    }
}

fn literal(value: &ColumnValue) -> String {
    match &value.value {
        None => "NULL".into(),
        Some(text) => format!(
            "CAST({} AS {})",
            Dialect::Trino.string_literal(text),
            value.data_type
        ),
    }
}

fn same_columns(a: &[ColumnValue], b: &[ColumnValue]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.column == b.column)
}

fn unexpected_count() -> Error {
    Error::Query("The server's row count isn't a number".into())
}
