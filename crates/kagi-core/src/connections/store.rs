//! Where saved connection profiles live: a TOML file on disk, or memory.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::app::toml_file;
use crate::{ConnectionProfile, Error, Result};

const FORMAT_VERSION: u32 = 1;

/// What a [`ProfileStore`] keeps: the connections, and the groups, which outlive their last connection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    /// The saved connections, in the order they were added.
    pub connections: Vec<ConnectionProfile>,
    /// The groups, including empty ones.
    pub groups: Vec<String>,
}

/// Loads and saves the full list of profiles and groups.
pub trait ProfileStore: Send + Sync {
    /**
     * Reads everything saved. A store that was never written is empty.
     *
     * # Errors
     * [`Error::Storage`] if the data exists but cannot be read or parsed.
     */
    fn load(&self) -> Result<Saved>;

    /**
     * Replaces what is saved with `saved`.
     *
     * # Errors
     * [`Error::Storage`] if the data cannot be written.
     */
    fn save(&self, saved: &Saved) -> Result<()>;
}

#[derive(Serialize, Deserialize)]
struct ProfilesFile {
    version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<String>,
    #[serde(default)]
    connections: Vec<ConnectionProfile>,
}

/// Writes `profiles` to `path` as a profiles file, atomically.
pub(crate) fn write_file(path: &Path, profiles: &[ConnectionProfile]) -> Result<()> {
    toml_file::write(
        path,
        &ProfilesFile {
            version: FORMAT_VERSION,
            groups: Vec::new(),
            connections: profiles.to_vec(),
        },
    )
}

/// The profiles in a profiles file's TOML; `None` when `text` isn't one.
pub(crate) fn from_toml(text: &str) -> Option<Vec<ConnectionProfile>> {
    toml::from_str::<ProfilesFile>(text)
        .ok()
        .filter(|file| file.version <= FORMAT_VERSION)
        .map(|file| file.connections)
}

/// Profiles in a TOML file, written atomically (see `toml_file::write`).
pub struct TomlFileStore {
    path: PathBuf,
}

impl TomlFileStore {
    /// A store backed by the file at `path` (created on first save).
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The file this store reads and writes.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl ProfileStore for TomlFileStore {
    fn load(&self) -> Result<Saved> {
        let Some(file) = toml_file::read::<ProfilesFile>(&self.path)? else {
            return Ok(Saved::default());
        };
        if file.version > FORMAT_VERSION {
            return Err(toml_file::storage_error(
                &self.path,
                "read",
                format!("it was written by a newer Kagi (format {})", file.version),
            ));
        }
        Ok(Saved {
            connections: file.connections,
            groups: file.groups,
        })
    }

    fn save(&self, saved: &Saved) -> Result<()> {
        let file = ProfilesFile {
            version: FORMAT_VERSION,
            groups: saved.groups.clone(),
            connections: saved.connections.clone(),
        };
        toml_file::write(&self.path, &file)
    }
}

/// Profiles kept in memory only; nothing survives the process.
#[derive(Default)]
pub struct MemoryStore {
    saved: Mutex<Saved>,
}

impl MemoryStore {
    /// A store that starts with `profiles`, in no groups but theirs.
    #[must_use]
    pub fn with(profiles: Vec<ConnectionProfile>) -> Self {
        Self {
            saved: Mutex::new(Saved {
                connections: profiles,
                groups: Vec::new(),
            }),
        }
    }
}

impl ProfileStore for MemoryStore {
    fn load(&self) -> Result<Saved> {
        Ok(self.lock()?.clone())
    }

    fn save(&self, saved: &Saved) -> Result<()> {
        *self.lock()? = saved.clone();
        Ok(())
    }
}

impl MemoryStore {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Saved>> {
        self.saved
            .lock()
            .map_err(|_| Error::Storage("profile store lock poisoned".into()))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{ConnectionId, Engine, SecretRef};

    fn profile(id: &str) -> ConnectionProfile {
        ConnectionProfile {
            group: None,
            id: ConnectionId(id.into()),
            name: format!("db {id}"),
            engine: Engine::Postgres,
            host: "localhost".into(),
            port: Some(6543),
            database: Some("app".into()),
            username: None,
            password: Some(SecretRef(id.into())),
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
    fn missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = TomlFileStore::new(dir.path().join("nope.toml"));
        assert_eq!(store.load(), Ok(Saved::default()));
    }

    fn saved(connections: Vec<ConnectionProfile>) -> Saved {
        Saved {
            connections,
            groups: Vec::new(),
        }
    }

    #[test]
    fn round_trips_through_a_nested_folder() {
        let dir = tempfile::tempdir().unwrap();
        let store = TomlFileStore::new(dir.path().join("a/b/connections.toml"));
        let all = Saved {
            connections: vec![profile("1"), profile("2")],
            groups: vec!["Empty".into(), "Prod".into()],
        };
        store.save(&all).unwrap();
        assert_eq!(store.load().unwrap(), all);
        assert!(!store.path().with_extension("toml.tmp").exists());
    }

    #[test]
    fn file_is_readable_and_holds_no_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let store = TomlFileStore::new(dir.path().join("c.toml"));
        store.save(&saved(vec![profile("x")])).unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.starts_with("version = 1"));
        assert!(text.contains("engine = \"postgres\""));
        assert!(text.contains("keychain_entry = \"x\""));
        assert!(!text.contains("username"), "empty fields are omitted");
        assert!(!text.contains("groups"), "no groups, no line");
    }

    #[test]
    fn hand_written_minimal_file_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.toml");
        fs::write(
            &path,
            "version = 1\n[[connections]]\nid = \"a\"\nname = \"local\"\nengine = \"sqlite\"\nhost = \"/x.db\"\n",
        )
        .unwrap();
        let profiles = TomlFileStore::new(&path).load().unwrap().connections;
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].engine, Engine::Sqlite);
        assert_eq!(profiles[0].port, None);
        assert_eq!(profiles[0].color, None, "files from before colors load");
    }

    #[test]
    fn a_color_is_saved_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let store = TomlFileStore::new(dir.path().join("c.toml"));
        let marked = ConnectionProfile {
            color: Some(crate::ConnectionColor::Red),
            ..profile("prod")
        };
        store
            .save(&saved(vec![marked.clone(), profile("dev")]))
            .unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        assert_eq!(text.matches("color = \"red\"").count(), 1);
        assert_eq!(
            store.load().unwrap().connections,
            vec![marked, profile("dev")]
        );
    }

    #[test]
    fn corrupt_or_newer_files_are_errors_not_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.toml");
        fs::write(&path, "this is = = not toml").unwrap();
        assert!(matches!(
            TomlFileStore::new(&path).load(),
            Err(Error::Storage(_))
        ));

        fs::write(&path, "version = 99\n").unwrap();
        let Err(Error::Storage(message)) = TomlFileStore::new(&path).load() else {
            panic!("a newer format must not load");
        };
        assert!(message.contains("newer"));
    }

    #[test]
    fn memory_store_round_trips() {
        let store = MemoryStore::with(vec![profile("1")]);
        assert_eq!(store.load().unwrap().connections.len(), 1);
        store.save(&Saved::default()).unwrap();
        assert_eq!(store.load(), Ok(Saved::default()));
    }
}
