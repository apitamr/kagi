//! Query history: a connection's runs, newest last, capped at [`HISTORY_LIMIT`] besides favourites.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

use crate::app::toml_file;
use crate::{ConnectionId, Error, Result};

/// Runs kept per connection besides the favourites.
pub const HISTORY_LIMIT: usize = 1000;

const FORMAT_VERSION: u32 = 1;

/// One statement that was run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryItem {
    /// Unique in its history; never reused while the history lives.
    pub id: u64,
    /// The statement as it was run.
    pub sql: String,
    /// When it started, in Unix seconds.
    pub at: i64,
    /// How long the database took, when it answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Rows returned or changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
    /// Why it failed, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Kept by [`History::clear`] and the cap.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favourite: bool,
    /// A saved query's name ([`History::save_query`]): kept like a favourite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl HistoryItem {
    /// Whether [`History::clear`] and the cap leave it: a favourite or a saved query.
    #[must_use]
    pub fn is_kept(&self) -> bool {
        self.favourite || self.name.is_some()
    }
}

/// What [`History::save_query`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    /// Saved anew, or again with the text it had.
    Saved,
    /// Another text saved under the name gave way.
    Replaced,
}

/// How a run went, for [`History::record`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// The statement.
    pub sql: String,
    /// When it started, in Unix seconds.
    pub at: i64,
    /// How long the database took, when it answered.
    pub duration_ms: Option<u64>,
    /// Rows returned or changed.
    pub rows: Option<u64>,
    /// Why it failed, if it did.
    pub error: Option<String>,
}

/// Loads and saves one connection's history.
pub trait HistoryStore: Send {
    /**
     * Reads the saved runs, oldest first. A store never written is empty.
     *
     * # Errors
     * [`Error::Storage`] if the data exists but cannot be read or parsed.
     */
    fn load(&self) -> Result<Vec<HistoryItem>>;

    /**
     * Replaces the saved runs with `items`.
     *
     * # Errors
     * [`Error::Storage`] if the data cannot be written.
     */
    fn save(&self, items: &[HistoryItem]) -> Result<()>;
}

#[derive(Serialize, Deserialize)]
struct HistoryFile {
    version: u32,
    #[serde(default)]
    runs: Vec<HistoryItem>,
}

/// A connection's history in its own TOML file, written atomically.
pub struct TomlHistoryFile {
    path: PathBuf,
}

impl TomlHistoryFile {
    /// The history of `connection`, in a file named after it in `dir`.
    #[must_use]
    pub fn new(dir: &Path, connection: &ConnectionId) -> Self {
        Self {
            path: toml_file::connection_file(dir, connection),
        }
    }

    /// The other databases of `connection` that have a history of their own in `dir` (see [`ConnectionId::on_database`]).
    #[must_use]
    pub fn databases(dir: &Path, connection: &ConnectionId) -> Vec<String> {
        let prefix = connection.on_database("").0;
        let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
        files
            .filter_map(|file| toml_file::connection_of(&file.path()))
            .filter_map(|id| Some(id.0.strip_prefix(&prefix)?.to_owned()))
            .collect()
    }

    /// The file this store reads and writes.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl HistoryStore for TomlHistoryFile {
    fn load(&self) -> Result<Vec<HistoryItem>> {
        let Some(file) = toml_file::read::<HistoryFile>(&self.path)? else {
            return Ok(Vec::new());
        };
        if file.version > FORMAT_VERSION {
            return Err(Error::Storage(format!(
                "{} was written by a newer Kagi (format {})",
                self.path.display(),
                file.version
            )));
        }
        Ok(file.runs)
    }

    fn save(&self, items: &[HistoryItem]) -> Result<()> {
        toml_file::write(
            &self.path,
            &HistoryFile {
                version: FORMAT_VERSION,
                runs: items.to_vec(),
            },
        )
    }
}

/// A history kept in memory only (demo mode, tests).
#[derive(Default)]
pub struct MemoryHistory(Mutex<Vec<HistoryItem>>);

impl HistoryStore for MemoryHistory {
    fn load(&self) -> Result<Vec<HistoryItem>> {
        Ok(self.0.lock().map_or_default(|items| items.clone()))
    }

    fn save(&self, items: &[HistoryItem]) -> Result<()> {
        if let Ok(mut saved) = self.0.lock() {
            *saved = items.to_vec();
        }
        Ok(())
    }
}

/// One connection's runs, written through to its store; one that couldn't be read is never written.
pub struct History {
    items: Vec<HistoryItem>,
    store: Box<dyn HistoryStore>,
    /// Off after a failed load.
    saving: bool,
}

impl History {
    /// Loads the history from `store`; unreadable, it starts empty in memory and the error is returned.
    pub fn open(store: Box<dyn HistoryStore>) -> (Self, Option<Error>) {
        let (items, error) = match store.load() {
            Ok(items) => (items, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let saving = error.is_none();
        (
            Self {
                items,
                store,
                saving,
            },
            error,
        )
    }

    /// The runs, oldest first.
    #[must_use]
    pub fn items(&self) -> &[HistoryItem] {
        &self.items
    }

    /**
     * Adds `run` as the newest item, dropping the oldest unkept runs past [`HISTORY_LIMIT`], and saves.
     *
     * # Errors
     * [`Error::Storage`] if it could not be saved; it is kept in memory.
     */
    pub fn record(&mut self, run: Run) -> Result<HistoryItem> {
        let item = HistoryItem {
            id: self.next_id(),
            sql: run.sql,
            at: run.at,
            duration_ms: run.duration_ms,
            rows: run.rows,
            error: run.error,
            favourite: false,
            name: None,
        };
        self.items.push(item.clone());
        let mut over = self
            .items
            .iter()
            .filter(|item| !item.is_kept())
            .count()
            .saturating_sub(HISTORY_LIMIT);
        self.items.retain(|item| {
            let drop = over > 0 && !item.is_kept();
            if drop {
                over -= 1;
            }
            !drop
        });
        self.save().map(|()| item)
    }

    /**
     * Stars or unstars run `id`, and saves.
     *
     * # Errors
     * [`Error::Storage`] if it could not be saved.
     */
    pub fn set_favourite(&mut self, id: u64, favourite: bool) -> Result<()> {
        if let Some(item) = self.items.iter_mut().find(|item| item.id == id) {
            item.favourite = favourite;
        }
        self.save()
    }

    /**
     * Forgets run `id`, and saves.
     *
     * # Errors
     * [`Error::Storage`] if it could not be saved.
     */
    pub fn remove(&mut self, id: u64) -> Result<()> {
        self.items.retain(|item| item.id != id);
        self.save()
    }

    /**
     * Forgets every run but the favourites and saved queries, and saves.
     *
     * # Errors
     * [`Error::Storage`] if it could not be saved.
     */
    pub fn clear(&mut self) -> Result<()> {
        self.items.retain(HistoryItem::is_kept);
        self.save()
    }

    /**
     * Saves `sql` as the starred query `name` (trimmed); one saved under that name takes the new text.
     *
     * # Errors
     * [`Error::Query`] for a blank name or text; [`Error::Storage`] if it could not be saved.
     */
    pub fn save_query(
        &mut self,
        name: &str,
        sql: &str,
        at: i64,
    ) -> Result<(HistoryItem, SaveOutcome)> {
        let (name, sql) = (name.trim(), sql.trim());
        if name.is_empty() {
            return Err(Error::Query("Give the query a name".into()));
        }
        if sql.is_empty() {
            return Err(Error::Query("There is no query to save".into()));
        }
        let known = self
            .items
            .iter_mut()
            .find(|item| item.name.as_deref() == Some(name));
        let (item, outcome) = if let Some(saved) = known {
            let outcome = if saved.sql == sql {
                SaveOutcome::Saved
            } else {
                SaveOutcome::Replaced
            };
            sql.clone_into(&mut saved.sql);
            saved.at = at;
            (saved.clone(), outcome)
        } else {
            let item = HistoryItem {
                id: self.next_id(),
                sql: sql.to_owned(),
                at,
                duration_ms: None,
                rows: None,
                error: None,
                favourite: true,
                name: Some(name.to_owned()),
            };
            self.items.push(item.clone());
            (item, SaveOutcome::Saved)
        };
        self.save().map(|()| (item, outcome))
    }

    /// Item `id`, if it is still there.
    #[must_use]
    pub fn get(&self, id: u64) -> Option<&HistoryItem> {
        self.items.iter().find(|item| item.id == id)
    }

    /// The name `sql` (trimmed) is saved under; the latest one, if several.
    #[must_use]
    pub fn saved_name(&self, sql: &str) -> Option<&str> {
        let sql = sql.trim();
        self.items
            .iter()
            .filter(|item| item.sql == sql)
            .filter_map(|item| Some((item.at, item.name.as_deref()?)))
            .max_by_key(|(at, _)| *at)
            .map(|(_, name)| name)
    }

    /// The saved queries, by name.
    #[must_use]
    pub fn saved(&self) -> Vec<&HistoryItem> {
        let mut saved: Vec<&HistoryItem> = self
            .items
            .iter()
            .filter(|item| item.name.is_some())
            .collect();
        saved.sort_by(|a, b| a.name.cmp(&b.name));
        saved
    }

    fn next_id(&self) -> u64 {
        self.items
            .iter()
            .map(|item| item.id)
            .max()
            .map_or(1, |id| id + 1)
    }

    fn save(&self) -> Result<()> {
        if self.saving {
            self.store.save(&self.items)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(sql: &str, at: i64) -> Run {
        Run {
            sql: sql.into(),
            at,
            duration_ms: Some(3),
            rows: Some(1),
            error: None,
        }
    }

    fn sqls(history: &History) -> Vec<&str> {
        history
            .items()
            .iter()
            .map(|item| item.sql.as_str())
            .collect()
    }

    #[test]
    fn records_star_remove_and_clear_round_trip_through_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let id = ConnectionId("4f6c-uuid".into());
        let (mut history, error) = History::open(Box::new(TomlHistoryFile::new(dir.path(), &id)));
        assert_eq!(error, None);
        let first = history.record(run("SELECT 1", 10)).unwrap();
        let second = history.record(run("SELECT 'two'\nFROM t", 20)).unwrap();
        history.record(run("SELECT 3", 30)).unwrap();
        assert!(second.id > first.id);
        history.set_favourite(first.id, true).unwrap();
        history.remove(second.id).unwrap();

        let (reopened, _) = History::open(Box::new(TomlHistoryFile::new(dir.path(), &id)));
        assert_eq!(reopened.items(), history.items());
        assert_eq!(sqls(&reopened), ["SELECT 1", "SELECT 3"]);

        history.clear().unwrap();
        assert_eq!(sqls(&history), ["SELECT 1"], "favourites survive clearing");
    }

    #[test]
    fn a_connections_other_databases_are_found_by_their_files() {
        let dir = tempfile::tempdir().unwrap();
        let shop = ConnectionId("shop".into());
        assert!(TomlHistoryFile::databases(&dir.path().join("none"), &shop).is_empty());
        let logs = ConnectionId("shop2".into());
        for id in [
            shop.clone(),
            shop.on_database("caf\u{e9} logs"),
            logs.on_database("other"),
        ] {
            TomlHistoryFile::new(dir.path(), &id).save(&[]).unwrap();
        }
        std::fs::write(dir.path().join("x\u{e9}0.toml"), "").unwrap();
        std::fs::write(dir.path().join("xyz.toml"), "").unwrap();
        assert_eq!(
            TomlHistoryFile::databases(dir.path(), &shop),
            ["caf\u{e9} logs"]
        );
    }

    #[test]
    fn saved_queries_are_named_kept_and_replaced_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let id = ConnectionId("saved".into());
        let (mut history, _) = History::open(Box::new(TomlHistoryFile::new(dir.path(), &id)));
        history.record(run("SELECT 1", 1)).unwrap();
        let (saved, outcome) = history
            .save_query(
                "  Paris users ",
                "SELECT * FROM users WHERE city = 'Paris';\n",
                5,
            )
            .unwrap();
        assert_eq!(outcome, SaveOutcome::Saved);
        assert_eq!(
            history.saved_name("SELECT * FROM users WHERE city = 'Paris';"),
            Some("Paris users")
        );
        assert_eq!(saved.name.as_deref(), Some("Paris users"));
        assert!(saved.favourite && saved.is_kept());
        assert_eq!(saved.sql, "SELECT * FROM users WHERE city = 'Paris';");
        assert_eq!(
            history.saved_name("SELECT * FROM users WHERE city = 'Paris';"),
            Some("Paris users")
        );
        let (again, outcome) = history.save_query("Paris users", "SELECT 2", 6).unwrap();
        assert_eq!(outcome, SaveOutcome::Replaced);
        assert_eq!(
            history.get(again.id).map(|i| i.sql.as_str()),
            Some("SELECT 2")
        );
        let (_, outcome) = history.save_query("Paris users", "SELECT 2", 6).unwrap();
        assert_eq!(outcome, SaveOutcome::Saved, "the same text again");
        assert_eq!((again.id, again.sql.as_str()), (saved.id, "SELECT 2"));
        history.save_query("all", "SELECT 3", 7).unwrap();
        let names: Vec<_> = history
            .saved()
            .iter()
            .filter_map(|i| i.name.as_deref())
            .collect();
        assert_eq!(names, ["Paris users", "all"]);
        history.set_favourite(saved.id, false).unwrap();
        history.clear().unwrap();
        assert_eq!(sqls(&history), ["SELECT 2", "SELECT 3"]);
        let (reopened, _) = History::open(Box::new(TomlHistoryFile::new(dir.path(), &id)));
        assert_eq!(reopened.saved().len(), 2, "kept in the file");
        for (name, sql) in [("", "SELECT 1"), ("x", "  ")] {
            assert!(
                history.save_query(name, sql, 8).is_err(),
                "{name:?} {sql:?}"
            );
        }
    }

    #[test]
    fn the_cap_drops_the_oldest_but_never_a_favourite() {
        let (mut history, _) = History::open(Box::<MemoryHistory>::default());
        let kept = history.record(run("starred", 0)).unwrap();
        history.set_favourite(kept.id, true).unwrap();
        for i in 1..=HISTORY_LIMIT + 2 {
            history
                .record(run(&format!("SELECT {i}"), i.try_into().unwrap()))
                .unwrap();
        }
        assert_eq!(history.items().len(), HISTORY_LIMIT + 1);
        assert_eq!(sqls(&history)[..2], ["starred", "SELECT 3"]);
        let last = history.items().last().unwrap();
        assert_eq!(last.sql, format!("SELECT {}", HISTORY_LIMIT + 2));
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let id = ConnectionId("c".into());
        let store = TomlHistoryFile::new(dir.path(), &id);
        std::fs::write(store.path(), "not = = toml").unwrap();
        let (mut history, error) = History::open(Box::new(store));
        assert!(matches!(error, Some(Error::Storage(_))));
        history.record(run("SELECT 1", 1)).unwrap();
        assert_eq!(sqls(&history), ["SELECT 1"], "kept for the session");
        let text = std::fs::read_to_string(dir.path().join("c.toml")).unwrap();
        assert_eq!(text, "not = = toml");
    }

    #[test]
    fn odd_ids_make_safe_file_names() {
        let dir = Path::new("/h");
        let path = |id: &str| TomlHistoryFile::new(dir, &ConnectionId(id.into())).path;
        assert_eq!(path("6b1e-42_a"), Path::new("/h/6b1e-42_a.toml"));
        assert_eq!(path("../x"), Path::new("/h/x2e2e2f78.toml"));
        assert_eq!(path(""), Path::new("/h/x.toml"));
        assert_eq!(path("é"), Path::new("/h/xc3a9.toml"));
    }
}
