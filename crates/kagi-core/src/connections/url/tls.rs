//! The TLS options a connection URL's query string carries, in each engine's own spelling.

use super::{decode, options};
use crate::connections::draft::non_empty;
use crate::{Engine, TlsMode, TlsOptions};

/// What a connection URL says about TLS; a part it doesn't name is `None`, so a form keeps its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlTls {
    /// The mode (`rediss://`, `?sslmode=`, `?tls=`…).
    pub mode: Option<TlsMode>,
    /// A CA certificate to trust.
    pub ca_file: Option<String>,
    /// A client certificate.
    pub client_cert: Option<String>,
    /// The client certificate's key.
    pub client_key: Option<String>,
}

impl UrlTls {
    /// `tls` with the parts the URL names put in.
    #[must_use]
    pub fn over(&self, tls: TlsOptions) -> TlsOptions {
        TlsOptions {
            mode: self.mode.unwrap_or(tls.mode),
            ca_file: self.ca_file.clone().or(tls.ca_file),
            client_cert: self.client_cert.clone().or(tls.client_cert),
            client_key: self.client_key.clone().or(tls.client_key),
        }
    }
}

/// What a URL of `scheme` (lowercase) for `engine` says about TLS, by its scheme and its `query`.
pub(super) fn read(engine: Engine, scheme: &str, query: &str) -> Result<UrlTls, &'static str> {
    let mut tls = UrlTls {
        mode: match scheme {
            "rediss" => Some(TlsMode::Require),
            // A broker's certificate is checked, as `mosquitto_sub` does.
            "mqtts" | "rabbitmqs" | "kafkas" => Some(TlsMode::VerifyFull),
            // NATS's clients write `tls://` for a server they reach by TLS.
            "tls" if engine == Engine::Nats => Some(TlsMode::VerifyFull),
            // Turso's URLs are HTTPS unless `tls=0` says otherwise.
            "libsql" | "https" if engine == Engine::Turso => Some(TlsMode::VerifyFull),
            _ => None,
        },
        ..UrlTls::default()
    };
    let mut mongo = MongoFlags::default();
    for (key, value) in options(query) {
        let text = || decode(value);
        match (engine, key.as_str()) {
            (Engine::Postgres, "sslmode") => tls.mode = Some(postgres_mode(&text()?)?),
            (Engine::Postgres, "sslrootcert") => {
                // libpq's `system` means the system's authorities: no file.
                tls.ca_file = path(value)?.filter(|path| path != "system");
            }
            (Engine::Postgres | Engine::Mysql | Engine::Mariadb, "sslcert") => {
                tls.client_cert = path(value)?;
            }
            (Engine::Postgres | Engine::Mysql | Engine::Mariadb, "sslkey") => {
                tls.client_key = path(value)?;
            }
            (Engine::Mysql | Engine::Mariadb, "sslmode") => tls.mode = Some(mysql_mode(&text()?)?),
            (Engine::Mysql | Engine::Mariadb, "tls") => tls.mode = Some(mysql_tls(&text()?)?),
            (Engine::Mysql | Engine::Mariadb, "ssl" | "usessl")
            | (Engine::Clickhouse, "secure")
            | (Engine::Trino | Engine::Elastic, "ssl") => {
                tls.mode = Some(if flag(&text()?)? {
                    TlsMode::Require
                } else {
                    TlsMode::Disable
                });
            }
            (Engine::Mongo, "tls" | "ssl") => mongo.enabled = Some(flag(&text()?)?),
            (Engine::Turso, "tls") => {
                tls.mode = Some(if flag(&text()?)? {
                    TlsMode::VerifyFull
                } else {
                    TlsMode::Disable
                });
            }
            /*
             * SQL Server's `encrypt` (`strict` and `mandatory` mean on) and
             * `trustServerCertificate` add up as MongoDB's switches do.
             */
            (Engine::Sqlserver, "encrypt") => {
                mongo.enabled = Some(match text()?.to_ascii_lowercase().as_str() {
                    "strict" | "mandatory" | "yes" => true,
                    "optional" | "no" => false,
                    other => flag(other)?,
                });
            }
            (Engine::Sqlserver, "trustservercertificate") => mongo.insecure |= flag(&text()?)?,
            (Engine::Mongo, "tlsinsecure" | "tlsallowinvalidcertificates") => {
                mongo.insecure |= flag(&text()?)?;
            }
            (Engine::Mongo, "tlsallowinvalidhostnames") => mongo.any_host |= flag(&text()?)?,
            (Engine::Mysql | Engine::Mariadb, "sslca") | (Engine::Mongo, "tlscafile") => {
                tls.ca_file = path(value)?;
            }
            // MongoDB reads the certificate and its key from one file.
            (Engine::Mongo, "tlscertificatekeyfile") => {
                tls.client_cert = path(value)?;
                tls.client_key.clone_from(&tls.client_cert);
            }
            _ => {}
        }
    }
    tls.mode = mongo.mode().or(tls.mode);
    Ok(tls)
}

/// MongoDB (and SQL Server) spread the mode over several switches, read in any order.
#[derive(Default)]
struct MongoFlags {
    enabled: Option<bool>,
    insecure: bool,
    any_host: bool,
}

impl MongoFlags {
    /// Turning a check off asks for TLS, as it means nothing without it.
    fn mode(&self) -> Option<TlsMode> {
        match self.enabled {
            Some(false) => Some(TlsMode::Disable),
            _ if self.insecure => Some(TlsMode::Require),
            _ if self.any_host => Some(TlsMode::VerifyCa),
            Some(true) => Some(TlsMode::VerifyFull),
            None => None,
        }
    }
}

/// `allow` (plain first, TLS if refused) is as close to `prefer` as the drivers come.
fn postgres_mode(value: &str) -> Result<TlsMode, &'static str> {
    match value.to_ascii_lowercase().as_str() {
        "allow" => Ok(TlsMode::Prefer),
        key => TlsMode::from_key(key)
            .ok_or("Use sslmode=disable, allow, prefer, require, verify-ca or verify-full"),
    }
}

/// MySQL's `ssl-mode`, also in libpq's and MariaDB Connector's words (`verify-full`, `trust`).
fn mysql_mode(value: &str) -> Result<TlsMode, &'static str> {
    match value.to_ascii_lowercase().replace('_', "-").as_str() {
        "disabled" => Ok(TlsMode::Disable),
        "preferred" => Ok(TlsMode::Prefer),
        "required" | "trust" => Ok(TlsMode::Require),
        "verify-identity" => Ok(TlsMode::VerifyFull),
        key => TlsMode::from_key(key)
            .ok_or("Use ssl-mode=disabled, preferred, required, verify_ca or verify_identity"),
    }
}

/// Go's MySQL driver's `tls`: `true` checks the certificate, `skip-verify` doesn't, `preferred` falls back.
fn mysql_tls(value: &str) -> Result<TlsMode, &'static str> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" => Ok(TlsMode::VerifyFull),
        "false" | "0" => Ok(TlsMode::Disable),
        "skip-verify" => Ok(TlsMode::Require),
        "preferred" => Ok(TlsMode::Prefer),
        _ => Err("Use tls=true, false, skip-verify or preferred"),
    }
}

/// A file option's path; `None` for an empty one.
pub(super) fn path(value: &str) -> Result<Option<String>, &'static str> {
    decode(value).map(|path| non_empty(&path))
}

fn flag(value: &str) -> Result<bool, &'static str> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err("Use true or false for a TLS option, e.g. tls=true"),
    }
}
