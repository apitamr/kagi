/*!
 * Redis driver, on the `redis` crate's blocking client. Valkey and other
 * servers speaking Redis's protocol work the same.
 *
 * Redis has no opportunistic TLS: disable and prefer connect plainly. Require
 * accepts any certificate; through an SSH tunnel the name checked is the
 * tunnel's, so use require there.
 *
 * The integration tests need a server and are ignored by default:
 *
 * ```sh
 * docker run -d --rm --name kagi-redis -p 63790:6379 redis:7
 * KAGI_TEST_REDIS=redis://127.0.0.1:63790 cargo test -p kagi-drivers redis -- --ignored
 * ```
 *
 * Valkey runs the same tests: `valkey/valkey:8` in place of `redis:7`.
 */

mod activity;
mod command;
mod items;
mod keys;
mod shared;

use std::{sync::Arc, time::Duration};

use kagi_core::{
    Activity, BrowseRequest, Canceller, Catalog, ConnectionProfile, Databases, Driver, EditTarget,
    Engine, Error, ForeignKeyDef, Kill, Namespace, QueryRequest, Result, ResultSet, RowChange,
    Session, TableStructure, TlsMode, TlsOptions,
};
use redis::{
    Client, ConnectionAddr, IntoConnectionInfo as _, ProtocolVersion, RedisConnectionInfo,
    TlsCertificates, cmd,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Connects to Redis servers.
pub struct RedisDriver;

impl Driver for RedisDriver {
    fn engine(&self) -> Engine {
        Engine::Redis
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        crate::rustls_ready();
        let db = database_index(profile.database.as_deref())?;
        let (host, port) = match profile.via {
            Some(via) => (via.ip().to_string(), via.port()),
            None => (
                profile.host.clone(),
                profile.effective_port().unwrap_or(6379),
            ),
        };
        let addr = match profile.tls.mode {
            TlsMode::Disable | TlsMode::Prefer => ConnectionAddr::Tcp(host, port),
            mode => ConnectionAddr::TcpTls {
                host,
                port,
                insecure: mode == TlsMode::Require,
                tls_params: None,
            },
        };
        let certificates = certificates(&profile.tls)?;
        let open = |protocol: ProtocolVersion| -> redis::RedisResult<(Client, redis::Connection)> {
            let mut settings = RedisConnectionInfo::default()
                .set_db(db)
                .set_protocol(protocol);
            if let Some(user) = &profile.username {
                settings = settings.set_username(user);
            }
            if let Some(password) = password {
                settings = settings.set_password(password);
            }
            let info = addr
                .clone()
                .into_connection_info()?
                .set_redis_settings(settings);
            let client = match &certificates {
                Some(certificates) => Client::build_with_tls(info, certificates.clone())?,
                None => Client::open(info)?,
            };
            let conn = client.get_connection_with_timeout(CONNECT_TIMEOUT)?;
            Ok((client, conn))
        };
        // RESP3 where the server has it; older servers don't know HELLO.
        let (client, mut conn) = match open(ProtocolVersion::RESP3) {
            Err(error) if error.to_string().contains("HELLO") => open(ProtocolVersion::RESP2),
            other => other,
        }
        .map_err(|error| connection_error(profile, &error))?;
        let id: i64 = cmd("CLIENT")
            .arg("ID")
            .query(&mut conn)
            .map_err(|error| connection_error(profile, &error))?;
        Ok(Box::new(RedisSession {
            conn,
            client,
            id,
            db,
        }))
    }
}

/// Blank is 0; `db3` reads as 3, as the sidebar lists them.
fn database_index(database: Option<&str>) -> Result<i64> {
    let text = database.unwrap_or_default().trim();
    let digits = text.strip_prefix("db").unwrap_or(text);
    if digits.is_empty() {
        return Ok(0);
    }
    digits
        .parse::<i64>()
        .ok()
        .filter(|n| *n >= 0)
        .ok_or_else(|| {
            Error::Connection(format!("The database is an index (0, 1, 2…), not {text}"))
        })
}

fn certificates(options: &TlsOptions) -> Result<Option<TlsCertificates>> {
    let read = |path: &str, what: &str| {
        let file = crate::home_path(path);
        std::fs::read(&file).map_err(|error| {
            Error::Connection(format!("Could not read the {what} {path}: {error}"))
        })
    };
    let root_cert = options
        .ca_file
        .as_deref()
        .map(|path| read(path, "CA certificate"))
        .transpose()?;
    let client_tls = match (&options.client_cert, &options.client_key) {
        (Some(cert), Some(key)) => Some(redis::ClientTlsConfig {
            client_cert: read(cert, "client certificate")?,
            client_key: read(key, "client key")?,
        }),
        _ => None,
    };
    Ok(
        (root_cert.is_some() || client_tls.is_some()).then_some(TlsCertificates {
            client_tls,
            root_cert,
        }),
    )
}

/// An open connection.
pub struct RedisSession {
    conn: redis::Connection,
    /// Opens another connection to stop this one's blocked command.
    client: Client,
    id: i64,
    db: i64,
}

struct RedisCanceller {
    client: Client,
    id: i64,
}

impl Canceller for RedisCanceller {
    fn cancel(&self) -> Result<()> {
        let fail = |error: redis::RedisError| {
            Error::Connection(format!("Could not cancel the command: {error}"))
        };
        let mut conn = self
            .client
            .get_connection_with_timeout(CONNECT_TIMEOUT)
            .map_err(fail)?;
        cmd("CLIENT")
            .arg("UNBLOCK")
            .arg(self.id)
            .arg("ERROR")
            .exec(&mut conn)
            .map_err(fail)
    }
}

impl Session for RedisSession {
    fn activity(&mut self) -> Result<Option<Vec<Activity>>> {
        let list: String = redis::cmd("CLIENT")
            .arg("LIST")
            .query(&mut self.conn)
            .map_err(redis_error)?;
        Ok(Some(activity::parse(&list, self.id)))
    }

    fn kill(&mut self, id: &str, kill: Kill) -> Result<()> {
        // Both answer how many clients they stopped.
        let stopped: i64 = activity::kill_command(id, kill)?
            .query(&mut self.conn)
            .map_err(redis_error)?;
        if stopped > 0 {
            return Ok(());
        }
        Err(Error::Query(match kill {
            Kill::Query => "Nothing was stopped: Redis stops only a blocked command.".into(),
            Kill::Session => "Nothing was stopped: that client is gone.".into(),
        }))
    }

    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(RedisCanceller {
            client: self.client.clone(),
            id: self.id,
        })
    }

    fn catalog(&mut self) -> Result<Catalog> {
        Ok(Catalog {
            namespaces: vec![Namespace {
                name: format!("db{}", self.db),
                tables: vec![keys::table(), items::table()],
                ..Namespace::default()
            }],
            ..Catalog::default()
        })
    }

    fn structure(&mut self, _namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        Ok(match Table::named(table)? {
            // A key's name opens its items.
            Table::Keys => TableStructure::virtual_table(
                keys::table(),
                vec![ForeignKeyDef::link("key_items", "key", items::TABLE, "key")],
            ),
            Table::Items => TableStructure::virtual_table(items::table(), Vec::new()),
        })
    }

    fn server_version(&mut self) -> Option<String> {
        let info: String = cmd("INFO").arg("server").query(&mut self.conn).ok()?;
        info.lines()
            .find_map(|line| line.strip_prefix("redis_version:"))
            .map(|version| version.trim().to_owned())
    }

    fn databases(&mut self) -> Result<Option<Databases>> {
        // Not every server lets one read its configuration.
        let count = cmd("CONFIG")
            .arg("GET")
            .arg("databases")
            .query::<redis::Value>(&mut self.conn)
            .ok()
            .and_then(|reply| match command::json(reply) {
                serde_json::Value::Object(map) => map.get("databases")?.as_str()?.parse().ok(),
                serde_json::Value::Array(items) => items.get(1)?.as_str()?.parse().ok(),
                _ => None,
            })
            .unwrap_or(16_i64);
        Ok(Some(Databases {
            current: format!("db{}", self.db),
            names: (0..count).map(|n| format!("db{n}")).collect(),
        }))
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        let mut last = None;
        for line in kagi_core::command_line::lines(&request.text) {
            let words = kagi_core::command_line::words(line)?;
            let Some((name, args)) = words.split_first() else {
                continue;
            };
            let mut command = redis::Cmd::new();
            command.arg(name).arg(args);
            let reply: redis::Value = command.query(&mut self.conn).map_err(redis_error)?;
            last = Some(paired(name, args, reply));
        }
        let reply = last.ok_or_else(|| Error::Query("Type a command, e.g. KEYS *".into()))?;
        command::result(reply, request.row_limit)
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        match Table::named(&request.table.name)? {
            Table::Keys => keys::browse(&mut self.conn, request),
            Table::Items => items::browse(&mut self.conn, request),
        }
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        match Table::named(&request.table.name)? {
            Table::Keys => keys::count(&mut self.conn, request),
            Table::Items => items::count(&mut self.conn, request),
        }
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        match Table::named(&target.table)? {
            Table::Keys => keys::apply(&mut self.conn, changes),
            Table::Items => items::apply(&mut self.conn, changes),
        }
    }
}

/**
 * `reply` as a map where the server sent field-value pairs flat (RESP2:
 * `HGETALL`, `CONFIG GET`).
 */
fn paired(name: &[u8], args: &[Vec<u8>], reply: redis::Value) -> redis::Value {
    let upper = |word: &[u8]| String::from_utf8_lossy(word).to_ascii_uppercase();
    let pairs = match upper(name).as_str() {
        "HGETALL" => true,
        "CONFIG" => args.first().is_some_and(|sub| upper(sub) == "GET"),
        _ => false,
    };
    match reply {
        redis::Value::Array(flat) if pairs => shared::pairs(flat),
        other => other,
    }
}

enum Table {
    Keys,
    Items,
}

impl Table {
    fn named(name: &str) -> Result<Self> {
        match name {
            keys::TABLE => Ok(Self::Keys),
            items::TABLE => Ok(Self::Items),
            other => Err(Error::Query(format!("{other} is neither keys nor items"))),
        }
    }
}

/// The password never appears.
fn connection_error(profile: &ConnectionProfile, error: &redis::RedisError) -> Error {
    Error::Connection(format!("{}: {error}", profile.address()))
}

/// The server's message for a failed command, or the client's.
pub(crate) fn redis_error(error: redis::RedisError) -> Error {
    // A slow reply that timed out leaves the connection up.
    let lost = !error.is_timeout()
        && (error.is_connection_dropped() || error.is_io_error() || error.is_connection_refusal());
    if lost {
        return Error::lost(&error);
    }
    Error::Query(error.to_string())
}

#[cfg(test)]
mod tests;
