//! The ids the shell gives sidebar items and tabs, and the rule that keeps the shared tab strip in order.

use kagi_core::{ConnectionId, ConnectionProfile};

/**
 * Separates the parts of an id. Not a character names contain, and not
 * the one a session's own schema ids use inside their part.
 */
const SEPARATOR: char = '\u{1e}';

/// Names one open session: a connection's own (`database: None`), or one on another database of its server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WorkspaceKey {
    /// The saved connection.
    pub profile: ConnectionId,
    /// The other database it is on, if it isn't the connection's own.
    pub database: Option<String>,
}

impl WorkspaceKey {
    /// A connection's own session.
    pub fn primary(profile: ConnectionId) -> Self {
        Self {
            profile,
            database: None,
        }
    }

    /// The session's name, that of its connection `profile` first.
    pub fn name(&self, profile: &ConnectionProfile) -> String {
        match &self.database {
            Some(database) => format!("{}/{database}", profile.name),
            None => profile.name.clone(),
        }
    }

    /// What the ids of this session's items and tabs start with.
    pub fn scope(&self) -> String {
        // "@" marks another database, so no name can pass for the own one.
        let database = self
            .database
            .as_deref()
            .map_or_else(String::new, |db| format!("@{db}"));
        format!(
            "w{SEPARATOR}{}{SEPARATOR}{database}{SEPARATOR}",
            self.profile.0
        )
    }
}

/// What a sidebar item or a tab of the shared strip stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavId {
    /// A group of saved connections, by name.
    Group(String),
    /// The connections in no group.
    Ungrouped,
    /// A saved connection.
    Connection(ConnectionId),
    /// A database of a connection's server.
    Database {
        /// The connection.
        profile: ConnectionId,
        /// The database's name.
        name: String,
    },
    /// The folder of a connection's roles.
    Roles(ConnectionId),
    /// A role of a connection's server.
    Role {
        /// The connection.
        profile: ConnectionId,
        /// The role's name.
        name: String,
    },
    /// Something of one session: a schema item or a tab, by the id the session knows it by.
    Session {
        /// The session.
        key: WorkspaceKey,
        /// Its own id for the item or tab.
        local: String,
    },
}

impl NavId {
    /// The id string.
    pub fn to_id(&self) -> String {
        match self {
            Self::Group(name) => format!("G{SEPARATOR}{name}"),
            Self::Ungrouped => "n".to_owned(),
            Self::Connection(profile) => format!("c{SEPARATOR}{}", profile.0),
            Self::Database { profile, name } => {
                format!("d{SEPARATOR}{}{SEPARATOR}{name}", profile.0)
            }
            Self::Roles(profile) => format!("g{SEPARATOR}{}", profile.0),
            Self::Role { profile, name } => format!("u{SEPARATOR}{}{SEPARATOR}{name}", profile.0),
            Self::Session { key, local } => format!("{}{local}", key.scope()),
        }
    }

    /// Reads an id made by [`Self::to_id`].
    pub fn parse(id: &str) -> Option<Self> {
        let mut parts = id.splitn(4, SEPARATOR);
        let tag = parts.next()?;
        if tag == "G" {
            return Some(Self::Group(id.split_once(SEPARATOR)?.1.to_owned()));
        }
        if id == "n" {
            return Some(Self::Ungrouped);
        }
        let profile = ConnectionId(parts.next()?.to_owned());
        let third = parts.next();
        match (tag, third, parts.next()) {
            ("c", None, None) => Some(Self::Connection(profile)),
            ("g", None, None) => Some(Self::Roles(profile)),
            ("d", Some(name), None) => Some(Self::Database {
                profile,
                name: name.to_owned(),
            }),
            ("u", Some(name), None) => Some(Self::Role {
                profile,
                name: name.to_owned(),
            }),
            ("w", Some(database), Some(local)) => {
                let database = match database {
                    "" => None,
                    other => Some(other.strip_prefix('@')?.to_owned()),
                };
                Some(Self::Session {
                    key: WorkspaceKey { profile, database },
                    local: local.to_owned(),
                })
            }
            _ => None,
        }
    }
}

/// Brings the strip's `order` in line with the `open` tabs: closed ones leave, new ones go right after `after` or at the end, and `pinned` ones stay before the rest.
pub fn reconcile(order: &mut Vec<String>, open: &[String], pinned: &[String], after: Option<&str>) {
    order.retain(|id| open.contains(id));
    let mut at = after
        .and_then(|after| order.iter().position(|id| id == after))
        .map_or(order.len(), |ix| ix + 1);
    for id in open {
        if !order.contains(id) {
            order.insert(at, id.clone());
            at += 1;
        }
    }
    // A stable sort: pinned first, each part keeping its order.
    order.sort_by_key(|id| !pinned.contains(id));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> ConnectionId {
        ConnectionId(s.into())
    }

    #[test]
    fn ids_round_trip() {
        let other = WorkspaceKey {
            profile: id("pg"),
            database: Some("ana\u{1f}lytics".into()),
        };
        for nav in [
            NavId::Group("Prod\u{1e}uction".into()),
            NavId::Ungrouped,
            NavId::Connection(id("pg")),
            NavId::Database {
                profile: id("pg"),
                name: "postgres".into(),
            },
            NavId::Roles(id("pg")),
            NavId::Role {
                profile: id("pg"),
                name: "app user".into(),
            },
            NavId::Session {
                key: WorkspaceKey::primary(id("pg")),
                local: "t\u{1f}public\u{1f}users".into(),
            },
            NavId::Session {
                key: other,
                local: "query-1".into(),
            },
        ] {
            assert_eq!(NavId::parse(&nav.to_id()), Some(nav));
        }
        assert_eq!(NavId::parse("nonsense"), None);
        assert_eq!(NavId::parse(""), None);
    }

    #[test]
    fn the_own_database_and_another_never_share_a_scope() {
        let own = WorkspaceKey::primary(id("pg"));
        let empty_named = WorkspaceKey {
            profile: id("pg"),
            database: Some(String::new()),
        };
        assert_ne!(own.scope(), empty_named.scope());
    }

    #[test]
    fn reconcile_drops_closed_tabs_and_opens_new_ones_after_the_front_one() {
        let ids = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let mut order = ids(&["a", "b", "c"]);
        reconcile(&mut order, &ids(&["a", "c", "x", "y"]), &[], Some("a"));
        assert_eq!(order, ids(&["a", "x", "y", "c"]));

        reconcile(
            &mut order,
            &ids(&["a", "x", "y", "c", "z"]),
            &[],
            Some("gone"),
        );
        assert_eq!(order, ids(&["a", "x", "y", "c", "z"]), "at the end");

        reconcile(
            &mut order,
            &ids(&["a", "x", "y", "c", "z"]),
            &ids(&["c"]),
            None,
        );
        assert_eq!(order, ids(&["c", "a", "x", "y", "z"]), "pinned first");

        reconcile(&mut order, &[], &[], None);
        assert_eq!(order, Vec::<String>::new());
    }
}
