//! The connections open when the app last quit, when each was last opened, and which Kagi ran.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::app::toml_file;
use crate::{ConnectionId, Error, Result, Version};

const FORMAT_VERSION: u32 = 1;
const RECENT_LIMIT: usize = 20;
/// The last version that didn't write its own number into the file.
const BEFORE_VERSIONS_WERE_KEPT: Version = Version {
    major: 0,
    minor: 17,
    patch: 1,
};

/// The connections open when the app last quit, in opening order, and the recently opened ones.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LastSession {
    /// The open connections, each once.
    pub connections: Vec<ConnectionId>,
    /// The connections opened lately, the latest first, each once.
    pub recent: Vec<RecentConnection>,
    /// The version of Kagi that last ran; `None` when none has yet.
    pub ran: Option<Version>,
}

/// A connection and when it was last opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentConnection {
    /// The saved connection.
    pub id: ConnectionId,
    /// When it was last opened, in seconds since the Unix epoch.
    pub opened_at: u64,
}

#[derive(Serialize, Deserialize)]
struct SessionFile {
    version: u32,
    #[serde(default)]
    connections: Vec<ConnectionId>,
    #[serde(default)]
    recent: Vec<RecentConnection>,
    /// The version of Kagi that wrote it.
    #[serde(default)]
    ran: Option<String>,
}

impl LastSession {
    /**
     * Reads `path`; no connections if it does not exist.
     *
     * # Errors
     * [`Error::Storage`] if it can't be read or parsed, or was written by a newer version.
     */
    pub fn load(path: &Path) -> Result<Self> {
        let Some(file) = toml_file::read::<SessionFile>(path)? else {
            return Ok(Self::default());
        };
        if file.version > FORMAT_VERSION {
            return Err(Error::Storage(format!(
                "{} was written by a newer Kagi (format {})",
                path.display(),
                file.version
            )));
        }
        Ok(Self {
            connections: file.connections,
            recent: file.recent,
            ran: file
                .ran
                .and_then(|version| version.parse().ok())
                .or(Some(BEFORE_VERSIONS_WERE_KEPT)),
        })
    }

    /**
     * Writes the session to `path`.
     *
     * # Errors
     * [`Error::Storage`] if the file cannot be written.
     */
    pub fn save(&self, path: &Path) -> Result<()> {
        toml_file::write(
            path,
            &SessionFile {
                version: FORMAT_VERSION,
                connections: self.connections.clone(),
                recent: self.recent.clone(),
                ran: self.ran.map(|version| version.to_string()),
            },
        )
    }

    /// The connections to open again: those still saved (`is_saved`), in order, each once.
    #[must_use]
    pub fn to_reopen(&self, is_saved: impl Fn(&ConnectionId) -> bool) -> Vec<ConnectionId> {
        let mut reopen: Vec<ConnectionId> = Vec::new();
        for id in &self.connections {
            if is_saved(id) && !reopen.contains(id) {
                reopen.push(id.clone());
            }
        }
        reopen
    }

    /**
     * Keeps `version` as the one that runs now. Returns the older one it replaced: once per update,
     * never at the first run or after a downgrade.
     */
    pub fn runs(&mut self, version: Version) -> Option<Version> {
        self.ran.replace(version).filter(|before| *before < version)
    }

    /// Notes that `id` was opened at `now` (Unix seconds): it becomes the most recent.
    pub fn opened(&mut self, id: &ConnectionId, now: u64) {
        self.recent.retain(|recent| recent.id != *id);
        self.recent.insert(
            0,
            RecentConnection {
                id: id.clone(),
                opened_at: now,
            },
        );
        self.recent.truncate(RECENT_LIMIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> ConnectionId {
        ConnectionId(s.into())
    }

    #[test]
    fn round_trips_and_a_missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        assert_eq!(LastSession::load(&path), Ok(LastSession::default()));

        let mut session = LastSession {
            connections: vec![id("shop"), id("analytics 🐕")],
            ran: Some("1.2.3".parse().unwrap()),
            ..LastSession::default()
        };
        session.opened(&id("shop"), 1_700_000_000);
        session.save(&path).unwrap();
        assert_eq!(LastSession::load(&path), Ok(session));
    }

    #[test]
    fn an_update_is_told_once_and_a_first_run_or_a_downgrade_never() {
        let version = |text: &str| text.parse::<Version>().unwrap();
        let mut session = LastSession::default();
        assert_eq!(session.runs(version("1.0.0")), None, "a first run");
        assert_eq!(session.runs(version("1.0.0")), None);
        assert_eq!(session.runs(version("1.2.0")), Some(version("1.0.0")));
        assert_eq!(session.runs(version("1.2.0")), None, "told once");
        assert_eq!(session.runs(version("1.1.0")), None, "a downgrade");
    }

    #[test]
    fn a_newer_format_or_a_broken_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        std::fs::write(&path, "version = 99\nconnections = [\"a\"]\n").unwrap();
        assert!(LastSession::load(&path).is_err());
        std::fs::write(&path, "not toml [").unwrap();
        assert!(LastSession::load(&path).is_err());
    }

    #[test]
    fn only_saved_connections_reopen_in_order_and_once() {
        let session = LastSession {
            connections: vec![id("b"), id("gone"), id("a"), id("b")],
            ..LastSession::default()
        };
        assert_eq!(session.to_reopen(|c| c.0 != "gone"), [id("b"), id("a")]);
        assert_eq!(
            LastSession::default().to_reopen(|_| true),
            Vec::<ConnectionId>::new()
        );
    }

    #[test]
    fn the_latest_opened_comes_first_once_and_the_oldest_drop() {
        let mut session = LastSession::default();
        session.opened(&id("a"), 10);
        session.opened(&id("b"), 20);
        session.opened(&id("a"), 30);
        let order: Vec<_> = session
            .recent
            .iter()
            .map(|r| (r.id.0.as_str(), r.opened_at))
            .collect();
        assert_eq!(order, [("a", 30), ("b", 20)]);

        for n in 0..RECENT_LIMIT + 3 {
            session.opened(&id(&n.to_string()), 100 + n as u64);
        }
        assert_eq!(session.recent.len(), RECENT_LIMIT);
        assert_eq!(session.recent[0].id, id(&(RECENT_LIMIT + 2).to_string()));
    }

    #[test]
    fn a_file_of_an_older_kagi_still_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        std::fs::write(&path, "version = 1\nconnections = [\"a\"]\n").unwrap();
        let session = LastSession::load(&path).unwrap();
        assert_eq!(session.connections, [id("a")]);
        assert_eq!(session.recent, Vec::<RecentConnection>::new());
        assert_eq!(session.ran, Some(BEFORE_VERSIONS_WERE_KEPT));
    }
}
