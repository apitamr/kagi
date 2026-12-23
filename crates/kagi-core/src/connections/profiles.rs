//! The saved connections, kept in step with their [`ProfileStore`], passwords in a [`SecretStore`].

use std::sync::Arc;

use crate::connections::store::{ProfileStore, Saved};
use crate::{ConnectionId, ConnectionProfile, Error, Result, SecretRef, SecretStore, group_names};

/**
 * `profile`'s password as `secrets` keep it, if it has one.
 *
 * # Errors
 * [`crate::Error::Storage`] if the secret store cannot be read.
 */
pub fn password_of(
    profile: &ConnectionProfile,
    secrets: &dyn SecretStore,
) -> Result<Option<String>> {
    match &profile.password {
        Some(entry) => secrets.get(entry),
        None => Ok(None),
    }
}

/**
 * `profile`'s Kafka Schema Registry secret as `secrets` keep it, if it has one.
 *
 * # Errors
 * [`crate::Error::Storage`] if the secret store cannot be read.
 */
pub fn registry_secret_of(
    profile: &ConnectionProfile,
    secrets: &dyn SecretStore,
) -> Result<Option<String>> {
    match profile
        .kafka
        .as_ref()
        .and_then(|k| k.registry_secret.as_ref())
    {
        Some(entry) => secrets.get(entry),
        None => Ok(None),
    }
}

/// Saved connection profiles and their groups, each change written through to the store before it shows.
pub struct Profiles {
    list: Vec<ConnectionProfile>,
    /// Saved groups (which outlive their last connection) and any a connection names.
    groups: Vec<String>,
    store: Box<dyn ProfileStore>,
    secrets: Arc<dyn SecretStore>,
}

impl Profiles {
    /**
     * Loads the profiles from `store`.
     *
     * # Errors
     * [`crate::Error::Storage`] if the store cannot be read; nothing is overwritten then.
     */
    pub fn open(store: Box<dyn ProfileStore>, secrets: Box<dyn SecretStore>) -> Result<Self> {
        let mut saved = store.load()?;
        // Saved as typed before hosts were kept plain.
        for profile in &mut saved.connections {
            profile.host =
                crate::connections::connection::plain_host(profile.engine, &profile.host)
                    .to_owned();
        }
        Ok(Self {
            groups: with_named(saved.groups, &saved.connections),
            list: saved.connections,
            store,
            secrets: Arc::from(secrets),
        })
    }

    /// Every group, empty ones too, sorted ignoring case.
    #[must_use]
    pub fn groups(&self) -> &[String] {
        &self.groups
    }

    fn write(&mut self, list: Vec<ConnectionProfile>, groups: Vec<String>) -> Result<()> {
        let saved = Saved {
            groups: with_named(groups, &list),
            connections: list,
        };
        self.store.save(&saved)?;
        self.list = saved.connections;
        self.groups = saved.groups;
        Ok(())
    }

    /// The profiles, in the order they were added.
    #[must_use]
    pub fn list(&self) -> &[ConnectionProfile] {
        &self.list
    }

    /// The profile with `id`.
    #[must_use]
    pub fn get(&self, id: &ConnectionId) -> Option<&ConnectionProfile> {
        self.list.iter().find(|p| &p.id == id)
    }

    /**
     * Adds `profile`, or replaces the one with the same id; `None` keeps its saved password.
     *
     * Returns `Ok(Some(warning))` when it was saved but an old password could not be removed.
     *
     * # Errors
     * [`crate::Error::Storage`] if it cannot be saved; the list and the password are then unchanged.
     */
    pub fn save(
        &mut self,
        profile: ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Option<Error>> {
        self.save_with_registry(profile, password, None)
    }

    /**
     * [`Self::save`], with a Kafka Schema Registry's secret, kept in an entry of its own.
     *
     * # Errors
     * As [`Self::save`].
     */
    pub fn save_with_registry(
        &mut self,
        mut profile: ConnectionProfile,
        password: Option<&str>,
        registry_secret: Option<&str>,
    ) -> Result<Option<Error>> {
        let existing = self.list.iter().position(|p| p.id == profile.id);
        let old_registry = existing.and_then(|ix| {
            self.list[ix]
                .kafka
                .as_ref()
                .and_then(|k| k.registry_secret.clone())
        });
        let registry_entry = SecretRef(format!("{}:registry", profile.id.0));
        let mut registry_replaced = None;
        if let Some(kafka) = profile.kafka.as_mut() {
            let own = kafka.registry_user.is_some();
            kafka.registry_secret = match registry_secret.filter(|_| own) {
                Some(secret) => {
                    registry_replaced = Some(self.secrets.get(&registry_entry)?);
                    self.secrets.set(&registry_entry, secret)?;
                    Some(registry_entry.clone())
                }
                None if own => old_registry.clone(),
                None => None,
            };
        }
        let registry_dropped = old_registry.filter(|_| {
            profile
                .kafka
                .as_ref()
                .is_none_or(|k| k.registry_secret.is_none())
        });
        let old_entry = existing.and_then(|ix| self.list[ix].password.clone());
        let takes_password = !profile.engine.is_file_based();
        let entry = SecretRef(profile.id.0.clone());

        // The secret it replaced, to put back if the list cannot be saved.
        let mut replaced = None;
        profile.password = match password.filter(|_| takes_password) {
            Some(password) => {
                let previous = self.secrets.get(&entry)?;
                self.secrets.set(&entry, password)?;
                replaced = Some(previous);
                Some(entry.clone())
            }
            None if takes_password => old_entry.clone(),
            None => None,
        };
        let dropped = old_entry.filter(|_| profile.password.is_none());

        let mut next = self.list.clone();
        match existing {
            Some(ix) => next[ix] = profile,
            None => next.push(profile),
        }
        if let Err(error) = self.write(next, self.groups.clone()) {
            // Best effort: the save's failure is the error worth reporting.
            for (entry, previous) in [(&entry, replaced), (&registry_entry, registry_replaced)] {
                let _ = match previous {
                    Some(Some(secret)) => self.secrets.set(entry, &secret),
                    Some(None) => self.secrets.delete(entry),
                    None => Ok(()),
                };
            }
            return Err(error);
        }
        Ok(self.delete_all([dropped, registry_dropped]))
    }

    /**
     * Adds new profiles without passwords (an import's), writing the list once.
     *
     * # Errors
     * [`crate::Error::Storage`] if the list cannot be saved; nothing is added then.
     */
    pub fn add_all(&mut self, profiles: Vec<ConnectionProfile>) -> Result<()> {
        let mut next = self.list.clone();
        next.extend(profiles.into_iter().map(ConnectionProfile::without_secrets));
        self.write(next, self.groups.clone())
    }

    /**
     * Deletes the profile with `id` and its saved password.
     *
     * Returns `Ok(Some(warning))` when its password could not be removed.
     *
     * # Errors
     * [`crate::Error::Storage`] if the list cannot be saved; nothing is deleted then.
     */
    pub fn remove(&mut self, id: &ConnectionId) -> Result<Option<Error>> {
        let Some(ix) = self.list.iter().position(|p| &p.id == id) else {
            return Ok(None);
        };
        let mut next = self.list.clone();
        let removed = next.remove(ix);
        self.write(next, self.groups.clone())?;
        let registry = removed.kafka.and_then(|k| k.registry_secret);
        Ok(self.delete_all([removed.password, registry]))
    }

    /**
     * Adds the group `name` (trimmed); a blank or existing name changes nothing.
     *
     * # Errors
     * [`crate::Error::Storage`] if it cannot be saved; nothing changes then.
     */
    pub fn add_group(&mut self, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || self.groups.iter().any(|group| group == name) {
            return Ok(());
        }
        let mut groups = self.groups.clone();
        groups.push(name.to_owned());
        self.write(self.list.clone(), groups)
    }

    /**
     * Renames the group `from` to `to` (trimmed): an existing `to` merges them, a blank one deletes the group.
     *
     * # Errors
     * [`crate::Error::Storage`] if the list cannot be saved; nothing changes then.
     */
    pub fn rename_group(&mut self, from: &str, to: &str) -> Result<()> {
        let to = Some(to.trim()).filter(|to| !to.is_empty());
        let mut next = self.list.clone();
        for profile in next.iter_mut().filter(|p| p.group.as_deref() == Some(from)) {
            profile.group = to.map(str::to_owned);
        }
        let mut groups: Vec<String> = self.groups.iter().filter(|g| *g != from).cloned().collect();
        groups.extend(to.map(str::to_owned));
        self.write(next, groups)
    }

    /**
     * Deletes the group `name`; its connections stay, in no group.
     *
     * # Errors
     * [`crate::Error::Storage`] if the list cannot be saved; nothing changes then.
     */
    pub fn delete_group(&mut self, name: &str) -> Result<()> {
        self.rename_group(name, "")
    }

    /// The connections in the group `name`.
    #[must_use]
    pub fn in_group(&self, name: &str) -> Vec<&ConnectionProfile> {
        self.list
            .iter()
            .filter(|p| p.group.as_deref() == Some(name))
            .collect()
    }

    /// Where passwords are kept, for reading one off the UI thread later.
    #[must_use]
    pub fn secrets(&self) -> Arc<dyn SecretStore> {
        self.secrets.clone()
    }

    /// Every entry is tried; the first failure comes back as a warning.
    fn delete_all(&self, entries: [Option<SecretRef>; 2]) -> Option<Error> {
        let mut first = None;
        for entry in entries.into_iter().flatten() {
            if let Err(error) = self.secrets.delete(&entry) {
                first.get_or_insert(error);
            }
        }
        first
    }

    /**
     * The saved Kafka Schema Registry secret of the profile with `id`, if it has one.
     *
     * # Errors
     * [`crate::Error::Storage`] if the secret store cannot be read.
     */
    pub fn registry_secret(&self, id: &ConnectionId) -> Result<Option<String>> {
        match self.get(id) {
            Some(profile) => registry_secret_of(profile, &*self.secrets),
            None => Ok(None),
        }
    }

    /**
     * The saved password of the profile with `id`, if it has one.
     *
     * # Errors
     * [`crate::Error::Storage`] if the secret store cannot be read.
     */
    pub fn password(&self, id: &ConnectionId) -> Result<Option<String>> {
        match self.get(id) {
            Some(profile) => password_of(profile, &*self.secrets),
            None => Ok(None),
        }
    }
}

fn with_named(saved: Vec<String>, list: &[ConnectionProfile]) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for name in saved.into_iter().chain(group_names(list)) {
        if !groups.contains(&name) {
            groups.push(name);
        }
    }
    groups.sort_by_key(|name| name.to_lowercase());
    groups
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{Engine, MemorySecrets, MemoryStore};

    #[derive(Default)]
    struct SharedStore {
        inner: MemoryStore,
        fail: std::sync::atomic::AtomicBool,
    }

    impl ProfileStore for Arc<SharedStore> {
        fn load(&self) -> Result<Saved> {
            self.inner.load()
        }

        fn save(&self, saved: &Saved) -> Result<()> {
            if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(Error::Storage("disk full".into()));
            }
            self.inner.save(saved)
        }
    }

    impl SecretStore for Arc<MemorySecrets> {
        fn get(&self, entry: &SecretRef) -> Result<Option<String>> {
            self.as_ref().get(entry)
        }

        fn set(&self, entry: &SecretRef, secret: &str) -> Result<()> {
            self.as_ref().set(entry, secret)
        }

        fn delete(&self, entry: &SecretRef) -> Result<()> {
            self.as_ref().delete(entry)
        }
    }

    fn profile(id: &str, name: &str) -> ConnectionProfile {
        ConnectionProfile {
            group: None,
            id: ConnectionId(id.into()),
            name: name.into(),
            engine: Engine::Postgres,
            host: "localhost".into(),
            port: None,
            database: None,
            username: None,
            password: None,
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

    fn open() -> (Profiles, Arc<SharedStore>, Arc<MemorySecrets>) {
        let store = Arc::new(SharedStore::default());
        let secrets = Arc::new(MemorySecrets::default());
        let profiles = Profiles::open(Box::new(store.clone()), Box::new(secrets.clone())).unwrap();
        (profiles, store, secrets)
    }

    fn id(id: &str) -> ConnectionId {
        ConnectionId(id.into())
    }

    #[test]
    fn imported_profiles_are_added_at_once_or_not_at_all() {
        let (mut profiles, store, _) = open();
        profiles.save(profile("a", "one"), None).unwrap();
        let imported = ConnectionProfile {
            password: Some(SecretRef("not ours".into())),
            ..profile("b", "two")
        };
        profiles
            .add_all(vec![imported, profile("c", "three")])
            .unwrap();
        let names: Vec<&str> = profiles.list().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["one", "two", "three"]);
        assert_eq!(
            profiles.list()[1].password,
            None,
            "no keychain entry of another's"
        );
        assert_eq!(
            store.load().unwrap().connections,
            profiles.list(),
            "written through"
        );

        store.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(profiles.add_all(vec![profile("d", "four")]).is_err());
        assert_eq!(profiles.list().len(), 3, "unchanged");
    }

    #[test]
    fn renaming_a_group_moves_merges_or_ungroups_its_connections() {
        let (mut profiles, store, _) = open();
        let in_group = |id: &str, name: &str, group: &str| ConnectionProfile {
            group: Some(group.into()),
            ..profile(id, name)
        };
        profiles
            .save(in_group("a", "one", "Staging"), None)
            .unwrap();
        profiles.save(in_group("b", "two", "Prod"), None).unwrap();
        profiles.save(profile("c", "three"), None).unwrap();
        let groups = |profiles: &Profiles| -> Vec<Option<String>> {
            profiles.list().iter().map(|p| p.group.clone()).collect()
        };

        profiles.rename_group("Staging", "  Prod ").unwrap();
        assert_eq!(
            groups(&profiles),
            [Some("Prod".into()), Some("Prod".into()), None]
        );
        assert_eq!(profiles.groups(), ["Prod"], "Staging merged into Prod");
        profiles.rename_group("Prod", "").unwrap();
        assert_eq!(groups(&profiles), [None, None, None], "blank ungroups");
        assert_eq!(profiles.groups(), Vec::<String>::new());
        assert_eq!(
            store.load().unwrap().connections,
            profiles.list(),
            "written through"
        );

        profiles
            .save(in_group("a", "one", "Staging"), None)
            .unwrap();
        store.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(profiles.rename_group("Staging", "Other").is_err());
        assert_eq!(
            profiles.list()[0].group.as_deref(),
            Some("Staging"),
            "unchanged"
        );
    }

    #[test]
    fn a_group_stays_until_deleted_and_its_connections_outlive_it() {
        let (mut profiles, store, _) = open();
        profiles.add_group("  Empty ").unwrap();
        profiles.add_group("").unwrap();
        let mut a = ConnectionProfile {
            group: Some("prod".into()),
            ..profile("a", "one")
        };
        profiles.save(a.clone(), None).unwrap();
        assert_eq!(profiles.groups(), ["Empty", "prod"], "sorted ignoring case");

        a.group = None;
        profiles.save(a, None).unwrap();
        assert_eq!(profiles.groups(), ["Empty", "prod"]);
        assert_eq!(store.load().unwrap().groups, ["Empty", "prod"], "saved");
        assert_eq!(profiles.in_group("prod").len(), 0);

        profiles
            .save(
                ConnectionProfile {
                    group: Some("Empty".into()),
                    ..profile("b", "two")
                },
                None,
            )
            .unwrap();
        profiles.delete_group("Empty").unwrap();
        assert_eq!(profiles.groups(), ["prod"]);
        assert_eq!(profiles.list().len(), 2, "its connections stay");
        assert_eq!(profiles.list()[1].group, None);

        let older = MemoryStore::with(vec![ConnectionProfile {
            group: Some("Old".into()),
            ..profile("c", "three")
        }]);
        let reopened = Profiles::open(Box::new(older), Box::new(MemorySecrets::default())).unwrap();
        assert_eq!(reopened.groups(), ["Old"]);

        let repeated = MemoryStore::default();
        repeated
            .save(&Saved {
                connections: Vec::new(),
                groups: vec!["Prod".into(), "prod".into(), "Prod".into()],
            })
            .unwrap();
        let reopened =
            Profiles::open(Box::new(repeated), Box::new(MemorySecrets::default())).unwrap();
        assert_eq!(reopened.groups(), ["Prod", "prod"]);
    }

    #[test]
    fn save_adds_then_replaces_in_place_and_writes_through() {
        let (mut profiles, store, _) = open();
        profiles.save(profile("a", "one"), None).unwrap();
        profiles.save(profile("b", "two"), None).unwrap();
        profiles.save(profile("a", "one renamed"), None).unwrap();

        let names: Vec<_> = profiles.list().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["one renamed", "two"]);
        assert_eq!(store.load().unwrap().connections, profiles.list());
    }

    #[test]
    fn passwords_go_to_the_secret_store_and_survive_edits() {
        let (mut profiles, store, secrets) = open();
        profiles.save(profile("a", "db"), Some("hunter2")).unwrap();
        assert_eq!(profiles.password(&id("a")), Ok(Some("hunter2".into())));
        assert_eq!(
            store.load().unwrap().connections[0].password,
            Some(SecretRef("a".into())),
            "the file holds only the reference"
        );

        profiles.save(profile("a", "renamed"), None).unwrap();
        assert_eq!(profiles.password(&id("a")), Ok(Some("hunter2".into())));

        profiles
            .save(profile("a", "renamed"), Some("s3cret"))
            .unwrap();
        assert_eq!(
            secrets.get(&SecretRef("a".into())),
            Ok(Some("s3cret".into()))
        );
    }

    #[test]
    fn remove_deletes_the_profile_and_its_password() {
        let (mut profiles, store, secrets) = open();
        profiles.save(profile("a", "db"), Some("pw")).unwrap();
        profiles.remove(&id("a")).unwrap();
        assert_eq!(profiles.list(), []);
        assert_eq!(store.load().unwrap().connections, []);
        assert_eq!(secrets.get(&SecretRef("a".into())), Ok(None));
        assert_eq!(profiles.remove(&id("a")), Ok(None));
    }

    #[test]
    fn a_registry_key_keeps_its_secret_beside_the_password_until_it_goes() {
        let (mut profiles, _, secrets) = open();
        let keyed = |user: Option<&str>| ConnectionProfile {
            engine: crate::Engine::Kafka,
            kafka: Some(crate::KafkaOptions {
                schema_registry: Some("https://psrc.example".into()),
                registry_user: user.map(str::to_owned),
                registry_secret: None,
            }),
            ..profile("k", "")
        };
        let entry = SecretRef("k:registry".into());
        profiles
            .save_with_registry(keyed(Some("SRKEY")), Some("pw"), Some("srsecret"))
            .unwrap();
        assert_eq!(secrets.get(&entry), Ok(Some("srsecret".into())));
        assert_eq!(
            profiles.registry_secret(&id("k")),
            Ok(Some("srsecret".into()))
        );
        profiles.save(keyed(Some("SRKEY")), None).unwrap();
        assert_eq!(
            profiles.registry_secret(&id("k")),
            Ok(Some("srsecret".into()))
        );
        profiles.save(keyed(None), None).unwrap();
        assert_eq!(secrets.get(&entry), Ok(None));
        assert_eq!(profiles.registry_secret(&id("k")), Ok(None));
        profiles
            .save_with_registry(keyed(Some("SRKEY")), None, Some("again"))
            .unwrap();
        profiles.remove(&id("k")).unwrap();
        assert_eq!(secrets.get(&entry), Ok(None));
        assert_eq!(secrets.get(&SecretRef("k".into())), Ok(None));
    }

    #[test]
    fn failed_writes_leave_the_list_unchanged() {
        let (mut profiles, store, _) = open();
        profiles.save(profile("a", "db"), None).unwrap();
        store.fail.store(true, std::sync::atomic::Ordering::SeqCst);

        assert!(profiles.save(profile("b", "new"), None).is_err());
        assert!(profiles.remove(&id("a")).is_err());
        assert_eq!(profiles.list().len(), 1);
        assert_eq!(profiles.list()[0].id, id("a"));
    }

    #[test]
    fn a_host_saved_in_brackets_opens_without_them() {
        let saved = ConnectionProfile {
            host: "[::1]".into(),
            ..profile("a", "A")
        };
        let profiles = Profiles::open(
            Box::new(MemoryStore::with(vec![saved])),
            Box::new(MemorySecrets::default()),
        )
        .unwrap();
        assert_eq!(profiles.list()[0].host, "::1");
    }

    #[test]
    fn opening_an_unreadable_store_fails() {
        struct Broken;
        impl ProfileStore for Broken {
            fn load(&self) -> Result<Saved> {
                Err(Error::Storage("corrupt".into()))
            }
            fn save(&self, _: &Saved) -> Result<()> {
                panic!("must never write over unreadable data");
            }
        }
        assert!(Profiles::open(Box::new(Broken), Box::new(MemorySecrets::default())).is_err());
    }

    #[test]
    fn password_of_unknown_or_passwordless_profile_is_none() {
        let (mut profiles, _, _) = open();
        profiles.save(profile("a", "db"), None).unwrap();
        assert_eq!(profiles.password(&id("a")), Ok(None));
        assert_eq!(profiles.password(&id("zzz")), Ok(None));
    }

    #[test]
    fn failed_save_puts_the_previous_password_back() {
        let (mut profiles, store, secrets) = open();
        profiles.save(profile("a", "db"), Some("old")).unwrap();
        store.fail.store(true, std::sync::atomic::Ordering::SeqCst);

        assert!(profiles.save(profile("a", "db"), Some("new")).is_err());
        assert_eq!(profiles.password(&id("a")), Ok(Some("old".into())));

        assert!(profiles.save(profile("b", "db"), Some("pw")).is_err());
        assert_eq!(secrets.get(&SecretRef("b".into())), Ok(None));
    }

    #[test]
    fn file_based_profiles_drop_passwords() {
        let (mut profiles, _, secrets) = open();
        profiles.save(profile("a", "db"), Some("pw")).unwrap();

        let mut sqlite = profile("a", "db");
        sqlite.engine = Engine::Sqlite;
        assert_eq!(profiles.save(sqlite.clone(), Some("ignored")), Ok(None));
        assert_eq!(profiles.get(&id("a")).unwrap().password, None);
        assert_eq!(secrets.get(&SecretRef("a".into())), Ok(None));

        sqlite.id = id("b");
        profiles.save(sqlite, Some("pw")).unwrap();
        assert_eq!(secrets.get(&SecretRef("b".into())), Ok(None));
    }

    #[test]
    fn cleanup_failures_are_warnings_not_errors() {
        #[derive(Default)]
        struct Undeletable(MemorySecrets);
        impl SecretStore for Undeletable {
            fn get(&self, entry: &SecretRef) -> Result<Option<String>> {
                self.0.get(entry)
            }
            fn set(&self, entry: &SecretRef, secret: &str) -> Result<()> {
                self.0.set(entry, secret)
            }
            fn delete(&self, _: &SecretRef) -> Result<()> {
                Err(Error::Storage("keychain locked".into()))
            }
        }

        let mut profiles = Profiles::open(
            Box::new(MemoryStore::default()),
            Box::new(Undeletable::default()),
        )
        .unwrap();
        profiles.save(profile("a", "db"), Some("pw")).unwrap();
        let warning = profiles.remove(&id("a")).unwrap();
        assert_eq!(warning, Some(Error::Storage("keychain locked".into())));
        assert_eq!(profiles.list(), [], "the profile is gone regardless");
    }
}
