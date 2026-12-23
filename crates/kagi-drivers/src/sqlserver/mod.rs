/*!
 * SQL Server driver, on the async `tiberius` client run on a tokio runtime per session.
 *
 * The integration tests need a server and are ignored by default:
 *
 * ```sh
 * docker run -d --rm --name kagi-mssql -p 14330:1433 -e ACCEPT_EULA=Y \
 *     -e MSSQL_SA_PASSWORD=Kagi_db_2026 mcr.microsoft.com/mssql/server:2022-latest
 * KAGI_TEST_SQLSERVER='sqlserver://sa:Kagi_db_2026@127.0.0.1:14330?trustServerCertificate=true' \
 *     cargo test -p kagi-drivers sqlserver -- --ignored --test-threads=1
 * ```
 */

mod catalog;
#[cfg(test)]
mod tests;
mod values;

use std::{sync::Arc, time::Duration};

use futures::StreamExt as _;
use kagi_core::{
    Activity, BrowseRequest, Canceller, Catalog, Column, ConnectionProfile, Databases, DbObject,
    Dialect, Driver, EditTarget, Engine, Error, Kill, Phase, QueryRequest, Result, ResultSet,
    RowChange, SHOWPLAN_OFF, SHOWPLAN_ON, SchemaKey, Session, TableStructure, TlsMode, Value,
    showplan_statement, stale_row,
};
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, Query, QueryItem};
use tokio::{net::TcpStream, runtime::Runtime};
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt as _};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

type Tds = Client<Compat<TcpStream>>;

/// Opens SQL Server sessions.
pub struct SqlserverDriver;

impl Driver for SqlserverDriver {
    fn engine(&self) -> Engine {
        Engine::Sqlserver
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        crate::rustls_ready();
        let dial = Dial::new(profile, password);
        let runtime = runtime()?;
        let mut client = runtime.block_on(Box::pin(dial.open()))?;
        let spid = runtime
            .block_on(async {
                let row = client
                    .simple_query("SELECT @@SPID")
                    .await?
                    .into_row()
                    .await?;
                Ok::<_, tiberius::error::Error>(row.and_then(|row| row.get::<i16, _>(0)))
            })
            .map_err(|error| dial.error(&error))?
            .unwrap_or_default();
        Ok(Box::new(SqlserverSession {
            runtime,
            client,
            dial: Arc::new(dial),
            spid,
            open: None,
        }))
    }
}

/// How to reach the server, kept so Stop can open a second connection.
struct Dial {
    config: Config,
    /// Where to dial: the server, or its tunnel's end.
    address: String,
    /// What messages call the place.
    place: String,
}

impl Dial {
    fn new(profile: &ConnectionProfile, password: Option<&str>) -> Self {
        let port = profile.effective_port().unwrap_or(1433);
        let mut config = Config::new();
        config.host(&profile.host);
        config.port(port);
        config.application_name("kagi");
        if let Some(database) = profile.database.as_deref().filter(|db| !db.is_empty()) {
            config.database(database);
        }
        config.authentication(AuthMethod::sql_server(
            profile.username.as_deref().unwrap_or_default(),
            password.unwrap_or_default(),
        ));
        let tls = &profile.tls;
        config.encryption(match tls.mode {
            TlsMode::Disable => EncryptionLevel::NotSupported,
            TlsMode::Prefer => EncryptionLevel::On,
            TlsMode::Require | TlsMode::VerifyCa | TlsMode::VerifyFull => EncryptionLevel::Required,
        });
        match (tls.mode, &tls.ca_file) {
            (TlsMode::Prefer | TlsMode::Require, _) => config.trust_cert(),
            (_, Some(ca)) => config.trust_cert_ca(crate::home_path(ca).to_string_lossy()),
            _ => {}
        }
        if let (Some(cert), Some(key)) = (&tls.client_cert, &tls.client_key) {
            config.client_certificate(crate::home_path(cert), crate::home_path(key));
        }
        let place = if profile.host.contains(':') {
            format!("[{}]:{port}", profile.host)
        } else {
            format!("{}:{port}", profile.host)
        };
        Self {
            config,
            address: profile
                .via
                .map_or_else(|| place.clone(), |via| via.to_string()),
            place,
        }
    }

    async fn open(&self) -> Result<Tds> {
        tokio::time::timeout(CONNECT_TIMEOUT, Box::pin(self.log_in()))
            .await
            .map_err(|_| Error::Connection(format!("{} didn't answer in time", self.place)))?
    }

    async fn log_in(&self) -> Result<Tds> {
        let tcp = TcpStream::connect(&self.address).await.map_err(|error| {
            Error::Connection(format!("Could not reach {}: {error}", self.place))
        })?;
        tcp.set_nodelay(true).ok();
        // Boxed: the login's future is large.
        Box::pin(Client::connect(self.config.clone(), tcp.compat_write()))
            .await
            .map_err(|error| self.error(&error))
    }

    fn error(&self, error: &tiberius::error::Error) -> Error {
        Error::Connection(format!("{}: {}", self.place, message(error)))
    }
}

fn runtime() -> Result<Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| {
            Error::Connection(format!("Could not start the SQL Server client: {error}"))
        })
}

/// A connection to SQL Server.
pub struct SqlserverSession {
    runtime: Runtime,
    client: Tds,
    dial: Arc<Dial>,
    /// The server's id for this session, which Stop kills.
    spid: i16,
    /// Read after a save in a transaction failed (SQL Server may have rolled it back); else unknown.
    open: Option<bool>,
}

impl SqlserverSession {
    fn rows(&mut self, sql: &str, params: &[&str]) -> Result<Vec<Vec<Value>>> {
        let mut query = Query::new(sql);
        for param in params {
            query.bind(param.to_string());
        }
        Ok(self.read(query, None)?.rows)
    }

    fn read(&mut self, query: Query<'_>, limit: Option<usize>) -> Result<ResultSet> {
        let Self {
            runtime, client, ..
        } = self;
        runtime.block_on(async {
            let mut stream = query.query(client).await.map_err(query_error)?;
            collect(&mut stream, limit).await
        })
    }

    fn batch(&mut self, text: &str, limit: Option<usize>) -> Result<ResultSet> {
        let Self {
            runtime, client, ..
        } = self;
        runtime.block_on(async {
            let mut stream = client.simple_query(text).await.map_err(query_error)?;
            collect(&mut stream, limit).await
        })
    }

    /// The setting goes off again after a failed plan too, so the session runs statements again.
    fn plan(&mut self, statement: &str, limit: Option<usize>) -> Result<ResultSet> {
        self.batch(SHOWPLAN_ON, None)?;
        let plan = self.batch(statement, limit);
        let off = self.batch(SHOWPLAN_OFF, None);
        let plan = plan?;
        off?;
        Ok(plan)
    }

    fn browse_sql(&mut self, (sql, params): (String, Vec<String>)) -> Result<ResultSet> {
        let mut query = Query::new(sql);
        for param in params {
            query.bind(param);
        }
        self.read(query, None)
    }
}

/// Reads `stream` to its end, keeping the first result set up to `limit` rows.
async fn collect(
    stream: &mut tiberius::QueryStream<'_>,
    limit: Option<usize>,
) -> Result<ResultSet> {
    let mut set = ResultSet::default();
    let mut first = None;
    while let Some(item) = stream.next().await {
        match item.map_err(query_error)? {
            QueryItem::Metadata(meta) => {
                if first.is_none() {
                    first = Some(meta.result_index());
                    set.columns = meta
                        .columns()
                        .iter()
                        .map(|column| Column {
                            name: column.name().to_owned(),
                            data_type: Some(values::type_name(column.column_type()).to_owned()),
                        })
                        .collect();
                }
            }
            QueryItem::Row(row) if Some(row.result_index()) == first => {
                if limit.is_some_and(|limit| set.rows.len() >= limit) {
                    set.truncated = true;
                } else {
                    set.rows
                        .push(row.cells().map(|(_, data)| values::decode(data)).collect());
                }
            }
            QueryItem::Row(_) => {}
        }
    }
    Ok(set)
}

/// Only one statement: a second one's rows would be lost to the count.
fn counts_rows(text: &str) -> bool {
    if text.trim().trim_end_matches(';').contains(';') {
        return false;
    }
    let first = text
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(first.as_str(), "INSERT" | "UPDATE" | "DELETE" | "MERGE")
        && !text.to_ascii_uppercase().contains("OUTPUT")
}

impl Session for SqlserverSession {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(Stop {
            dial: self.dial.clone(),
            spid: self.spid,
        })
    }

    fn catalog(&mut self) -> Result<Catalog> {
        self.read_catalog()
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        self.read_structure(namespace.unwrap_or("dbo"), table)
    }

    fn foreign_keys(&mut self, namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        self.namespace_keys(namespace).map(Some)
    }

    fn server_version(&mut self) -> Option<String> {
        let rows = self
            .rows(
                "SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(40))",
                &[],
            )
            .ok()?;
        match rows.first()?.first()? {
            Value::Text(version) => Some(version.clone()),
            _ => None,
        }
    }

    fn databases(&mut self) -> Result<Option<Databases>> {
        self.read_databases().map(Some)
    }

    fn definition(&mut self, object: &DbObject) -> Result<String> {
        match object {
            DbObject::Routine { namespace, routine } => {
                self.read_definition(namespace, &routine.name, false)
            }
            DbObject::Sequence { namespace, name } => self.read_definition(namespace, name, true),
            DbObject::View { namespace, name } => self.read_definition(namespace, name, false),
            DbObject::Role(_) => Err(Error::Unsupported(Engine::Sqlserver)),
        }
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        self.open = None;
        if let Some(statement) = showplan_statement(&request.text) {
            return self.plan(statement, request.row_limit);
        }
        if counts_rows(&request.text) {
            let Self {
                runtime, client, ..
            } = self;
            let done = runtime
                .block_on(client.execute(request.text.as_str(), &[]))
                .map_err(query_error)?;
            return Ok(ResultSet {
                rows_affected: Some(done.total()),
                ..ResultSet::default()
            });
        }
        self.batch(&request.text, request.row_limit)
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let sql = request
            .select_sql(Dialect::Sqlserver)
            .map_err(Error::Query)?;
        self.browse_sql(sql)
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let (sql, params) = request
            .count_sql(Dialect::Sqlserver)
            .map_err(Error::Query)?;
        // COUNT_BIG: count(*) is an int, too small for a big table.
        let sql = sql.replacen("SELECT count(*)", "SELECT COUNT_BIG(*)", 1);
        match self
            .browse_sql((sql, params))?
            .rows
            .first()
            .and_then(|row| row.first())
        {
            Some(Value::Int(n)) => u64::try_from(*n).map_err(|_| unexpected_count()),
            _ => Err(unexpected_count()),
        }
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let Self {
            runtime, client, ..
        } = self;
        runtime.block_on(async {
            // A transaction the app didn't see open is committed first, as PostgreSQL's is.
            client
                .simple_query("WHILE @@TRANCOUNT > 0 COMMIT; BEGIN TRANSACTION")
                .await
                .map_err(query_error)?
                .into_results()
                .await
                .map_err(query_error)?;
            let outcome = apply_all(client, target, changes).await;
            let end = if outcome.is_ok() {
                "COMMIT"
            } else {
                "IF @@TRANCOUNT > 0 ROLLBACK"
            };
            let ended = async { client.simple_query(end).await?.into_results().await }
                .await
                .map_err(query_error);
            let written = outcome?;
            ended?;
            Ok(written)
        })
    }

    fn in_transaction(&self) -> Option<bool> {
        self.open
    }

    fn apply_in_transaction(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let Self {
            runtime,
            client,
            open,
            ..
        } = self;
        *open = None;
        runtime.block_on(async {
            client
                .simple_query("SAVE TRANSACTION kagi_apply")
                .await
                .map_err(query_error)?
                .into_results()
                .await
                .map_err(query_error)?;
            let error = match apply_all(client, target, changes).await {
                Ok(written) => return Ok(written),
                Err(error) => error,
            };
            /*
             * Back to the savepoint while the transaction can still commit;
             * XACT_ABORT rolls it all back, and an error in TRY dooms it.
             */
            let undo = async {
                client
                    .simple_query(
                        "IF XACT_STATE() = 1 ROLLBACK TRANSACTION kagi_apply; \
                         SELECT CAST(XACT_STATE() AS smallint)",
                    )
                    .await?
                    .into_row()
                    .await
            }
            .await
            .map_err(query_error);
            let state = undo
                .as_ref()
                .ok()
                .and_then(|row| row.as_ref()?.get::<i16, _>(0));
            *open = state.map(|state| state != 0);
            Err(match state {
                Some(-1) => Error::Query(format!(
                    "{error} SQL Server can't commit the transaction after this error: roll \
                     it back."
                )),
                Some(0) => Error::Query(format!(
                    "{error} SQL Server rolled the whole transaction back."
                )),
                _ => crate::undone(error, undo.map(drop)),
            })
        })
    }

    fn activity(&mut self) -> Result<Option<Vec<Activity>>> {
        let own = self.spid;
        let rows = self.rows(
            "SELECT s.session_id, s.login_name, DB_NAME(s.database_id), \
             COALESCE(s.host_name, ''), COALESCE(r.status, s.status), \
             DATEDIFF_BIG(millisecond, COALESCE(r.start_time, s.last_request_start_time), SYSDATETIME()), \
             COALESCE(t.text, ''), IIF(r.blocking_session_id > 0, 1, 0) \
             FROM sys.dm_exec_sessions s \
             LEFT JOIN sys.dm_exec_requests r ON r.session_id = s.session_id \
             OUTER APPLY sys.dm_exec_sql_text(r.sql_handle) t \
             WHERE s.is_user_process = 1 ORDER BY IIF(r.session_id IS NULL, 1, 0), s.session_id",
            &[],
        )?;
        let text = |row: &[Value], ix: usize| match row.get(ix) {
            Some(Value::Text(text)) => text.clone(),
            Some(Value::Int(n)) => n.to_string(),
            _ => String::new(),
        };
        Ok(Some(
            rows.iter()
                .map(|row| {
                    let id = text(row, 0);
                    let state = text(row, 4);
                    let phase = match (state.as_str(), row.get(7)) {
                        (_, Some(Value::Int(1))) => Phase::Blocked,
                        ("running" | "runnable" | "suspended", _) => Phase::Running,
                        _ => Phase::Idle,
                    };
                    Activity {
                        own: id == own.to_string(),
                        user: text(row, 1),
                        database: text(row, 2),
                        client: text(row, 3),
                        state,
                        phase,
                        running: match row.get(5) {
                            Some(Value::Int(ms)) if *ms >= 0 => Some(Duration::from_millis(
                                u64::try_from(*ms).unwrap_or_default(),
                            )),
                            _ => None,
                        },
                        query: text(row, 6),
                        id,
                    }
                })
                .collect(),
        ))
    }

    fn kill(&mut self, id: &str, kill: Kill) -> Result<()> {
        if kill == Kill::Query {
            return Err(Error::Query(
                "SQL Server stops another session's statement only by ending the session: \
                 use Kill session"
                    .into(),
            ));
        }
        let spid: i16 = id
            .parse()
            .map_err(|_| Error::Query(format!("{id} isn't a session id")))?;
        self.batch(&format!("KILL {spid}"), Some(0)).map(drop)
    }
}

/// Each update or delete must hit exactly one row; returns how many rows were written.
async fn apply_all(client: &mut Tds, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
    let mut written = 0;
    for change in changes {
        let (sql, params) = change.sql(target, Dialect::Sqlserver, |n, column| {
            if column.binary {
                format!("@P{n}")
            } else {
                format!("CAST(@P{n} AS {})", column.data_type)
            }
        });
        let mut query = Query::new(sql);
        for param in params {
            match (param.value, param.binary) {
                (Some(text), true) => query.bind(text.into_bytes()),
                (Some(text), false) => query.bind(text),
                (None, _) => query.bind(Option::<String>::None),
            }
        }
        let rows = query.execute(client).await.map_err(query_error)?.total();
        if change.targets_one_row() && rows != 1 {
            return Err(stale_row(rows));
        }
        written += rows;
    }
    Ok(written)
}

/// Stops the running statement by killing the session from a second connection.
struct Stop {
    dial: Arc<Dial>,
    spid: i16,
}

impl Canceller for Stop {
    fn cancel(&self) -> Result<()> {
        let runtime = runtime()?;
        runtime.block_on(async {
            let mut client = Box::pin(self.dial.open()).await?;
            client
                .simple_query(format!("KILL {}", self.spid))
                .await
                .map_err(query_error)?
                .into_results()
                .await
                .map_err(query_error)?;
            Ok(())
        })
    }
}

fn message(error: &tiberius::error::Error) -> String {
    match error {
        tiberius::error::Error::Server(token) => token.message().to_owned(),
        other => other.to_string(),
    }
}

/// A severity of 20 and up ends the session.
fn query_error(error: tiberius::error::Error) -> Error {
    match &error {
        tiberius::error::Error::Io { .. } => Error::lost(message(&error)),
        tiberius::error::Error::Server(token) if token.class() >= 20 => {
            Error::lost(message(&error))
        }
        _ => Error::Query(message(&error)),
    }
}

fn unexpected_count() -> Error {
    Error::Query("The server's row count isn't a number".into())
}
