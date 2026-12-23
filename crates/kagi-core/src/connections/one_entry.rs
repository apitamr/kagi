/*!
 * Every password in one entry of another [`SecretStore`]: the macOS Keychain asks once per entry
 * read, so one entry means one question. Passwords filed on their own before move in when read.
 */

use std::{
    collections::{BTreeMap, HashSet},
    sync::{Mutex, MutexGuard},
};

use crate::{Error, Result, SecretRef, SecretStore};

/// The entry every password is kept in; profile ids are UUIDs, so none's own entry is named so.
pub const ALL_PASSWORDS: &str = "passwords";

/// Passwords kept together in [`ALL_PASSWORDS`] of `inner`.
pub struct OneEntrySecrets {
    inner: Box<dyn SecretStore>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// `None` before the first read.
    all: Option<BTreeMap<String, String>>,
    /// Looked for in `inner` and not found, so a password that isn't anywhere isn't looked for again.
    not_filed: HashSet<String>,
}

impl OneEntrySecrets {
    /// Keeps every password in one entry of `inner`.
    pub fn new(inner: Box<dyn SecretStore>) -> Self {
        Self {
            inner,
            state: Mutex::default(),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, State>> {
        self.state
            .lock()
            .map_err(|_| Error::Storage("secret store lock poisoned".into()))
    }

    /// An unreadable entry is an error, never taken for none (which would lose them at the next write).
    fn all<'a>(&self, state: &'a mut State) -> Result<&'a mut BTreeMap<String, String>> {
        if state.all.is_none() {
            let read = match self.inner.get(&SecretRef(ALL_PASSWORDS.into()))? {
                Some(text) => serde_json::from_str(&text).map_err(|error| {
                    Error::Storage(format!("The saved passwords can't be read: {error}"))
                })?,
                None => BTreeMap::new(),
            };
            state.all = Some(read);
        }
        state
            .all
            .as_mut()
            .ok_or_else(|| Error::Storage("The saved passwords weren't read".into()))
    }

    fn write(&self, all: &BTreeMap<String, String>) -> Result<()> {
        let text = serde_json::to_string(all)
            .map_err(|error| Error::Storage(format!("The passwords can't be written: {error}")))?;
        self.inner.set(&SecretRef(ALL_PASSWORDS.into()), &text)
    }

    /// Keeps the passwords as they were if they can't be written.
    fn change(&self, change: impl FnOnce(&mut BTreeMap<String, String>)) -> Result<()> {
        let mut state = self.lock()?;
        let all = self.all(&mut state)?;
        let before = all.clone();
        change(all);
        if *all == before {
            return Ok(());
        }
        if let Err(error) = self.write(all) {
            *all = before;
            return Err(error);
        }
        Ok(())
    }
}

impl SecretStore for OneEntrySecrets {
    fn get(&self, entry: &SecretRef) -> Result<Option<String>> {
        let mut state = self.lock()?;
        if let Some(secret) = self.all(&mut state)?.get(&entry.0) {
            return Ok(Some(secret.clone()));
        }
        if state.not_filed.contains(&entry.0) {
            return Ok(None);
        }
        // Filed on its own before: moved in with the others.
        let Some(secret) = self.inner.get(entry)? else {
            state.not_filed.insert(entry.0.clone());
            return Ok(None);
        };
        let all = self.all(&mut state)?;
        all.insert(entry.0.clone(), secret.clone());
        if self.write(all).is_ok() {
            // Best effort: the copy is what is read from now on.
            let _ = self.inner.delete(entry);
        } else {
            all.remove(&entry.0);
        }
        Ok(Some(secret))
    }

    fn set(&self, entry: &SecretRef, secret: &str) -> Result<()> {
        self.change(|all| {
            all.insert(entry.0.clone(), secret.to_owned());
        })?;
        self.lock()?.not_filed.remove(&entry.0);
        Ok(())
    }

    fn delete(&self, entry: &SecretRef) -> Result<()> {
        self.change(|all| {
            all.remove(&entry.0);
        })?;
        // One filed on its own and never read since goes too.
        let filed = !self.lock()?.not_filed.contains(&entry.0);
        if filed {
            self.inner.delete(entry)?;
        }
        Ok(())
    }

    fn preload(&self) -> Result<()> {
        let mut state = self.lock()?;
        self.all(&mut state).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    use super::*;
    use crate::MemorySecrets;

    #[derive(Default)]
    struct Counted {
        secrets: MemorySecrets,
        reads: AtomicUsize,
        refuse: AtomicBool,
    }

    impl SecretStore for Arc<Counted> {
        fn get(&self, entry: &SecretRef) -> Result<Option<String>> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            self.secrets.get(entry)
        }

        fn set(&self, entry: &SecretRef, secret: &str) -> Result<()> {
            if self.refuse.load(Ordering::SeqCst) {
                return Err(Error::Storage("refused".into()));
            }
            self.secrets.set(entry, secret)
        }

        fn delete(&self, entry: &SecretRef) -> Result<()> {
            self.secrets.delete(entry)
        }
    }

    fn entry(name: &str) -> SecretRef {
        SecretRef(name.into())
    }

    #[test]
    fn passwords_are_read_once_and_kept_in_one_entry() {
        let inner = Arc::new(Counted::default());
        let store = OneEntrySecrets::new(Box::new(inner.clone()));
        store.preload().unwrap();
        store.set(&entry("a"), "one").unwrap();
        store.set(&entry("b"), "two").unwrap();
        assert_eq!(store.get(&entry("a")).unwrap().as_deref(), Some("one"));
        assert_eq!(store.get(&entry("b")).unwrap().as_deref(), Some("two"));
        assert_eq!(inner.reads.load(Ordering::SeqCst), 1, "read once, at start");
        assert_eq!(inner.secrets.get(&entry("a")).unwrap(), None);
        let all = inner.secrets.get(&entry(ALL_PASSWORDS)).unwrap().unwrap();
        assert!(all.contains("one") && all.contains("two"));
        let again = OneEntrySecrets::new(Box::new(inner.clone()));
        assert_eq!(again.get(&entry("b")).unwrap().as_deref(), Some("two"));
        again.delete(&entry("b")).unwrap();
        assert_eq!(again.get(&entry("b")).unwrap(), None);
    }

    #[test]
    fn one_filed_on_its_own_moves_in_when_read() {
        let inner = Arc::new(Counted::default());
        inner.secrets.set(&entry("old"), "s3cret").unwrap();
        let store = OneEntrySecrets::new(Box::new(inner.clone()));
        assert_eq!(store.get(&entry("old")).unwrap().as_deref(), Some("s3cret"));
        assert_eq!(inner.secrets.get(&entry("old")).unwrap(), None, "moved");
        let reads = inner.reads.load(Ordering::SeqCst);
        assert_eq!(store.get(&entry("old")).unwrap().as_deref(), Some("s3cret"));
        assert_eq!(store.get(&entry("none")).unwrap(), None);
        assert_eq!(store.get(&entry("none")).unwrap(), None);
        assert_eq!(inner.reads.load(Ordering::SeqCst), reads + 1);
    }

    #[test]
    fn a_refused_write_keeps_the_passwords_as_they_were() {
        let inner = Arc::new(Counted::default());
        let store = OneEntrySecrets::new(Box::new(inner.clone()));
        store.set(&entry("a"), "one").unwrap();
        inner.refuse.store(true, Ordering::SeqCst);
        assert!(store.set(&entry("a"), "two").is_err());
        assert_eq!(store.get(&entry("a")).unwrap().as_deref(), Some("one"));
    }

    #[test]
    fn an_unreadable_entry_is_an_error_not_none() {
        let inner = Arc::new(Counted::default());
        inner
            .secrets
            .set(&entry(ALL_PASSWORDS), "not json")
            .unwrap();
        let store = OneEntrySecrets::new(Box::new(inner.clone()));
        assert!(store.get(&entry("a")).is_err());
        assert!(store.set(&entry("a"), "one").is_err(), "never written over");
        assert_eq!(
            inner.secrets.get(&entry(ALL_PASSWORDS)).unwrap().as_deref(),
            Some("not json")
        );
    }
}
