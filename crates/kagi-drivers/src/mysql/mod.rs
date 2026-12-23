/*!
 * MySQL and MariaDB driver, on the blocking `mysql` client; the server's
 * databases are the catalog's namespaces. TiDB works through it too, its
 * binary default collation being why text filters compare lowercased.
 *
 * TLS goes through rustls, trusting Mozilla's roots and the CA file given
 * (not the macOS keychain). `prefer` falls back to a plain connection;
 * `verify-full` checks the chain alone through an SSH tunnel, where the
 * client only sees the tunnel's end.
 *
 * Updates count the rows they matched, not the ones they changed
 * (`CLIENT_FOUND_ROWS`), so saving an unchanged value still finds its row.
 *
 * Vitess, `SingleStore` and Apache Doris speak the same protocol; [`Server`]
 * says where each differs. Vitess's tests:
 *
 * ```sh
 * docker run -d --rm --name kagi-vitess -p 33577:33577 --platform linux/amd64 \
 *     vitess/vttestserver:mysql80 /vt/bin/vttestserver --port=33574 --keyspaces=shop \
 *     --num_shards=1 --mysql_bind_host=0.0.0.0
 * KAGI_TEST_VITESS=mysql://root@127.0.0.1:33577 cargo test -p kagi-drivers vitess -- --ignored
 * ```
 *
 * `SingleStore`'s, on its free developer image (emulated on Apple silicon):
 *
 * ```sh
 * docker run -d --name kagi-singlestore --platform linux/amd64 -e ROOT_PASSWORD=pw \
 *     -p 33063:3306 ghcr.io/singlestore-labs/singlestoredb-dev:latest
 * KAGI_TEST_SINGLESTORE=mysql://root:pw@127.0.0.1:33063 cargo test -p kagi-drivers singlestore -- --ignored
 * ```
 *
 * Each database takes about 5 GB of log space up front; where Docker's
 * disk is short, `SET GLOBAL log_file_size_partitions = 16777216` and
 * `SET GLOBAL default_partitions_per_leaf = 2` make it a few hundred MB.
 *
 * Doris's, on the sandbox's `doris-fe` and `doris-be`:
 *
 * ```sh
 * make sandbox
 * KAGI_TEST_DORIS=mysql://root@127.0.0.1:59030 cargo test -p kagi-drivers doris -- --ignored
 * ```
 *
 * MySQL's and MariaDB's, with throwaway containers:
 *
 * ```sh
 * docker run -d --rm --name kagi-mysql -e MYSQL_ROOT_PASSWORD=pw -e MYSQL_DATABASE=shop -p 33061:3306 mysql:8
 * docker run -d --rm --name kagi-mariadb -e MARIADB_ROOT_PASSWORD=pw -e MARIADB_DATABASE=shop -p 33062:3306 mariadb:11
 * KAGI_TEST_MYSQL=mysql://root:pw@127.0.0.1:33061/shop \
 *     KAGI_TEST_MARIADB=mariadb://root:pw@127.0.0.1:33062/shop \
 *     cargo test -p kagi-drivers mysql -- --ignored
 * ```
 *
 * The client certificate test also takes the MySQL container's own
 * certificates: `docker cp kagi-mysql:/var/lib/mysql/. /tmp/mysql-certs`
 * (the `.pem` files), then `KAGI_TEST_MYSQL_CERTS=/tmp/mysql-certs`.
 */

mod activity;
mod bind;
mod catalog;
mod values;

use std::{path::Path, sync::Arc, time::Duration};

use kagi_core::{
    Activity, BrowseRequest, Canceller, Catalog, Column, CommitMode, ConnectionProfile, DbObject,
    Dialect, Driver, EditTarget, Engine, Error, InsertForm, Kill, QueryRequest, Result, ResultSet,
    RowChange, SchemaKey, Session, TableStructure, TlsMode, TlsOptions, Transaction, stale_row,
};
use mysql::{
    Conn, Opts, OptsBuilder, SslOpts, Value as MyValue, consts::CapabilityFlags, prelude::Queryable,
};

use self::bind::{Binding, inline};
use self::values::{Kind, decode, type_name};
use crate::shared::limit::limited_query;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// MySQL's error for a statement stopped by `KILL QUERY`.
const QUERY_INTERRUPTED: u16 = 1317;

/// Connects to MySQL or MariaDB servers (the same protocol).
pub struct MysqlDriver(pub Engine);

impl Driver for MysqlDriver {
    fn engine(&self) -> Engine {
        self.0
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        crate::rustls_ready();
        let (host, port) = match profile.via {
            Some(via) => (via.ip().to_string(), via.port()),
            None => (
                profile.host.clone(),
                profile.effective_port().unwrap_or(3306),
            ),
        };
        let socket = profile.socket().map(|socket| socket.file());
        // Dialled here only without a tunnel, whose local end stands for it.
        let local = socket.clone().filter(|_| profile.via.is_none());
        if let Some(folder) = local.as_deref().filter(|path| Path::new(path).is_dir()) {
            return Err(Error::Connection(format!(
                "{folder} is a folder: give the socket file in it, e.g. {}/mysql.sock",
                folder.trim_end_matches('/')
            )));
        }
        let database = profile.database.clone().filter(|name| !name.is_empty());
        let plain = OptsBuilder::new()
            .ip_or_hostname(Some(host))
            .tcp_port(port)
            .socket(local)
            .user(profile.username.clone())
            .pass(password.map(str::to_owned))
            .db_name(database.clone())
            // No switch to a socket the server names, even for `localhost`.
            .prefer_socket(false)
            .tcp_connect_timeout(Some(CONNECT_TIMEOUT))
            .additional_capabilities(CapabilityFlags::CLIENT_FOUND_ROWS)
            .init(vec!["SET NAMES utf8mb4"]);
        // A socket is as private as its machine: no TLS on it.
        let tls = match socket {
            Some(_) => None,
            None => ssl_opts(&profile.tls, profile.via.is_some())?,
        };
        let (conn, opts) = match tls {
            None => open(plain.into()),
            Some(tls) => {
                let secure: Opts = plain.clone().ssl_opts(tls).into();
                match open(secure) {
                    Err(mysql::Error::DriverError(mysql::DriverError::TlsNotSupported))
                        if profile.tls.mode == TlsMode::Prefer =>
                    {
                        open(plain.into())
                    }
                    other => other,
                }
            }
        }
        .map_err(|error| connection_error(profile, &error))?;
        let mut conn = conn;
        // Whatever the profile picked, the server says what it is.
        let server = match conn
            .query_first::<(String, Option<String>), _>("SELECT VERSION(), @@version_comment")
        {
            Ok(found) => found.map_or(Server::Mysql, |(version, comment)| {
                Server::of(&version, comment.as_deref().unwrap_or_default())
            }),
            // Not every server has the comment (Vitess may not).
            Err(_) => conn
                .query_first::<String, _>("SELECT VERSION()")
                .map_err(query_error)?
                .map_or(Server::Mysql, |version| Server::of(&version, "")),
        };
        Ok(Box::new(MysqlSession {
            conn,
            opts,
            database,
            server,
            read_only: false,
            transaction: Transaction::new(Engine::Mysql, CommitMode::Auto),
        }))
    }
}

/// Connects with `opts`, returning them too: a cancel connects the same way.
fn open(opts: Opts) -> std::result::Result<(Conn, Opts), mysql::Error> {
    Conn::new(opts.clone()).map(|conn| (conn, opts))
}

/**
 * `None`: no TLS. `tunneled` connections can't check the host name: the
 * client only sees the tunnel's end.
 */
fn ssl_opts(options: &TlsOptions, tunneled: bool) -> Result<Option<SslOpts>> {
    let (accept_any, skip_host) = match options.mode {
        TlsMode::Disable => return Ok(None),
        TlsMode::Prefer | TlsMode::Require => (true, true),
        TlsMode::VerifyCa => (false, true),
        TlsMode::VerifyFull => (false, tunneled),
    };
    let mut ssl = SslOpts::default()
        .with_danger_accept_invalid_certs(accept_any)
        .with_danger_skip_domain_validation(skip_host);
    let file = |path: &str, what: &str| {
        let file = crate::home_path(path);
        if file.is_file() {
            Ok(file)
        } else {
            Err(Error::Connection(format!(
                "Could not read the {what} {path}"
            )))
        }
    };
    if let Some(ca) = &options.ca_file {
        ssl = ssl.with_root_cert_path(Some(file(ca, "CA certificate")?));
    }
    if let (Some(cert), Some(key)) = (&options.client_cert, &options.client_key) {
        ssl = ssl.with_client_identity(Some(mysql::ClientIdentity::new(
            file(cert, "client certificate")?,
            file(key, "client key")?,
        )));
    }
    Ok(Some(ssl))
}

/// An open connection.
pub struct MysqlSession {
    conn: Conn,
    /// A cancel request connects the same way.
    opts: Opts,
    /// The database the profile names, the only one the catalog lists.
    database: Option<String>,
    server: Server,
    /**
     * Vitess ignores the session's read-only mode, so each statement runs in
     * a read-only transaction of its own there; `SingleStore` has none.
     */
    read_only: bool,
    /// From what ran: starting a read-only transaction would commit an open one.
    transaction: Transaction,
}

/// The server behind MySQL's protocol, where its catalog differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Server {
    Mysql,
    /// MariaDB reports column defaults as SQL.
    Mariadb,
    /**
     * Vitess (PlanetScale's): its `information_schema` answers with the
     * shard's name (`vt_shop_0`); `SHOW DATABASES` lists them as they are used.
     */
    Vitess,
    /**
     * `SingleStore` (once `MemSQL`): no read-only mode, savepoints that do
     * nothing, plans and some DDL of its own.
     */
    Singlestore,
    /**
     * Apache Doris: no prepared statements the client reads, no read-only
     * mode or savepoints, unique keys for primary keys.
     */
    Doris,
}

impl Server {
    /// `SingleStore` and Doris take `SET SESSION TRANSACTION READ ONLY` and go on writing.
    fn has_read_only(self) -> bool {
        !matches!(self, Self::Singlestore | Self::Doris)
    }

    /// `SingleStore`'s do nothing; Doris has none.
    fn has_savepoints(self) -> bool {
        !matches!(self, Self::Singlestore | Self::Doris)
    }

    fn has_foreign_keys(self) -> bool {
        !matches!(self, Self::Singlestore | Self::Doris)
    }

    /// By its `VERSION()` and `@@version_comment` (`SingleStore`'s version is a MySQL 5.7's).
    fn of(version: &str, comment: &str) -> Self {
        if version.contains("MariaDB") {
            Self::Mariadb
        } else if version.contains("Vitess") || version.contains("PlanetScale") {
            Self::Vitess
        } else if comment.contains("SingleStore") || comment.contains("MemSQL") {
            Self::Singlestore
        } else if comment.starts_with("Doris") {
            Self::Doris
        } else {
            Self::Mysql
        }
    }
}

/// Stops a session's statement with `KILL QUERY`, over a connection of its own.
struct MysqlCanceller {
    opts: Opts,
    connection_id: u32,
}

impl Canceller for MysqlCanceller {
    fn cancel(&self) -> Result<()> {
        let fail = |error: mysql::Error| {
            let message = message(&error);
            // Vitess refuses `KILL` unless its vtgate allows it.
            if message.contains("VT07001") {
                return Error::Connection(
                    "This Vitess server doesn't allow KILL, so the query can't be stopped \
                     from Kagi: wait for it, or close the connection."
                        .into(),
                );
            }
            Error::Connection(format!("Could not cancel the query: {message}"))
        };
        let mut conn = Conn::new(self.opts.clone()).map_err(fail)?;
        conn.query_drop(format!("KILL QUERY {}", self.connection_id))
            .map_err(fail)
    }
}

impl Session for MysqlSession {
    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        if self.server.has_read_only() {
            let sql = if read_only {
                "SET SESSION TRANSACTION READ ONLY"
            } else {
                "SET SESSION TRANSACTION READ WRITE"
            };
            self.execute(&QueryRequest::quiet(sql))?;
        }
        self.read_only = read_only;
        Ok(())
    }
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(MysqlCanceller {
            opts: self.opts.clone(),
            connection_id: self.conn.connection_id(),
        })
    }

    fn catalog(&mut self) -> Result<Catalog> {
        catalog::read(&mut self.conn, self.database.as_deref(), self.server)
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        catalog::structure(&mut self.conn, self.server, namespace, table)
    }

    fn foreign_keys(&mut self, namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        if !self.server.has_foreign_keys() {
            return Ok(Some(Vec::new()));
        }
        let keys = catalog::keys(&mut self.conn, Binding::of(self.server), namespace, None)?;
        Ok(Some(SchemaKey::in_namespace(namespace, keys)))
    }

    fn server_version(&mut self) -> Option<String> {
        self.conn.query_first("SELECT VERSION()").ok().flatten()
    }

    fn definition(&mut self, object: &DbObject) -> Result<String> {
        catalog::definition(&mut self.conn, self.server, object)
    }

    /**
     * Vitess's process list is its tablet's own connections, not the
     * clients': none is offered.
     */
    fn activity(&mut self) -> Result<Option<Vec<Activity>>> {
        if self.server == Server::Vitess {
            return Ok(None);
        }
        activity::read(&mut self.conn).map(Some)
    }

    fn kill(&mut self, id: &str, kill: Kill) -> Result<()> {
        activity::kill(&mut self.conn, id, kill)
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        /*
         * The server stops at the limit when the statement still works
         * wrapped (preparing checks, running nothing); else it runs as written.
         * Doris can't prepare it: `EXPLAIN` plans it without running too.
         */
        let doris = self.server == Server::Doris;
        let limited = request
            .row_limit
            .and_then(|limit| limited_query(&request.text, limit))
            .filter(|sql| {
                if doris {
                    self.conn.query_drop(format!("EXPLAIN {sql}")).is_ok()
                } else {
                    self.conn.prep(sql).is_ok()
                }
            });
        let sql = limited.as_deref().unwrap_or(&request.text);
        // Inside one already open, a read-only one would commit it first.
        let guard = self.read_only && self.server == Server::Vitess && !self.transaction.is_open();
        let result = if guard {
            // Nothing it runs can write: what it changed is rolled back too.
            self.conn
                .query_drop("START TRANSACTION READ ONLY")
                .map_err(query_error)?;
            let result = read_text(&mut self.conn, sql, request.row_limit);
            self.conn.query_drop("ROLLBACK").map_err(query_error)?;
            result
        } else {
            read_text(&mut self.conn, sql, request.row_limit)
        };
        self.transaction.ran(&request.text, false, result.is_ok());
        result
    }

    fn database_type(&self) -> Option<&'static str> {
        match self.server {
            Server::Vitess => Some(kagi_core::VITESS),
            Server::Singlestore => Some(kagi_core::SINGLESTORE),
            Server::Doris => Some(kagi_core::DORIS),
            Server::Mysql | Server::Mariadb => None,
        }
    }

    /**
     * Without savepoints (`SingleStore`, Doris), after a failed save
     * rolled it back; elsewhere only the statements run tell.
     */
    fn in_transaction(&self) -> Option<bool> {
        (!self.server.has_savepoints()).then(|| self.transaction.is_open())
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let (sql, params) = request.select_sql(Dialect::Mysql).map_err(Error::Query)?;
        read_binary(
            &mut self.conn,
            Binding::of(self.server),
            &sql,
            text_params(params),
            Some(request.limit),
        )
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let (sql, params) = request.count_sql(Dialect::Mysql).map_err(Error::Query)?;
        let count: Option<u64> = Binding::of(self.server)
            .first(&mut self.conn, &sql, text_params(params))
            .map_err(query_error)?;
        Ok(count.unwrap_or_default())
    }

    /**
     * The edits commit their own transaction (`START TRANSACTION` commits
     * one already open: that one takes them through
     * [`Session::apply_in_transaction`]). Doris keeps statements in one
     * only after `BEGIN`: after `START TRANSACTION` it commits each.
     */
    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let begin = if self.server == Server::Doris {
            "BEGIN"
        } else {
            "START TRANSACTION"
        };
        self.conn.query_drop(begin).map_err(query_error)?;
        // A failed COMMIT is rolled back too, so nothing stays open.
        let saved =
            write_changes(&mut self.conn, self.server, target, changes).and_then(|written| {
                self.conn.query_drop("COMMIT").map_err(query_error)?;
                Ok(written)
            });
        saved.map_err(|error| {
            let undo = self.conn.query_drop("ROLLBACK").map_err(query_error);
            crate::undone(error, undo)
        })
    }

    fn apply_in_transaction(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        if !self.server.has_savepoints() {
            return write_changes(&mut self.conn, self.server, target, changes).map_err(|error| {
                let undo = self.conn.query_drop("ROLLBACK").map_err(query_error);
                self.transaction.ran("ROLLBACK", false, undo.is_ok());
                match undo {
                    // Only a server of a type of its own has no savepoints.
                    Ok(()) => crate::rolled_back(&error, self.database_type().unwrap_or("MySQL")),
                    Err(undo) => crate::undone(error, Err(undo)),
                }
            });
        }
        self.conn
            .query_drop("SAVEPOINT kagi_apply")
            .map_err(query_error)?;
        match write_changes(&mut self.conn, self.server, target, changes) {
            Ok(written) => {
                self.conn
                    .query_drop("RELEASE SAVEPOINT kagi_apply")
                    .map_err(query_error)?;
                Ok(written)
            }
            Err(error) => {
                let undo = self
                    .conn
                    .query_drop("ROLLBACK TO SAVEPOINT kagi_apply")
                    .and_then(|()| self.conn.query_drop("RELEASE SAVEPOINT kagi_apply"))
                    .map_err(query_error);
                Err(crate::undone(error, undo))
            }
        }
    }
}

/**
 * Writes `changes`, values bound as text the server converts to each
 * column's type; the rows written.
 */
fn write_changes(
    conn: &mut impl Queryable,
    server: Server,
    target: &EditTarget,
    changes: &[RowChange],
) -> Result<u64> {
    let binding = Binding::of(server);
    // Doris refuses `VALUES` in a transaction beside updates and deletes.
    let form = if server == Server::Doris {
        InsertForm::Select
    } else {
        InsertForm::Values
    };
    let mut written = 0;
    for change in changes {
        let (sql, params) = change.sql_with(target, Dialect::Mysql, form, |_, _| "?".into());
        let params = params
            .into_iter()
            .map(|cv| {
                cv.value
                    .map_or(MyValue::NULL, |text| MyValue::Bytes(text.into_bytes()))
            })
            .collect();
        let rows = binding.affected(conn, &sql, params).map_err(query_error)?;
        if change.targets_one_row() && rows != 1 {
            return Err(stale_row(rows));
        }
        written += rows;
    }
    Ok(written)
}

/// Runs `sql` unprepared (any statement) and keeps up to `row_limit` rows of its first result.
fn read_text(conn: &mut Conn, sql: &str, row_limit: Option<usize>) -> Result<ResultSet> {
    let mut result = conn.query_iter(sql).map_err(query_error)?;
    let kinds: Vec<Kind> = result.columns().as_ref().iter().map(Kind::of).collect();
    let mut set = ResultSet {
        columns: headers(result.columns().as_ref()),
        ..ResultSet::default()
    };
    if kinds.is_empty() {
        set.rows_affected = Some(result.affected_rows());
        return Ok(set);
    }
    for row in result.by_ref() {
        let row = row.map_err(query_error)?;
        push_row(&mut set, row, &kinds, row_limit);
    }
    Ok(set)
}

/// Runs `sql` with `params` as `binding` says and keeps up to `row_limit` rows.
fn read_binary(
    conn: &mut Conn,
    binding: Binding,
    sql: &str,
    params: Vec<MyValue>,
    row_limit: Option<usize>,
) -> Result<ResultSet> {
    if binding == Binding::Inline {
        return read_text(conn, &inline(sql, &params), row_limit);
    }
    let mut result = conn
        .exec_iter(sql, bind::positional(params))
        .map_err(query_error)?;
    let kinds: Vec<Kind> = result.columns().as_ref().iter().map(Kind::of).collect();
    let mut set = ResultSet {
        columns: headers(result.columns().as_ref()),
        ..ResultSet::default()
    };
    for row in result.by_ref() {
        let row = row.map_err(query_error)?;
        push_row(&mut set, row, &kinds, row_limit);
    }
    Ok(set)
}

/**
 * Adds `row`, or marks `set` cut at `row_limit`; the rest is still read, as
 * the protocol has no way to stop.
 */
fn push_row(set: &mut ResultSet, row: mysql::Row, kinds: &[Kind], row_limit: Option<usize>) {
    if row_limit.is_some_and(|limit| set.rows.len() >= limit) {
        set.truncated = true;
        return;
    }
    let cells = row
        .unwrap()
        .into_iter()
        .zip(kinds)
        .map(|(value, kind)| decode(value, *kind))
        .collect();
    set.rows.push(cells);
}

fn headers(columns: &[mysql::Column]) -> Vec<Column> {
    columns
        .iter()
        .map(|column| Column {
            name: column.name_str().into_owned(),
            data_type: Some(type_name(Kind::of(column)).to_owned()),
        })
        .collect()
}

fn text_params(params: Vec<String>) -> Vec<MyValue> {
    params.into_iter().map(MyValue::from).collect()
}

/// The message prefixed with where it tried; no message contains the password.
fn connection_error(profile: &ConnectionProfile, error: &mysql::Error) -> Error {
    Error::Connection(format!("{}: {}", profile.address(), message(error)))
}

/// The server's message for a failed statement, or the client's.
pub(crate) fn query_error(error: mysql::Error) -> Error {
    if is_lost(&error) {
        return Error::lost(message(&error));
    }
    Error::Query(message(&error))
}

/**
 * The server's codes for a connection it ended (killed, idle too long), and
 * the client's for a server that went away.
 */
const LOST_CODES: [u16; 4] = [1927, 4031, 2006, 2013];

fn is_lost(error: &mysql::Error) -> bool {
    match error {
        mysql::Error::IoError(_)
        | mysql::Error::CodecError(_)
        | mysql::Error::DriverError(
            mysql::DriverError::PacketOutOfSync | mysql::DriverError::CouldNotConnect(_),
        ) => true,
        mysql::Error::MySqlError(server) => LOST_CODES.contains(&server.code),
        _ => false,
    }
}

/// What went wrong, worded by the server when it said, else by the client.
fn message(error: &mysql::Error) -> String {
    match error {
        mysql::Error::MySqlError(server) if server.code == QUERY_INTERRUPTED => {
            "The query was cancelled".into()
        }
        mysql::Error::MySqlError(server) => doris_detail(&server.message).to_owned(),
        mysql::Error::DriverError(mysql::DriverError::TlsNotSupported) => {
            "The server doesn't offer TLS (SSL); connect with prefer or disable".into()
        }
        other => other.to_string(),
    }
}

/// A Doris message without the `errCode = 2, detailMessage = ` it starts with.
fn doris_detail(message: &str) -> &str {
    match message.split_once("detailMessage = ") {
        Some((code, detail)) if code.starts_with("errCode = ") => detail.trim(),
        _ => message,
    }
}

#[cfg(test)]
mod doris_tests;
#[cfg(test)]
mod singlestore_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod vitess_tests;
