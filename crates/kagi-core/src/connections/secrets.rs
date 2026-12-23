//! Where connection passwords live: profiles only hold a [`SecretRef`].

use std::{collections::HashMap, sync::Mutex};

use crate::{Error, Result, SecretRef};

/// Reads and writes secrets by reference.
pub trait SecretStore: Send + Sync {
    /**
     * The secret for `entry`, or `None` if there is none.
     *
     * # Errors
     * [`Error::Storage`] if the store cannot be read.
     */
    fn get(&self, entry: &SecretRef) -> Result<Option<String>>;

    /**
     * Stores `secret` under `entry`, replacing any old one.
     *
     * # Errors
     * [`Error::Storage`] if the store cannot be written.
     */
    fn set(&self, entry: &SecretRef, secret: &str) -> Result<()>;

    /**
     * Removes `entry`. Removing a missing entry is not an error.
     *
     * # Errors
     * [`Error::Storage`] if the store cannot be written.
     */
    fn delete(&self, entry: &SecretRef) -> Result<()>;

    /**
     * Reads ahead of the first password wanted, so a keychain that asks first asks at start.
     *
     * # Errors
     * [`Error::Storage`] if the store cannot be read.
     */
    fn preload(&self) -> Result<()> {
        Ok(())
    }
}

/// Secrets kept in memory only.
#[derive(Default)]
pub struct MemorySecrets {
    secrets: Mutex<HashMap<String, String>>,
}

impl MemorySecrets {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, String>>> {
        self.secrets
            .lock()
            .map_err(|_| Error::Storage("secret store lock poisoned".into()))
    }
}

impl SecretStore for MemorySecrets {
    fn get(&self, entry: &SecretRef) -> Result<Option<String>> {
        Ok(self.lock()?.get(&entry.0).cloned())
    }

    fn set(&self, entry: &SecretRef, secret: &str) -> Result<()> {
        self.lock()?.insert(entry.0.clone(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, entry: &SecretRef) -> Result<()> {
        self.lock()?.remove(&entry.0);
        Ok(())
    }
}
