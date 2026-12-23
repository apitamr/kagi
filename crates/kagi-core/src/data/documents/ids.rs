//! The `_id` a new document gets before it is saved, so kept typing still names what was written.

use std::collections::{HashMap, HashSet};

use serde_json::value::RawValue;

use super::id_of;
use crate::data::json_edits::object_fields;

/**
 * Text to insert in `edited` so each new document names the `_id` `new_id` makes. Not for one
 * standing where an original was removed, which [`super::document_edits`] would read as an `_id` changed.
 */
pub fn new_document_ids(
    originals: &[String],
    edited: &str,
    mut new_id: impl FnMut() -> String,
) -> Vec<IdInsert> {
    let Ok(items) = serde_json::from_str::<Vec<&RawValue>>(edited) else {
        return Vec::new();
    };
    let by_id: HashMap<String, usize> = originals
        .iter()
        .enumerate()
        .filter_map(|(at, doc)| Some((id_of(&object_fields(doc)?)?, at)))
        .collect();
    let ids: Vec<Option<Option<String>>> = items
        .iter()
        .map(|item| object_fields(item.get()).map(|fields| id_of(&fields)))
        .collect();
    let kept: HashSet<usize> = ids
        .iter()
        .flatten()
        .flatten()
        .filter_map(|id| by_id.get(id).copied())
        .collect();
    item_starts(edited)
        .into_iter()
        .zip(&ids)
        .enumerate()
        .filter_map(|(at, (start, id))| {
            // A document without an _id, not where an original went.
            let new = matches!(id, Some(None)) && (at >= originals.len() || kept.contains(&at));
            if !new {
                return None;
            }
            let rest = edited.get(start..)?.strip_prefix('{')?;
            let id = new_id();
            Some(IdInsert {
                at: start + 1,
                text: id_field(rest, &id),
                id,
            })
        })
        .collect()
}

/// `edited` with `inserts` (in order, as [`new_document_ids`] gives them) in it.
#[must_use]
pub fn with_ids(edited: &str, inserts: &[IdInsert]) -> String {
    let added: usize = inserts.iter().map(|insert| insert.text.len()).sum();
    let mut text = String::with_capacity(edited.len() + added);
    let mut from = 0;
    for insert in inserts {
        let Some(before) = edited.get(from..insert.at) else {
            continue;
        };
        text.push_str(before);
        text.push_str(&insert.text);
        from = insert.at;
    }
    text.push_str(edited.get(from..).unwrap_or_default());
    text
}

fn item_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let (mut depth, mut in_string, mut escaped, mut expecting) = (0usize, false, false, false);
    for (at, byte) in text.bytes().enumerate() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        if byte.is_ascii_whitespace() {
            continue;
        }
        if depth == 1 && expecting && byte != b']' {
            starts.push(at);
            expecting = false;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                expecting = depth == 1;
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 1 => expecting = true,
            _ => {}
        }
    }
    starts
}

/// Text inserted into an edited document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdInsert {
    /// The byte offset in the edited text, right after the document's `{`.
    pub at: usize,
    /// The `_id` field, laid out as the document's fields are.
    pub text: String,
    /// The `_id` made, as Extended JSON.
    pub id: String,
}

/// An `_id` field to put first, laid out as the document's next field is.
fn id_field(rest: &str, id: &str) -> String {
    if rest.trim_start().starts_with('}') {
        return format!(r#""_id": {id}"#);
    }
    match rest.strip_prefix('\n') {
        Some(lines) => {
            let indent: String = lines
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            format!("\n{indent}\"_id\": {id},")
        }
        None if rest.starts_with(' ') => format!(r#" "_id": {id},"#),
        None => format!(r#""_id": {id}, "#),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocumentChange, document_edits};

    fn originals() -> Vec<String> {
        vec![
            r#"{"_id":{"$oid":"aa"},"name":"ana","tags":["x"],"n":1}"#.into(),
            r#"{"_id":{"$oid":"bb"},"name":"bo"}"#.into(),
        ]
    }

    #[test]
    fn new_documents_get_an_id_laid_out_as_their_fields() {
        let edited = "[\n  {\n    \"_id\": {\"$oid\": \"aa\"}\n  },\n  {\"_id\":{\"$oid\":\"bb\"}},\n  {\n    \"name\": \"new\"\n  },\n  { \"n\": 1 },\n  {}\n]";
        let mut n = 0;
        let inserts = new_document_ids(&originals(), edited, || {
            n += 1;
            format!(r#"{{"$oid": "{n}"}}"#)
        });
        assert_eq!(
            with_ids(edited, &inserts),
            "[\n  {\n    \"_id\": {\"$oid\": \"aa\"}\n  },\n  {\"_id\":{\"$oid\":\"bb\"}},\n  {\n    \"_id\": {\"$oid\": \"1\"},\n    \"name\": \"new\"\n  },\n  { \"_id\": {\"$oid\": \"2\"}, \"n\": 1 },\n  {\"_id\": {\"$oid\": \"3\"}}\n]"
        );
        let changes = document_edits(&originals(), &with_ids(edited, &inserts)).unwrap();
        let inserted: Vec<_> = changes
            .iter()
            .filter_map(|change| match change {
                DocumentChange::Insert { document } => Some(document),
                _ => None,
            })
            .collect();
        assert_eq!(inserted.len(), 3);
        assert!(inserted.iter().all(|document| document.contains("$oid")));
    }

    #[test]
    fn a_new_document_where_an_original_was_gets_no_id() {
        let edited = r#"[{"_id":{"$oid":"aa"}}, {"name":"new"}]"#;
        assert_eq!(new_document_ids(&originals(), edited, || "x".into()), []);
        assert_eq!(
            new_document_ids(&originals(), "not json", || "x".into()),
            []
        );
    }

    #[test]
    fn items_are_found_however_written() {
        let text = r#" [ {"a": "]}, {"}, [1, 2] ,"x\"" , {} ] "#;
        let starts: Vec<char> = item_starts(text)
            .into_iter()
            .map(|at| text[at..].chars().next().unwrap())
            .collect();
        assert_eq!(starts, ['{', '[', '"', '{']);
        assert_eq!(item_starts("[]"), Vec::<usize>::new());
    }
}
