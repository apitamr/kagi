//! What the catalog lists, a namespace each; nothing has a primary key, so nothing is edited.

use kagi_core::{ColumnDef, Error, PublishFrom, Result, TableDef, TableKind, TableStructure};

/// The namespace of the lists.
pub(super) const OVERVIEW_NAMESPACE: &str = "Overview";
/// The namespace of the topics.
pub(super) const TOPICS_NAMESPACE: &str = "Topics";
/// The namespace of the consumer groups.
pub(super) const GROUPS_NAMESPACE: &str = "Consumer groups";
/// The topics' list.
pub(super) const TOPICS: &str = "topics";
/// The consumer groups' list.
pub(super) const GROUPS: &str = "groups";
/// The brokers' list.
pub(super) const BROKERS: &str = "brokers";

/// Which table a request names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    Topics,
    Groups,
    Brokers,
    /// A topic's messages.
    Topic(String),
    /// A consumer group's lag.
    Group(String),
}

impl Place {
    /// The table `table` of `namespace`.
    pub(super) fn of(namespace: Option<&str>, table: &str) -> Result<Self> {
        match (namespace.unwrap_or(OVERVIEW_NAMESPACE), table) {
            (OVERVIEW_NAMESPACE, TOPICS) => Ok(Self::Topics),
            (OVERVIEW_NAMESPACE, GROUPS) => Ok(Self::Groups),
            (OVERVIEW_NAMESPACE, BROKERS) => Ok(Self::Brokers),
            (TOPICS_NAMESPACE, name) => Ok(Self::Topic(name.to_owned())),
            (GROUPS_NAMESPACE, name) => Ok(Self::Group(name.to_owned())),
            (namespace, table) => Err(Error::Query(format!("{namespace} has no table {table}"))),
        }
    }

    /// Its definition, as the catalog lists it.
    pub(super) fn def(&self) -> TableDef {
        let (name, columns): (&str, &[(&str, &str)]) = match self {
            Self::Topics => (TOPICS, TOPIC_COLUMNS),
            Self::Groups => (GROUPS, GROUP_COLUMNS),
            Self::Brokers => (BROKERS, BROKER_COLUMNS),
            Self::Topic(name) => (name, MESSAGE_COLUMNS),
            Self::Group(name) => (name, LAG_COLUMNS),
        };
        /*
         * A topic's row names where a message goes; a message's row is one
         * to send again, key and all.
         */
        let publish = match self {
            Self::Topics => Some(PublishFrom::to("name")),
            Self::Topic(_) => Some(PublishFrom::to("topic").keyed("key").body("value")),
            Self::Groups | Self::Brokers | Self::Group(_) => None,
        };
        TableDef {
            name: name.to_owned(),
            kind: TableKind::Table,
            columns: columns
                .iter()
                .map(|&(name, data_type)| ColumnDef {
                    name: name.into(),
                    data_type: data_type.into(),
                    nullable: true,
                    primary_key: false,
                })
                .collect(),
            publish,
            caution: None,
        }
    }

    /// Its structure.
    pub(super) fn structure(&self) -> TableStructure {
        TableStructure::virtual_table(self.def(), Vec::new())
    }
}

/// A topic's row in the list.
pub(super) const TOPIC_COLUMNS: &[(&str, &str)] = &[
    ("name", "text"),
    ("partitions", "integer"),
    ("replicas", "integer"),
    ("in_sync", "integer"),
    ("internal", "boolean"),
];

/// A consumer group's row in the list.
pub(super) const GROUP_COLUMNS: &[(&str, &str)] =
    &[("group", "text"), ("state", "text"), ("type", "text")];

/// A broker's row.
pub(super) const BROKER_COLUMNS: &[(&str, &str)] = &[
    ("id", "integer"),
    ("host", "text"),
    ("port", "integer"),
    ("rack", "text"),
    ("controller", "boolean"),
];

/// A message's row.
pub(super) const MESSAGE_COLUMNS: &[(&str, &str)] = &[
    ("partition", "integer"),
    ("offset", "integer"),
    ("timestamp", "timestamp"),
    ("key", "text"),
    ("value", "text"),
    ("decoded", "json"),
    ("headers", "json"),
    ("size", "integer"),
    ("topic", "text"),
];

/// A consumer group's row for one partition.
pub(super) const LAG_COLUMNS: &[(&str, &str)] = &[
    ("topic", "text"),
    ("partition", "integer"),
    ("committed", "integer"),
    ("end", "integer"),
    ("lag", "integer"),
    ("consumer", "text"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_named_by_namespace() {
        assert_eq!(Place::of(None, TOPICS).unwrap(), Place::Topics);
        assert_eq!(
            Place::of(Some(TOPICS_NAMESPACE), "groups").unwrap(),
            Place::Topic("groups".into()),
            "a topic may share a list's name"
        );
        assert!(Place::of(Some(OVERVIEW_NAMESPACE), "nope").is_err());
    }

    #[test]
    fn publish_names_columns_each_table_has() {
        for place in [Place::Topics, Place::Topic("orders".into())] {
            let def = place.def();
            let from = def.publish.expect("its rows go somewhere");
            let has = |name: &str| def.columns.iter().any(|c| c.name == name);
            for column in [from.to, from.key, from.body].into_iter().flatten() {
                assert!(has(column), "{place:?} lacks {column}");
            }
        }
        assert!(Place::Group("billing".into()).def().publish.is_none());
    }
}
