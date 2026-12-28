/*!
 * PostgreSQL driver, on the blocking `postgres` client.
 *
 * TLS as the profile's `TlsMode` says (`prefer` by default, as `psql`'s), through
 * the operating system's, so no OpenSSL is needed.
 *
 * Plain queries (`SELECT`, `WITH`, `VALUES`, `TABLE`) are wrapped in `LIMIT` so the
 * server stops at the row limit; other row-returning statements (`EXPLAIN`,
 * `RETURNING`) stream and the client keeps only the first rows.
 *
 * Limits: one statement per [`Session::execute`]; statements with `$1`
 * parameters fail (there is nothing to bind them to).
 *
 * `CockroachDB` and `CrateDB` speak the same protocol and connect through this
 * driver too ([`Server`] says which one answered).
 *
 * `CrateDB`'s tests, on a throwaway node:
 *
 * ```sh
 * docker run -d --rm --name kagi-crate -p 55440:5432 crate:5.10 -Cdiscovery.type=single-node
 * KAGI_TEST_CRATE="host=127.0.0.1 port=55440 user=crate dbname=doc" \
 *     cargo test -p kagi-drivers cratedb -- --ignored
 * ```
 * `CockroachDB`'s:
 *
 * ```sh
 * docker run -d --rm --name kagi-crdb -p 26257:26257 cockroachdb/cockroach:v25.2.4 \
 *     start-single-node --insecure
 * docker exec kagi-crdb cockroach sql --insecure -e "CREATE DATABASE kagi_test"
 * KAGI_TEST_COCKROACH="host=127.0.0.1 port=26257 user=root dbname=kagi_test" \
 *     cargo test -p kagi-drivers cockroach -- --ignored
 * ```
 *
 * PostgreSQL's own need a server and are ignored by default. On a throwaway cluster:
 *
 * ```sh
 * initdb -D /tmp/pg -U postgres --auth=trust && pg_ctl -D /tmp/pg -o "-p 54329 -k /tmp" start
 * KAGI_TEST_POSTGRES="host=localhost port=54329 user=postgres dbname=postgres" \
 *     cargo test -p kagi-drivers postgres -- --ignored
 * ```
 *
 * PostGIS's shapes (`postgis_tests.rs`) need a server with PostGIS:
 *
 * ```sh
 * docker run -d --rm --platform linux/amd64 -p 54330:5432 \
 *     -e POSTGRES_HOST_AUTH_METHOD=trust postgis/postgis:17-3.5
 * KAGI_TEST_POSTGIS="host=localhost port=54330 user=postgres dbname=postgres" \
 *     cargo test -p kagi-drivers postgis -- --ignored
 * ```
 *
 * The TLS test takes a server whose certificate names `localhost`, signed
 * by a CA of its own. macOS refuses one without `extendedKeyUsage =
 * serverAuth`:
 *
 * ```sh
 * openssl req -x509 -newkey rsa:2048 -nodes -days 2 -keyout ca.key -out ca.crt -subj "/CN=test CA"
 * openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr -subj "/CN=localhost"
 * printf "subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n" > ext.cnf
 * openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 2 -out server.crt -extfile ext.cnf
 * docker run -d --rm --name kagi-pg-tls -e POSTGRES_HOST_AUTH_METHOD=trust -p 54330:5432 \
 *     -v "$PWD":/certs:ro --entrypoint bash postgres:17 -c 'mkdir /tls && cp /certs/server.* /tls \
 *     && chown -R postgres /tls && chmod 600 /tls/server.key && exec docker-entrypoint.sh postgres \
 *     -c ssl=on -c ssl_cert_file=/tls/server.crt -c ssl_key_file=/tls/server.key'
 * KAGI_TEST_POSTGRES="host=127.0.0.1 port=54330 user=postgres dbname=postgres" \
 *     KAGI_TEST_POSTGRES_TLS="host=localhost port=54330 user=postgres dbname=postgres" \
 *     KAGI_TEST_POSTGRES_CA="$PWD/ca.crt" cargo test -p kagi-drivers tls_modes -- --ignored
 * ```
 */

mod activity;
mod catalog;
mod definition;
mod structure;
mod values;

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use kagi_core::{
    Activity, BrowseRequest, Canceller, Catalog, Column, ConnectionProfile, Databases, DbObject,
    Dialect, Driver, EditTarget, Engine, Error, Kill, QueryRequest, Result, ResultSet, RowChange,
    SchemaKey, Session, TableStructure, TlsMode, TlsOptions, UnixSocket, row_changed, stale_row,
};
use postgres::{
    CancelToken, Client, Config, GenericClient, Statement,
    config::SslMode,
    fallible_iterator::FallibleIterator as _,
    types::{ToSql, Type},
};
use postgres_native_tls::MakeTlsConnector;

use self::values::{Raw, decode, wkt_point};
use crate::shared::limit::limited_query;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Connects to PostgreSQL servers.
pub struct PostgresDriver;

impl Driver for PostgresDriver {
    fn engine(&self) -> Engine {
        Engine::Postgres
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        let mut config = Config::new();
        let socket = profile.socket();
        /*
         * Through a tunnel: dial its end (`hostaddr`), while `host` names
         * the server for TLS to check; a socket's path there would be taken
         * for a local folder, and a socket has no TLS to check. Else a
         * socket: its folder as `host`, which the client takes for one,
         * and its port. `port` adds to a list, so it is set once.
         */
        let (host, port) = match (profile.via, &socket) {
            (Some(via), Some(_)) => {
                config.hostaddr(via.ip());
                ("localhost", via.port())
            }
            (Some(via), None) => {
                config.hostaddr(via.ip());
                (profile.host.as_str(), via.port())
            }
            (None, Some(UnixSocket::Folder { path, port })) => (path.as_str(), *port),
            (None, _) => (
                profile.host.as_str(),
                profile.effective_port().unwrap_or(5432),
            ),
        };
        config
            .host(host)
            .port(port)
            .connect_timeout(CONNECT_TIMEOUT)
            .application_name("kagi")
            .ssl_mode(match profile.tls.mode {
                TlsMode::Disable => SslMode::Disable,
                // The server never speaks TLS on its socket, tunnelled or not.
                _ if socket.is_some() => SslMode::Disable,
                TlsMode::Prefer => SslMode::Prefer,
                // The verify modes check the certificate in the connector.
                TlsMode::Require | TlsMode::VerifyCa | TlsMode::VerifyFull => SslMode::Require,
            });
        if let Some(user) = &profile.username {
            config.user(user);
        }
        if let Some(database) = &profile.database {
            config.dbname(database);
        }
        if let Some(password) = password {
            config.password(password);
        }

        let tls = MakeTlsConnector::new(tls_connector(&profile.tls)?);
        let mut client = config
            .connect(tls.clone())
            .map_err(|error| connection_error(profile, &error))?;
        let (server, version) = Server::of(&mut client)?;
        Ok(Box::new(PostgresSession {
            client,
            tls,
            server,
            version,
            stop: Arc::default(),
        }))
    }
}

/**
 * As libpq: no checks for `prefer` and `require`, the chain for `verify-ca`, the
 * host name too for `verify-full`.
 */
fn tls_connector(options: &TlsOptions) -> Result<native_tls::TlsConnector> {
    let mut builder = native_tls::TlsConnector::builder();
    match options.mode {
        TlsMode::Disable | TlsMode::Prefer | TlsMode::Require => {
            builder.danger_accept_invalid_certs(true);
        }
        TlsMode::VerifyCa => {
            builder.danger_accept_invalid_hostnames(true);
        }
        TlsMode::VerifyFull => {}
    }
    if let Some(ca) = &options.ca_file {
        let pem = read_pem(ca, "CA certificate")?;
        let certificate = native_tls::Certificate::from_pem(&pem).map_err(|error| {
            Error::Connection(format!("The CA certificate {ca} isn't PEM: {error}"))
        })?;
        builder.add_root_certificate(certificate);
    }
    if let (Some(cert), Some(key)) = (&options.client_cert, &options.client_key) {
        let identity = native_tls::Identity::from_pkcs8(
            &read_pem(cert, "client certificate")?,
            &read_pem(key, "client key")?,
        )
        .map_err(|error| {
            Error::Connection(format!(
                "The client certificate or key can't be used ({error}); both must be PEM, \
                 the key in PKCS#8 (BEGIN PRIVATE KEY)"
            ))
        })?;
        builder.identity(identity);
    }
    builder
        .build()
        .map_err(|error| Error::Connection(format!("TLS setup failed: {error}")))
}

fn read_pem(path: &str, what: &str) -> Result<Vec<u8>> {
    let file = crate::home_path(path);
    std::fs::read(&file)
        .map_err(|error| Error::Connection(format!("Could not read the {what} {path}: {error}")))
}

/// An open connection.
pub struct PostgresSession {
    client: Client,
    /// A cancel request connects the same way.
    tls: MakeTlsConnector,
    server: Server,
    /// Its `server_version_num` (`170002`), read when it connected.
    version: i32,
    /**
     * Set by a cancel, so a `CrateDB` save stops between its changes,
     * where no statement runs for the cancel request to stop.
     */
    stop: Arc<AtomicBool>,
}

/// The server behind PostgreSQL's protocol, where its catalog or session commands differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Server {
    Postgres,
    /**
     * `CockroachDB`: sessions are its own (`crdb_internal`, `CANCEL
     * SESSION`), and it has an internal `system` database.
     */
    Cockroach,
    /**
     * `CrateDB`: no transactions or read-only mode, a catalog with gaps,
     * jobs instead of sessions.
     */
    Crate,
}

impl Server {
    /**
     * `CockroachDB` is told to keep DDL inside its transaction: since 25.1 it commits
     * the open one first, so a structure change failing midway would stay half done.
     * Older versions don't have the setting and never did that.
     */
    fn of(client: &mut Client) -> Result<(Self, i32)> {
        /*
         * The setting is null where the server has none (PostgreSQL, older
         * CockroachDB), so one query asks all three.
         */
        let row = client
            .query_one(
                "SELECT version(), current_setting('autocommit_before_ddl', true), \
                 current_setting('server_version_num')::int4",
                &[],
            )
            .map_err(query_error)?;
        let version: String = row.try_get(0).map_err(query_error)?;
        let number: i32 = row.try_get(2).map_err(query_error)?;
        if version.starts_with("CrateDB") {
            return Ok((Self::Crate, number));
        }
        if !version.starts_with("CockroachDB") {
            return Ok((Self::Postgres, number));
        }
        let autocommit: Option<String> = row.try_get(1).map_err(query_error)?;
        if autocommit.is_some_and(|on| on != "off") {
            client
                .batch_execute("SET autocommit_before_ddl = false")
                .map_err(query_error)?;
        }
        Ok((Self::Cockroach, number))
    }
}

/// Asks the server, over a connection of its own, to stop a session's statement.
struct PostgresCanceller {
    token: CancelToken,
    tls: MakeTlsConnector,
    stop: Arc<AtomicBool>,
}

impl Canceller for PostgresCanceller {
    fn cancel(&self) -> Result<()> {
        self.stop.store(true, Ordering::SeqCst);
        self.token
            .cancel_query(self.tls.clone())
            .map_err(|error| Error::Connection(format!("Could not cancel the query: {error}")))
    }
}

impl Session for PostgresSession {
    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        // `CrateDB` takes the setting and goes on writing.
        if self.server == Server::Crate {
            return Ok(());
        }
        let sql = if read_only {
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY"
        } else {
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE"
        };
        self.execute(&QueryRequest::quiet(sql)).map(drop)
    }
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(PostgresCanceller {
            token: self.client.cancel_token(),
            tls: self.tls.clone(),
            stop: self.stop.clone(),
        })
    }

    fn catalog(&mut self) -> Result<Catalog> {
        catalog::read(&mut self.client, self.version, self.server)
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        if self.server == Server::Crate {
            return structure::read_crate(&mut self.client, namespace, table);
        }
        structure::read(&mut self.client, namespace, table)
    }

    fn foreign_keys(&mut self, namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        if self.server == Server::Crate {
            return Ok(Some(Vec::new()));
        }
        let keys = structure::namespace_keys(&mut self.client, namespace)?;
        Ok(Some(SchemaKey::in_namespace(namespace, keys)))
    }

    fn database_type(&self) -> Option<&'static str> {
        match self.server {
            Server::Postgres => None,
            Server::Cockroach => Some(kagi_core::COCKROACH),
            Server::Crate => Some(kagi_core::CRATEDB),
        }
    }

    fn server_version(&mut self) -> Option<String> {
        /*
         * `CrateDB` says a PostgreSQL version there; its own is in `version()`
         * (`CrateDB 5.10.16 (built …)`).
         */
        if self.server == Server::Crate {
            let row = self.client.query_one("SELECT version()", &[]).ok()?;
            let version: String = row.try_get(0).ok()?;
            return version.split_whitespace().nth(1).map(str::to_owned);
        }
        let row = self.client.query_one("SHOW server_version", &[]).ok()?;
        row.try_get(0).ok()
    }

    /// None on `CrateDB`: a cluster holds one database, its schemas.
    fn databases(&mut self) -> Result<Option<Databases>> {
        if self.server == Server::Crate {
            return Ok(None);
        }
        catalog::databases(&mut self.client, self.server)
    }

    fn definition(&mut self, object: &DbObject) -> Result<String> {
        if self.server == Server::Crate {
            return definition::read_crate(&mut self.client, object);
        }
        definition::read(&mut self.client, object)
    }

    /**
     * Never open on `CrateDB`, which takes `BEGIN` and `COMMIT` and does
     * nothing; elsewhere only the statements run tell.
     */
    fn in_transaction(&self) -> Option<bool> {
        (self.server == Server::Crate).then_some(false)
    }

    fn activity(&mut self) -> Result<Option<Vec<Activity>>> {
        activity::read(&mut self.client, self.server).map(Some)
    }

    fn kill(&mut self, id: &str, kill: Kill) -> Result<()> {
        activity::kill(&mut self.client, self.server, id, kill)
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        let statement = self.client.prepare(&request.text).map_err(query_error)?;
        if statement.columns().is_empty() {
            let changed = self.client.execute(&statement, &[]).map_err(query_error)?;
            return Ok(ResultSet {
                rows_affected: Some(changed),
                ..ResultSet::default()
            });
        }

        /*
         * Let the server stop at the limit when the statement is a plain
         * query; anything that cannot be wrapped runs as written.
         */
        let statement = request
            .row_limit
            .and_then(|limit| limited_query(&request.text, limit))
            .and_then(|sql| self.client.prepare(&sql).ok())
            .unwrap_or(statement);
        read_rows(
            &mut self.client,
            self.server,
            &statement,
            &[],
            request.row_limit,
        )
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let (sql, params) = request
            .select_sql(Dialect::Postgres)
            .map_err(Error::Query)?;
        let statement = self
            .client
            .prepare_typed(&sql, &vec![Type::TEXT; params.len()])
            .map_err(query_error)?;
        read_rows(
            &mut self.client,
            self.server,
            &statement,
            &params,
            Some(request.limit),
        )
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let (sql, params) = request.count_sql(Dialect::Postgres).map_err(Error::Query)?;
        let statement = self
            .client
            .prepare_typed(&sql, &vec![Type::TEXT; params.len()])
            .map_err(query_error)?;
        let params: Vec<&(dyn ToSql + Sync)> =
            params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        let count: i64 = self
            .client
            .query_one(&statement, &params)
            .and_then(|row| row.try_get(0))
            .map_err(query_error)?;
        Ok(u64::try_from(count).unwrap_or_default())
    }

    /**
     * The edits commit their own transaction; one already open takes
     * them through [`Session::apply_in_transaction`].
     */
    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        if self.server == Server::Crate {
            return write_without_transaction(&mut self.client, &self.stop, target, changes);
        }
        let mut transaction = self.client.transaction().map_err(query_error)?;
        // Dropping the transaction on an error rolls everything back.
        let written = write_changes(&mut transaction, target, changes)?;
        transaction.commit().map_err(query_error)?;
        Ok(written)
    }

    fn apply_in_transaction(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        if self.server == Server::Crate {
            return write_without_transaction(&mut self.client, &self.stop, target, changes);
        }
        self.client
            .batch_execute("SAVEPOINT kagi_apply")
            .map_err(query_error)?;
        match write_changes(&mut self.client, target, changes) {
            Ok(written) => {
                self.client
                    .batch_execute("RELEASE SAVEPOINT kagi_apply")
                    .map_err(query_error)?;
                Ok(written)
            }
            Err(error) => {
                let undo = self
                    .client
                    .batch_execute("ROLLBACK TO SAVEPOINT kagi_apply; RELEASE SAVEPOINT kagi_apply")
                    .map_err(query_error);
                Err(crate::undone(error, undo))
            }
        }
    }
}

/// By SQL, so changes of one shape (a page of edits to one column) are prepared once.
type Prepared = HashMap<String, Statement>;

fn write_changes(
    client: &mut impl GenericClient,
    target: &EditTarget,
    changes: &[RowChange],
) -> Result<u64> {
    let mut prepared = Prepared::new();
    let mut written = 0;
    for change in changes {
        let rows = write_change(client, &mut prepared, target, change)?;
        if change.targets_one_row() && rows != 1 {
            return Err(stale_row(rows));
        }
        written += rows;
    }
    Ok(written)
}

/**
 * Values are bound as text and cast to each column's type on the server
 * (`CAST($1::text AS integer)`), which every type supports. Each parameter's type
 * is declared, as `CrateDB` would otherwise take the cast's (and read the text as a
 * `geo_point`'s `(x,y)`, not the WKT the cast takes).
 */
fn write_change(
    client: &mut impl GenericClient,
    prepared: &mut Prepared,
    target: &EditTarget,
    change: &RowChange,
) -> Result<u64> {
    /*
     * Bytes (a `bytea` holding text) are bound as bytes, which a text cast
     * would misread (it treats backslashes as escapes).
     */
    let (sql, params) = change.sql(target, Dialect::Postgres, |n, cv| {
        if cv.binary {
            format!("${n}::bytea")
        } else {
            format!("CAST(${n}::text AS {})", cv.data_type)
        }
    });
    let statement = if let Some(statement) = prepared.get(&sql) {
        statement.clone()
    } else {
        let types: Vec<Type> = params
            .iter()
            .map(|cv| if cv.binary { Type::BYTEA } else { Type::TEXT })
            .collect();
        let statement = client.prepare_typed(&sql, &types).map_err(query_error)?;
        prepared.insert(sql, statement.clone());
        statement
    };
    let values: Vec<Box<dyn ToSql + Sync>> = params
        .into_iter()
        .map(|cv| -> Box<dyn ToSql + Sync> {
            if cv.binary {
                Box::new(cv.value.map(String::into_bytes))
            } else {
                Box::new(cv.value)
            }
        })
        .collect();
    let values: Vec<&(dyn ToSql + Sync)> = values.iter().map(AsRef::as_ref).collect();
    client.execute(&statement, &values).map_err(query_error)
}

/**
 * `CrateDB` has no transaction: a change at a time, the error saying how many were
 * done before it, a cancel (`stop`) ending it before the next. A written table is
 * refreshed after, as `CrateDB` reads tables as of their last refresh (once a
 * second); a refresh that fails only delays that.
 */
fn write_without_transaction(
    client: &mut Client,
    stop: &AtomicBool,
    target: &EditTarget,
    changes: &[RowChange],
) -> Result<u64> {
    // A cancel sent for an earlier run is not this one's.
    stop.store(false, Ordering::SeqCst);
    let mut prepared = Prepared::new();
    let (mut written, mut done) = (0, 0);
    let outcome = changes.iter().try_for_each(|change| {
        if stop.swap(false, Ordering::SeqCst) {
            return Err(Error::Cancelled);
        }
        let rows = write_change(client, &mut prepared, target, change)?;
        if change.targets_one_row() && rows != 1 {
            return Err(Error::Query(row_changed(rows)));
        }
        written += rows;
        done += 1;
        Ok(())
    });
    if written > 0 {
        let table = Dialect::Postgres.qualified(target.namespace.as_deref(), &target.table);
        let _ = client.batch_execute(&format!("REFRESH TABLE {table}"));
    }
    outcome
        .map(|()| written)
        .map_err(|error| error.after_written(done, "CrateDB"))
}

/**
 * Rows are streamed, so the read stops at `row_limit` rather than collecting the
 * whole result first.
 */
fn read_rows(
    client: &mut Client,
    server: Server,
    statement: &Statement,
    params: &[String],
    row_limit: Option<usize>,
) -> Result<ResultSet> {
    let mut result = ResultSet {
        columns: statement
            .columns()
            .iter()
            .map(|column| Column {
                name: column.name().to_owned(),
                data_type: Some(column.type_().name().to_owned()),
            })
            .collect(),
        ..ResultSet::default()
    };
    let mut rows = client
        .query_raw(statement, params.iter().map(|p| p as &(dyn ToSql + Sync)))
        .map_err(query_error)?;
    while let Some(row) = rows.next().map_err(query_error)? {
        if row_limit.is_some_and(|limit| result.rows.len() >= limit) {
            result.truncated = true;
            break;
        }
        let cells = (0..row.len())
            .map(|ix| {
                let raw: Raw<'_> = row.try_get(ix).map_err(query_error)?;
                let ty = row.columns()[ix].type_();
                // A `geo_point` as the WKT its column casts from.
                Ok(if server == Server::Crate && *ty == Type::POINT {
                    wkt_point(raw.0)
                } else {
                    decode(ty, raw.0)
                })
            })
            .collect::<Result<_>>()?;
        result.rows.push(cells);
    }
    Ok(result)
}

/**
 * The server's own message when it sent one, otherwise the client's; neither
 * contains the password.
 */
fn connection_error(profile: &ConnectionProfile, error: &postgres::Error) -> Error {
    let mut reason = error
        .as_db_error()
        .map_or_else(|| error.to_string(), |db| db.message().to_owned());
    /*
     * "error performing TLS handshake" alone doesn't say why: the TLS
     * library's own reason is further down the chain.
     */
    let mut cause = std::error::Error::source(error);
    while let Some(inner) = cause {
        let text = inner.to_string();
        if !reason.contains(&text) {
            reason.push_str(": ");
            reason.push_str(&text);
        }
        cause = inner.source();
    }
    Error::Connection(format!("{}: {reason}", profile.address()))
}

/**
 * Closed, broken, or ended by the server (class 57P, and the connection
 * exceptions, class 08).
 */
fn is_lost(error: &postgres::Error) -> bool {
    use std::error::Error as _;
    if error.is_closed()
        || error
            .source()
            .is_some_and(|source| source.downcast_ref::<std::io::Error>().is_some())
    {
        return true;
    }
    error.as_db_error().is_some_and(|db| {
        let code = db.code().code();
        code.starts_with("57P") || code.starts_with("08")
    })
}

/// The server's message for a failed statement, with one friendlier case.
pub(crate) fn query_error(error: postgres::Error) -> Error {
    if is_lost(&error) {
        return Error::lost(&error);
    }
    let Some(db) = error.as_db_error() else {
        return Error::Query(error.to_string());
    };
    if db.message().contains("multiple commands") {
        return Error::Query("Run one statement at a time".into());
    }
    let mut message = db.message().to_owned();
    if let Some(detail) = db.detail() {
        // On a line of its own: it can hold the whole row, which `FailedRun` leaves out.
        message.push('\n');
        message.push_str(detail);
    }
    Error::Query(message)
}

#[cfg(test)]
mod cockroach_tests;
#[cfg(test)]
mod cratedb_tests;
#[cfg(test)]
mod postgis_tests;
#[cfg(test)]
mod tests;
