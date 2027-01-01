//! Database drivers for kagi, each engine in its own module behind a cargo feature of the same name.

use std::{ffi::OsStr, net::SocketAddr, path::PathBuf, process::Command};

use kagi_core::{ConnectionProfile, Driver, Engine, Error, Result, Session};

pub use crate::programs::snap;
use crate::programs::ssh;
pub use crate::programs::{
    ssh::{Target, Tunnel, TunneledSession},
    tools::{run_task, run_tool, use_downloaded_tools},
};

#[cfg(feature = "clickhouse")]
mod clickhouse;
#[cfg(feature = "duckdb")]
mod duckdb;
#[cfg(feature = "elastic")]
mod elastic;
#[cfg(feature = "kafka")]
mod kafka;
#[cfg(feature = "mongo")]
mod mongo;
#[cfg(feature = "mqtt")]
mod mqtt;
#[cfg(feature = "mysql")]
mod mysql;
#[cfg(feature = "nats")]
mod nats;
mod net;
#[cfg(feature = "postgres")]
mod postgres;
mod programs;
#[cfg(feature = "rabbitmq")]
mod rabbitmq;
#[cfg(feature = "redis")]
mod redis;
#[cfg(feature = "s3")]
mod s3;
mod shared;
#[cfg(feature = "sqlite")]
mod sqlite;
#[cfg(feature = "sqlserver")]
mod sqlserver;
#[cfg(feature = "trino")]
mod trino;
#[cfg(feature = "turso")]
mod turso;

/**
 * A [`Command`] for a program run out of sight; on Windows without the console window a GUI
 * app's child would open.
 */
#[cfg(windows)]
#[must_use]
pub fn background_command(program: impl AsRef<OsStr>) -> Command {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// A [`Command`] for a program the app runs out of sight (ssh, the dump tools, the installer).
#[cfg(not(windows))]
#[must_use]
pub fn background_command(program: impl AsRef<OsStr>) -> Command {
    Command::new(program)
}

/**
 * Makes ring the process's TLS provider, once: SQL Server's client brings aws-lc in too, and with
 * two providers rustls picks neither.
 */
#[cfg(any(
    feature = "mysql",
    feature = "redis",
    feature = "mongo",
    feature = "clickhouse",
    feature = "sqlserver",
    feature = "s3",
    feature = "turso",
    feature = "trino",
    feature = "mqtt",
    feature = "nats",
    feature = "rabbitmq",
    feature = "kafka",
    feature = "elastic"
))]
fn rustls_ready() {
    static READY: std::sync::Once = std::sync::Once::new();
    READY.call_once(|| {
        // Another one installed first is as good: ignored.
        #[expect(
            deprecated,
            reason = "ring has no post-quantum key exchange; every client here is on it"
        )]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[cfg(any(
    feature = "s3",
    feature = "mqtt",
    feature = "nats",
    feature = "rabbitmq"
))]
struct FlagStop(std::sync::Arc<std::sync::atomic::AtomicBool>);

#[cfg(any(
    feature = "s3",
    feature = "mqtt",
    feature = "nats",
    feature = "rabbitmq"
))]
impl kagi_core::Canceller for FlagStop {
    fn cancel(&self) -> Result<()> {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

/// Whether this build has `engine`'s driver: its cargo feature is on.
#[must_use]
pub const fn has_driver(engine: Engine) -> bool {
    match engine {
        Engine::Postgres => cfg!(feature = "postgres"),
        Engine::Mysql | Engine::Mariadb => cfg!(feature = "mysql"),
        Engine::Sqlite => cfg!(feature = "sqlite"),
        Engine::Duckdb => cfg!(feature = "duckdb"),
        Engine::Redis => cfg!(feature = "redis"),
        Engine::Mongo => cfg!(feature = "mongo"),
        Engine::Clickhouse => cfg!(feature = "clickhouse"),
        Engine::Sqlserver => cfg!(feature = "sqlserver"),
        Engine::S3 => cfg!(feature = "s3"),
        Engine::Turso => cfg!(feature = "turso"),
        Engine::Trino => cfg!(feature = "trino"),
        Engine::Mqtt => cfg!(feature = "mqtt"),
        Engine::Nats => cfg!(feature = "nats"),
        Engine::Rabbitmq => cfg!(feature = "rabbitmq"),
        Engine::Kafka => cfg!(feature = "kafka"),
        Engine::Elastic => cfg!(feature = "elastic"),
    }
}

/// The driver for `engine`, or `None` if its feature is not compiled in.
#[must_use]
pub fn driver_for(engine: Engine) -> Option<Box<dyn Driver>> {
    match engine {
        #[cfg(feature = "postgres")]
        Engine::Postgres => Some(Box::new(postgres::PostgresDriver)),
        #[cfg(feature = "mysql")]
        Engine::Mysql | Engine::Mariadb => Some(Box::new(mysql::MysqlDriver(engine))),
        #[cfg(feature = "sqlite")]
        Engine::Sqlite => Some(Box::new(sqlite::SqliteDriver)),
        #[cfg(feature = "duckdb")]
        Engine::Duckdb => Some(Box::new(duckdb::DuckdbDriver)),
        #[cfg(feature = "redis")]
        Engine::Redis => Some(Box::new(redis::RedisDriver)),
        #[cfg(feature = "mongo")]
        Engine::Mongo => Some(Box::new(mongo::MongoDriver)),
        #[cfg(feature = "clickhouse")]
        Engine::Clickhouse => Some(Box::new(clickhouse::ClickhouseDriver)),
        #[cfg(feature = "sqlserver")]
        Engine::Sqlserver => Some(Box::new(sqlserver::SqlserverDriver)),
        #[cfg(feature = "s3")]
        Engine::S3 => Some(Box::new(s3::S3Driver)),
        #[cfg(feature = "turso")]
        Engine::Turso => Some(Box::new(turso::TursoDriver)),
        #[cfg(feature = "trino")]
        Engine::Trino => Some(Box::new(trino::TrinoDriver)),
        #[cfg(feature = "mqtt")]
        Engine::Mqtt => Some(Box::new(mqtt::MqttDriver)),
        #[cfg(feature = "nats")]
        Engine::Nats => Some(Box::new(nats::NatsDriver)),
        #[cfg(feature = "rabbitmq")]
        Engine::Rabbitmq => Some(Box::new(rabbitmq::RabbitmqDriver)),
        #[cfg(feature = "kafka")]
        Engine::Kafka => Some(Box::new(kafka::KafkaDriver)),
        #[cfg(feature = "elastic")]
        Engine::Elastic => Some(Box::new(elastic::ElasticDriver)),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

/**
 * Connects with `profile`, through its SSH tunnel when it has one.
 *
 * # Errors
 * [`Error::Unsupported`] without a driver for the engine; else the driver's or the tunnel's error.
 */
pub fn connect(profile: &ConnectionProfile, password: Option<&str>) -> Result<Box<dyn Session>> {
    connect_secrets(profile, password, None)
}

/**
 * [`connect`], with a second secret where the engine takes one ([`Driver::connect_secrets`]).
 *
 * # Errors
 * As [`connect`].
 */
pub fn connect_secrets(
    profile: &ConnectionProfile,
    password: Option<&str>,
    registry_secret: Option<&str>,
) -> Result<Box<dyn Session>> {
    connect_telling(profile, password, registry_secret, || {})
}

/**
 * [`connect_secrets`], calling `tunnel_up` once the SSH tunnel forwards, before the server is
 * dialled through it; never called without a tunnel.
 *
 * # Errors
 * As [`connect`].
 */
pub fn connect_telling(
    profile: &ConnectionProfile,
    password: Option<&str>,
    registry_secret: Option<&str>,
    tunnel_up: impl FnOnce(),
) -> Result<Box<dyn Session>> {
    connect_with(ssh::SSH, profile, password, registry_secret, tunnel_up)
}

fn connect_with(
    program: &str,
    profile: &ConnectionProfile,
    password: Option<&str>,
    registry_secret: Option<&str>,
    tunnel_up: impl FnOnce(),
) -> Result<Box<dyn Session>> {
    let driver = driver_for(profile.engine).ok_or(Error::Unsupported(profile.engine))?;
    // A file has no port to tunnel to: the server's own sqlite3 opens it.
    #[cfg(feature = "sqlite")]
    if let Some(server) = profile.file_server() {
        return Ok(Box::new(sqlite::RemoteSqlite::connect(
            program,
            server,
            &profile.host,
        )?));
    }
    let Some(ssh) = profile
        .ssh
        .as_ref()
        .filter(|_| !profile.engine.is_file_based())
    else {
        return driver.connect_secrets(profile, password, registry_secret);
    };
    let target = if let Some(socket) = profile.socket() {
        Target::Socket(socket.file())
    } else if profile.engine == Engine::Kafka {
        // Its brokers are wherever its metadata says, so each is named to a SOCKS proxy.
        Target::Socks
    } else if profile.engine == Engine::S3 {
        // Its host is an endpoint's URL, its port in it.
        let (host, port) = kagi_core::endpoint_address(&profile.host)
            .map_err(|why| Error::Connection(why.into()))?;
        Target::Tcp(host, port)
    } else {
        Target::Tcp(
            profile.host.clone(),
            profile.effective_port().ok_or_else(|| {
                Error::Connection("A seed list (mongodb+srv) can't go through an SSH tunnel".into())
            })?,
        )
    };
    let tunnel = Tunnel::open_with(program, ssh, &target, ssh::READY_WITHIN)?;
    tunnel_up();
    // The driver dials the tunnel's end; `host` stays, for TLS to check.
    let through = ConnectionProfile {
        via: Some(SocketAddr::from(([127, 0, 0, 1], tunnel.local_port()))),
        ssh: None,
        ..profile.clone()
    };
    let inner = driver
        .connect_secrets(&through, password, registry_secret)
        .map_err(|error| match error {
            Error::Connection(message) => {
                Error::Connection(format!("{message} (through SSH via {})", ssh.host))
            }
            other => other,
        })?;
    Ok(Box::new(TunneledSession::new(inner, tunnel)))
}

/**
 * When undoing to the savepoint failed too, earlier changes may still be in the transaction, so
 * the error says to roll it back.
 */
#[cfg(any(feature = "postgres", feature = "mysql", feature = "sqlserver"))]
fn undone(error: Error, undo: Result<()>) -> Error {
    match (error, undo) {
        (Error::Query(message), Err(undo)) => Error::Query(format!(
            "{message} Undoing the changes failed too ({undo}), so roll the transaction back."
        )),
        (error, _) => error,
    }
}

#[cfg(any(feature = "duckdb", feature = "mysql"))]
fn rolled_back(error: &Error, engine: &str) -> Error {
    Error::Query(format!(
        "{error} {engine} can't undo only these changes, so the open transaction was rolled back."
    ))
}

fn home_path(path: &str) -> PathBuf {
    expand_home(path, dirs::home_dir())
}

fn expand_home(path: &str, home: Option<PathBuf>) -> PathBuf {
    match (path.strip_prefix('~'), home) {
        (Some(""), Some(home)) => home,
        (Some(rest), Some(home)) if rest.starts_with(std::path::is_separator) => {
            home.join(&rest[1..])
        }
        _ => PathBuf::from(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_expansion() {
        let home = Some(PathBuf::from("/Users/me"));
        assert_eq!(
            expand_home("~/a.db", home.clone()),
            PathBuf::from("/Users/me/a.db")
        );
        assert_eq!(expand_home("~", home.clone()), PathBuf::from("/Users/me"));
        assert_eq!(
            expand_home("/abs/a.db", home.clone()),
            PathBuf::from("/abs/a.db")
        );
        assert_eq!(
            expand_home("~other/a.db", home),
            PathBuf::from("~other/a.db")
        );
        assert_eq!(expand_home("~/a.db", None), PathBuf::from("~/a.db"));
    }

    #[test]
    fn every_compiled_engine_has_a_driver() {
        for engine in Engine::ALL {
            let driver = driver_for(engine).expect("default features include every engine");
            assert_eq!(driver.engine(), engine);
        }
    }
}
