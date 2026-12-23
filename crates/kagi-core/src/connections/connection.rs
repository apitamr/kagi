use std::{fmt::Write as _, net::SocketAddr};

use serde::{Deserialize, Serialize};

use crate::{CommitMode, DatabaseType, Error, ObjectStore, Result, database_type_of, service_of};

/// Stable identifier of a saved connection.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ConnectionId(pub String);

impl ConnectionId {
    /// The id its session on another `database` of the same server keeps tabs and history under.
    #[must_use]
    pub fn on_database(&self, database: &str) -> Self {
        Self(format!("{}@{database}", self.0))
    }

    /// The id a session's tabs and history are kept under: its own, or [`Self::on_database`]'s for `database`.
    #[must_use]
    pub fn kept_as(&self, database: Option<&str>) -> Self {
        database.map_or_else(|| self.clone(), |database| self.on_database(database))
    }
}

/// The database engines kagi is designed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    /// PostgreSQL.
    Postgres,
    /// SQLite (a local file).
    Sqlite,
    /// Redis.
    Redis,
    /// MongoDB.
    Mongo,
    /// MySQL.
    Mysql,
    /// MariaDB: MySQL's fork, spoken by the same driver.
    Mariadb,
    /// DuckDB (a local file).
    Duckdb,
    /// ClickHouse, over its HTTP interface.
    Clickhouse,
    /// Microsoft SQL Server (and Azure SQL), over TDS.
    Sqlserver,
    /// S3-compatible object storage (Amazon S3, Cloudflare R2, `MinIO`); `host` is the endpoint's URL.
    S3,
    /// Turso and other libSQL servers: SQLite over HTTP, the password its auth token.
    Turso,
    /// Trino, and Presto, which speaks the same HTTP protocol.
    Trino,
    /// An MQTT broker (3.1.1 or 5.0).
    Mqtt,
    /// A NATS server: core subjects and `JetStream`.
    Nats,
    /// A RabbitMQ server through its management HTTP API.
    Rabbitmq,
    /// A Kafka cluster (and Redpanda, which speaks its protocol).
    Kafka,
    /// Elasticsearch, and `OpenSearch`, which grew from it.
    Elastic,
}

impl Engine {
    /// Every engine, in the order the UI lists them.
    pub const ALL: [Self; 17] = [
        Self::Postgres,
        Self::Mysql,
        Self::Mariadb,
        Self::Sqlserver,
        Self::Clickhouse,
        Self::Trino,
        Self::Sqlite,
        Self::Duckdb,
        Self::Turso,
        Self::Redis,
        Self::Mongo,
        Self::Elastic,
        Self::Mqtt,
        Self::Nats,
        Self::Rabbitmq,
        Self::Kafka,
        Self::S3,
    ];

    /// Human-readable name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::Sqlite => "SQLite",
            Self::Redis => "Redis",
            Self::Mongo => "MongoDB",
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
            Self::Duckdb => "DuckDB",
            Self::Clickhouse => "ClickHouse",
            Self::Sqlserver => "SQL Server",
            Self::S3 => "S3",
            Self::Turso => "Turso",
            Self::Trino => "Trino",
            Self::Mqtt => "MQTT",
            Self::Nats => "NATS",
            Self::Rabbitmq => "RabbitMQ",
            Self::Kafka => "Kafka",
            Self::Elastic => "Elasticsearch",
        }
    }

    /// The default port; `None` for file-based engines and object storage.
    #[must_use]
    pub const fn default_port(self) -> Option<u16> {
        match self {
            Self::Postgres => Some(5432),
            // Object storage's endpoint URL brings its port, or its scheme's.
            Self::Sqlite | Self::Duckdb | Self::S3 => None,
            Self::Redis => Some(6379),
            Self::Mongo => Some(27017),
            Self::Mysql | Self::Mariadb => Some(3306),
            Self::Clickhouse => Some(8123),
            Self::Sqlserver => Some(1433),
            // HTTPS's (a local libSQL server without TLS listens on 8080).
            Self::Turso => Some(443),
            Self::Trino => Some(8080),
            Self::Mqtt => Some(1883),
            Self::Nats => Some(4222),
            Self::Rabbitmq => Some(15672),
            Self::Kafka => Some(9092),
            Self::Elastic => Some(9200),
        }
    }

    /// The user a fresh server of the engine starts with.
    #[must_use]
    pub const fn default_user(self) -> Option<&'static str> {
        match self {
            Self::Postgres => Some("postgres"),
            Self::Mysql | Self::Mariadb => Some("root"),
            Self::Sqlserver => Some("sa"),
            // Any name does where the server checks no password.
            Self::Trino => Some("trino"),
            // A fresh server's, which signs in from its own host only.
            Self::Rabbitmq => Some("guest"),
            Self::Sqlite
            | Self::Duckdb
            | Self::Redis
            | Self::Mongo
            | Self::Clickhouse
            | Self::S3
            | Self::Turso
            | Self::Mqtt
            | Self::Nats
            | Self::Kafka
            | Self::Elastic => None,
        }
    }

    /// Whether a connection needs a user name (Redis and MongoDB allow anonymous access).
    #[must_use]
    pub const fn requires_user(self) -> bool {
        matches!(
            self,
            Self::Postgres
                | Self::Mysql
                | Self::Mariadb
                | Self::Sqlserver
                | Self::Trino
                | Self::Rabbitmq
        )
    }

    /// Whether a host that is an absolute path names the server's Unix socket.
    #[must_use]
    pub const fn takes_socket(self) -> bool {
        matches!(self, Self::Postgres | Self::Mysql | Self::Mariadb)
    }

    /// Whether the engine opens a local file instead of a network address.
    #[must_use]
    pub const fn is_file_based(self) -> bool {
        matches!(self, Self::Sqlite | Self::Duckdb)
    }

    /// Whether it is a message broker (MQTT's, a NATS server), whose messages arrive on their own.
    #[must_use]
    pub const fn is_broker(self) -> bool {
        matches!(self, Self::Mqtt | Self::Nats)
    }

    /// Whether the server lists its sessions and stops them (the Activity tab).
    #[must_use]
    pub const fn lists_activity(self) -> bool {
        !self.is_file_based()
            && !self.is_broker()
            && !matches!(self, Self::S3 | Self::Turso | Self::Rabbitmq | Self::Kafka)
    }

    /// Whether a save (`Session::apply`) is all or nothing.
    #[must_use]
    pub const fn saves_whole(self) -> bool {
        !matches!(self, Self::S3 | Self::Elastic | Self::Nats)
    }

    /// Whether its tables' rows are files and folders (object storage).
    #[must_use]
    pub const fn lists_files(self) -> bool {
        matches!(self, Self::S3)
    }

    /// Whether rows can be added to its tables (an import).
    #[must_use]
    pub const fn takes_rows(self) -> bool {
        !self.is_broker() && !matches!(self, Self::S3 | Self::Rabbitmq | Self::Kafka)
    }

    /// Whether rows arrive on their own, so a table tab follows them live.
    #[must_use]
    pub const fn streams_rows(self) -> bool {
        self.is_broker()
    }

    /// Whether its query tab takes commands a line each, rather than SQL or JSON.
    #[must_use]
    pub const fn takes_command_lines(self) -> bool {
        self.is_broker() || matches!(self, Self::Redis | Self::Rabbitmq | Self::Kafka)
    }

    /// Whether a session's one namespace is only where it is, so the sidebar leaves it out.
    #[must_use]
    pub const fn namespace_is_the_session(self) -> bool {
        self.is_file_based() || matches!(self, Self::Redis | Self::Mqtt | Self::Elastic)
    }

    /// Whether each namespace is a folder of one kind of thing, its tables listed right under it.
    #[must_use]
    pub const fn namespaces_are_folders(self) -> bool {
        matches!(self, Self::Nats | Self::Rabbitmq | Self::Kafka)
    }

    /// Whether it takes typed statements or commands (a query tab).
    #[must_use]
    pub const fn has_queries(self) -> bool {
        !matches!(self, Self::S3)
    }

    /// Whether the server closes another session on request, not only stops operations.
    #[must_use]
    pub const fn kills_sessions(self) -> bool {
        self.lists_activity()
            && !matches!(
                self,
                Self::Mongo | Self::Clickhouse | Self::Trino | Self::Elastic
            )
    }
}

/// A color the user gives a connection so it is recognized at a glance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionColor {
    /// Red.
    Red,
    /// Orange.
    Orange,
    /// Yellow.
    Yellow,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Purple.
    Purple,
}

impl ConnectionColor {
    /// Every color, in the order the form lists them.
    pub const ALL: [Self; 6] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
    ];
}

/// What a connection lets run that changes data or the schema.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafeMode {
    /// Anything runs.
    #[default]
    Off,
    /// A change runs once the user agrees.
    Ask,
    /// As [`Self::Ask`], then the system checks it's them (Touch ID, Windows Hello) where it can.
    Approve,
    /// Changes are refused; reading still works.
    ReadOnly,
}

/// Whether the system can check it's the user: not on Linux, which would need a polkit action.
pub const SYSTEM_APPROVAL: bool = cfg!(any(target_os = "macos", windows));

impl SafeMode {
    /// Every mode, in the order the form lists them.
    pub const ALL: [Self; 4] = [Self::Off, Self::Ask, Self::Approve, Self::ReadOnly];

    /// The modes the form offers: [`Self::Approve`] only where the system checks, or already set.
    #[must_use]
    pub fn offered(current: Self) -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|mode| *mode != Self::Approve || SYSTEM_APPROVAL || current == Self::Approve)
            .collect()
    }

    /// Whether a change waits for the user to agree.
    #[must_use]
    pub const fn asks(self) -> bool {
        matches!(self, Self::Ask | Self::Approve)
    }

    /// Whether the system checks it's the user once they agree, here.
    #[must_use]
    pub const fn approves(self) -> bool {
        matches!(self, Self::Approve) && SYSTEM_APPROVAL
    }

    /// Whether going to `to` takes the system's check first, so a click alone can't guard less.
    #[must_use]
    pub const fn approval_to_leave(self, to: Self) -> bool {
        self.approves() && !matches!(to, Self::Approve | Self::ReadOnly)
    }

    /// Its name in `connections.toml`, and the form's value.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Ask => "ask",
            Self::Approve => "approve",
            Self::ReadOnly => "read_only",
        }
    }

    /// The mode with key `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == key)
    }

    /// What the form calls it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Ask => "Ask before changes",
            Self::Approve => {
                if cfg!(windows) {
                    "Ask, then Windows Hello"
                } else {
                    "Ask, then Touch ID"
                }
            }
            Self::ReadOnly => "Read-only",
        }
    }

    /// The mode a connection marked `color` starts with: red asks before changes.
    #[must_use]
    pub fn suggested_for(color: Option<ConnectionColor>) -> Self {
        if color == Some(ConnectionColor::Red) {
            Self::Ask
        } else {
            Self::Off
        }
    }

    #[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference.
    fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

/// A reference to a secret held in the OS keychain; profiles never carry the secret itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretRef(pub String);

const PG_SOCKET_PREFIX: &str = ".s.PGSQL.";

fn is_ipv6(host: &str) -> bool {
    let address = host.split('%').next().unwrap_or_default();
    address.parse::<std::net::Ipv6Addr>().is_ok()
}

/// `host` as drivers and tools take it: an IPv6 address without a URL's brackets.
pub(crate) fn plain_host(engine: Engine, host: &str) -> &str {
    if engine.is_file_based() || engine == Engine::S3 {
        return host;
    }
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .filter(|inner| is_ipv6(inner))
        .unwrap_or(host)
}

/// `/tmp/.s.PGSQL.5432` is `/tmp` and `5432`; the port may not be a number.
pub(crate) fn pg_socket_parts(path: &str) -> Option<(&str, &str)> {
    let (folder, name) = path.rsplit_once('/')?;
    let port = name.strip_prefix(PG_SOCKET_PREFIX)?;
    Some((if folder.is_empty() { "/" } else { folder }, port))
}

/// The Unix socket a server is reached on, when its host is a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnixSocket {
    /// PostgreSQL's: the folder and the port naming its `.s.PGSQL.<port>` file, as libpq asks.
    Folder {
        /// The folder.
        path: String,
        /// The port.
        port: u16,
    },
    /// The socket file itself (MySQL's and MariaDB's).
    File(String),
}

impl UnixSocket {
    /// The socket file's path, for ssh to forward to and to show.
    #[must_use]
    pub fn file(&self) -> String {
        match self {
            Self::Folder { path, port } => {
                format!("{}/{PG_SOCKET_PREFIX}{port}", path.trim_end_matches('/'))
            }
            Self::File(path) => path.clone(),
        }
    }
}

/// A saved connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionProfile {
    /// Stable id.
    pub id: ConnectionId,
    /// Name shown in the sidebar.
    pub name: String,
    /// The engine to connect with.
    pub engine: Engine,
    /// Host name, a file-based engine's file path, or a Unix socket's path.
    pub host: String,
    /// Port; `None` uses the engine's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Database (or schema, or Redis db index) to open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    /// User name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Keychain entry holding the password.
    #[serde(
        default,
        rename = "keychain_entry",
        skip_serializing_if = "Option::is_none"
    )]
    pub password: Option<SecretRef>,
    /// The color it is marked with, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ConnectionColor>,
    /// What it lets run that changes data or the schema.
    #[serde(default, skip_serializing_if = "SafeMode::is_off")]
    pub safe_mode: SafeMode,
    /// When its changes are committed: as each runs, or on Commit.
    #[serde(default, skip_serializing_if = "CommitMode::is_auto")]
    pub commit: CommitMode,
    /// The group it is listed under in the sidebar, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// MongoDB only: `host` names a DNS seed list (`mongodb+srv://`), so there is no port.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub srv: bool,
    /// The SSH server the database is reached through, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshTunnel>,
    /// How the connection uses TLS (server engines).
    #[serde(default, skip_serializing_if = "TlsOptions::is_default")]
    pub tls: TlsOptions,
    /// The database type it was made as, when that isn't its engine's own (`CockroachDB`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database_type: Option<String>,
    /// Object storage only: the region and URL style its requests use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_store: Option<ObjectStore>,
    /// An MQTT broker's options; `None` for its defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mqtt: Option<crate::MqttOptions>,
    /// A NATS server's credentials file and `JetStream` domain; `None` for its defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nats: Option<crate::NatsOptions>,
    /// A Kafka cluster's Schema Registry, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kafka: Option<crate::KafkaOptions>,
    /**
     * Where to dial instead of `host:port` (an SSH tunnel's local end, for Kafka a SOCKS5 proxy);
     * `host` still names the server for TLS. Never saved.
     */
    #[serde(skip)]
    pub via: Option<SocketAddr>,
}

/// How a connection uses TLS, as libpq's `sslmode` names the choices.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TlsMode {
    /// Never encrypt.
    Disable,
    /// Encrypt when the server offers it, without checking its certificate.
    #[default]
    Prefer,
    /// Always encrypt, without checking the certificate.
    Require,
    /// Always encrypt, and check the certificate is signed by a trusted authority.
    VerifyCa,
    /// As `VerifyCa`, and check the certificate names the host.
    VerifyFull,
}

impl TlsMode {
    /// Every mode, from least to most strict.
    pub const ALL: [Self; 5] = [
        Self::Disable,
        Self::Prefer,
        Self::Require,
        Self::VerifyCa,
        Self::VerifyFull,
    ];

    /// The mode's name in `connections.toml` and libpq's `sslmode` (`verify-ca`).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Prefer => "prefer",
            Self::Require => "require",
            Self::VerifyCa => "verify-ca",
            Self::VerifyFull => "verify-full",
        }
    }

    /// The mode whose [`Self::key`] is `key`, if any.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == key)
    }

    /// The mode's name, as shown.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Disable => "Disable",
            Self::Prefer => "Prefer",
            Self::Require => "Require",
            Self::VerifyCa => "Verify CA",
            Self::VerifyFull => "Verify full",
        }
    }

    /// What the mode does, in a line.
    #[must_use]
    pub const fn describe(self) -> &'static str {
        match self {
            Self::Disable => "Never encrypt.",
            Self::Prefer => "Encrypt when the server offers it; the certificate isn't checked.",
            Self::Require => "Always encrypt; the certificate isn't checked.",
            Self::VerifyCa => "Always encrypt, with a certificate from a trusted authority.",
            Self::VerifyFull => "Always encrypt, with a trusted certificate that names the host.",
        }
    }

    /// Whether the server's certificate is checked.
    #[must_use]
    pub const fn verifies(self) -> bool {
        matches!(self, Self::VerifyCa | Self::VerifyFull)
    }
}

/// A connection's TLS settings. Files are PEM; `~/` is allowed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsOptions {
    /// The mode.
    #[serde(default)]
    pub mode: TlsMode,
    /// A CA certificate to trust besides the system's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_file: Option<String>,
    /// A client certificate, for servers that ask for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_cert: Option<String>,
    /// The client certificate's key (PKCS#8, `BEGIN PRIVATE KEY`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_key: Option<String>,
}

impl TlsOptions {
    /// Whether these are the defaults, left out of the saved file.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// An SSH server a connection goes through (`ssh -L`); never a stored password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshTunnel {
    /// The SSH server (an alias from `~/.ssh/config` works too).
    pub host: String,
    /// Its port; `None` for SSH's own default (22, or the config's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// The user to log in as; `None` for SSH's own default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// A private key file (`~/` allowed); `None` for the agent or config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_file: Option<String>,
    /// SSH servers to hop through first (`ssh -J`, apart by commas); `None` for a direct login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump: Option<String>,
}

impl ConnectionProfile {
    /// The profile without its keychain entries (the password's, a Kafka Schema Registry's).
    #[must_use]
    pub fn without_secrets(self) -> Self {
        Self {
            password: None,
            kafka: self.kafka.map(|kafka| crate::KafkaOptions {
                registry_secret: None,
                ..kafka
            }),
            ..self
        }
    }

    /// The port to dial: explicit, its database type's, else the engine's; none for a seed list.
    #[must_use]
    pub fn effective_port(&self) -> Option<u16> {
        if self.srv {
            return None;
        }
        self.port
            .or_else(|| self.database_type().and_then(|t| t.port))
            .or(self.engine.default_port())
    }

    /// The Unix socket to connect to; PostgreSQL's may be named by its folder or its file.
    #[must_use]
    pub fn socket(&self) -> Option<UnixSocket> {
        let host = self.host.trim();
        if !self.engine.takes_socket() || !host.starts_with('/') {
            return None;
        }
        let path = match host.trim_end_matches('/') {
            "" => "/",
            trimmed => trimmed,
        };
        if self.engine != Engine::Postgres {
            return Some(UnixSocket::File(path.to_owned()));
        }
        Some(
            match pg_socket_parts(path)
                .and_then(|(folder, port)| Some((folder, port.parse().ok()?)))
            {
                Some((folder, port)) => UnixSocket::Folder {
                    path: folder.to_owned(),
                    port,
                },
                None => UnixSocket::Folder {
                    path: path.to_owned(),
                    port: self.effective_port().unwrap_or(5432),
                },
            },
        )
    }

    /**
     * Checks the profile can be used to connect.
     *
     * # Errors
     * Returns [`Error::InvalidProfile`] naming the first bad field.
     */
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(Error::InvalidProfile("name is empty"));
        }
        if self.host.trim().is_empty() {
            return Err(Error::InvalidProfile(if self.engine.is_file_based() {
                "file path is empty"
            } else {
                "host is empty"
            }));
        }
        if self.port == Some(0) {
            return Err(Error::InvalidProfile("port must be 1-65535"));
        }
        Ok(())
    }

    /// The SSH server that holds its file, for a file that isn't on this machine.
    #[must_use]
    pub fn file_server(&self) -> Option<&SshTunnel> {
        self.ssh
            .as_ref()
            .filter(|_| self.engine.is_file_based() && crate::EngineForm(self.engine).takes_ssh())
    }

    /// `host:port/database`, or the file path (`server:path` on an SSH server), for display; never credentials.
    #[must_use]
    pub fn address(&self) -> String {
        if let Some(server) = self.file_server() {
            return format!("{}:{}", server.host, self.host);
        }
        if self.engine.is_file_based() {
            return self.host.clone();
        }
        let mut address = if is_ipv6(&self.host) {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if let Some(socket) = self.socket() {
            address = socket.file();
        } else if let Some(port) = self.effective_port() {
            // Writing to a String cannot fail.
            let _ = write!(address, ":{port}");
        }
        if let Some(database) = self.database.as_deref().filter(|db| !db.is_empty()) {
            address.push('/');
            address.push_str(database);
        }
        address
    }

    /// Whether the sidebar lists the server's databases under it: only when it names none.
    #[must_use]
    pub fn lists_databases(&self) -> bool {
        self.database.is_none()
    }

    /// Where the server is, without the database: `host:port`, or a file's name (`shop.db`), after its SSH server's.
    #[must_use]
    pub fn endpoint(&self) -> String {
        if let Some(server) = self.file_server() {
            return format!("{}:{}", server.host, self.short_address());
        }
        if self.engine.is_file_based() {
            return self.short_address();
        }
        if let Some(socket) = self.socket() {
            return socket.file();
        }
        match self.effective_port() {
            Some(port) => format!("{}:{port}", self.host),
            None => self.host.clone(),
        }
    }

    /// [`Self::address`] made short for a title: a file's name without its folders.
    #[must_use]
    pub fn short_address(&self) -> String {
        if self.engine.is_file_based() {
            let name = self
                .host
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or_default();
            if !name.is_empty() {
                return name.to_owned();
            }
        }
        self.address()
    }

    /// The database type it shows as: the one it was made as, else its engine's own.
    #[must_use]
    pub fn database_type(&self) -> Option<&'static DatabaseType> {
        service_of(self.engine, self.database_type.as_deref())
            .or_else(|| database_type_of(self.engine))
    }

    /// The name of what it connects to (`CockroachDB`, "PostgreSQL").
    #[must_use]
    pub fn type_label(&self) -> &'static str {
        crate::type_label(self.engine, self.database_type.as_deref())
    }

    /// Whether each word of a search is in the name, address, engine, type or group, in any case; blank matches all.
    #[must_use]
    pub fn matches(&self, query: &str) -> bool {
        if query.trim().is_empty() {
            return true;
        }
        let about = [
            self.name.as_str(),
            &self.endpoint(),
            self.engine.label(),
            self.type_label(),
            self.group.as_deref().unwrap_or_default(),
        ]
        .join("\n")
        .to_lowercase();
        let query = query.to_lowercase();
        query.split_whitespace().all(|word| about.contains(word))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(engine: Engine) -> ConnectionProfile {
        ConnectionProfile {
            group: None,
            id: ConnectionId("a".into()),
            name: "local".into(),
            engine,
            host: "localhost".into(),
            port: None,
            database: None,
            username: None,
            password: None,
            color: None,
            srv: false,
            ssh: None,
            tls: crate::TlsOptions::default(),
            safe_mode: crate::SafeMode::Off,
            commit: crate::CommitMode::Auto,
            via: None,
            database_type: None,
            object_store: None,
            mqtt: None,
            nats: None,
            kafka: None,
        }
    }

    #[test]
    fn only_a_profile_without_a_database_lists_the_servers() {
        let mut profile = profile(Engine::Postgres);
        profile.database = None;
        assert!(profile.lists_databases());
        profile.database = Some("sobat".into());
        assert!(!profile.lists_databases());
    }

    #[test]
    fn only_a_whole_ipv6_address_loses_its_brackets() {
        let plain = |host| plain_host(Engine::Postgres, host);
        assert_eq!(plain("[::1]"), "::1");
        assert_eq!(plain("[fe80::1%en0]"), "fe80::1%en0");
        assert_eq!(plain("[not-an-address]"), "[not-an-address]");
        assert_eq!(plain("[::1]:27017,[::2]:27017"), "[::1]:27017,[::2]:27017");
        assert_eq!(plain_host(Engine::S3, "[::1]"), "[::1]");
    }

    #[test]
    fn an_ipv6_address_is_shown_in_brackets() {
        let mut profile = profile(Engine::Postgres);
        profile.host = "::1".into();
        profile.port = Some(5432);
        profile.database = None;
        assert_eq!(profile.address(), "[::1]:5432");
        profile.host = "a:27017,b:27017".into();
        assert!(profile.address().starts_with("a:27017,b:27017"));
    }

    #[test]
    fn the_endpoint_leaves_the_database_out() {
        let mut server = profile(Engine::Postgres);
        server.host = "172.22.22.73".into();
        server.database = Some("sobat".into());
        assert_eq!(server.endpoint(), "172.22.22.73:5432");
        let mut file = profile(Engine::Sqlite);
        file.host = "/Users/me/data/shop.db".into();
        assert_eq!(file.endpoint(), "shop.db");
    }

    #[test]
    fn an_absolute_host_is_a_socket_for_the_engines_that_take_one() {
        let mut postgres = profile(Engine::Postgres);
        postgres.host = "/var/run/postgresql/".into();
        postgres.port = Some(5433);
        assert_eq!(
            postgres.socket(),
            Some(UnixSocket::Folder {
                path: "/var/run/postgresql".into(),
                port: 5433
            })
        );
        assert_eq!(postgres.endpoint(), "/var/run/postgresql/.s.PGSQL.5433");
        postgres.host = "/tmp/.s.PGSQL.5432/".into();
        assert_eq!(
            postgres.socket(),
            Some(UnixSocket::Folder {
                path: "/tmp".into(),
                port: 5432
            })
        );
        postgres.database = Some("shop".into());
        assert_eq!(postgres.address(), "/tmp/.s.PGSQL.5432/shop");

        let mut mysql = profile(Engine::Mariadb);
        mysql.host = "/tmp/mysql.sock".into();
        assert_eq!(
            mysql.socket(),
            Some(UnixSocket::File("/tmp/mysql.sock".into()))
        );
        assert_eq!(mysql.endpoint(), "/tmp/mysql.sock");

        let mut redis = profile(Engine::Redis);
        redis.host = "/tmp/redis.sock".into();
        assert_eq!(redis.socket(), None);
        assert_eq!(profile(Engine::Postgres).socket(), None);
    }

    #[test]
    fn a_postgres_socket_file_is_its_folder_and_port() {
        let socket = |host: &str| {
            let mut postgres = profile(Engine::Postgres);
            postgres.host = host.into();
            postgres.socket()
        };
        let folder = |path: &str, port| {
            Some(UnixSocket::Folder {
                path: path.into(),
                port,
            })
        };
        assert_eq!(socket("/.s.PGSQL.1"), folder("/", 1));
        assert_eq!(socket("/"), folder("/", 5432));
        assert_eq!(folder("/", 1).unwrap().file(), "/.s.PGSQL.1");
        assert_eq!(pg_socket_parts("/tmp/.s.PGSQL.abc"), Some(("/tmp", "abc")));
        assert_eq!(pg_socket_parts("/tmp/mysql.sock"), None);
    }

    #[test]
    fn short_address_keeps_only_a_file_name() {
        let mut profile = profile(Engine::Sqlite);
        profile.host = "/Users/me/data/shop.db".into();
        assert_eq!(profile.short_address(), "shop.db");
        profile.host = "~/shop.db".into();
        assert_eq!(profile.short_address(), "shop.db");
        profile.host = "shop.db".into();
        assert_eq!(profile.short_address(), "shop.db");
        profile.engine = Engine::Postgres;
        profile.host = "db.example.com".into();
        profile.port = Some(6543);
        assert_eq!(profile.short_address(), "db.example.com:6543");
    }

    #[test]
    fn the_safe_mode_is_saved_only_when_on() {
        let mut profile = profile(Engine::Postgres);
        let text = toml::to_string(&profile).unwrap();
        assert!(!text.contains("safe_mode"), "{text}");
        profile.safe_mode = SafeMode::ReadOnly;
        let text = toml::to_string(&profile).unwrap();
        assert!(text.contains("safe_mode = \"read_only\""), "{text}");
        let back: ConnectionProfile = toml::from_str(&text).unwrap();
        assert_eq!(back.safe_mode, SafeMode::ReadOnly);
        assert_eq!(SafeMode::from_key("ask"), Some(SafeMode::Ask));
        assert_eq!(SafeMode::from_key("approve"), Some(SafeMode::Approve));
        assert_eq!(
            SafeMode::suggested_for(Some(ConnectionColor::Red)),
            SafeMode::Ask
        );
        assert_eq!(SafeMode::suggested_for(None), SafeMode::Off);
    }

    #[test]
    fn approving_asks_and_is_offered_where_the_system_checks() {
        assert!(SafeMode::Approve.asks() && SafeMode::Ask.asks());
        assert!(!SafeMode::Off.asks() && !SafeMode::ReadOnly.asks());
        assert_eq!(SafeMode::Approve.approves(), SYSTEM_APPROVAL);
        assert!(!SafeMode::Ask.approves());
        assert_eq!(
            SafeMode::offered(SafeMode::Off).contains(&SafeMode::Approve),
            SYSTEM_APPROVAL
        );
        assert!(SafeMode::offered(SafeMode::Approve).contains(&SafeMode::Approve));

        let leaving = |to| SafeMode::Approve.approval_to_leave(to);
        assert_eq!(leaving(SafeMode::Off), SYSTEM_APPROVAL);
        assert_eq!(leaving(SafeMode::Ask), SYSTEM_APPROVAL);
        assert!(!leaving(SafeMode::ReadOnly));
        assert!(!SafeMode::Ask.approval_to_leave(SafeMode::Off));
    }

    #[test]
    fn manual_commit_is_saved_only_when_on() {
        let mut profile = profile(Engine::Postgres);
        assert!(!toml::to_string(&profile).unwrap().contains("commit"));
        profile.commit = CommitMode::Manual;
        let text = toml::to_string(&profile).unwrap();
        assert!(text.contains("commit = \"manual\""), "{text}");
        let back: ConnectionProfile = toml::from_str(&text).unwrap();
        assert_eq!(back.commit, CommitMode::Manual);
    }

    #[test]
    fn effective_port_falls_back_to_engine_default() {
        assert_eq!(profile(Engine::Postgres).effective_port(), Some(5432));
        assert_eq!(profile(Engine::Sqlite).effective_port(), None);
        let mut p = profile(Engine::Redis);
        p.port = Some(7000);
        assert_eq!(p.effective_port(), Some(7000));
    }

    #[test]
    fn address_shows_host_port_and_database_or_the_file_path() {
        let mut p = profile(Engine::Postgres);
        assert_eq!(p.address(), "localhost:5432");
        p.database = Some("app".into());
        assert_eq!(p.address(), "localhost:5432/app");
        p.database = Some(String::new());
        assert_eq!(p.address(), "localhost:5432");

        let mut p = profile(Engine::Sqlite);
        p.host = "/data/app.db".into();
        p.database = Some("ignored".into());
        assert_eq!(p.address(), "/data/app.db");
    }

    #[test]
    fn matches_name_address_or_engine_ignoring_case() {
        let mut p = profile(Engine::Postgres);
        p.name = "Orders Prod".into();
        p.database = Some("orders".into());
        assert!(p.matches(""));
        assert!(p.matches("   "));
        assert!(p.matches("prod"));
        assert!(p.matches("  ORDERS "));
        assert!(p.matches("5432"));
        assert!(p.matches("postgres"));
        assert!(!p.matches("redis"));
        assert!(!p.matches("orders staging"));
        p.group = Some("Billing".into());
        assert!(p.matches("bill"), "the group's name too");
    }

    #[test]
    fn matches_unicode_names() {
        let mut p = profile(Engine::Mongo);
        p.name = "Ünïcode Café".into();
        assert!(p.matches("café"));
        assert!(p.matches("ÜNÏ"));
    }

    #[test]
    fn validate_names_the_first_bad_field() {
        assert_eq!(profile(Engine::Mongo).validate(), Ok(()));
        let mut p = profile(Engine::Mongo);
        p.name = "  ".into();
        assert_eq!(p.validate(), Err(Error::InvalidProfile("name is empty")));
        let mut p = profile(Engine::Sqlite);
        p.host.clear();
        assert_eq!(
            p.validate(),
            Err(Error::InvalidProfile("file path is empty"))
        );
        let mut p = profile(Engine::Postgres);
        p.port = Some(0);
        assert!(p.validate().is_err());
    }
}
