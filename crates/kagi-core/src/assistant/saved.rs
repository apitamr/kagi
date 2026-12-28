//! A connection's chats with the assistant, kept across restarts.

use std::{
    cmp::Reverse,
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use super::chat::{ChatId, Exchange};
use crate::{ConnectionId, Error, Result, app::toml_file};

const FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct ChatFile {
    /// First in the file, so what is added after it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<u32>,
    #[serde(default)]
    exchanges: Vec<Exchange>,
}

/// A connection's chats in a TOML file of its own; one that could not be read is never written.
#[derive(Debug, Default)]
pub struct SavedChats {
    /// `None` keeps the chats in memory only.
    path: Option<PathBuf>,
    /// Of all chats, in the order they ended.
    exchanges: Vec<Exchange>,
}

impl SavedChats {
    /**
     * The chats of `connection`, in a file named after it in `dir`, or in memory without one. If
     * it can't be read they start empty, in memory only, and the error is returned.
     */
    #[must_use]
    pub fn open(dir: Option<&Path>, connection: &ConnectionId) -> (Self, Option<Error>) {
        let Some(path) = dir.map(|dir| toml_file::connection_file(dir, connection)) else {
            return (Self::default(), None);
        };
        match read(&path) {
            Ok(exchanges) => (
                Self {
                    path: Some(path),
                    exchanges,
                },
                None,
            ),
            Err(error) => (Self::default(), Some(error)),
        }
    }

    /// The chats, the last one gone on with first, each with the start of its first question.
    #[must_use]
    pub fn chats(&self) -> Vec<(ChatId, String)> {
        let mut seen = HashMap::new();
        for (ix, exchange) in self.exchanges.iter().enumerate() {
            let (_, last) = seen
                .entry(exchange.chat)
                .or_insert((&exchange.question, ix));
            *last = ix;
        }
        let mut chats: Vec<_> = seen.into_iter().collect();
        chats.sort_by_key(|(_, (_, last))| Reverse(*last));
        chats
            .into_iter()
            .map(|(id, (question, _))| (id, title(question)))
            .collect()
    }

    /// The chat last gone on with, or one for the first question.
    #[must_use]
    pub fn latest(&self) -> ChatId {
        let last = self.exchanges.last();
        last.map_or_else(|| self.unused_id(), |exchange| exchange.chat)
    }

    /// The exchanges of the chat `id`.
    #[must_use]
    pub fn chat(&self, id: ChatId) -> Vec<Exchange> {
        let of_it = self.exchanges.iter().filter(|exchange| exchange.chat == id);
        of_it.cloned().collect()
    }

    /// An id for a new chat: the time, so that two windows of a connection don't pick the same.
    #[must_use]
    pub fn unused_id(&self) -> ChatId {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |now| u64::try_from(now.as_millis()).unwrap_or(1));
        let ids = self.exchanges.iter().map(|exchange| exchange.chat.0);
        let after = ids.max().map_or(0, |id| id.saturating_add(1));
        ChatId(now.max(after))
    }

    /**
     * Adds an `exchange` that ended to the end of the file, which is not written anew: chats can
     * grow long.
     *
     * # Errors
     * [`Error::Storage`] if the file can't be written.
     */
    pub fn add(&mut self, exchange: &Exchange) -> Result<()> {
        self.exchanges.push(exchange.clone());
        let Some(path) = &self.path else {
            return Ok(());
        };
        toml_file::append(
            path,
            &ChatFile {
                version: (!path.exists()).then_some(FORMAT_VERSION),
                exchanges: vec![exchange.clone()],
            },
        )
    }

    /**
     * Erases the chat `id`, from the file too.
     *
     * # Errors
     * [`Error::Storage`] if the file can't be read, written or removed.
     */
    pub fn remove(&mut self, id: ChatId) -> Result<()> {
        self.exchanges.retain(|exchange| exchange.chat != id);
        let Some(path) = &self.path else {
            return Ok(());
        };
        // As it is now: another window may have added to it.
        let mut exchanges = read(path)?;
        exchanges.retain(|exchange| exchange.chat != id);
        if !exchanges.is_empty() {
            let version = Some(FORMAT_VERSION);
            return toml_file::write(path, &ChatFile { version, exchanges });
        }
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(toml_file::storage_error(path, "remove", error))
            }
            _ => Ok(()),
        }
    }
}

/// The first line of `question`, or its start if that is long.
fn title(question: &str) -> String {
    const MAX_CHARS: usize = 48;
    let line = question.trim().lines().next().unwrap_or_default();
    match line.char_indices().nth(MAX_CHARS) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line.to_owned(),
    }
}

fn read(path: &Path) -> Result<Vec<Exchange>> {
    let Some(file) = toml_file::read::<ChatFile>(path)? else {
        return Ok(Vec::new());
    };
    if let Some(version) = file.version.filter(|version| *version > FORMAT_VERSION) {
        return Err(Error::Storage(format!(
            "{} was written by a newer Kagi (format {version})",
            path.display(),
        )));
    }
    Ok(file.exchanges)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AnswerEnd;

    fn chat() -> Vec<Exchange> {
        let exchange = |answer: &str, end| Exchange {
            partial: answer == "half",
            question: "why?\n\"\"\" 🐕".into(),
            service: "https://api.example.com".into(),
            chat: ChatId::default(),
            answer: answer.into(),
            end: Some(end),
        };
        vec![
            exchange("```sql\nSELECT 'é';\n```", AnswerEnd::Whole),
            exchange("", AnswerEnd::Failed("no \"such\" model".into())),
            exchange("half", AnswerEnd::CutShort),
            exchange("ha", AnswerEnd::Stopped),
        ]
    }

    fn open(dir: &Path, connection: &str) -> SavedChats {
        let (saved, error) = SavedChats::open(Some(dir), &ConnectionId(connection.into()));
        assert_eq!(error, None);
        saved
    }

    fn said(question: &str, chat: ChatId) -> Exchange {
        Exchange {
            chat,
            ..Exchange::new(question.into(), "https://a".into())
        }
    }

    #[test]
    fn a_chat_comes_back_until_it_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let mut saved = open(dir.path(), "c-1");
        assert_eq!(saved.chats(), []);
        for exchange in chat() {
            saved.add(&exchange).unwrap();
        }
        let mut again = open(dir.path(), "c-1");
        for saved in [&saved, &again] {
            assert_eq!(saved.chat(saved.latest()), chat());
        }
        assert_eq!(open(dir.path(), "c-2").chats(), [], "another connection's");
        again.remove(again.latest()).unwrap();
        again.remove(again.latest()).unwrap();
        assert_eq!(again.chats(), []);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn chats_are_kept_apart_the_last_one_used_first() {
        let dir = tempfile::tempdir().unwrap();
        let mut saved = open(dir.path(), "c");
        let first = ChatId::default();
        saved.add(&said("one\nmore", first)).unwrap();
        let second = saved.unused_id();
        assert_ne!(second, first);
        saved.add(&said("two", second)).unwrap();
        assert_ne!(saved.unused_id(), second);
        assert_eq!(saved.latest(), second);
        saved.add(&said("again", first)).unwrap();
        let expected = [(first, "one".to_owned()), (second, "two".to_owned())];
        assert_eq!(saved.chats(), expected);
        assert_eq!(open(dir.path(), "c").chats(), expected);

        // Another window's goes on beside what is removed here.
        let third = ChatId(second.0 + 1);
        open(dir.path(), "c").add(&said("three", third)).unwrap();
        saved.remove(first).unwrap();
        let left = open(dir.path(), "c");
        assert_eq!(left.chat(first), []);
        assert_eq!(left.chat(second), [said("two", second)]);
        assert_eq!(left.latest(), third);
    }

    #[test]
    fn a_chat_is_named_after_its_first_line() {
        assert_eq!(title(" why?\nSELECT 1"), "why?");
        assert_eq!(title(""), "");
        assert_eq!(title(&"é".repeat(48)), "é".repeat(48));
        assert_eq!(title(&"é".repeat(49)), format!("{}…", "é".repeat(48)));
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        for text in ["not = = toml", "version = 99"] {
            let path = dir.path().join("c.toml");
            fs::write(&path, text).unwrap();
            let id = ConnectionId("c".into());
            let (mut saved, error) = SavedChats::open(Some(dir.path()), &id);
            assert!(matches!(error, Some(Error::Storage(_))));
            saved.add(&chat()[0]).unwrap();
            assert_eq!(saved.chats().len(), 1, "in memory");
            saved.remove(saved.latest()).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }

        // Broken since it was read.
        let mut saved = open(dir.path(), "d");
        saved.add(&chat()[0]).unwrap();
        let path = dir.path().join("d.toml");
        fs::write(&path, "not = = toml").unwrap();
        assert!(saved.remove(saved.latest()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "not = = toml");
    }
}
