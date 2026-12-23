/*!
 * DuckDB driver, on the `duckdb` crate with DuckDB compiled in.
 *
 * Connecting never creates a file, as for SQLite. DuckDB locks a file it writes, so one open in another program fails to open here.
 * SQL is PostgreSQL's dialect for what core builds; the catalog lists the file's own schemas, not ones attached to it.
 */

mod catalog;
mod values;

use std::{path::Path, sync::Arc};

use duckdb::{AccessMode, Config, Connection, InterruptHandle, ToSql, params_from_iter};
use kagi_core::{
    BrowseRequest, Canceller, Catalog, Column, ConnectionProfile, DbObject, Dialect, Driver,
    EditTarget, Engine, Error, QueryRequest, Result, ResultSet, RowChange, SchemaKey, Session,
    TableStructure, stale_row,
};

use self::values::decode;
use crate::shared::limit::limited_query;

/// Opens DuckDB database files.
pub struct DuckdbDriver;

impl Driver for DuckdbDriver {
    fn engine(&self) -> Engine {
        Engine::Duckdb
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        _password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        let path = crate::home_path(&profile.host);
        Ok(Box::new(DuckdbSession::open(&path, &profile.host)?))
    }
}

/// An open database file.
pub struct DuckdbSession {
    conn: Connection,
}

impl DuckdbSession {
    /**
     * Opens an existing database file; errors name it as `shown_as` (the path the user typed).
     *
     * # Errors
     * [`Error::Connection`] if the file is missing, not a DuckDB database, or locked by another program.
     */
    pub fn open(path: &Path, shown_as: &str) -> Result<Self> {
        if !path.is_file() {
            return Err(Error::Connection(format!("{shown_as} does not exist")));
        }
        let failed = |error: duckdb::Error| Error::Connection(format!("{shown_as}: {error}"));
        let config = Config::default()
            .access_mode(AccessMode::ReadWrite)
            .map_err(failed)?;
        let conn = Connection::open_with_flags(path, config).map_err(failed)?;
        Ok(Self { conn })
    }
}

struct DuckdbCanceller(Arc<InterruptHandle>);

impl Canceller for DuckdbCanceller {
    fn cancel(&self) -> Result<()> {
        self.0.interrupt();
        Ok(())
    }
}

impl Session for DuckdbSession {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(DuckdbCanceller(self.conn.interrupt_handle()))
    }

    fn catalog(&mut self) -> Result<Catalog> {
        catalog::read(&self.conn)
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        catalog::structure(&self.conn, namespace, table)
    }

    fn foreign_keys(&mut self, namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        catalog::namespace_keys(&self.conn, namespace).map(Some)
    }

    fn server_version(&mut self) -> Option<String> {
        self.conn
            .query_row("SELECT version()", [], |row| row.get(0))
            .ok()
    }

    fn definition(&mut self, object: &DbObject) -> Result<String> {
        catalog::definition(&self.conn, object)
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        // A plain query that still works wrapped stops at the limit (preparing checks, running nothing).
        let limited = request
            .row_limit
            .and_then(|limit| limited_query(&request.text, limit))
            .filter(|sql| self.conn.prepare(sql).is_ok());
        let sql = limited.as_deref().unwrap_or(&request.text);
        let mut result = read(&self.conn, sql, &[], request.row_limit)?;
        // A data change answers with its count in one `Count` column.
        if is_change(&request.text)
            && let [column] = result.columns.as_slice()
            && column.name == "Count"
            && let [row] = result.rows.as_slice()
            && let [kagi_core::Value::Int(count)] = row.as_slice()
        {
            result = ResultSet {
                rows_affected: u64::try_from(*count).ok(),
                ..ResultSet::default()
            };
        }
        Ok(result)
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let (sql, params) = request.select_sql(Dialect::Duckdb).map_err(Error::Query)?;
        let params: Vec<&dyn ToSql> = params.iter().map(|p| p as &dyn ToSql).collect();
        read(&self.conn, &sql, &params, Some(request.limit))
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let (sql, params) = request.count_sql(Dialect::Duckdb).map_err(Error::Query)?;
        let count: i64 = self
            .conn
            .query_row(&sql, params_from_iter(params.iter()), |row| row.get(0))
            .map_err(query_error)?;
        Ok(u64::try_from(count).unwrap_or_default())
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let transaction = self.conn.transaction().map_err(query_error)?;
        // Dropping the transaction on an error rolls everything back.
        let written = write_changes(&transaction, target, changes)?;
        transaction.commit().map_err(query_error)?;
        Ok(written)
    }

    /// DuckDB has no savepoints: a failure rolls the whole open transaction back.
    fn apply_in_transaction(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        write_changes(&self.conn, target, changes).map_err(|error| {
            let _ = self.conn.execute_batch("ROLLBACK");
            crate::rolled_back(&error, "DuckDB")
        })
    }
}

/// Values bound as text and cast to each column's type, as for PostgreSQL; bytes bound as bytes.
fn write_changes(conn: &Connection, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
    let mut written = 0;
    for change in changes {
        let (sql, params) = change.sql(target, Dialect::Duckdb, |n, cv| {
            if cv.binary {
                format!("${n}::BLOB")
            } else {
                format!("CAST(${n}::text AS {})", cv.data_type)
            }
        });
        let params: Vec<Box<dyn ToSql>> = params
            .into_iter()
            .map(|cv| -> Box<dyn ToSql> {
                if cv.binary {
                    Box::new(cv.value.map(String::into_bytes))
                } else {
                    Box::new(cv.value)
                }
            })
            .collect();
        let rows = conn
            .execute(&sql, params_from_iter(params.iter().map(AsRef::as_ref)))
            .map_err(query_error)? as u64;
        if change.targets_one_row() && rows != 1 {
            return Err(stale_row(rows));
        }
        written += rows;
    }
    Ok(written)
}

fn is_change(sql: &str) -> bool {
    let first: String = sql
        .trim_start()
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(first.as_str(), "insert" | "update" | "delete" | "merge")
        && !sql.to_ascii_lowercase().contains("returning")
}

fn read(
    conn: &Connection,
    sql: &str,
    params: &[&dyn ToSql],
    row_limit: Option<usize>,
) -> Result<ResultSet> {
    let mut statement = conn.prepare(sql).map_err(query_error)?;
    let mut rows = statement.query(params).map_err(query_error)?;
    // Column names and types are known once it has run.
    let columns: Vec<Column> = rows.as_ref().map_or_default(|statement| {
        (0..statement.column_count())
            .map(|ix| Column {
                name: statement.column_name(ix).cloned().unwrap_or_default(),
                data_type: Some(type_name(&statement.column_type(ix))),
            })
            .collect()
    });
    let mut result = ResultSet {
        columns,
        ..ResultSet::default()
    };
    let width = result.columns.len();
    while let Some(row) = rows.next().map_err(query_error)? {
        if row_limit.is_some_and(|limit| result.rows.len() >= limit) {
            result.truncated = true;
            break;
        }
        let cells = (0..width)
            .map(|ix| row.get_ref(ix).map(decode).map_err(query_error))
            .collect::<Result<_>>()?;
        result.rows.push(cells);
    }
    Ok(result)
}

fn type_name(data_type: &duckdb::arrow::datatypes::DataType) -> String {
    use duckdb::arrow::datatypes::DataType as T;
    match data_type {
        T::Boolean => "BOOLEAN".into(),
        T::Int8 => "TINYINT".into(),
        T::Int16 => "SMALLINT".into(),
        T::Int32 => "INTEGER".into(),
        T::Int64 => "BIGINT".into(),
        T::UInt8 => "UTINYINT".into(),
        T::UInt16 => "USMALLINT".into(),
        T::UInt32 => "UINTEGER".into(),
        T::UInt64 => "UBIGINT".into(),
        T::Float16 | T::Float32 => "FLOAT".into(),
        T::Float64 => "DOUBLE".into(),
        T::Decimal128(..) | T::Decimal256(..) => "DECIMAL".into(),
        T::Utf8 | T::LargeUtf8 | T::Utf8View => "VARCHAR".into(),
        T::Binary | T::LargeBinary | T::BinaryView | T::FixedSizeBinary(_) => "BLOB".into(),
        T::Date32 | T::Date64 => "DATE".into(),
        T::Time32(_) | T::Time64(_) => "TIME".into(),
        T::Timestamp(..) => "TIMESTAMP".into(),
        T::Interval(_) | T::Duration(_) => "INTERVAL".into(),
        T::List(_) | T::LargeList(_) | T::FixedSizeList(..) => "LIST".into(),
        T::Struct(_) => "STRUCT".into(),
        T::Map(..) => "MAP".into(),
        T::Dictionary(..) => "ENUM".into(),
        other => format!("{other:?}").to_uppercase(),
    }
}

/// DuckDB's message for a failed statement.
pub(crate) fn query_error(error: duckdb::Error) -> Error {
    Error::Query(error.to_string())
}

#[cfg(test)]
mod tests;
