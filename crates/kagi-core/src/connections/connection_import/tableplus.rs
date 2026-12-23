//! TablePlus's `Connections.plist`; passwords, TLS modes, colors and groups are left out.

use serde::Deserialize;

use super::{ConnectionImport, ImportSource, engine_named, libsql_address, port_or_default};
use crate::{Engine, ProfileDraft, SshDraft};

/// Every key is optional: older versions write fewer.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct Entry {
    connection_name: String,
    driver: String,
    database_host: String,
    #[serde(deserialize_with = "text_or_number")]
    database_port: String,
    database_user: String,
    database_name: String,
    database_path: String,
    database_socket: String,
    #[serde(rename = "isUseSocket")]
    use_socket: bool,
    #[serde(rename = "isOverSSH")]
    over_ssh: bool,
    server_address: String,
    #[serde(deserialize_with = "text_or_number")]
    server_port: String,
    server_user: String,
    #[serde(rename = "isUsePrivateKey")]
    use_private_key: bool,
    server_private_key_name: String,
}

/// The connections in a `Connections.plist`.
pub(super) fn read(bytes: &[u8]) -> Result<ConnectionImport, String> {
    let connections: Vec<Entry> = plist::from_bytes(bytes)
        .map_err(|error| format!("This property list isn't TablePlus's connections: {error}"))?;
    let mut import = ConnectionImport::new(ImportSource::TablePlus);
    for connection in connections {
        let name = connection.connection_name.clone();
        match engine_named(&connection.driver) {
            Some(engine) => {
                import.push(&name, &draft(engine, connection));
            }
            None => import.skip(
                &name,
                format!("{} connections aren't supported yet", connection.driver),
            ),
        }
    }
    Ok(import)
}

fn draft(engine: Engine, connection: Entry) -> ProfileDraft {
    let host = if engine.is_file_based() {
        connection.database_path
    } else if connection.use_socket && !connection.database_socket.is_empty() {
        connection.database_socket
    } else {
        connection.database_host
    };
    let port = port_or_default(engine, Some(connection.database_port));
    let ssh = connection.over_ssh.then(|| SshDraft {
        host: connection.server_address,
        port: connection.server_port,
        user: connection.server_user,
        key_file: if connection.use_private_key {
            key_path(&connection.server_private_key_name)
        } else {
            String::new()
        },
        jump: String::new(),
    });
    let mut draft = ProfileDraft {
        name: connection.connection_name,
        host,
        port,
        database: connection.database_name,
        username: connection.database_user,
        ssh,
        ..ProfileDraft::new(engine)
    };
    if engine == Engine::Turso {
        let address = draft.host.clone();
        libsql_address(&mut draft, &address);
    }
    draft
}

fn text_or_number<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Port {
        Text(String),
        Number(u64),
    }
    Ok(match Port::deserialize(deserializer)? {
        Port::Text(text) => text,
        Port::Number(number) => number.to_string(),
    })
}

/// TablePlus may keep only the name of a key in `~/.ssh`.
fn key_path(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() || name.contains('/') {
        name.to_owned()
    } else {
        format!("~/.ssh/{name}")
    }
}
