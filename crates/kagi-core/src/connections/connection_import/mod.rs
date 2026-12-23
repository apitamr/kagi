//! Saved connections brought in from a file, and written out to one; passwords never travel.

mod dbeaver;
mod tableplus;
#[cfg(test)]
mod tests;
mod urls;

use std::path::Path;

use crate::connections::store;
use crate::{ConnectionId, ConnectionProfile, DraftField, Engine, ProfileDraft, Result};

/// Where an import's connections came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportSource {
    /// Connection URLs, one a line.
    Urls,
    /// TablePlus's `Connections.plist`.
    TablePlus,
    /// DBeaver's `data-sources.json`.
    Dbeaver,
    /// A kagi export.
    Kagi,
}

impl ImportSource {
    /// Its name, for messages ("4 connections from TablePlus").
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Urls => "the URL list",
            Self::TablePlus => "TablePlus",
            Self::Dbeaver => "DBeaver",
            Self::Kagi => "the export",
        }
    }
}

/// A connection the import says something about: why it was left out, or what to check after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportNote {
    /// The connection's name in the file (or its line, for a URL list).
    pub name: String,
    /// What happened, worded for the user.
    pub text: String,
}

/// What a file holds, ready to save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionImport {
    /// The file's kind.
    pub source: ImportSource,
    /// The connections to save, without passwords; their ids are blank.
    pub connections: Vec<ConnectionProfile>,
    /// The ones left out, and why.
    pub skipped: Vec<ImportNote>,
    /// Imported ones to check (a user filled in that the file didn't have).
    pub notes: Vec<ImportNote>,
}

impl ConnectionImport {
    fn new(source: ImportSource) -> Self {
        Self {
            source,
            connections: Vec::new(),
            skipped: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Whether it was added; notes why when not.
    fn push(&mut self, name: &str, draft: &ProfileDraft) -> bool {
        match draft.build(ConnectionId(String::new())) {
            Ok(profile) => {
                self.connections.push(profile);
                true
            }
            Err(errors) => {
                let reason = DraftField::ALL
                    .into_iter()
                    .find_map(|field| errors.get(field))
                    .unwrap_or("it isn't complete");
                self.skip(name, reason);
                false
            }
        }
    }

    fn skip(&mut self, name: &str, reason: impl Into<String>) {
        self.skipped.push(ImportNote {
            name: name.to_owned(),
            text: reason.into(),
        });
    }

    /// Leaves out connections to a place already in `saved` or earlier in the file.
    #[must_use]
    pub fn without_saved(mut self, saved: &[ConnectionProfile]) -> Self {
        let mut kept: Vec<ConnectionProfile> = Vec::new();
        for profile in std::mem::take(&mut self.connections) {
            match saved
                .iter()
                .chain(&kept)
                .find(|other| same_place(other, &profile))
            {
                Some(other) => {
                    let text = format!("already saved as {}", other.name);
                    self.skip(&profile.name, text);
                }
                None => kept.push(profile),
            }
        }
        self.connections = kept;
        self
    }
}

/**
 * Reads the connections in a file, telling its kind by its content.
 *
 * # Errors
 * What is wrong when it holds no connections this can read, worded for the user.
 */
pub fn read_connections(bytes: &[u8]) -> std::result::Result<ConnectionImport, String> {
    let head = &bytes[..bytes.len().min(512)];
    if head.starts_with(b"bplist") || String::from_utf8_lossy(head).contains("<plist") {
        return tableplus::read(bytes);
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "This isn't a file of connections: it isn't text".to_owned())?;
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with('{') {
        return dbeaver::read(text);
    }
    if let Some(profiles) = store::from_toml(text) {
        return Ok(own(profiles));
    }
    urls::read(text)
}

/**
 * Writes `profiles` to `path` in kagi's own format, without keychain entries.
 *
 * # Errors
 * [`crate::Error::Storage`] naming the file if it can't be written.
 */
pub fn export_connections(path: &Path, profiles: &[ConnectionProfile]) -> Result<()> {
    let bare: Vec<ConnectionProfile> = profiles
        .iter()
        .map(|profile| ConnectionProfile {
            via: None,
            database_type: None,
            ..profile.clone().without_secrets()
        })
        .collect();
    store::write_file(path, &bare)
}

fn own(profiles: Vec<ConnectionProfile>) -> ConnectionImport {
    let mut import = ConnectionImport::new(ImportSource::Kagi);
    for profile in profiles {
        match profile.validate() {
            Ok(()) => import.connections.push(ConnectionProfile {
                id: ConnectionId(String::new()),
                ..profile.without_secrets()
            }),
            Err(error) => import.skip(&profile.name, error.to_string()),
        }
    }
    import
}

fn same_place(a: &ConnectionProfile, b: &ConnectionProfile) -> bool {
    a.engine == b.engine && a.address() == b.address() && a.username == b.username && a.ssh == b.ssh
}

fn port_or_default(engine: Engine, port: Option<String>) -> String {
    port.filter(|port| !port.trim().is_empty())
        .or_else(|| engine.default_port().map(|port| port.to_string()))
        .unwrap_or_default()
}

fn libsql_address(draft: &mut ProfileDraft, text: &str) {
    // DBeaver's JDBC URL keeps the server's address after its subprotocol.
    let text = text.trim();
    let address = text
        .rsplit_once("libsql:")
        .map_or(text, |(_, rest)| rest)
        .trim_start_matches('/');
    let (address, plain) = match address.split_once("://") {
        Some((scheme, rest)) => (rest, scheme.eq_ignore_ascii_case("http")),
        None => (address, false),
    };
    let tls = match (plain, address.contains('?')) {
        (false, _) => "",
        (true, false) => "?tls=0",
        (true, true) => "&tls=0",
    };
    if let Ok(url) = crate::UrlDraft::parse(&format!("libsql://{address}{tls}")) {
        draft.host = url.draft.host;
        draft.port = url.draft.port;
        draft.tls = url.draft.tls;
    }
}

fn engine_named(name: &str) -> Option<Engine> {
    let name = name.to_ascii_lowercase();
    // MariaDB first: its drivers often say MySQL too.
    [
        ("maria", Engine::Mariadb),
        ("mysql", Engine::Mysql),
        ("postgres", Engine::Postgres),
        // Before SQLite: a libSQL driver may name it too.
        ("libsql", Engine::Turso),
        ("turso", Engine::Turso),
        ("sqlite", Engine::Sqlite),
        ("duckdb", Engine::Duckdb),
        ("redis", Engine::Redis),
        ("mongo", Engine::Mongo),
    ]
    .into_iter()
    .find_map(|(word, engine)| name.contains(word).then_some(engine))
}
