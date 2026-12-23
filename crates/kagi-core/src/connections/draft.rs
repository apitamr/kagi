//! Turning what the user typed into a connection form into a valid profile.

use std::path::Path;

use crate::{
    CommitMode, ConnectionColor, ConnectionId, ConnectionProfile, Engine, ObjectStore, SafeMode,
    SshTunnel, TlsOptions,
};

/// The raw text of a connection form, one string per field; unused fields are ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileDraft {
    /// The engine to connect with.
    pub engine: Engine,
    /// Display name; blank means "derive it from the address".
    pub name: String,
    /// Host name, or the file path for file-based engines. Required.
    pub host: String,
    /// Port as typed. Required for server engines.
    pub port: String,
    /// Database, schema or Redis db index; blank means none.
    pub database: String,
    /// User name; required when the engine [`Engine::requires_user`].
    pub username: String,
    /// The color to mark the connection with; `None` for none.
    pub color: Option<ConnectionColor>,
    /// What it lets run that changes data or the schema.
    pub safe_mode: SafeMode,
    /// When its changes are committed.
    pub commit: CommitMode,
    /// The group to list it under; blank means none.
    pub group: String,
    /// MongoDB: the host is a DNS seed list, and there is no port.
    pub srv: bool,
    /// The SSH tunnel's fields, when one is used.
    pub ssh: Option<SshDraft>,
    /// The TLS settings; blank file paths mean none.
    pub tls: TlsOptions,
    /// The database type picked, by name, when it isn't the engine's own; other names are dropped.
    pub database_type: Option<String>,
    /// The region requests are signed for: required for object storage, optional for Elasticsearch.
    pub region: String,
    /// Object storage: buckets as paths on the endpoint.
    pub path_style: bool,
    /// An MQTT broker's own fields.
    pub mqtt: crate::MqttDraft,
    /// A NATS server's credentials file, as typed.
    pub nats_credentials: String,
    /// A NATS server's `JetStream` domain, as typed.
    pub nats_domain: String,
    /// A Kafka cluster's Schema Registry URL, as typed.
    pub kafka_registry: String,
    /// Its own user (an API key), as typed; blank for the connection's.
    pub kafka_registry_user: String,
}

/// The SSH tunnel's fields as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshDraft {
    /// The SSH server. Required.
    pub host: String,
    /// Its port; blank for SSH's default.
    pub port: String,
    /// The user; blank for SSH's default.
    pub user: String,
    /// A private key file; blank for the agent or `~/.ssh/config`.
    pub key_file: String,
    /// SSH servers to hop through first, apart by commas; blank for none.
    pub jump: String,
}

/// Why a draft cannot become a profile, one message per field; `None` means the field is fine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftErrors {
    /// Problem with the host, or the file path for file-based engines.
    pub host: Option<&'static str>,
    /// Problem with the port.
    pub port: Option<&'static str>,
    /// Problem with the user name.
    pub username: Option<&'static str>,
    /// Problem with the SSH server.
    pub ssh_host: Option<&'static str>,
    /// Problem with the SSH port.
    pub ssh_port: Option<&'static str>,
    /// Problem with the SSH jump hosts.
    pub ssh_jump: Option<&'static str>,
    /// Problem with the client certificate and key.
    pub tls_client: Option<&'static str>,
    /// Problem with the object storage region.
    pub region: Option<&'static str>,
    /// Problems with an MQTT broker's own fields.
    pub mqtt: crate::MqttErrors,
    /// Problem with a NATS server's `JetStream` domain.
    pub nats_domain: Option<&'static str>,
    /// Problem with the Kafka Schema Registry's URL.
    pub kafka_registry: Option<&'static str>,
}

impl DraftErrors {
    /// Whether every field is fine.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl ProfileDraft {
    /// An empty draft for `engine`.
    #[must_use]
    pub fn new(engine: Engine) -> Self {
        Self {
            engine,
            name: String::new(),
            host: String::new(),
            port: String::new(),
            database: String::new(),
            username: String::new(),
            color: None,
            safe_mode: SafeMode::Off,
            commit: CommitMode::Auto,
            group: String::new(),
            srv: false,
            ssh: None,
            tls: TlsOptions::default(),
            database_type: None,
            region: String::new(),
            path_style: false,
            mqtt: crate::MqttDraft::default(),
            nats_credentials: String::new(),
            nats_domain: String::new(),
            kafka_registry: String::new(),
            kafka_registry_user: String::new(),
        }
    }

    /**
     * Checks every field and builds the profile.
     *
     * # Errors
     * Returns every field problem at once, so the form can mark them all.
     */
    #[allow(clippy::result_large_err)] // One message per field, read once per check.
    pub fn build(&self, id: ConnectionId) -> Result<ConnectionProfile, DraftErrors> {
        let file_based = self.engine.is_file_based();
        let host = crate::connections::connection::plain_host(self.engine, self.host.trim());
        let mut errors = DraftErrors {
            host: host_error(self.engine, host),
            ..DraftErrors::default()
        };
        let srv = self.srv && self.engine == Engine::Mongo;
        // An endpoint's URL brings its port.
        let port = if file_based || srv || self.engine == Engine::S3 {
            None
        } else {
            match parse_port(&self.port) {
                Ok(port) => Some(port),
                Err(message) => {
                    errors.port = Some(message);
                    None
                }
            }
        };
        // A file has no user, nor a libSQL server, whose form hides it.
        let asked = !file_based && crate::EngineForm(self.engine).asks_user_and_database();
        let username = non_empty(&self.username).filter(|_| asked);
        if username.is_none() && self.engine.requires_user() {
            errors.username = Some("Enter a user");
        }
        let ssh = match self
            .ssh
            .as_ref()
            .filter(|_| crate::EngineForm(self.engine).takes_ssh())
        {
            None => None,
            Some(ssh) => {
                let host = ssh.host.trim();
                if host.is_empty() {
                    errors.ssh_host = Some("Enter the SSH server");
                }
                let port = match ssh.port.trim() {
                    "" => None,
                    text => match parse_port(text) {
                        Ok(port) => Some(port),
                        Err(message) => {
                            errors.ssh_port = Some(message);
                            None
                        }
                    },
                };
                let jump = match parse_jump(&ssh.jump) {
                    Ok(jump) => jump,
                    Err(message) => {
                        errors.ssh_jump = Some(message);
                        None
                    }
                };
                Some(SshTunnel {
                    host: host.to_owned(),
                    port,
                    user: non_empty(&ssh.user),
                    key_file: non_empty(&ssh.key_file),
                    jump,
                })
            }
        };
        let tls = self.tls_options(&mut errors);
        let object_store = self.store_options(username.is_some(), &mut errors);
        let mqtt = self.mqtt_options(&mut errors);
        let nats = self.nats_options(&mut errors);
        let kafka = self.kafka_options(&mut errors);
        if !errors.is_empty() {
            return Err(errors);
        }

        let name = match self.name.trim() {
            "" => default_name(self.engine, host),
            name => name.to_owned(),
        };
        Ok(ConnectionProfile {
            id,
            name,
            engine: self.engine,
            host: host.to_owned(),
            port,
            database: non_empty(&self.database).filter(|_| asked),
            username,
            password: None,
            color: self.color,
            safe_mode: self.safe_mode,
            commit: self.commit,
            group: non_empty(&self.group),
            srv,
            ssh,
            tls,
            via: None,
            database_type: crate::service_of(self.engine, self.database_type.as_deref())
                .map(|t| t.name.to_owned()),
            object_store,
            mqtt,
            nats,
            kafka,
        })
    }

    fn kafka_options(&self, errors: &mut DraftErrors) -> Option<crate::KafkaOptions> {
        if self.engine != Engine::Kafka {
            return None;
        }
        let options =
            crate::KafkaOptions::from_typed(&self.kafka_registry, &self.kafka_registry_user)?;
        if let Some(registry) = &options.schema_registry {
            errors.kafka_registry = crate::KafkaOptions::registry_problem(registry);
        }
        Some(options)
    }

    fn nats_options(&self, errors: &mut DraftErrors) -> Option<crate::NatsOptions> {
        if self.engine != Engine::Nats {
            return None;
        }
        let options = crate::NatsOptions::from_typed(&self.nats_credentials, &self.nats_domain)?;
        if let Some(domain) = &options.domain {
            errors.nats_domain = crate::NatsOptions::domain_problem(domain);
        }
        Some(options)
    }

    fn tls_options(&self, errors: &mut DraftErrors) -> TlsOptions {
        if self.engine.is_file_based() {
            return TlsOptions::default();
        }
        let tls = TlsOptions {
            mode: self.tls.mode,
            ca_file: self.tls.ca_file.as_deref().and_then(non_empty),
            client_cert: self.tls.client_cert.as_deref().and_then(non_empty),
            client_key: self.tls.client_key.as_deref().and_then(non_empty),
        };
        if tls.client_cert.is_some() != tls.client_key.is_some() {
            errors.tls_client = Some("Give the client certificate and its key together");
        }
        tls
    }

    /// Only where they differ from the defaults.
    fn mqtt_options(&self, errors: &mut DraftErrors) -> Option<crate::MqttOptions> {
        if self.engine != Engine::Mqtt {
            return None;
        }
        match self.mqtt.build() {
            Ok(options) => Some(options).filter(|o| *o != crate::MqttOptions::default()),
            Err(mqtt) => {
                errors.mqtt = mqtt;
                None
            }
        }
    }

    /// Object storage always; Elasticsearch and Kafka (Amazon MSK's IAM) when a region says to sign.
    fn store_options(&self, has_user: bool, errors: &mut DraftErrors) -> Option<ObjectStore> {
        let region = self.region.trim();
        match self.engine {
            Engine::S3 => Some(self.object_store(errors)),
            Engine::Elastic | Engine::Kafka if !region.is_empty() => {
                if !has_user {
                    errors.username = Some("Enter the access key that signs for the region");
                }
                Some(ObjectStore {
                    region: region.to_owned(),
                    path_style: false,
                })
            }
            _ => None,
        }
    }

    fn object_store(&self, errors: &mut DraftErrors) -> ObjectStore {
        let region = self.region.trim();
        if region.is_empty() {
            errors.region = Some("Enter a region, e.g. us-east-1");
        }
        ObjectStore {
            region: region.to_owned(),
            path_style: self.path_style,
        }
    }
}

fn parse_port(text: &str) -> Result<u16, &'static str> {
    match text.trim() {
        "" => Err("Enter a port"),
        text => match text.parse::<u16>() {
            Ok(0) | Err(_) => Err("Use 1-65535"),
            Ok(port) => Ok(port),
        },
    }
}

fn host_error(engine: Engine, host: &str) -> Option<&'static str> {
    let file_based = engine.is_file_based();
    if engine == Engine::S3 {
        crate::endpoint_error(host)
    } else if host.is_empty() {
        Some(if file_based {
            "Choose a database file"
        } else {
            "Enter a host"
        })
    } else if host.starts_with('/') && !file_based && !engine.takes_socket() {
        Some("Unix sockets work with PostgreSQL and MySQL; enter a host")
    } else if engine == Engine::Postgres
        && crate::connections::connection::pg_socket_parts(host.trim_end_matches('/'))
            .is_some_and(|(_, port)| port.parse::<u16>().is_err())
    {
        Some("Name the socket folder, or its .s.PGSQL.<port> file")
    } else {
        None
    }
}

/// Jump hosts as `ssh -J` takes them: `[user@]host[:port]`, apart by commas.
fn parse_jump(text: &str) -> Result<Option<String>, &'static str> {
    let Some(text) = non_empty(text) else {
        return Ok(None);
    };
    let hops: Vec<&str> = text.split(',').map(str::trim).collect();
    if hops
        .iter()
        .any(|hop| hop.is_empty() || hop.contains(char::is_whitespace))
    {
        return Err("Write user@host:port, hosts apart by commas");
    }
    Ok(Some(hops.join(",")))
}

fn default_name(engine: Engine, host: &str) -> String {
    if engine.is_file_based() {
        Path::new(host).file_name().map_or_else(
            || host.to_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
    } else if let Some(host) = crate::endpoint_host(host).filter(|_| engine == Engine::S3) {
        host.to_owned()
    } else {
        host.to_owned()
    }
}

/// `text` trimmed, or `None` when that leaves nothing.
pub(crate) fn non_empty(text: &str) -> Option<String> {
    Some(text.trim())
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> ConnectionId {
        ConnectionId("x".into())
    }

    fn draft(engine: Engine, host: &str) -> ProfileDraft {
        ProfileDraft {
            host: host.into(),
            port: engine
                .default_port()
                .map_or_default(|port| port.to_string()),
            username: "app".into(),
            ..ProfileDraft::new(engine)
        }
    }

    #[test]
    fn an_ipv6_host_in_brackets_is_kept_without_them() {
        let built = |engine, host: &str| {
            ProfileDraft {
                host: host.into(),
                port: "1433".into(),
                username: "sa".into(),
                ..ProfileDraft::new(engine)
            }
            .build(ConnectionId("h".into()))
            .unwrap()
            .host
        };
        assert_eq!(built(Engine::Sqlserver, " [::1] "), "::1");
        assert_eq!(built(Engine::Postgres, "[2001:db8::1]"), "2001:db8::1");
        assert_eq!(built(Engine::Postgres, "::1"), "::1");
        assert_eq!(built(Engine::Postgres, "db.local"), "db.local");
        assert_eq!(built(Engine::Sqlite, "[a:b]"), "[a:b]");
    }

    #[test]
    fn the_group_is_trimmed_and_blank_means_none() {
        let mut draft = draft(Engine::Sqlite, "/tmp/a.db");
        draft.group = "  Production ".into();
        let id = ConnectionId("a".into());
        assert_eq!(
            draft.build(id.clone()).unwrap().group.as_deref(),
            Some("Production")
        );
        draft.group = "   ".into();
        assert_eq!(draft.build(id).unwrap().group, None);
    }

    #[test]
    fn minimal_server_draft_uses_defaults() {
        let profile = draft(Engine::Postgres, "  db.local ").build(id()).unwrap();
        assert_eq!(profile.name, "db.local");
        assert_eq!(profile.host, "db.local");
        assert_eq!(profile.port, Some(5432));
        assert_eq!(profile.database, None);
        assert_eq!(profile.username.as_deref(), Some("app"));
        assert_eq!(profile.validate(), Ok(()));
    }

    #[test]
    fn full_draft_keeps_trimmed_values() {
        let profile = ProfileDraft {
            name: " Orders ".into(),
            port: " 6543 ".into(),
            database: " orders ".into(),
            username: " app ".into(),
            ..draft(Engine::Postgres, "localhost")
        }
        .build(id())
        .unwrap();
        assert_eq!(profile.name, "Orders");
        assert_eq!(profile.port, Some(6543));
        assert_eq!(profile.database.as_deref(), Some("orders"));
        assert_eq!(profile.username.as_deref(), Some("app"));
    }

    #[test]
    fn every_missing_required_field_gets_its_own_error() {
        let errors = ProfileDraft::new(Engine::Postgres).build(id()).unwrap_err();
        assert_eq!(
            errors,
            DraftErrors {
                host: Some("Enter a host"),
                port: Some("Enter a port"),
                username: Some("Enter a user"),
                ..DraftErrors::default()
            }
        );
    }

    #[test]
    fn an_ssh_tunnel_needs_a_server_and_takes_defaults_for_the_rest() {
        let draft = |ssh: SshDraft| ProfileDraft {
            host: "10.0.0.5".into(),
            port: "5432".into(),
            username: "app".into(),
            ssh: Some(ssh),
            ..ProfileDraft::new(Engine::Postgres)
        };
        let errors = draft(SshDraft {
            port: "x".into(),
            ..SshDraft::default()
        })
        .build(id())
        .unwrap_err();
        assert_eq!(errors.ssh_host, Some("Enter the SSH server"));
        assert_eq!(errors.ssh_port, Some("Use 1-65535"));

        let profile = draft(SshDraft {
            host: " bastion ".into(),
            ..SshDraft::default()
        })
        .build(id())
        .unwrap();
        assert_eq!(
            profile.ssh,
            Some(SshTunnel {
                host: "bastion".into(),
                port: None,
                user: None,
                key_file: None,
                jump: None,
            })
        );

        #[allow(clippy::result_large_err)]
        let file = |engine| {
            ProfileDraft {
                host: "/x.db".into(),
                ssh: Some(SshDraft::default()),
                ..ProfileDraft::new(engine)
            }
            .build(id())
        };
        assert_eq!(file(Engine::Duckdb).unwrap().ssh, None, "opened here only");
        assert_eq!(
            file(Engine::Sqlite).unwrap_err().ssh_host,
            Some("Enter the SSH server")
        );
    }

    #[test]
    fn jump_hosts_are_trimmed_and_checked() {
        #[allow(clippy::result_large_err)]
        let tunnel = |jump: &str| {
            ProfileDraft {
                host: "10.0.0.5".into(),
                port: "5432".into(),
                username: "app".into(),
                ssh: Some(SshDraft {
                    host: "db-gateway".into(),
                    jump: jump.into(),
                    ..SshDraft::default()
                }),
                ..ProfileDraft::new(Engine::Postgres)
            }
            .build(id())
        };
        let jump = |text: &str| tunnel(text).unwrap().ssh.unwrap().jump;
        assert_eq!(jump("  "), None);
        assert_eq!(jump(" ops@bastion:2222 "), Some("ops@bastion:2222".into()));
        assert_eq!(jump("edge , ops@inner"), Some("edge,ops@inner".into()));
        for bad in ["edge,", "ops @bastion", ",inner"] {
            assert_eq!(
                tunnel(bad).unwrap_err().ssh_jump,
                Some("Write user@host:port, hosts apart by commas"),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_path_as_host_is_a_socket_where_the_engine_takes_one() {
        let draft = |engine: Engine| ProfileDraft {
            host: " /tmp ".into(),
            port: "5432".into(),
            username: "app".into(),
            ..ProfileDraft::new(engine)
        };
        let postgres = draft(Engine::Postgres).build(id()).unwrap();
        assert_eq!(postgres.host, "/tmp");
        assert_eq!(
            postgres.socket().map(|socket| socket.file()).as_deref(),
            Some("/tmp/.s.PGSQL.5432")
        );
        assert!(draft(Engine::Mysql).build(id()).is_ok());
        let bad_file = ProfileDraft {
            host: "/tmp/.s.PGSQL.x".into(),
            ..draft(Engine::Postgres)
        };
        assert_eq!(
            bad_file.build(id()).unwrap_err().host,
            Some("Name the socket folder, or its .s.PGSQL.<port> file")
        );
        assert_eq!(
            draft(Engine::Redis).build(id()).unwrap_err().host,
            Some("Unix sockets work with PostgreSQL and MySQL; enter a host")
        );
    }

    #[test]
    fn tls_files_are_trimmed_and_a_client_certificate_needs_its_key() {
        let draft = |tls: TlsOptions| ProfileDraft {
            host: "db".into(),
            port: "5432".into(),
            username: "app".into(),
            tls,
            ..ProfileDraft::new(Engine::Postgres)
        };
        let errors = draft(TlsOptions {
            client_cert: Some("/c.pem".into()),
            ..TlsOptions::default()
        })
        .build(id())
        .unwrap_err();
        assert_eq!(
            errors.tls_client,
            Some("Give the client certificate and its key together")
        );

        let profile = draft(TlsOptions {
            mode: crate::TlsMode::VerifyFull,
            ca_file: Some(" ~/ca.pem ".into()),
            client_cert: Some(String::new()),
            client_key: Some("  ".into()),
        })
        .build(id())
        .unwrap();
        assert_eq!(
            profile.tls,
            TlsOptions {
                mode: crate::TlsMode::VerifyFull,
                ca_file: Some("~/ca.pem".into()),
                client_cert: None,
                client_key: None,
            }
        );
    }

    #[test]
    fn user_is_optional_where_the_engine_allows_anonymous_access() {
        for engine in [Engine::Redis, Engine::Mongo] {
            let profile = ProfileDraft {
                username: String::new(),
                ..draft(engine, "h")
            }
            .build(id())
            .unwrap();
            assert_eq!(profile.username, None, "{engine:?}");
        }
    }

    #[test]
    fn port_bounds() {
        for bad in ["0", "65536", "-1", "80.5", "99999999999", "abc"] {
            let errors = ProfileDraft {
                port: bad.into(),
                ..draft(Engine::Mongo, "h")
            }
            .build(id())
            .unwrap_err();
            assert_eq!(errors.port, Some("Use 1-65535"), "{bad}");
        }
        for (good, port) in [("1", 1), ("65535", 65535)] {
            let draft = ProfileDraft {
                port: good.into(),
                ..draft(Engine::Mongo, "h")
            };
            assert_eq!(draft.build(id()).unwrap().port, Some(port));
        }
    }

    #[test]
    fn sqlite_needs_only_a_file_and_ignores_server_fields() {
        let errors = ProfileDraft::new(Engine::Sqlite).build(id()).unwrap_err();
        assert_eq!(
            errors,
            DraftErrors {
                host: Some("Choose a database file"),
                ..DraftErrors::default()
            }
        );

        let profile = ProfileDraft {
            port: "not a port".into(),
            database: "main".into(),
            username: "root".into(),
            ..draft(Engine::Sqlite, "/data/shop.db")
        }
        .build(id())
        .unwrap();
        assert_eq!(profile.name, "shop.db");
        assert_eq!(profile.port, None);
        assert_eq!(profile.database, None);
        assert_eq!(profile.username, None);
    }

    #[test]
    fn object_storage_takes_an_endpoint_and_a_region() {
        let elastic = |user: &str| ProfileDraft {
            host: "search-x.es.amazonaws.com".into(),
            port: "443".into(),
            username: user.into(),
            region: "eu-west-1".into(),
            ..ProfileDraft::new(Engine::Elastic)
        };
        let errors = elastic("").build(ConnectionId("a".into())).unwrap_err();
        assert!(errors.username.is_some());
        assert!(elastic("KEY").build(ConnectionId("a".into())).is_ok());

        let store = |host: &str, region: &str| ProfileDraft {
            host: host.into(),
            region: region.into(),
            path_style: true,
            port: "not a port: ignored".into(),
            ..ProfileDraft::new(Engine::S3)
        };
        let profile = store(" https://s3.eu-west-1.amazonaws.com ", " eu-west-1 ")
            .build(id())
            .unwrap();
        assert_eq!(profile.name, "s3.eu-west-1.amazonaws.com");
        assert_eq!(profile.host, "https://s3.eu-west-1.amazonaws.com");
        assert_eq!(profile.port, None);
        assert_eq!(
            profile.object_store,
            Some(ObjectStore {
                region: "eu-west-1".into(),
                path_style: true
            })
        );
        let errors = store("s3.amazonaws.com", " ").build(id()).unwrap_err();
        assert!(errors.host.is_some());
        assert!(errors.region.is_some());
        assert_eq!(errors.port, None);
        assert_eq!(
            ProfileDraft {
                region: "x".into(),
                ..draft(Engine::Postgres, "h")
            }
            .build(id())
            .unwrap()
            .object_store,
            None,
            "only object storage keeps one"
        );
    }

    #[test]
    fn a_libsql_server_keeps_no_user_or_database() {
        let draft = ProfileDraft {
            host: "db-org.turso.io".into(),
            port: "443".into(),
            username: "left over".into(),
            database: "left over".into(),
            ..ProfileDraft::new(Engine::Turso)
        };
        let profile = draft.build(ConnectionId("t".into())).unwrap();
        assert_eq!(profile.username, None);
        assert_eq!(profile.database, None);
    }
}
