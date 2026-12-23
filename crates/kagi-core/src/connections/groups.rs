//! Connection groups: the sidebar lists saved connections under the groups they name.

use crate::ConnectionProfile;

/// Every group named by `profiles`, once each (exact names), sorted ignoring case.
#[must_use]
pub fn group_names(profiles: &[ConnectionProfile]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for group in profiles.iter().filter_map(|p| p.group.as_ref()) {
        if !names.contains(group) {
            names.push(group.clone());
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionId, Engine, TlsOptions};

    fn profile(id: &str, name: &str, group: Option<&str>) -> ConnectionProfile {
        ConnectionProfile {
            id: ConnectionId(id.into()),
            name: name.into(),
            engine: Engine::Postgres,
            host: "localhost".into(),
            port: None,
            database: None,
            username: None,
            password: None,
            color: None,
            group: group.map(Into::into),
            srv: false,
            ssh: None,
            tls: TlsOptions::default(),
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

    fn profiles() -> Vec<ConnectionProfile> {
        vec![
            profile("1", "orders", Some("staging")),
            profile("2", "loose", None),
            profile("3", "billing", Some("Production")),
            profile("4", "users", Some("staging")),
        ]
    }

    #[test]
    fn names_each_group_once_by_name_ignoring_case() {
        assert_eq!(group_names(&profiles()), ["Production", "staging"]);
        assert_eq!(group_names(&[]), Vec::<String>::new());
    }
}
