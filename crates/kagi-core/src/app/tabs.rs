//! A connection's open tabs, kept across restarts.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::app::toml_file;
use crate::{ConnectionId, Error, Result};

const FORMAT_VERSION: u32 = 1;

/// One tab as it is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SavedTab {
    /// A query tab.
    Query {
        /// The editor's text.
        text: String,
        /// The `.sql` file it was opened from or saved to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<PathBuf>,
    },
    /// A table's tab.
    Table {
        /// The table's namespace.
        namespace: String,
        /// The table.
        table: String,
    },
}

/// A connection's tabs in order, and the one in front.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTabs {
    /// The tabs, in tab order.
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    /// Index into `tabs` of the one in front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<usize>,
    /// Indexes into `tabs` of the left and right panes of a split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<[usize; 2]>,
}

/// Loads and saves one connection's tabs.
pub trait TabsStore: Send {
    /**
     * Reads the saved tabs. A store never written has none.
     *
     * # Errors
     * [`Error::Storage`] if the data exists but cannot be read or parsed.
     */
    fn load(&self) -> Result<SavedTabs>;

    /**
     * Replaces the saved tabs.
     *
     * # Errors
     * [`Error::Storage`] if the data cannot be written.
     */
    fn save(&self, tabs: &SavedTabs) -> Result<()>;
}

#[derive(Serialize, Deserialize)]
struct TabsFile {
    version: u32,
    #[serde(flatten)]
    tabs: SavedTabs,
}

/// A connection's tabs in its own TOML file, written atomically.
pub struct TomlTabsFile {
    path: PathBuf,
}

impl TomlTabsFile {
    /// The tabs of `connection`, in a file named after it in `dir`.
    #[must_use]
    pub fn new(dir: &Path, connection: &ConnectionId) -> Self {
        Self {
            path: toml_file::connection_file(dir, connection),
        }
    }

    /// The file this store reads and writes.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl TabsStore for TomlTabsFile {
    fn load(&self) -> Result<SavedTabs> {
        let Some(file) = toml_file::read::<TabsFile>(&self.path)? else {
            return Ok(SavedTabs::default());
        };
        if file.version > FORMAT_VERSION {
            return Err(Error::Storage(format!(
                "{} was written by a newer Kagi (format {})",
                self.path.display(),
                file.version
            )));
        }
        Ok(file.tabs)
    }

    fn save(&self, tabs: &SavedTabs) -> Result<()> {
        toml_file::write(
            &self.path,
            &TabsFile {
                version: FORMAT_VERSION,
                tabs: tabs.clone(),
            },
        )
    }
}

/// Tabs kept in memory only (demo mode, tests).
#[derive(Default)]
pub struct MemoryTabs(Mutex<SavedTabs>);

impl TabsStore for MemoryTabs {
    fn load(&self) -> Result<SavedTabs> {
        Ok(self.0.lock().map_or_default(|tabs| tabs.clone()))
    }

    fn save(&self, tabs: &SavedTabs) -> Result<()> {
        if let Ok(mut saved) = self.0.lock() {
            saved.clone_from(tabs);
        }
        Ok(())
    }
}

/// A connection's tabs as last saved, written through to its store; one that could not be read is never written.
pub struct OpenTabs {
    saved: SavedTabs,
    store: Box<dyn TabsStore>,
    /// Whether changes are saved; off after a failed load.
    saving: bool,
}

impl OpenTabs {
    /// Loads the tabs from `store`; if they can't be read there are none, kept in memory only, and the error is returned.
    pub fn open(store: Box<dyn TabsStore>) -> (Self, Option<Error>) {
        match store.load() {
            Ok(saved) => (
                Self {
                    saved,
                    store,
                    saving: true,
                },
                None,
            ),
            Err(error) => (
                Self {
                    saved: SavedTabs::default(),
                    store,
                    saving: false,
                },
                Some(error),
            ),
        }
    }

    /// The tabs as last saved.
    #[must_use]
    pub fn saved(&self) -> &SavedTabs {
        &self.saved
    }

    /**
     * Saves `tabs`, unless they are what was saved last.
     *
     * # Errors
     * [`Error::Storage`] if they could not be written; they are kept.
     */
    pub fn set(&mut self, tabs: SavedTabs) -> Result<()> {
        if tabs == self.saved {
            return Ok(());
        }
        self.saved = tabs;
        if self.saving {
            self.store.save(&self.saved)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SavedTabs {
        SavedTabs {
            tabs: vec![
                SavedTab::Query {
                    text: "SELECT 1;\n-- \"quoted\"\n".into(),
                    file: None,
                },
                SavedTab::Table {
                    namespace: "main".into(),
                    table: "users".into(),
                },
                SavedTab::Query {
                    text: String::new(),
                    file: Some("/tmp/report.sql".into()),
                },
            ],
            active: Some(1),
            split: None,
        }
    }

    #[test]
    fn tabs_round_trip_through_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let id = ConnectionId("c-1".into());
        let (mut tabs, error) = OpenTabs::open(Box::new(TomlTabsFile::new(dir.path(), &id)));
        assert_eq!(error, None);
        assert_eq!(tabs.saved(), &SavedTabs::default(), "none at first");
        tabs.set(sample()).unwrap();
        let (reopened, _) = OpenTabs::open(Box::new(TomlTabsFile::new(dir.path(), &id)));
        assert_eq!(reopened.saved(), &sample());
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let store = TomlTabsFile::new(dir.path(), &ConnectionId("c".into()));
        std::fs::write(store.path(), "not = = toml").unwrap();
        let path = store.path().to_owned();
        let (mut tabs, error) = OpenTabs::open(Box::new(store));
        assert!(matches!(error, Some(Error::Storage(_))));
        tabs.set(sample()).unwrap();
        assert_eq!(tabs.saved(), &sample(), "kept for the session");
        assert_eq!(std::fs::read_to_string(path).unwrap(), "not = = toml");
    }
}
