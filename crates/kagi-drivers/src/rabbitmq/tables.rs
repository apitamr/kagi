/*!
 * What the catalog lists for a virtual host, a namespace each. Nothing has a
 * primary key, so nothing is edited.
 */

use kagi_core::{ColumnDef, Error, PublishFrom, Result, TableDef, TableKind, TableStructure};

/// The namespace of the lists.
pub(super) const OVERVIEW_NAMESPACE: &str = "Overview";
/// The namespace of the queues.
pub(super) const QUEUES_NAMESPACE: &str = "Queues";
/// The namespace of the exchanges.
pub(super) const EXCHANGES_NAMESPACE: &str = "Exchanges";
/// The queues' list.
pub(super) const QUEUES: &str = "queues";
/// The exchanges' list.
pub(super) const EXCHANGES: &str = "exchanges";
/// The bindings' list.
pub(super) const BINDINGS: &str = "bindings";

/**
 * What a queue's tab says: RabbitMQ reads a queue only by taking its
 * messages, and a quorum queue counts each return as a delivery, so
 * enough peeks dead-letter or drop a message.
 */
pub(super) const PEEK_CAUTION: &str =
    "Peeking requeues these: marked redelivered, nearer a delivery limit";

/// Which table a request names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    Queues,
    Exchanges,
    Bindings,
    /// A queue's messages.
    Queue(String),
    /// The bindings an exchange routes by.
    Exchange(String),
}

impl Place {
    /// The table `table` of `namespace`.
    pub(super) fn of(namespace: Option<&str>, table: &str) -> Result<Self> {
        match (namespace.unwrap_or(OVERVIEW_NAMESPACE), table) {
            (OVERVIEW_NAMESPACE, QUEUES) => Ok(Self::Queues),
            (OVERVIEW_NAMESPACE, EXCHANGES) => Ok(Self::Exchanges),
            (OVERVIEW_NAMESPACE, BINDINGS) => Ok(Self::Bindings),
            (QUEUES_NAMESPACE, name) => Ok(Self::Queue(name.to_owned())),
            (EXCHANGES_NAMESPACE, name) => Ok(Self::Exchange(name.to_owned())),
            (namespace, table) => Err(Error::Query(format!("{namespace} has no table {table}"))),
        }
    }

    /// Its definition, as the catalog lists it.
    pub(super) fn def(&self) -> TableDef {
        let (name, columns): (&str, &[(&str, &str)]) = match self {
            Self::Queues => (QUEUES, QUEUE_COLUMNS),
            Self::Exchanges => (EXCHANGES, EXCHANGE_COLUMNS),
            Self::Bindings => (BINDINGS, BINDING_COLUMNS),
            Self::Queue(name) => (name, MESSAGE_COLUMNS),
            Self::Exchange(name) => (name, BINDING_COLUMNS),
        };
        /*
         * Each row names where a message would go: a queue by its name
         * through the default exchange, an exchange, a binding's source and
         * key, a message's own.
         */
        let publish = match self {
            Self::Queues => PublishFrom::to("name"),
            Self::Exchanges => PublishFrom::exchange("name"),
            Self::Bindings | Self::Exchange(_) => PublishFrom::to("routing_key").through("source"),
            Self::Queue(_) => PublishFrom::to("routing_key")
                .through("exchange")
                .body("payload"),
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
            publish: Some(publish),
            caution: matches!(self, Self::Queue(_)).then_some(PEEK_CAUTION),
        }
    }

    /// Its structure.
    pub(super) fn structure(&self) -> TableStructure {
        TableStructure::virtual_table(self.def(), Vec::new())
    }
}

/// A queue's row in the list.
pub(super) const QUEUE_COLUMNS: &[(&str, &str)] = &[
    ("name", "text"),
    ("type", "text"),
    ("state", "text"),
    ("ready", "integer"),
    ("unacked", "integer"),
    ("messages", "integer"),
    ("consumers", "integer"),
    ("publish_rate", "double"),
    ("deliver_rate", "double"),
    ("dead_letter_exchange", "text"),
    ("durable", "boolean"),
    ("auto_delete", "boolean"),
    ("arguments", "json"),
];

/// An exchange's row in the list.
pub(super) const EXCHANGE_COLUMNS: &[(&str, &str)] = &[
    ("name", "text"),
    ("type", "text"),
    ("durable", "boolean"),
    ("auto_delete", "boolean"),
    ("internal", "boolean"),
    ("arguments", "json"),
];

/// A binding's row.
pub(super) const BINDING_COLUMNS: &[(&str, &str)] = &[
    ("source", "text"),
    ("destination", "text"),
    ("destination_type", "text"),
    ("routing_key", "text"),
    ("arguments", "json"),
];

/// A peeked message's row.
pub(super) const MESSAGE_COLUMNS: &[(&str, &str)] = &[
    ("position", "integer"),
    ("exchange", "text"),
    ("routing_key", "text"),
    ("redelivered", "boolean"),
    ("content_type", "text"),
    ("size", "integer"),
    ("payload", "text"),
    ("headers", "json"),
    ("properties", "json"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_named_by_namespace() {
        assert_eq!(Place::of(None, QUEUES).unwrap(), Place::Queues);
        assert_eq!(
            Place::of(Some(QUEUES_NAMESPACE), "queues").unwrap(),
            Place::Queue("queues".into()),
            "a queue may share a list's name"
        );
        assert!(Place::of(Some(OVERVIEW_NAMESPACE), "nope").is_err());
        assert!(Place::of(Some("Elsewhere"), "x").is_err());
    }

    #[test]
    fn publish_names_columns_each_table_has_and_only_a_peek_cautions() {
        let places = [
            Place::Queues,
            Place::Exchanges,
            Place::Bindings,
            Place::Queue("q".into()),
            Place::Exchange("x".into()),
        ];
        for place in places {
            let def = place.def();
            let from = def.publish.expect("every row names where a message goes");
            let has = |name: &str| def.columns.iter().any(|c| c.name == name);
            for column in [from.to, from.exchange, from.body].into_iter().flatten() {
                assert!(has(column), "{place:?} lacks {column}");
            }
            assert_eq!(
                def.caution.is_some(),
                matches!(place, Place::Queue(_)),
                "{place:?}"
            );
        }
    }
}
