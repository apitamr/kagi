/*!
 * Edits made to documents shown as Extended JSON (MongoDB's), turned into what saves them:
 * changed fields set, removed ones unset, new documents inserted, missing ones deleted, by `_id`.
 */

use std::collections::{HashMap, HashSet};

use serde_json::value::RawValue;

use crate::Error;
use crate::data::json_edits::{Fields, canon, field, object_fields};

mod ids;

pub use ids::{IdInsert, new_document_ids, with_ids};

/// One document's change, its values as Extended JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentChange {
    /// Fields of an existing document set (changed or new) and unset (removed).
    Update {
        /// The document's `_id`.
        id: String,
        /// Each field set and its new value.
        set: Vec<(String, String)>,
        /// The fields removed.
        unset: Vec<String>,
    },
    /// A new document, whole.
    Insert {
        /// The document.
        document: String,
    },
    /// A document removed.
    Delete {
        /// The document's `_id`.
        id: String,
    },
}

/**
 * What `edited` changes of `originals`: an array of documents, or one standing for the only
 * original. A document no original has is new, unless it stands where an original it doesn't
 * match was (an `_id` changed, refused); an original the array leaves out is deleted.
 *
 * # Errors
 * What is wrong with `edited`: not JSON, not documents, the same `_id` twice, an `_id` changed.
 */
pub fn document_edits(originals: &[String], edited: &str) -> Result<Vec<DocumentChange>, Error> {
    diff(originals, edited).map_err(Error::Invalid)
}

/**
 * `page` once `done` were written, for typing kept after a save that stopped part way to be
 * compared with, so Apply again saves only the rest.
 */
#[must_use]
pub fn documents_after(page: &[String], done: &[DocumentChange]) -> Vec<String> {
    let mut documents = page.to_vec();
    let at = |documents: &[String], id: &str| {
        let id = canon(id);
        documents
            .iter()
            .position(|doc| object_fields(doc).and_then(|f| id_of(&f)).as_ref() == Some(&id))
    };
    for change in done {
        match change {
            DocumentChange::Insert { document } => documents.push(document.clone()),
            DocumentChange::Delete { id } => {
                if let Some(at) = at(&documents, id) {
                    documents.remove(at);
                }
            }
            DocumentChange::Update { id, set, unset } => {
                let Some(at) = at(&documents, id) else {
                    continue;
                };
                let Some(fields) = documents.get(at).and_then(|doc| object_fields(doc)) else {
                    continue;
                };
                let mut written: Vec<(String, String)> = fields
                    .into_iter()
                    .filter(|(name, _)| !unset.contains(name))
                    .map(|(name, value)| (name, value.get().to_owned()))
                    .collect();
                for (name, value) in set {
                    match written.iter_mut().find(|(old, _)| old == name) {
                        Some((_, old)) => old.clone_from(value),
                        None => written.push((name.clone(), value.clone())),
                    }
                }
                let fields: Vec<String> = written
                    .iter()
                    .map(|(name, value)| {
                        let name = serde_json::to_string(name).unwrap_or_default();
                        format!("{name}:{value}")
                    })
                    .collect();
                documents[at] = format!("{{{}}}", fields.join(","));
            }
        }
    }
    documents
}

/**
 * Refuses an `_id` changed in place: MongoDB never changes one, and reading it as a document
 * deleted and another inserted would lose what isn't shown.
 */
fn changed_in_place(
    items: &[Box<RawValue>],
    originals: usize,
    by_id: &HashMap<String, usize>,
    seen: &HashSet<usize>,
) -> Result<(), String> {
    for (at, item) in items.iter().enumerate() {
        let renamed = object_fields(item.get())
            .and_then(|fields| id_of(&fields))
            .is_some_and(|id| !by_id.contains_key(&id));
        if renamed && at < originals && !seen.contains(&at) {
            return Err(format!(
                "Document {}'s _id changed: an _id can't change (to replace a \
                 document, remove it and add the new one in two steps)",
                at + 1
            ));
        }
    }
    Ok(())
}

fn deleted(originals: &[Fields], seen: &HashSet<usize>) -> Vec<DocumentChange> {
    originals
        .iter()
        .enumerate()
        .filter(|(at, _)| !seen.contains(at))
        .filter_map(|(_, fields)| {
            Some(DocumentChange::Delete {
                id: field(fields, "_id")?.get().trim().to_owned(),
            })
        })
        .collect()
}

fn id_of(fields: &Fields) -> Option<String> {
    field(fields, "_id").map(|value| canon(value.get()))
}

fn diff(originals: &[String], edited: &str) -> Result<Vec<DocumentChange>, String> {
    let alone = edited.trim_start().starts_with('{');
    let items: Vec<Box<RawValue>> = if alone {
        vec![
            RawValue::from_string(edited.trim().to_owned())
                .map_err(|e| format!("Not JSON: {e}"))?,
        ]
    } else {
        match serde_json::from_str(edited) {
            Ok(items) => items,
            Err(_) if serde_json::from_str::<&RawValue>(edited).is_ok() => {
                return Err("The JSON must be documents: an array of objects".into());
            }
            Err(error) => return Err(format!("Not JSON: {error}")),
        }
    };
    let originals: Vec<Fields> = originals
        .iter()
        .map(|doc| object_fields(doc).unwrap_or_default())
        .collect();
    let by_id: HashMap<String, usize> = originals
        .iter()
        .enumerate()
        .filter_map(|(at, fields)| Some((id_of(fields)?, at)))
        .collect();
    let mut seen = HashSet::new();
    let mut changes = Vec::new();
    for (at, item) in items.iter().enumerate() {
        let document =
            object_fields(item.get()).ok_or_else(|| format!("Item {} isn't a document", at + 1))?;
        let id = id_of(&document);
        // One edited alone keeps its _id: MongoDB never lets it change.
        if alone && id.as_ref().is_none_or(|id| !by_id.contains_key(id)) {
            return Err("A document's _id can't change".into());
        }
        let Some(original) = id.as_ref().and_then(|id| by_id.get(id).copied()) else {
            changes.push(DocumentChange::Insert {
                document: item.get().trim().to_owned(),
            });
            continue;
        };
        if !seen.insert(original) {
            return Err(format!(
                "Two documents have the _id of document {}",
                original + 1
            ));
        }
        let was = &originals[original];
        let set: Vec<(String, String)> = document
            .iter()
            .filter(|(name, value)| {
                !was.iter().any(|(old, old_value)| {
                    old == name && canon(old_value.get()) == canon(value.get())
                })
            })
            .map(|(name, value)| (name.clone(), value.get().trim().to_owned()))
            .collect();
        let unset: Vec<String> = was
            .iter()
            .filter(|(name, _)| !document.iter().any(|(new, _)| new == name))
            .map(|(name, _)| name.clone())
            .collect();
        if !set.is_empty() || !unset.is_empty() {
            let id = field(was, "_id").map_or_default(|value| value.get().trim().to_owned());
            changes.push(DocumentChange::Update { id, set, unset });
        }
    }
    if !alone {
        changed_in_place(&items, originals.len(), &by_id, &seen)?;
        changes.extend(deleted(&originals, &seen));
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn originals() -> Vec<String> {
        vec![
            r#"{"_id":{"$oid":"aa"},"name":"ana","tags":["x"],"n":1}"#.into(),
            r#"{"_id":{"$oid":"bb"},"name":"bo"}"#.into(),
        ]
    }

    #[test]
    fn unchanged_documents_save_nothing_however_written() {
        let edited = r#"[ {"name": "bo", "_id": {"$oid": "bb"}},
                          {"_id": {"$oid": "aa"}, "n": 1.0, "tags": ["x"], "name": "ana"} ]"#;
        assert_eq!(document_edits(&originals(), edited).unwrap(), []);
    }

    #[test]
    fn fields_set_and_unset_documents_added_and_removed() {
        let edited = r#"[{"_id":{"$oid":"aa"},"name":"Ana","tags":["x"],"city":{"x":1}},
                         {"name":"cy","at":{"$date":"2026-01-01T00:00:00Z"}}]"#;
        assert_eq!(
            document_edits(&originals(), edited).unwrap(),
            [
                DocumentChange::Update {
                    id: r#"{"$oid":"aa"}"#.into(),
                    set: vec![
                        ("name".into(), r#""Ana""#.into()),
                        ("city".into(), r#"{"x":1}"#.into()),
                    ],
                    unset: vec!["n".into()],
                },
                DocumentChange::Insert {
                    document: r#"{"name":"cy","at":{"$date":"2026-01-01T00:00:00Z"}}"#.into(),
                },
                DocumentChange::Delete {
                    id: r#"{"$oid":"bb"}"#.into(),
                },
            ]
        );
    }

    #[test]
    fn one_document_edited_alone_deletes_nothing_else() {
        let edited = r#"{"_id":{"$oid":"bb"},"name":"Bo"}"#;
        assert_eq!(
            document_edits(&originals(), edited).unwrap(),
            [DocumentChange::Update {
                id: r#"{"$oid":"bb"}"#.into(),
                set: vec![("name".into(), r#""Bo""#.into())],
                unset: vec![],
            }]
        );
    }

    #[test]
    fn a_new_document_keeps_an_id_of_its_own() {
        let edited = r#"[{"_id":{"$oid":"aa"},"name":"ana","tags":["x"],"n":1},
                         {"_id":{"$oid":"bb"},"name":"bo"},
                         {"_id":"cy","name":"cy"}]"#;
        assert_eq!(
            document_edits(&originals(), edited).unwrap(),
            [DocumentChange::Insert {
                document: r#"{"_id":"cy","name":"cy"}"#.into(),
            }]
        );
        let between = r#"[{"_id":{"$oid":"aa"},"name":"ana","tags":["x"],"n":1},
                          {"_id":"cy"}, {"_id":{"$oid":"bb"},"name":"bo"}]"#;
        assert_eq!(
            document_edits(&originals(), between).unwrap(),
            [DocumentChange::Insert {
                document: r#"{"_id":"cy"}"#.into(),
            }]
        );
    }

    #[test]
    fn documents_after_a_save_are_what_it_wrote() {
        let done = [
            DocumentChange::Update {
                id: r#"{"$oid": "aa"}"#.into(),
                set: vec![("n".into(), "2".into()), ("new".into(), "true".into())],
                unset: vec!["tags".into()],
            },
            DocumentChange::Delete {
                id: r#"{"$oid":"bb"}"#.into(),
            },
            DocumentChange::Insert {
                document: r#"{"_id":"cy"}"#.into(),
            },
        ];
        assert_eq!(
            documents_after(&originals(), &done),
            [
                r#"{"_id":{"$oid":"aa"},"name":"ana","n":2,"new":true}"#,
                r#"{"_id":"cy"}"#
            ]
        );
        let typed = r#"[{"_id":{"$oid":"aa"},"name":"ana","n":2,"new":true},{"_id":"cy"}]"#;
        assert_eq!(
            document_edits(&documents_after(&originals(), &done), typed).unwrap(),
            []
        );
    }

    #[test]
    fn what_isn_t_documents_is_refused() {
        let refused = |edited: &str| {
            document_edits(&originals(), edited)
                .unwrap_err()
                .to_string()
        };
        assert!(refused("[").starts_with("Not JSON"));
        assert!(refused("1").contains("documents"));
        assert!(refused("[1]").contains("Item 1"));
        let twice = r#"[{"_id":{"$oid":"aa"}},{"_id":{"$oid":"aa"}}]"#;
        assert!(refused(twice).contains("document 1"));
    }

    #[test]
    fn an_id_never_changes() {
        let refused = |originals: &[String], edited: &str| {
            document_edits(originals, edited).unwrap_err().to_string()
        };
        let all = originals();
        let moved = r#"[{"_id":{"$oid":"cc"},"name":"ana"},{"_id":{"$oid":"bb"},"name":"bo"}]"#;
        assert!(
            refused(&all, moved).starts_with("Document 1's _id changed"),
            "{}",
            refused(&all, moved)
        );
        let bo = &all[1..];
        assert!(refused(bo, r#"{"_id":{"$oid":"cc"},"name":"bo"}"#).contains("can't change"));
        assert!(refused(bo, r#"{"name":"bo"}"#).contains("can't change"));
    }
}
