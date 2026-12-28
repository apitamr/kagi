//! Where the app keeps its data: files in the platform data folder, passwords in the OS keychain.

use std::{path::PathBuf, sync::OnceLock};

use kagi_core::{
    ConnectionId, Error, HistoryStore, MemoryHistory, MemoryTabs, Result, SavedChats, SecretRef,
    SecretStore, TabsStore, TomlHistoryFile, TomlTabsFile,
};

use crate::dev::demo;

const KEYCHAIN_SERVICE: &str = "kagi";

const DATA_FOLDER: &str = "kagi";

/// Where passwords are kept, as a message names it.
pub const KEYCHAIN: &str = if cfg!(target_os = "macos") {
    "the Keychain"
} else if cfg!(target_os = "windows") {
    "the Credential Manager"
} else {
    "the keyring"
};

/// The app where the user sees and removes saved passwords.
pub const KEYCHAIN_APP: &str = if cfg!(target_os = "macos") {
    "Keychain Access"
} else if cfg!(target_os = "windows") {
    "the Credential Manager"
} else {
    "the keyring manager (Passwords and Keys, KWalletManager)"
};

/// The profiles file, `connections.toml` in the data folder.
pub fn profiles_path() -> Result<PathBuf> {
    data_file("connections.toml")
}

/// The settings file.
pub fn settings_path() -> Result<PathBuf> {
    data_file("settings.toml")
}

/// The user's SQL snippets file.
pub fn snippets_path() -> Result<PathBuf> {
    data_file("snippets.toml")
}

/// The last session's file.
pub fn session_path() -> Result<PathBuf> {
    data_file("session.toml")
}

/// The backup schedules and their log.
pub fn backups_path() -> Result<PathBuf> {
    data_file("backups.toml")
}

/// The folder of programs Kagi downloads (MongoDB's database tools).
pub fn tools_path() -> Result<PathBuf> {
    data_file("tools")
}

/// Where `connection`'s query history is kept: a file, or memory in demo mode.
pub fn history_store(connection: &ConnectionId) -> Box<dyn HistoryStore> {
    match data_file("history") {
        Ok(dir) if !demo::enabled() => Box::new(TomlHistoryFile::new(&dir, connection)),
        _ => Box::<MemoryHistory>::default(),
    }
}

/// The other databases of `connection` with a history of their own.
pub fn history_databases(connection: &ConnectionId) -> Vec<String> {
    match data_file("history") {
        Ok(dir) if !demo::enabled() => TomlHistoryFile::databases(&dir, connection),
        _ => Vec::new(),
    }
}

/// Where `connection`'s open tabs are kept, as for [`history_store`].
pub fn tabs_store(connection: &ConnectionId) -> Box<dyn TabsStore> {
    match data_file("tabs") {
        Ok(dir) if !demo::enabled() => Box::new(TomlTabsFile::new(&dir, connection)),
        _ => Box::<MemoryTabs>::default(),
    }
}

/// `connection`'s chat with the assistant, as for [`history_store`], and why it couldn't be read.
pub fn saved_chat(connection: &ConnectionId) -> (SavedChats, Option<Error>) {
    let dir = data_file("chats").ok().filter(|_| !demo::enabled());
    SavedChats::open(dir.as_deref(), connection)
}

/// The folder map tiles are kept in; `None` on a system without a cache folder.
pub fn tile_cache() -> Option<PathBuf> {
    dirs::cache_dir().map(|dir| dir.join(DATA_FOLDER).join("tiles"))
}

fn data_file(name: &str) -> Result<PathBuf> {
    static ROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
    ROOT.get_or_init(|| dirs::data_dir().map(|dir| dir.join(DATA_FOLDER)))
        .as_ref()
        .map(|root| root.join(name))
        .ok_or_else(|| Error::Storage("This system has no application data folder".into()))
}

/**
 * Where passwords are kept: the OS keychain. On macOS all of them in one
 * entry (`kagi_core::OneEntrySecrets`), as its Keychain asks once for each
 * entry an app reads; elsewhere one entry each, as those don't ask per
 * entry (and Windows caps an entry's size).
 */
pub fn keychain() -> Box<dyn SecretStore> {
    if cfg!(target_os = "macos") {
        Box::new(kagi_core::OneEntrySecrets::new(Box::new(KeychainSecrets)))
    } else {
        Box::new(KeychainSecrets)
    }
}

/// Passwords in the OS keychain, one entry per connection.
pub struct KeychainSecrets;

impl KeychainSecrets {
    fn entry(entry: &SecretRef) -> Result<keyring::Entry> {
        keyring::Entry::new(KEYCHAIN_SERVICE, &entry.0).map_err(keychain_error)
    }
}

impl SecretStore for KeychainSecrets {
    fn get(&self, entry: &SecretRef) -> Result<Option<String>> {
        match Self::entry(entry)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(keychain_error(error)),
        }
    }

    fn set(&self, entry: &SecretRef, secret: &str) -> Result<()> {
        Self::entry(entry)?
            .set_password(secret)
            .map_err(keychain_error)
    }

    fn delete(&self, entry: &SecretRef) -> Result<()> {
        match Self::entry(entry)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(keychain_error(error)),
        }
    }
}

fn keychain_error(error: keyring::Error) -> Error {
    let hint = kagi_drivers::snap::missing_plug_hint(kagi_drivers::snap::PASSWORDS)
        .map_or_default(|hint| format!(". {hint}"));
    Error::Storage(format!("Couldn't reach {KEYCHAIN}: {error}{hint}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses the OS keychain"]
    fn the_keychain_keeps_replaces_and_forgets_a_password() {
        let entry = SecretRef(format!("test-{}", uuid::Uuid::new_v4()));
        let store = KeychainSecrets;
        assert_eq!(store.get(&entry).unwrap(), None);

        store.set(&entry, "pässwörd 🐕").unwrap();
        assert_eq!(store.get(&entry).unwrap().as_deref(), Some("pässwörd 🐕"));
        store.set(&entry, "second").unwrap();
        assert_eq!(store.get(&entry).unwrap().as_deref(), Some("second"));

        store.delete(&entry).unwrap();
        assert_eq!(store.get(&entry).unwrap(), None);
        store.delete(&entry).unwrap();
    }
}
