//! DBeaver's `data-sources.json` (in its workspace's `General/.dbeaver/`).

use serde_json::Value;

use super::{
    ConnectionImport, ImportNote, ImportSource, engine_named, libsql_address, port_or_default,
};
use crate::{Engine, ProfileDraft, SshDraft};

/// The connections in a `data-sources.json`.
pub(super) fn read(text: &str) -> Result<ConnectionImport, String> {
    let file: Value = serde_json::from_str(text)
        .map_err(|error| format!("This JSON isn't DBeaver's data sources: {error}"))?;
    let connections = file
        .get("connections")
        .and_then(Value::as_object)
        .ok_or("This JSON isn't DBeaver's data sources: it has no connections")?;
    let mut import = ConnectionImport::new(ImportSource::Dbeaver);
    for (id, connection) in connections {
        let name = text_at(connection, &["name"]).unwrap_or_else(|| id.clone());
        let config = connection.get("configuration").unwrap_or(&Value::Null);
        let url = text_at(config, &["url"]).unwrap_or_default();
        /*
         * The driver and the URL's subprotocol (never its host) first: the
         * provider is a family (`mysql` for MariaDB's driver too).
         */
        let driver = text_at(connection, &["driver"]).unwrap_or_default();
        let kind = [
            Some(driver.as_str()),
            subprotocol(&url),
            connection.get("provider").and_then(Value::as_str),
        ]
        .into_iter()
        .flatten()
        .find_map(engine_named);
        let Some(engine) = kind else {
            import.skip(&name, format!("{driver} connections aren't supported yet"));
            continue;
        };
        let mut draft = draft(engine, &name, connection, config, &url);
        if engine == Engine::Turso {
            let address = if draft.host.is_empty() {
                url.clone()
            } else {
                draft.host.clone()
            };
            libsql_address(&mut draft, &address);
        }
        let guessed = draft.username.is_empty() && engine.requires_user();
        if guessed {
            draft.username = engine.default_user().unwrap_or_default().into();
        }
        if import.push(&name, &draft) && guessed {
            import.notes.push(ImportNote {
                name: name.clone(),
                text: format!(
                    "DBeaver keeps the user encrypted: set to {}, check it in Edit",
                    draft.username
                ),
            });
        }
    }
    Ok(import)
}

fn draft(
    engine: Engine,
    name: &str,
    connection: &Value,
    config: &Value,
    url: &str,
) -> ProfileDraft {
    let host = if engine.is_file_based() {
        text_at(config, &["database"])
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| file_from_url(url))
    } else {
        text_at(config, &["host"]).unwrap_or_default()
    };
    let port = port_or_default(engine, text_at(config, &["port"]));
    let tunnel = config
        .get("handlers")
        .and_then(|handlers| handlers.get("ssh_tunnel"))
        .filter(|tunnel| tunnel.get("enabled").and_then(Value::as_bool) == Some(true));
    let ssh = tunnel.map(|tunnel| SshDraft {
        host: text_at(tunnel, &["properties", "host"]).unwrap_or_default(),
        port: text_at(tunnel, &["properties", "port"]).unwrap_or_default(),
        user: text_at(tunnel, &["user"])
            .or_else(|| text_at(tunnel, &["properties", "user"]))
            .unwrap_or_default(),
        key_file: text_at(tunnel, &["properties", "keyPath"]).unwrap_or_default(),
        jump: String::new(),
    });
    ProfileDraft {
        name: name.to_owned(),
        host,
        port,
        database: text_at(config, &["database"])
            .filter(|_| !engine.is_file_based())
            .unwrap_or_default(),
        username: text_at(config, &["user"]).unwrap_or_default(),
        group: text_at(connection, &["folder"]).unwrap_or_default(),
        ssh,
        ..ProfileDraft::new(engine)
    }
}

fn text_at(value: &Value, path: &[&str]) -> Option<String> {
    let found = path.iter().try_fold(value, |value, key| value.get(key))?;
    match found {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// `jdbc:sqlite:/data/shop.db` is `sqlite` and `/data/shop.db`.
fn jdbc_parts(url: &str) -> Option<(&str, &str)> {
    url.strip_prefix("jdbc:")?.split_once(':')
}

fn subprotocol(url: &str) -> Option<&str> {
    jdbc_parts(url).map(|(protocol, _)| protocol)
}

fn file_from_url(url: &str) -> String {
    jdbc_parts(url).map_or_default(|(_, path)| path.to_owned())
}
