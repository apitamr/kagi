//! Connection URLs read into a connection form, so a pasted URL fills every field at once.

mod tls;

pub use tls::UrlTls;

use crate::{Engine, ProfileDraft, TlsMode, TlsOptions};

/// A connection URL as a filled-in form; its password stays apart, so it only ever reaches the keychain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlDraft {
    /// The form's fields; its TLS is the URL's over the defaults.
    pub draft: ProfileDraft,
    /// The URL's password, if it had one.
    pub password: Option<String>,
    /// What the URL says about TLS, for a form that keeps what it doesn't name.
    pub tls: UrlTls,
}

impl UrlDraft {
    /**
     * Reads a connection URL of any engine's scheme: parts are percent-decoded, a missing port is the engine's default.
     *
     * # Errors
     * What is wrong with the URL, worded for the user.
     */
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let text = text.trim();
        let (scheme, rest) = text
            .split_once(':')
            .ok_or("Start with a scheme, e.g. postgres://")?;
        let scheme = scheme.to_ascii_lowercase();
        let srv = scheme == "mongodb+srv";
        // A service's own scheme: its engine's protocol, on its port.
        let service = crate::type_of_scheme(&scheme);
        let engine = match service.map(|t| t.engine) {
            Some(engine) => engine,
            // Turso's dashboard also gives a database's HTTPS address.
            None if scheme == "https" && on_turso(rest) => Engine::Turso,
            None => engine_for(&scheme)?,
        };
        if engine.is_file_based() {
            return file(engine, rest);
        }
        let rest = rest
            .strip_prefix("//")
            .ok_or("Put // after the scheme, e.g. postgres://host")?;
        let fragment = rest.contains('#');
        let rest = rest.split('#').next().unwrap_or_default();
        let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        server_only(engine, fragment, path)?;
        let (user_info, host_port) = match authority.rsplit_once('@') {
            Some((user_info, host_port)) => (Some(user_info), host_port),
            None => (None, authority),
        };
        if host_port.contains(',') {
            return Err("Use a URL with a single host");
        }
        let (host, port) = split_host_port(host_port)?;
        if srv && port.is_some() {
            return Err("A mongodb+srv:// URL has no port: its servers are looked up");
        }
        let (username, password) = match user_info {
            Some(info) => match info.split_once(':') {
                Some((user, password)) => (decode(user)?, Some(decode(password)?)),
                None => (decode(info)?, None),
            },
            None => (String::new(), None),
        };
        let explicit_port = port.is_some();
        let port = match port {
            Some(port) => port.to_string(),
            None if srv => String::new(),
            None => service
                .and_then(|t| t.port)
                .or(engine.default_port())
                .map_or_default(|port| port.to_string()),
        };
        let url_tls = tls::read(engine, &scheme, query)?;
        /*
         * ClickHouse, Trino and MQTT brokers serve TLS on a port of their
         * own; a libSQL server without it listens on 8080.
         */
        let port = match url_tls.mode {
            Some(TlsMode::Require | TlsMode::VerifyCa | TlsMode::VerifyFull)
                if engine == Engine::Clickhouse && !explicit_port =>
            {
                "8443".to_owned()
            }
            Some(mode)
                if matches!(
                    engine,
                    Engine::Turso | Engine::Trino | Engine::Mqtt | Engine::Rabbitmq
                ) && !explicit_port =>
            {
                crate::EngineForm(engine)
                    .port_for_tls(mode)
                    .map_or(port, |port| port.to_string())
            }
            _ => port,
        };
        let host = match query_host(engine, query)? {
            Some(path) => path,
            None if host.is_empty() => "localhost".into(),
            // `%2Ftmp` is a socket folder, as libpq writes it in the host.
            None if host
                .get(..3)
                .is_some_and(|start| start.eq_ignore_ascii_case("%2F")) =>
            {
                decode(host)?
            }
            None => host.into(),
        };
        Ok(Self {
            draft: ProfileDraft {
                host,
                port,
                database: decode(path.trim_end_matches('/'))?,
                username,
                srv,
                tls: url_tls.over(TlsOptions::default()),
                database_type: service.map(|t| t.name.to_owned()),
                region: aws_region(engine, query)?,
                ..ProfileDraft::new(engine)
            },
            password: password
                .or(auth_token(engine, query)?)
                .filter(|p| !p.is_empty()),
            tls: url_tls,
        })
    }
}

/// PostgreSQL's `host=` (libpq's spelling), MySQL's and MariaDB's `socket=/file`.
fn query_host(engine: Engine, query: &str) -> Result<Option<String>, &'static str> {
    let name = match engine {
        Engine::Postgres => "host",
        Engine::Mysql | Engine::Mariadb => "socket",
        _ => return Ok(None),
    };
    for (_, value) in options(query).filter(|(key, _)| key == name) {
        let Some(path) = tls::path(value)? else {
            continue;
        };
        if engine != Engine::Postgres && !path.starts_with('/') {
            return Err("Give the socket as an absolute path, e.g. /tmp/mysql.sock");
        }
        return Ok(Some(path));
    }
    Ok(None)
}

fn on_turso(rest: &str) -> bool {
    let authority = rest
        .trim_start_matches('/')
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    let host = host.split(':').next().unwrap_or_default();
    host.to_ascii_lowercase().ends_with(".turso.io")
}

fn aws_region(engine: Engine, query: &str) -> Result<String, &'static str> {
    if engine != Engine::Elastic {
        return Ok(String::new());
    }
    options(query)
        .find(|(key, _)| key == "region")
        .map_or(Ok(String::new()), |(_, value)| decode(value))
}

fn auth_token(engine: Engine, query: &str) -> Result<Option<String>, &'static str> {
    if engine != Engine::Turso {
        return Ok(None);
    }
    options(query)
        .find(|(key, _)| key == "authtoken")
        .map(|(_, value)| decode(value))
        .transpose()
}

/// Names lowercased without `-` and `_`, so `ssl-mode`, `sslMode` and `ssl_mode` are one.
fn options(query: &str) -> impl Iterator<Item = (String, &str)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let key = key
                .chars()
                .filter(|c| !matches!(c, '-' | '_'))
                .map(|c| c.to_ascii_lowercase())
                .collect();
            (key, value)
        })
}

/// Refuses a broker's URL that names more than where it is: topics go in Subscribe to.
fn server_only(engine: Engine, fragment: bool, path: &str) -> Result<(), &'static str> {
    let path = !path.trim_matches('/').is_empty();
    match engine {
        // A topic filter's `#` would read as the URL's fragment and be cut.
        Engine::Mqtt if fragment || path => {
            Err("An mqtt:// URL names the broker only: put topics in Subscribe to")
        }
        Engine::Nats if path => {
            Err("A nats:// URL names the server only: put subjects in Subscribe to")
        }
        _ => Ok(()),
    }
}

fn engine_for(scheme: &str) -> Result<Engine, &'static str> {
    match scheme {
        "postgres" | "postgresql" => Ok(Engine::Postgres),
        "mysql" => Ok(Engine::Mysql),
        "mariadb" => Ok(Engine::Mariadb),
        "redis" | "rediss" => Ok(Engine::Redis),
        "mongodb" | "mongodb+srv" => Ok(Engine::Mongo),
        "sqlite" | "sqlite3" | "file" => Ok(Engine::Sqlite),
        "duckdb" => Ok(Engine::Duckdb),
        "clickhouse" => Ok(Engine::Clickhouse),
        "sqlserver" | "mssql" => Ok(Engine::Sqlserver),
        "libsql" => Ok(Engine::Turso),
        "trino" => Ok(Engine::Trino),
        "mqtt" | "mqtts" => Ok(Engine::Mqtt),
        "nats" | "tls" => Ok(Engine::Nats),
        "rabbitmq" | "rabbitmqs" => Ok(Engine::Rabbitmq),
        "kafka" | "kafkas" | "redpanda" => Ok(Engine::Kafka),
        "elasticsearch" | "elastic" => Ok(Engine::Elastic),
        _ => Err(
            "Use a postgres://, cockroachdb://, mysql://, mariadb://, sqlserver://, clickhouse://, trino://, presto://, elasticsearch://, opensearch://, libsql://, redis://, mongodb://, mqtt://, nats:// (or tls://), rabbitmq://, kafka://, sqlite: or duckdb: URL",
        ),
    }
}

/// `sqlite:///abs/path.db`, `sqlite://path.db` or `sqlite:path.db` (`duckdb:` alike).
fn file(engine: Engine, rest: &str) -> Result<UrlDraft, &'static str> {
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let path = rest.strip_prefix("//").unwrap_or(rest);
    let path = decode(path)?;
    if path.is_empty() {
        return Err("Add the database file's path, e.g. sqlite:///data/shop.db");
    }
    Ok(UrlDraft {
        draft: ProfileDraft {
            host: path,
            ..ProfileDraft::new(engine)
        },
        password: None,
        tls: UrlTls::default(),
    })
}

/// `host`, `host:port`, `[::1]` or `[::1]:port`.
fn split_host_port(text: &str) -> Result<(&str, Option<u16>), &'static str> {
    let (host, port) = if let Some(bracketed) = text.strip_prefix('[') {
        let (host, after) = bracketed
            .split_once(']')
            .ok_or("Close the IPv6 address with ]")?;
        match after {
            "" => (host, None),
            _ => (
                host,
                Some(after.strip_prefix(':').ok_or("Put : before the port")?),
            ),
        }
    } else {
        match text.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (text, None),
        }
    };
    let port = match port {
        None | Some("") => None,
        Some(port) => match port.parse::<u16>() {
            Ok(0) | Err(_) => return Err("The port must be 1-65535"),
            Ok(port) => Some(port),
        },
    };
    Ok((host, port))
}

fn decode(text: &str) -> Result<String, &'static str> {
    const BAD: &str = "The URL has a broken % escape";
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        if byte == b'%' {
            let hex = bytes.get(i + 1..i + 3).ok_or(BAD)?;
            // `from_str_radix` alone would take a sign: `%+1` is no escape.
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return Err(BAD);
            }
            let hex = std::str::from_utf8(hex).map_err(|_| BAD)?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| BAD)?);
            i += 3;
        } else {
            out.push(byte);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| BAD)
}

#[cfg(test)]
mod tests;
