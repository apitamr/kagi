/*!
 * Saving edits. No transactions: every document touched is read first, then written whole under the sequence number read, so one changed meanwhile is refused.
 * Whole documents need no script, which a cluster may turn off.
 * They are found by a search, not by id alone: a document routed by hand isn't where its id leads.
 * Its source stays the text the server gave, as JSON's numbers go through `f64` here and a long one would come back changed.
 * New documents go in `_bulk` batches; should one fail, those of its batch written after it are taken out again.
 */

use std::{collections::HashMap, fmt::Write as _};

use indexmap::IndexMap;
use kagi_core::{
    ColumnValue, DocumentChange, EditTarget, Error, Result, RowChange, row_changed, stale_row,
};
use serde::Deserialize;
use serde_json::{Value as Json, json, value::RawValue};

use super::{
    ElasticSession, bulk_problem,
    catalog::Field,
    http::{Body, Http, checked, encoded, reason_of, refused},
};

/// The ids asked for at once, unless the index's window is less.
const READ_BATCH: usize = 1000;
const BATCH_BYTES: usize = 8 * 1024 * 1024;

type Source = IndexMap<String, Box<RawValue>>;

#[derive(Deserialize)]
struct Found {
    hits: Hits,
}

#[derive(Deserialize)]
struct Hits {
    hits: Vec<Hit>,
}

#[derive(Deserialize)]
struct Hit {
    #[serde(rename = "_id")]
    id: String,
    #[serde(rename = "_seq_no")]
    seq_no: Option<u64>,
    #[serde(rename = "_primary_term")]
    primary_term: Option<u64>,
    #[serde(rename = "_routing")]
    routing: Option<String>,
    #[serde(rename = "_source")]
    source: Option<Source>,
}

#[derive(Debug)]
struct Stored {
    source: Source,
    version: Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    seq_no: u64,
    primary_term: u64,
    routing: Option<String>,
}

impl Version {
    fn query(&self) -> String {
        let mut query = format!(
            "?if_seq_no={}&if_primary_term={}",
            self.seq_no, self.primary_term
        );
        if let Some(routing) = &self.routing {
            // Writing to a String cannot fail.
            let _ = write!(query, "&routing={}", encoded(routing));
        }
        query
    }
}

#[derive(Debug, PartialEq)]
enum Write {
    Insert {
        id: Option<String>,
        body: String,
    },
    Change {
        id: String,
        version: Version,
        /// `None` deletes it.
        body: Option<String>,
    },
}

impl ElasticSession {
    /// Writes grid edits of `target`; the documents written.
    pub(super) fn write_rows(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let began = self.http.stops();
        let index = target.table.as_str();
        let fields = self.fields_of(index)?.to_vec();
        let ids: Vec<String> = changes.iter().filter_map(row_id).collect();
        let mut stored = self.read_stored(index, &ids)?;
        let writes = changes
            .iter()
            .map(|change| row_write(change, &mut stored, &fields))
            .collect::<Result<Vec<_>>>()?;
        self.write_all(index, writes, began)
    }

    /// Writes edits made to `target`'s documents as JSON; the documents written.
    pub(super) fn write_documents(
        &mut self,
        target: &EditTarget,
        changes: &[DocumentChange],
    ) -> Result<u64> {
        let began = self.http.stops();
        let index = target.table.as_str();
        let ids = changes
            .iter()
            .filter_map(|change| match change {
                DocumentChange::Update { id, .. } | DocumentChange::Delete { id } => {
                    Some(plain_id(id))
                }
                DocumentChange::Insert { .. } => None,
            })
            .collect::<Result<Vec<_>>>()?;
        let mut stored = self.read_stored(index, &ids)?;
        let writes = changes
            .iter()
            .map(|change| document_write(change, &mut stored))
            .collect::<Result<Vec<_>>>()?;
        self.write_all(index, writes, began)
    }

    /// The documents `ids` of `index` that are there; an id that's two documents, routed apart, is refused.
    fn read_stored(&mut self, index: &str, ids: &[String]) -> Result<HashMap<String, Stored>> {
        let mut stored = HashMap::with_capacity(ids.len());
        if ids.is_empty() {
            return Ok(stored);
        }
        let window = self.window_of(index);
        let path = format!("/{}/_search", encoded(index));
        for batch in ids.chunks(READ_BATCH.min(window)) {
            let body = json!({
                "query": {"ids": {"values": batch}},
                // One more than asked shows an id that's twice there.
                "size": (batch.len() + 1).min(window),
                "seq_no_primary_term": true,
                "track_total_hits": false,
            });
            let reply = self
                .http
                .send("POST", &path, body.to_string(), Body::Json)?;
            if reply.status >= 400 {
                return Err(refused(&reply));
            }
            let found: Found = serde_json::from_str(&reply.text)
                .map_err(|error| Error::Query(format!("The server's answer: {error}")))?;
            for hit in found.hits.hits {
                let (id, document) = read_document(hit)?;
                if stored.insert(id.clone(), document).is_some() {
                    return Err(Error::Query(format!(
                        "{id} is two documents of different routing: change it with a request"
                    )));
                }
            }
        }
        Ok(stored)
    }

    fn write_all(&mut self, index: &str, writes: Vec<Write>, began: u64) -> Result<u64> {
        let outcome = run_all(&self.http, index, writes, began);
        // A new field may be in the mapping now, however the save ended.
        self.forget();
        // Searches see a write once refreshed. A user allowed to write may not be allowed this, and the server refreshes within a second anyway.
        if !matches!(outcome, Err((0, _))) {
            let refresh = format!("/{}/_refresh", encoded(index));
            self.http.send("POST", &refresh, "", Body::Json).ok();
        }
        outcome
            .map(|done| done as u64)
            .map_err(|(done, error)| error.after_written(done, self.flavor.label()))
    }
}

fn read_document(hit: Hit) -> Result<(String, Stored)> {
    let (Some(seq_no), Some(primary_term)) = (hit.seq_no, hit.primary_term) else {
        return Err(Error::Query(
            "This server doesn't say documents' sequence numbers, so they can't be edited safely"
                .into(),
        ));
    };
    let Some(source) = hit.source else {
        return Err(Error::Query(format!(
            "Document {} can't be edited: its index keeps no _source",
            hit.id
        )));
    };
    Ok((
        hit.id,
        Stored {
            source,
            version: Version {
                seq_no,
                primary_term,
                routing: hit.routing,
            },
        },
    ))
}

fn row_id(change: &RowChange) -> Option<String> {
    match change {
        RowChange::Update { key, .. } | RowChange::Delete { key } => key_id(key),
        RowChange::Insert { .. } => None,
    }
}

fn key_id(key: &[ColumnValue]) -> Option<String> {
    key.iter()
        .find(|value| value.column == "_id")
        .and_then(|value| value.value.clone())
}

fn take(stored: &mut HashMap<String, Stored>, id: &str) -> Result<Stored> {
    stored.remove(id).ok_or_else(|| stale_row(0))
}

fn raw(text: String) -> Result<Box<RawValue>> {
    RawValue::from_string(text).map_err(|error| Error::Invalid(error.to_string()))
}

fn body_of(source: &Source) -> Result<String> {
    serde_json::to_string(source).map_err(|error| Error::Query(error.to_string()))
}

fn row_write(
    change: &RowChange,
    stored: &mut HashMap<String, Stored>,
    fields: &[Field],
) -> Result<Write> {
    let id_of = |key: &[ColumnValue]| key_id(key).ok_or_else(|| stale_row(0));
    Ok(match change {
        RowChange::Insert { values } => {
            let mut source = Source::new();
            let mut id = None;
            for value in values {
                let Some(text) = value.value.as_deref() else {
                    continue;
                };
                if value.column == "_id" {
                    id = Some(text.to_owned());
                } else {
                    let typed = typed(text, None, kind_of(fields, &value.column))?;
                    place(&mut source, &value.column, typed)?;
                }
            }
            Write::Insert {
                id,
                body: body_of(&source)?,
            }
        }
        RowChange::Update { key, set } => {
            let id = id_of(key)?;
            let Stored {
                mut source,
                version,
            } = take(stored, &id)?;
            for value in set {
                if value.column == "_id" {
                    return Err(Error::Query("A document's _id can't change".into()));
                }
                let typed = match value.value.as_deref() {
                    None => raw("null".to_owned())?,
                    Some(text) => {
                        let old = old_value(&source, &value.column);
                        typed(text, old.as_ref(), kind_of(fields, &value.column))?
                    }
                };
                place(&mut source, &value.column, typed)?;
            }
            Write::Change {
                id,
                version,
                body: Some(body_of(&source)?),
            }
        }
        RowChange::Delete { key } => {
            let id = id_of(key)?;
            let version = take(stored, &id)?.version;
            Write::Change {
                id,
                version,
                body: None,
            }
        }
    })
}

fn kind_of<'a>(fields: &'a [Field], column: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|field| field.path == column)
        .map(|field| field.kind.as_str())
}

/// Any field may hold a list of its values, which is the value it replaces's to say.
fn takes_structure(kind: &str) -> bool {
    matches!(
        kind,
        "object"
            | "nested"
            | "flattened"
            | "dense_vector"
            | "knn_vector"
            | "sparse_vector"
            | "geo_shape"
            | "geo_point"
            | "join"
            | "percolator"
    ) || kind.ends_with("_range")
}

/// What doesn't read as its field holds it stays text, for the server to refuse. As typed, not through a number, so all its digits arrive.
fn typed(text: &str, old: Option<&Json>, kind: Option<&str>) -> Result<Box<RawValue>> {
    let trimmed = text.trim();
    let reads_as = |wanted: fn(&Json) -> bool| {
        serde_json::from_str::<Json>(trimmed).is_ok_and(|json| wanted(&json))
    };
    let structured = |json: &Json| json.is_object() || json.is_array();
    let keep = if matches!(old, Some(Json::Object(_) | Json::Array(_))) && reads_as(structured) {
        true
    } else {
        match kind {
            Some(
                "long" | "integer" | "short" | "byte" | "double" | "float" | "half_float"
                | "scaled_float" | "unsigned_long",
            ) => reads_as(Json::is_number),
            Some("boolean") => reads_as(Json::is_boolean),
            Some(kind) if takes_structure(kind) => reads_as(structured),
            _ => match old {
                Some(Json::Number(_)) => reads_as(Json::is_number),
                Some(Json::Bool(_)) => reads_as(Json::is_boolean),
                _ => false,
            },
        }
    };
    raw(if keep {
        trimmed.to_owned()
    } else {
        Json::from(text).to_string()
    })
}

/// A key holding the dots itself comes first, as a document may be written so.
fn old_value(source: &Source, path: &str) -> Option<Json> {
    if let Some(value) = source.get(path) {
        return serde_json::from_str(value.get()).ok();
    }
    let (head, rest) = path.split_once('.')?;
    let inner: Source = serde_json::from_str(source.get(head)?.get()).ok()?;
    old_value(&inner, rest)
}

/// Makes the objects on the way; a key holding the dots itself first, as a page reads it.
fn place(source: &mut Source, path: &str, value: Box<RawValue>) -> Result<()> {
    let inside = path.split_once('.').filter(|_| !source.contains_key(path));
    let Some((head, rest)) = inside else {
        source.insert(path.to_owned(), value);
        return Ok(());
    };
    let mut inner = match source.get(head).map(|inner| inner.get()) {
        None | Some("null") => Source::new(),
        Some(text) => serde_json::from_str(text).map_err(|_| {
            Error::Query(format!(
                "{path} is inside a list: edit the document as JSON"
            ))
        })?,
    };
    place(&mut inner, rest, value)?;
    source.insert(head.to_owned(), raw(body_of(&inner)?)?);
    Ok(())
}

fn plain_id(id: &str) -> Result<String> {
    match serde_json::from_str::<Json>(id) {
        Ok(Json::String(text)) => Ok(text),
        Ok(Json::Number(number)) => Ok(number.to_string()),
        _ => Err(Error::Query(format!("{id} isn't a document's _id"))),
    }
}

fn document_write(change: &DocumentChange, stored: &mut HashMap<String, Stored>) -> Result<Write> {
    Ok(match change {
        DocumentChange::Insert { document } => {
            let mut source: Source = serde_json::from_str(document)
                .map_err(|_| Error::Invalid("A document must be an object".into()))?;
            let id = source
                .shift_remove("_id")
                .map(|id| plain_id(id.get()))
                .transpose()?;
            Write::Insert {
                id,
                body: body_of(&source)?,
            }
        }
        DocumentChange::Update { id, set, unset } => {
            let id = plain_id(id)?;
            let Stored {
                mut source,
                version,
            } = take(stored, &id)?;
            for name in unset {
                source.shift_remove(name);
            }
            for (name, text) in set {
                source.insert(name.clone(), raw(text.clone())?);
            }
            Write::Change {
                id,
                version,
                body: Some(body_of(&source)?),
            }
        }
        DocumentChange::Delete { id } => {
            let id = plain_id(id)?;
            let version = take(stored, &id)?.version;
            Write::Change {
                id,
                version,
                body: None,
            }
        }
    })
}

/// Runs `writes` in order until one fails or Stop; how many stayed, with why it stopped. Stop giving up on a write leaves it unknown.
fn run_all(
    http: &Http,
    index: &str,
    writes: Vec<Write>,
    began: u64,
) -> std::result::Result<usize, (usize, Error)> {
    let mut done = 0;
    let mut inserts: Vec<(Option<String>, String)> = Vec::new();
    for write in writes {
        if http.stopped_since(began) {
            return Err((done, Error::Cancelled));
        }
        match write {
            Write::Insert { id, body } => inserts.push((id, body)),
            Write::Change { id, version, body } => {
                flush(http, index, &mut inserts, &mut done, began)?;
                change(http, index, &id, &version, body.as_deref())
                    .map_err(|error| (done, error))?;
                done += 1;
            }
        }
    }
    flush(http, index, &mut inserts, &mut done, began)?;
    Ok(done)
}

fn flush(
    http: &Http,
    index: &str,
    inserts: &mut Vec<(Option<String>, String)>,
    done: &mut usize,
    began: u64,
) -> std::result::Result<(), (usize, Error)> {
    let mut lines = String::new();
    let mut ready = 0;
    for (id, body) in inserts.drain(..) {
        let action = match id {
            Some(id) => json!({"create": {"_id": id}}),
            None => json!({"create": {}}),
        };
        // A document a line; a typed value may run over several, never inside a string, which JSON has no raw line breaks in.
        let body = if body.contains(['\n', '\r']) {
            body.replace(['\n', '\r'], " ")
        } else {
            body
        };
        // Writing to a String cannot fail.
        let _ = writeln!(lines, "{action}\n{body}");
        ready += 1;
        if lines.len() >= BATCH_BYTES {
            let batch = std::mem::take(&mut lines);
            *done += bulk(http, index, batch, ready).map_err(|(n, e)| (*done + n, e))?;
            ready = 0;
            if http.stopped_since(began) {
                return Err((*done, Error::Cancelled));
            }
        }
    }
    if ready > 0 {
        *done += bulk(http, index, lines, ready).map_err(|(n, e)| (*done + n, e))?;
    }
    Ok(())
}

fn post_bulk(http: &Http, index: &str, lines: String) -> Result<Json> {
    let path = format!("/{}/_bulk", encoded(index));
    checked(&http.send("POST", &path, lines, Body::Lines)?)
}

fn bulk(
    http: &Http,
    index: &str,
    lines: String,
    count: usize,
) -> std::result::Result<usize, (usize, Error)> {
    let reply = post_bulk(http, index, lines).map_err(|error| (0, error))?;
    let items = reply.get("items").and_then(Json::as_array);
    let results: Vec<&Json> = items
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("create"))
        .collect();
    let Some(failed) = results.iter().position(|item| item.get("error").is_some()) else {
        return Ok(count);
    };
    let reason = results
        .get(failed)
        .and_then(|item| item.get("error"))
        .map_or_else(|| "A document was refused".to_owned(), reason_of);
    let later: Vec<&str> = results
        .iter()
        .skip(failed + 1)
        .filter(|item| item.get("error").is_none())
        .filter_map(|item| item.get("_id").and_then(Json::as_str))
        .collect();
    let undone = take_out(http, index, &later);
    Err((
        failed,
        undone.map_or(Error::Query(reason.clone()), |why| {
            Error::Query(format!("{reason}. Documents after it stay too: {why}"))
        }),
    ))
}

/// Deletes `ids`, written past a failed one; why not, if not.
fn take_out(http: &Http, index: &str, ids: &[&str]) -> Option<String> {
    if ids.is_empty() {
        return None;
    }
    let mut lines = String::new();
    for id in ids {
        // Writing to a String cannot fail.
        let _ = writeln!(lines, "{}", json!({"delete": {"_id": id}}));
    }
    match post_bulk(http, index, lines) {
        Ok(reply) => bulk_problem(&reply),
        Err(error) => Some(error.to_string()),
    }
}

fn change(http: &Http, index: &str, id: &str, version: &Version, body: Option<&str>) -> Result<()> {
    let path = format!(
        "/{}/_doc/{}{}",
        encoded(index),
        encoded(id),
        version.query()
    );
    let reply = match body {
        Some(body) => http.send("PUT", &path, body, Body::Json)?,
        None => http.send("DELETE", &path, "", Body::Json)?,
    };
    match reply.status {
        // Changed since it was read, or gone.
        404 | 409 => Err(Error::Query(row_changed(0))),
        status if status >= 400 => Err(refused(&reply)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use kagi_core::{ConnectionId, UrlDraft};

    use super::{super::reach, *};

    fn object(json: &Json) -> Source {
        serde_json::from_str(&json.to_string()).unwrap()
    }

    fn value(column: &str, text: Option<&str>) -> ColumnValue {
        ColumnValue {
            column: column.into(),
            data_type: String::new(),
            value: text.map(str::to_owned),
            binary: false,
        }
    }

    fn version() -> Version {
        Version {
            seq_no: 3,
            primary_term: 1,
            routing: None,
        }
    }

    fn stored_text(id: &str, source: &str) -> HashMap<String, Stored> {
        HashMap::from([(
            id.to_owned(),
            Stored {
                source: serde_json::from_str(source).unwrap(),
                version: version(),
            },
        )])
    }

    fn stored(id: &str, source: &Json) -> HashMap<String, Stored> {
        stored_text(id, &source.to_string())
    }

    fn json_of(raw: &RawValue) -> Json {
        serde_json::from_str(raw.get()).unwrap()
    }

    fn typed_json(text: &str, old: Option<&Json>, kind: Option<&str>) -> Json {
        json_of(&typed(text, old, kind).unwrap())
    }

    fn body_json(write: &Write) -> Json {
        let (Write::Insert { body, .. }
        | Write::Change {
            body: Some(body), ..
        }) = write
        else {
            panic!("a body");
        };
        serde_json::from_str(body).unwrap()
    }

    #[test]
    fn values_take_their_fields_types() {
        assert_eq!(typed_json("7", None, Some("long")), json!(7));
        assert_eq!(typed_json("7", None, Some("keyword")), json!("7"));
        assert_eq!(typed_json("1.5", None, Some("double")), json!(1.5));
        assert_eq!(typed_json("true", None, Some("boolean")), json!(true));
        assert_eq!(
            typed_json(r#"{"a":1}"#, None, Some("nested")),
            json!({"a": 1})
        );
        assert_eq!(typed_json("nope", None, Some("long")), json!("nope"));
        assert_eq!(typed_json("7", Some(&json!(1)), None), json!(7));
        assert_eq!(typed_json("[1]", Some(&json!([2])), None), json!([1]));
        assert_eq!(typed_json("7", Some(&json!("x")), None), json!("7"));
        assert_eq!(typed_json("7", None, None), json!("7"));
    }

    #[test]
    fn a_field_holding_a_list_takes_a_list_or_one_value() {
        let old = json!([1, 2]);
        assert_eq!(
            typed_json("[1,2,3]", Some(&old), Some("long")),
            json!([1, 2, 3])
        );
        assert_eq!(typed_json("4", Some(&old), Some("long")), json!(4));
        let tags = json!(["a"]);
        assert_eq!(
            typed_json(r#"["a","b"]"#, Some(&tags), Some("keyword")),
            json!(["a", "b"])
        );
        assert_eq!(typed_json("[1]", None, Some("keyword")), json!("[1]"));
    }

    #[test]
    fn shaped_fields_take_objects_and_their_text_forms() {
        let point = r#"{"lat":1,"lon":2}"#;
        assert_eq!(
            typed_json(point, None, Some("geo_point")),
            json!({"lat": 1, "lon": 2})
        );
        assert_eq!(typed_json("1,2", None, Some("geo_point")), json!("1,2"));
        assert_eq!(
            typed_json(r#"{"gte":1}"#, None, Some("integer_range")),
            json!({"gte": 1})
        );
    }

    #[test]
    fn a_number_typed_keeps_all_its_digits() {
        let digits = "123456789012345678901234567890";
        assert_eq!(typed(digits, None, Some("double")).unwrap().get(), digits);
    }

    #[test]
    fn a_path_is_placed_through_objects() {
        let mut source = object(&json!({"a": {"b": 1}, "x.y": 2, "n": null}));
        let one = |text: &str| raw(text.to_owned()).unwrap();
        place(&mut source, "a.b", one("9")).unwrap();
        place(&mut source, "a.c.d", one("8")).unwrap();
        place(&mut source, "x.y", one("7")).unwrap();
        place(&mut source, "n.m", one("6")).unwrap();
        assert_eq!(
            serde_json::from_str::<Json>(&body_of(&source).unwrap()).unwrap(),
            json!({"a": {"b": 9, "c": {"d": 8}}, "x.y": 7, "n": {"m": 6}})
        );
    }

    #[test]
    fn a_field_inside_a_list_is_refused() {
        let mut source = object(&json!({"lines": [{"sku": "p"}]}));
        let new = raw("\"q\"".to_owned()).unwrap();
        assert!(place(&mut source, "lines.sku", new).is_err());
    }

    #[test]
    fn what_a_page_reads_is_what_an_edit_replaces() {
        let source = object(&json!({"a": {"b": 1}, "x.y": true}));
        assert_eq!(old_value(&source, "a.b"), Some(json!(1)));
        assert_eq!(old_value(&source, "x.y"), Some(json!(true)));
        assert_eq!(old_value(&source, "a.c"), None);
    }

    #[test]
    fn an_update_keeps_the_rest_of_the_document() {
        let mut found = stored("1", &json!({"a": 1, "b": {"c": "x"}, "unseen": true}));
        let change = RowChange::Update {
            key: vec![value("_id", Some("1"))],
            set: vec![value("a", Some("2")), value("b.c", None)],
        };
        let write = row_write(&change, &mut found, &[Field::new("a", "long", None)]).unwrap();
        assert_eq!(
            body_json(&write),
            json!({"a": 2, "b": {"c": null}, "unseen": true})
        );
        let Write::Change { id, version: v, .. } = write else {
            panic!("a change");
        };
        assert_eq!((id.as_str(), v), ("1", version()));
    }

    #[test]
    fn numbers_too_long_for_a_float_come_back_unchanged() {
        let source = r#"{"n":1,"big":123456789012345678901234567890,"o":{"x":1,"d":0.12345678901234567890123}}"#;
        let change = RowChange::Update {
            key: vec![value("_id", Some("1"))],
            set: vec![value("n", Some("2")), value("o.x", Some("2"))],
        };
        let write = row_write(&change, &mut stored_text("1", source), &[]).unwrap();
        let Write::Change {
            body: Some(body), ..
        } = write
        else {
            panic!("a change");
        };
        assert_eq!(
            body,
            r#"{"n":2,"big":123456789012345678901234567890,"o":{"x":2,"d":0.12345678901234567890123}}"#
        );
        let change = DocumentChange::Update {
            id: "\"1\"".into(),
            set: vec![("n".into(), "3".into())],
            unset: Vec::new(),
        };
        let write = document_write(&change, &mut stored_text("1", source)).unwrap();
        let Write::Change {
            body: Some(body), ..
        } = write
        else {
            panic!("a change");
        };
        assert!(body.contains("123456789012345678901234567890"), "{body}");
        assert!(body.contains("0.12345678901234567890123"), "{body}");
    }

    #[test]
    fn a_routed_document_is_written_under_its_routing() {
        let routed = Version {
            routing: Some("a/b".into()),
            ..version()
        };
        assert_eq!(
            routed.query(),
            "?if_seq_no=3&if_primary_term=1&routing=a%2Fb"
        );
        assert_eq!(version().query(), "?if_seq_no=3&if_primary_term=1");
    }

    #[test]
    fn an_insert_leaves_out_what_is_empty_and_takes_its_id() {
        let change = RowChange::Insert {
            values: vec![
                value("_id", Some("k")),
                value("n", Some("1")),
                value("a.b", Some("x")),
                value("gone", None),
            ],
        };
        let write = row_write(
            &change,
            &mut HashMap::new(),
            &[Field::new("n", "long", None)],
        )
        .unwrap();
        assert_eq!(body_json(&write), json!({"n": 1, "a": {"b": "x"}}));
        assert!(matches!(write, Write::Insert { id: Some(id), .. } if id == "k"));
    }

    #[test]
    fn a_document_gone_stops_the_save() {
        let change = RowChange::Delete {
            key: vec![value("_id", Some("1"))],
        };
        assert_eq!(
            row_write(&change, &mut HashMap::new(), &[]).unwrap_err(),
            stale_row(0)
        );
    }

    fn hit(text: &str) -> Hit {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_hit_reads_with_its_routing() {
        let (id, found) = read_document(hit(
            r#"{"_id":"1","_seq_no":4,"_primary_term":2,"_routing":"r","_source":{"a":1}}"#,
        ))
        .unwrap();
        assert_eq!(id, "1");
        assert_eq!(found.version.routing.as_deref(), Some("r"));
        assert_eq!(found.version.seq_no, 4);
    }

    #[test]
    fn an_index_without_source_is_refused_by_name() {
        let hit = hit(r#"{"_id":"1","_seq_no":1,"_primary_term":1}"#);
        let error = read_document(hit).err().unwrap();
        assert!(error.to_string().contains("no _source"), "{error}");
    }

    #[test]
    fn document_edits_set_and_unset_top_level_fields() {
        let mut found = stored("1", &json!({"a": 1, "b": 2}));
        let change = DocumentChange::Update {
            id: "\"1\"".into(),
            set: vec![("c".into(), "[1]".into())],
            unset: vec!["a".into()],
        };
        let write = document_write(&change, &mut found).unwrap();
        assert_eq!(body_json(&write), json!({"b": 2, "c": [1]}));
    }

    #[test]
    fn a_new_documents_id_is_its_own_text() {
        let insert = |document: &str| {
            let change = DocumentChange::Insert {
                document: document.into(),
            };
            document_write(&change, &mut HashMap::new())
        };
        let id_of = |write| match write {
            Ok(Write::Insert { id, .. }) => id,
            other => panic!("an insert: {other:?}"),
        };
        assert_eq!(id_of(insert(r#"{"_id":"k","a":1}"#)), Some("k".into()));
        assert_eq!(id_of(insert(r#"{"_id":7}"#)), Some("7".into()));
        assert_eq!(id_of(insert(r#"{"a":1}"#)), None);
        assert!(insert(r#"{"_id":{"$oid":"abc"}}"#).is_err());
        assert!(insert("[1]").is_err());
    }

    fn server() -> Http {
        let url = std::env::var("KAGI_TEST_ELASTIC").expect("KAGI_TEST_ELASTIC names the server");
        let draft = UrlDraft::parse(&url).expect("an elasticsearch:// URL");
        let profile = draft.draft.build(ConnectionId("write".into())).unwrap();
        reach(&profile, draft.password.as_deref()).unwrap().0
    }

    #[test]
    #[ignore = "needs a server: see the module docs"]
    fn a_document_changed_after_it_was_read_is_refused() {
        let http = server();
        let index = "kagi_changed";
        http.send("DELETE", &format!("/{index}"), "", Body::Json)
            .unwrap();
        let path = format!("/{index}/_doc/1?refresh=true");
        let first = http
            .json("PUT", &path, &json!({"n": 1, "kept": "yes"}))
            .unwrap();
        let read = Version {
            seq_no: first["_seq_no"].as_u64().unwrap(),
            primary_term: first["_primary_term"].as_u64().unwrap(),
            routing: None,
        };
        http.json("PUT", &path, &json!({"n": 2, "kept": "theirs"}))
            .unwrap();

        let writes = |body: Option<&str>| {
            vec![Write::Change {
                id: "1".into(),
                version: read.clone(),
                body: body.map(str::to_owned),
            }]
        };
        for body in [Some(r#"{"n":3}"#), None] {
            let (done, error) = run_all(&http, index, writes(body), http.stops()).unwrap_err();
            assert_eq!(done, 0);
            assert_eq!(error, Error::Query(row_changed(0)));
        }
        let now = http
            .json("GET", &format!("/{index}/_doc/1"), &Json::Null)
            .unwrap();
        assert_eq!(now["_source"], json!({"n": 2, "kept": "theirs"}));
    }
}
