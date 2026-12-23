/*!
 * What the connection form asks for, per engine. The view only draws what
 * this says, so a new engine or field is declared here.
 */

use crate::{DraftErrors, Engine, TlsMode};

/// A section of the connection form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormSection {
    /// How to reach the database: address, user, password, database, and the SSH tunnel to it.
    Connection,
    /// TLS mode and certificate files.
    Tls,
    /// How an MQTT client introduces itself.
    Session,
    /// What organizes the connection: its group.
    Advanced,
}

impl FormSection {
    /// Its name on the switch.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Connection => "Connection",
            Self::Tls => "TLS/SSL",
            Self::Session => "Session",
            Self::Advanced => "Advanced",
        }
    }
}

/// A field of the form that has its own check, and so its own error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftField {
    /// The host, or the file for a file-based engine.
    Host,
    /// The server's port.
    Port,
    /// The user name.
    Username,
    /// The SSH server.
    SshHost,
    /// The SSH server's port.
    SshPort,
    /// The SSH jump hosts.
    SshJump,
    /// The TLS client certificate and key.
    TlsClient,
    /// Object storage's region.
    Region,
    /// An MQTT client id.
    MqttClientId,
    /// An MQTT keep-alive.
    MqttKeepAlive,
    /// An MQTT will's topic.
    WillTopic,
    /// A NATS server's `JetStream` domain.
    NatsDomain,
    /// A Kafka cluster's Schema Registry URL.
    KafkaRegistry,
}

impl DraftField {
    /// Every checked field, in the form's order.
    pub const ALL: [Self; 13] = [
        Self::Host,
        Self::Port,
        Self::Region,
        Self::Username,
        Self::NatsDomain,
        Self::KafkaRegistry,
        Self::MqttClientId,
        Self::MqttKeepAlive,
        Self::WillTopic,
        Self::SshHost,
        Self::SshPort,
        Self::SshJump,
        Self::TlsClient,
    ];

    /// The section it is in.
    #[must_use]
    pub const fn section(self) -> FormSection {
        match self {
            Self::Host
            | Self::Port
            | Self::Username
            | Self::Region
            | Self::NatsDomain
            | Self::KafkaRegistry
            | Self::SshHost
            | Self::SshPort
            | Self::SshJump => FormSection::Connection,
            Self::TlsClient => FormSection::Tls,
            Self::MqttClientId | Self::MqttKeepAlive | Self::WillTopic => FormSection::Session,
        }
    }
}

impl DraftErrors {
    /// The problem with `field`, if any.
    #[must_use]
    pub const fn get(&self, field: DraftField) -> Option<&'static str> {
        match field {
            DraftField::Host => self.host,
            DraftField::Port => self.port,
            DraftField::Username => self.username,
            DraftField::SshHost => self.ssh_host,
            DraftField::SshPort => self.ssh_port,
            DraftField::SshJump => self.ssh_jump,
            DraftField::TlsClient => self.tls_client,
            DraftField::Region => self.region,
            DraftField::MqttClientId => self.mqtt.client_id,
            DraftField::MqttKeepAlive => self.mqtt.keep_alive,
            DraftField::WillTopic => self.mqtt.will_topic,
            DraftField::NatsDomain => self.nats_domain,
            DraftField::KafkaRegistry => self.kafka_registry,
        }
    }

    /// Forgets the problem with `field`, as editing it makes it stale.
    pub fn clear(&mut self, field: DraftField) {
        let slot = match field {
            DraftField::Host => &mut self.host,
            DraftField::Port => &mut self.port,
            DraftField::Username => &mut self.username,
            DraftField::SshHost => &mut self.ssh_host,
            DraftField::SshPort => &mut self.ssh_port,
            DraftField::SshJump => &mut self.ssh_jump,
            DraftField::TlsClient => &mut self.tls_client,
            DraftField::Region => &mut self.region,
            DraftField::MqttClientId => &mut self.mqtt.client_id,
            DraftField::MqttKeepAlive => &mut self.mqtt.keep_alive,
            DraftField::WillTopic => &mut self.mqtt.will_topic,
            DraftField::NatsDomain => &mut self.nats_domain,
            DraftField::KafkaRegistry => &mut self.kafka_registry,
        };
        *slot = None;
    }

    /// The first section, in the form's order, with a problem.
    #[must_use]
    pub fn section(&self) -> Option<FormSection> {
        DraftField::ALL
            .into_iter()
            .find(|field| self.get(*field).is_some())
            .map(DraftField::section)
    }
}

/// How the form asks where the database is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Address {
    /// A file, picked with Browse.
    File,
    /// A host and port.
    Server {
        /// Whether a DNS seed list may replace host and port (MongoDB).
        seed_list: bool,
    },
    /// An HTTP endpoint's URL (object storage).
    Endpoint,
}

/// The connection form of one engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineForm(pub Engine);

impl EngineForm {
    /// The sections it has.
    #[must_use]
    pub const fn sections(self) -> &'static [FormSection] {
        use FormSection::{Advanced, Connection, Session, Tls};
        match self.0 {
            Engine::Sqlite | Engine::Duckdb => &[Connection, Advanced],
            Engine::Postgres
            | Engine::Mongo
            | Engine::Mysql
            | Engine::Mariadb
            | Engine::Clickhouse
            | Engine::Trino
            | Engine::Elastic
            | Engine::Sqlserver
            | Engine::Redis
            | Engine::S3
            | Engine::Turso
            | Engine::Nats
            | Engine::Rabbitmq
            | Engine::Kafka => &[Connection, Tls, Advanced],
            Engine::Mqtt => &[Connection, Session, Tls, Advanced],
        }
    }

    /// Whether SSH can lead to it: a tunnel to a server, or a `SQLite` file the SSH server itself holds.
    #[must_use]
    pub const fn takes_ssh(self) -> bool {
        !self.0.is_file_based() || matches!(self.0, Engine::Sqlite)
    }

    /// The titles of the connection's own fields and of SSH's beside them.
    #[must_use]
    pub const fn column_titles(self) -> (&'static str, &'static str) {
        if self.0.is_file_based() {
            ("File", "On an SSH server")
        } else {
            ("Server", "SSH tunnel")
        }
    }

    /// What SSH is for, shown while it is off.
    #[must_use]
    pub const fn ssh_note(self) -> &'static str {
        if self.0.is_file_based() {
            "For a file on a server: the sqlite3 program there opens it in place."
        } else {
            "For a server you can only reach through another one."
        }
    }

    /// Whether it has `section`.
    #[must_use]
    pub fn has(self, section: FormSection) -> bool {
        self.sections().contains(&section)
    }

    /// How it asks where the database is.
    #[must_use]
    pub const fn address(self) -> Address {
        match self.0 {
            Engine::Sqlite | Engine::Duckdb => Address::File,
            Engine::Mongo => Address::Server { seed_list: true },
            Engine::S3 => Address::Endpoint,
            Engine::Postgres
            | Engine::Redis
            | Engine::Mysql
            | Engine::Mariadb
            | Engine::Clickhouse
            | Engine::Trino
            | Engine::Elastic
            | Engine::Sqlserver
            | Engine::Turso
            | Engine::Mqtt
            | Engine::Nats
            | Engine::Rabbitmq
            | Engine::Kafka => Address::Server { seed_list: false },
        }
    }

    /// The database field's label.
    #[must_use]
    pub const fn database_label(self) -> &'static str {
        match self.0 {
            Engine::Redis => "DB index",
            Engine::S3 => "Bucket",
            Engine::Trino => "Catalog",
            Engine::Mqtt | Engine::Nats => "Subscribe to",
            Engine::Elastic => "Indices",
            Engine::Rabbitmq => "Virtual host",
            Engine::Kafka => "Topics",
            _ => "Database",
        }
    }

    /// The database field's placeholder.
    #[must_use]
    pub const fn database_placeholder(self) -> &'static str {
        match self.0 {
            Engine::Mqtt => "# (everything), or a filter a line",
            Engine::Nats => "> (everything), or a subject a line",
            Engine::Elastic => "All, or a pattern such as logs-*",
            Engine::Rabbitmq => "All, or one such as /",
            Engine::Kafka => "All, or a prefix such as orders",
            _ => "Optional",
        }
    }

    /// Whether the database field takes a line each (a broker's topic filters).
    #[must_use]
    pub const fn database_takes_lines(self) -> bool {
        self.0.is_broker()
    }

    /// Whether it asks for a Kafka cluster's Schema Registry.
    #[must_use]
    pub const fn asks_schema_registry(self) -> bool {
        matches!(self.0, Engine::Kafka)
    }

    /// Whether it asks for a NATS server's credentials file and `JetStream` domain.
    #[must_use]
    pub const fn asks_nats_options(self) -> bool {
        matches!(self.0, Engine::Nats)
    }

    /// The user field's label.
    #[must_use]
    pub const fn user_label(self) -> &'static str {
        match self.0 {
            Engine::S3 => "Access key",
            _ => "User",
        }
    }

    /// Whether it asks for a user and a database (a libSQL server has neither).
    #[must_use]
    pub const fn asks_user_and_database(self) -> bool {
        !matches!(self.0, Engine::Turso)
    }

    /// The password field's label.
    #[must_use]
    pub const fn password_label(self) -> &'static str {
        match self.0 {
            Engine::S3 => "Secret key",
            Engine::Turso => "Auth token",
            _ => "Password",
        }
    }

    /// The TLS modes its form offers, the first shown for a saved mode it doesn't offer.
    #[must_use]
    pub const fn tls_modes(self) -> &'static [TlsMode] {
        match self.0 {
            Engine::S3 => &[TlsMode::VerifyFull, TlsMode::Require],
            Engine::Turso => &[TlsMode::VerifyFull, TlsMode::Require, TlsMode::Disable],
            // A broker listens with TLS or without: no opportunistic TLS.
            Engine::Mqtt | Engine::Nats | Engine::Rabbitmq | Engine::Kafka => &[
                TlsMode::Disable,
                TlsMode::Require,
                TlsMode::VerifyCa,
                TlsMode::VerifyFull,
            ],
            _ => &TlsMode::ALL,
        }
    }

    /// `mode` as its form shows it: one it offers, else the first it offers.
    #[must_use]
    pub fn shown_tls(self, mode: TlsMode) -> TlsMode {
        let modes = self.tls_modes();
        if modes.contains(&mode) {
            mode
        } else {
            modes.first().copied().unwrap_or(mode)
        }
    }

    /**
     * How the last leg to `host` as typed is protected, in a word or two. Never claims more than
     * the driver does: under Prefer some don't try TLS, MongoDB's only for a seed list.
     */
    #[must_use]
    pub fn protection(self, mode: TlsMode, host: &str, seed_list: bool) -> &'static str {
        if self.0.is_file_based() {
            // On an SSH server, whose own program opens it.
            return "sqlite3";
        }
        let host = host.trim();
        if self.0.takes_socket() && host.starts_with('/') {
            return "Unix socket";
        }
        // An object store's scheme decides, whatever is checked.
        let plain = self.0 == Engine::S3
            && host
                .get(..7)
                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://"));
        match self.shown_tls(mode) {
            _ if plain => "Not encrypted",
            TlsMode::Disable => "Not encrypted",
            TlsMode::Prefer => match self.0 {
                Engine::Mongo if seed_list => "TLS",
                Engine::Mongo | Engine::Redis | Engine::Clickhouse | Engine::Trino => {
                    "Not encrypted"
                }
                _ => "TLS if offered",
            },
            TlsMode::Require | TlsMode::VerifyCa | TlsMode::VerifyFull => "TLS",
        }
    }

    /// What its TLS section says under the mode, besides the mode's own line.
    #[must_use]
    pub const fn tls_note(self) -> Option<&'static str> {
        match self.0 {
            Engine::S3 => {
                Some("The endpoint's scheme says whether it is encrypted: http:// never is.")
            }
            _ => None,
        }
    }

    /// The port a server listens on under TLS `mode`, where that differs by mode.
    #[must_use]
    pub const fn port_for_tls(self, mode: TlsMode) -> Option<u16> {
        match (self.0, mode) {
            (Engine::Turso, TlsMode::Disable)
            | (Engine::Trino, TlsMode::Disable | TlsMode::Prefer) => Some(8080),
            (Engine::Turso, _) => Some(443),
            (Engine::Trino, _) => Some(8443),
            (Engine::Mqtt, TlsMode::Disable | TlsMode::Prefer) => Some(1883),
            (Engine::Mqtt, _) => Some(8883),
            (Engine::Rabbitmq, TlsMode::Disable | TlsMode::Prefer) => Some(15672),
            (Engine::Rabbitmq, _) => Some(15671),
            _ => None,
        }
    }

    /**
     * The port to show once TLS goes from `old` to `new`, where `port`
     * still holds the old mode's (a typed one stays).
     */
    #[must_use]
    pub fn followed_port(self, port: &str, old: TlsMode, new: TlsMode) -> Option<u16> {
        let old = self.port_for_tls(self.shown_tls(old))?;
        (port.trim() == old.to_string()).then_some(self.port_for_tls(new)?)
    }

    /// Whether the form starts with a connection URL box (object storage has no URL of its own).
    #[must_use]
    pub const fn takes_url(self) -> bool {
        !matches!(self.0, Engine::S3)
    }

    /// An example connection URL, as the URL box's placeholder.
    #[must_use]
    pub const fn url_example(self) -> &'static str {
        match self.0 {
            Engine::Postgres => "postgres://user:password@host:5432/database",
            Engine::Sqlite => "sqlite:/path/to/file.db",
            Engine::Duckdb => "duckdb:/path/to/file.duckdb",
            Engine::Redis => "redis://user:password@host:6379/0",
            Engine::Mongo => "mongodb://user:password@host:27017/database",
            Engine::Mysql => "mysql://user:password@host:3306/database",
            Engine::Mariadb => "mariadb://user:password@host:3306/database",
            Engine::Clickhouse => "clickhouse://user:password@host:8123/database",
            Engine::Sqlserver => "sqlserver://user:password@host:1433/database",
            Engine::S3 => "https://s3.us-east-1.amazonaws.com",
            Engine::Turso => "libsql://db-org.turso.io",
            Engine::Trino => "trino://user@host:8080/catalog",
            Engine::Mqtt => "mqtt://user:password@host:1883",
            Engine::Nats => "nats://user:password@host:4222",
            Engine::Rabbitmq => "rabbitmq://user:password@host:15672/vhost",
            Engine::Kafka => "kafka://user:password@broker:9092",
            Engine::Elastic => "elasticsearch://user:password@host:9200",
        }
    }

    /// The host field's placeholder (the file's, for a file).
    #[must_use]
    pub const fn host_placeholder(self) -> &'static str {
        match self.address() {
            Address::File if matches!(self.0, Engine::Duckdb) => "/path/to/database.duckdb",
            Address::File => "/path/to/database.db",
            Address::Endpoint => crate::connections::object_store::AMAZON_S3.endpoint_placeholder,
            Address::Server { .. } => match self.0 {
                Engine::Postgres | Engine::Mysql | Engine::Mariadb => "Host or socket path",
                Engine::Turso => "e.g. db-org.turso.io",
                _ => "e.g. localhost",
            },
        }
    }

    /// The user field's placeholder: an example when a user is required.
    #[must_use]
    pub const fn user_placeholder(self) -> &'static str {
        match self.0 {
            Engine::Mysql | Engine::Mariadb => "e.g. root",
            Engine::Sqlserver => "e.g. sa",
            Engine::Trino => "e.g. trino",
            Engine::Rabbitmq => "e.g. guest",
            Engine::S3 => "Optional for a public bucket",
            _ if self.0.requires_user() => "e.g. postgres",
            _ => "Optional",
        }
    }

    /// The password field's placeholder.
    #[must_use]
    pub const fn password_placeholder(self) -> &'static str {
        match self.0 {
            Engine::S3 => "Needed with an access key",
            Engine::Turso => "turso db tokens create",
            Engine::Elastic => "Optional; an API key with no user",
            Engine::Kafka => "Optional; an API secret, or AWS secret key with a region",
            Engine::Nats => "Optional; a token or NKey seed",
            _ => "Optional",
        }
    }

    /**
     * Whether a server's form asks for the AWS region to sign for, which
     * makes the user an access key and the password its secret.
     */
    #[must_use]
    pub const fn asks_aws_region(self) -> bool {
        matches!(self.0, Engine::Elastic | Engine::Kafka)
    }

    /// Whether `field` must be filled in (its label gets a marker).
    #[must_use]
    pub const fn required(self, field: DraftField) -> bool {
        match field {
            DraftField::Username => self.0.requires_user(),
            // Elasticsearch's is for Amazon's domains alone, Kafka's for MSK.
            DraftField::Region => matches!(self.0, Engine::S3),
            DraftField::Host | DraftField::Port | DraftField::SshHost | DraftField::WillTopic => {
                true
            }
            DraftField::SshPort
            | DraftField::SshJump
            | DraftField::TlsClient
            | DraftField::MqttClientId
            | DraftField::MqttKeepAlive
            | DraftField::NatsDomain
            | DraftField::KafkaRegistry => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProfileDraft;

    #[test]
    fn each_engine_has_its_sections_and_address() {
        use FormSection::{Advanced, Connection, Tls};
        let form = EngineForm(Engine::Sqlite);
        assert_eq!(form.sections(), [Connection, Advanced]);
        assert_eq!(form.address(), Address::File);
        assert!(form.takes_ssh(), "the server's own sqlite3 opens it");
        assert!(!EngineForm(Engine::Duckdb).takes_ssh());
        assert_eq!(
            EngineForm(Engine::Postgres).sections(),
            [Connection, Tls, Advanced]
        );
        assert_eq!(
            EngineForm(Engine::Mongo).address(),
            Address::Server { seed_list: true }
        );
        assert!(EngineForm(Engine::Redis).has(Tls));
        assert_eq!(EngineForm(Engine::Redis).database_label(), "DB index");
    }

    #[test]
    fn every_engine_has_a_section_with_its_connection_first() {
        for engine in Engine::ALL {
            let form = EngineForm(engine);
            assert_eq!(form.sections().first(), Some(&FormSection::Connection));
            assert!(form.has(FormSection::Advanced));
            assert!(form.url_example().contains(':'), "{engine:?}");
        }
    }

    #[test]
    fn errors_are_read_cleared_and_lead_to_their_section() {
        let mut draft = ProfileDraft::new(Engine::Postgres);
        draft.ssh = Some(crate::SshDraft::default());
        let mut errors = draft.build(crate::ConnectionId("x".into())).unwrap_err();
        assert!(errors.get(DraftField::Host).is_some());
        assert_eq!(errors.section(), Some(FormSection::Connection));

        errors.clear(DraftField::Host);
        errors.clear(DraftField::Port);
        errors.clear(DraftField::Username);
        assert_eq!(errors.get(DraftField::Host), None);
        assert_eq!(
            errors.section(),
            Some(FormSection::Connection),
            "what is left is the tunnel's, beside the address"
        );
        errors.clear(DraftField::SshHost);
        assert!(errors.is_empty());
        assert_eq!(errors.section(), None);
    }

    #[test]
    fn a_libsql_port_follows_its_tls() {
        let turso = EngineForm(Engine::Turso);
        assert_eq!(turso.port_for_tls(TlsMode::Disable), Some(8080));
        assert_eq!(turso.port_for_tls(TlsMode::VerifyFull), Some(443));
        assert_eq!(
            EngineForm(Engine::Postgres).port_for_tls(TlsMode::Disable),
            None
        );
        let mqtt = EngineForm(Engine::Mqtt);
        assert_eq!(mqtt.port_for_tls(TlsMode::Disable), Some(1883));
        assert_eq!(mqtt.port_for_tls(TlsMode::Require), Some(8883));
        assert!(
            !mqtt.tls_modes().contains(&TlsMode::Prefer),
            "no opportunistic TLS"
        );
        assert_eq!(mqtt.database_label(), "Subscribe to");
        let follow = |port, new| turso.followed_port(port, TlsMode::VerifyFull, new);
        assert_eq!(follow("443", TlsMode::Disable), Some(8080));
        assert_eq!(follow("9000", TlsMode::Disable), None);
        assert_eq!(
            EngineForm(Engine::Postgres).followed_port("5432", TlsMode::Prefer, TlsMode::Disable),
            None
        );
    }

    #[test]
    fn required_fields_follow_the_engine() {
        assert!(EngineForm(Engine::Postgres).required(DraftField::Username));
        assert!(!EngineForm(Engine::Redis).required(DraftField::Username));
        assert!(EngineForm(Engine::Redis).required(DraftField::Host));
        assert!(!EngineForm(Engine::Postgres).required(DraftField::SshPort));
    }

    #[test]
    fn a_plain_endpoint_or_socket_is_never_said_to_use_tls() {
        let full = TlsMode::VerifyFull;
        let s3 = EngineForm(Engine::S3);
        assert_eq!(
            s3.protection(full, " HTTP://minio:9000", false),
            "Not encrypted"
        );
        assert_eq!(s3.protection(full, "https://minio:9000", false), "TLS");
        assert_eq!(s3.protection(full, "é", false), "TLS");
        let postgres = EngineForm(Engine::Postgres);
        assert_eq!(postgres.protection(full, "/var/run", false), "Unix socket");
        assert_eq!(postgres.protection(full, "db.internal", false), "TLS");
        assert_eq!(
            postgres.protection(TlsMode::Prefer, "", false),
            "TLS if offered"
        );
        assert_eq!(
            postgres.protection(TlsMode::Disable, "", false),
            "Not encrypted"
        );
        let (prefer, mongo) = (TlsMode::Prefer, EngineForm(Engine::Mongo));
        let redis = EngineForm(Engine::Redis);
        assert_eq!(redis.protection(prefer, "", false), "Not encrypted");
        assert_eq!(mongo.protection(prefer, "", false), "Not encrypted");
        assert_eq!(mongo.protection(prefer, "", true), "TLS");
    }

    #[test]
    fn object_storage_asks_only_whether_certificates_are_checked() {
        let form = EngineForm(Engine::S3);
        assert!(form.has(FormSection::Tls));
        assert!(form.takes_ssh());
        assert_eq!(form.tls_modes(), [TlsMode::VerifyFull, TlsMode::Require]);
        assert_eq!(form.shown_tls(TlsMode::Prefer), TlsMode::VerifyFull);
        assert_eq!(form.shown_tls(TlsMode::Require), TlsMode::Require);
        assert_eq!(
            EngineForm(Engine::Postgres).shown_tls(TlsMode::Prefer),
            TlsMode::Prefer
        );
        let tls = |mode| crate::TlsOptions {
            mode,
            ..crate::TlsOptions::default()
        };
        assert!(crate::checks_certificate(&tls(TlsMode::Prefer)));
        assert!(!crate::checks_certificate(&tls(TlsMode::Require)));
    }
}
