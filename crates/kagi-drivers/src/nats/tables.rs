/*!
 * What the catalog lists, a namespace per kind. Only a bucket's keys have a
 * primary key (the key and its revision), so only they are edited.
 */

use kagi_core::{
    ColumnDef, Error, ForeignKeyDef, PublishFrom, Result, TableDef, TableKind, TableStructure,
};

/// The namespace of the buffer's two tables.
pub(super) const SUBJECTS_NAMESPACE: &str = "Subjects";
/// The namespace of the streams.
pub(super) const STREAMS_NAMESPACE: &str = "Streams";
/// The namespace of the key-value buckets.
pub(super) const KV_NAMESPACE: &str = "Key-value";
/// The namespace of the object stores.
pub(super) const OBJECTS_NAMESPACE: &str = "Object stores";
/// The messages' table.
pub(super) const MESSAGES: &str = "messages";
/// The subjects' table.
pub(super) const SUBJECTS: &str = "subjects";

/// Which table a request names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    Messages,
    Subjects,
    Stream(String),
    Bucket(String),
    Store(String),
}

impl Place {
    /// The table `table` of `namespace`.
    pub(super) fn of(namespace: Option<&str>, table: &str) -> Result<Self> {
        match (namespace.unwrap_or(SUBJECTS_NAMESPACE), table) {
            (SUBJECTS_NAMESPACE, MESSAGES) => Ok(Self::Messages),
            (SUBJECTS_NAMESPACE, SUBJECTS) => Ok(Self::Subjects),
            (STREAMS_NAMESPACE, name) => Ok(Self::Stream(name.to_owned())),
            (KV_NAMESPACE, name) => Ok(Self::Bucket(name.to_owned())),
            (OBJECTS_NAMESPACE, name) => Ok(Self::Store(name.to_owned())),
            (namespace, table) => Err(Error::Query(format!("{namespace} has no table {table}"))),
        }
    }

    /// Its definition, as the catalog lists it.
    pub(super) fn def(&self) -> TableDef {
        let (name, columns): (&str, &[(&str, &str, bool, bool)]) = match self {
            Self::Messages => (
                MESSAGES,
                &[
                    ("seq", "integer", false, false),
                    ("received", "timestamp", false, false),
                    ("subject", "text", false, false),
                    ("reply", "text", true, false),
                    ("size", "integer", false, false),
                    ("payload", "text", true, false),
                    ("headers", "json", true, false),
                    ("matched", "text", false, false),
                ],
            ),
            Self::Subjects => (
                SUBJECTS,
                &[
                    ("subject", "text", false, false),
                    ("messages", "integer", false, false),
                    ("last_received", "timestamp", false, false),
                    ("last_size", "integer", false, false),
                ],
            ),
            Self::Stream(name) => (
                name,
                &[
                    ("seq", "integer", false, false),
                    ("time", "timestamp", true, false),
                    ("subject", "text", false, false),
                    ("size", "integer", false, false),
                    ("data", "text", true, false),
                    ("headers", "json", true, false),
                ],
            ),
            Self::Bucket(name) => (
                name,
                &[
                    ("key", "text", false, true),
                    ("value", "text", true, false),
                    /*
                     * With the key, the row's identity: a save writes only
                     * over the revision it read.
                     */
                    ("revision", "integer", false, true),
                    ("updated", "timestamp", true, false),
                ],
            ),
            Self::Store(name) => return crate::shared::object_browser::table_named(name),
        };
        let publish = match self {
            Self::Messages => Some(PublishFrom::to("subject").body("payload")),
            Self::Subjects => Some(PublishFrom::to("subject")),
            Self::Stream(_) => Some(PublishFrom::to("subject").body("data")),
            Self::Bucket(_) | Self::Store(_) => None,
        };
        TableDef {
            name: name.to_owned(),
            kind: TableKind::Table,
            columns: columns
                .iter()
                .map(|&(name, data_type, nullable, primary_key)| ColumnDef {
                    name: name.into(),
                    data_type: data_type.into(),
                    nullable,
                    primary_key,
                })
                .collect(),
            publish,
            caution: None,
        }
    }

    /// Its structure: a subject's name opens its messages.
    pub(super) fn structure(&self) -> TableStructure {
        if let Self::Store(name) = self {
            return crate::shared::object_browser::structure_named(name);
        }
        let keys = match self {
            Self::Subjects => vec![ForeignKeyDef::link(
                "subject_messages",
                "subject",
                MESSAGES,
                "subject",
            )],
            _ => Vec::new(),
        };
        TableStructure::virtual_table(self.def(), keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_names_columns_each_table_has() {
        let places = [
            Place::Messages,
            Place::Subjects,
            Place::Stream("ORDERS".into()),
        ];
        for place in places {
            let def = place.def();
            let from = def.publish.expect("its rows go somewhere");
            let has = |name: &str| def.columns.iter().any(|c| c.name == name);
            assert!(
                from.to.is_some_and(has) && from.body.is_none_or(has),
                "{place:?}"
            );
        }
        assert!(Place::Bucket("config".into()).def().publish.is_none());
        assert!(Place::Store("files".into()).def().publish.is_none());
    }

    #[test]
    fn places_are_named_by_namespace() {
        assert_eq!(Place::of(None, MESSAGES).unwrap(), Place::Messages);
        assert_eq!(
            Place::of(Some(STREAMS_NAMESPACE), "ORDERS").unwrap(),
            Place::Stream("ORDERS".into())
        );
        assert!(Place::of(Some(SUBJECTS_NAMESPACE), "nope").is_err());
        assert!(Place::of(Some("Elsewhere"), "x").is_err());
        let bucket = Place::Bucket("config".into()).def();
        assert!(bucket.columns[0].primary_key);
        assert!(
            Place::Stream("S".into())
                .def()
                .columns
                .iter()
                .all(|c| !c.primary_key)
        );
        assert_eq!(
            Place::Subjects.structure().foreign_keys[0].ref_table,
            MESSAGES
        );
    }
}
