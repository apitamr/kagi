/*!
 * Saving a collection's grid edits by `_id`, each edited value keeping its field's type.
 *
 * In a transaction where the server has them (a replica set, Atlas). A standalone server has
 * none: every document is first checked to still be there, then the writes go one by one, so a
 * document removed in between can still leave some written.
 */

use bson::{Bson, Document, doc, oid::ObjectId};
use kagi_core::{ColumnValue, DocumentChange, EditTarget, Error, Result, RowChange, stale_row};
use mongodb::sync::{Client, ClientSession, Collection};

use super::{query_error, values};

enum Write {
    Insert(Document),
    Update { key: Document, update: Document },
    Delete { key: Document },
}

/**
 * Writes `changes` to `target` (database `database`); the documents written.
 *
 * # Errors
 * A value that doesn't fit its field, a server error, or a stale row ([`stale_row`]).
 */
pub fn apply(
    client: &Client,
    database: &str,
    target: &EditTarget,
    changes: &[RowChange],
) -> Result<u64> {
    let collection = client
        .database(database)
        .collection::<Document>(&target.table);
    let writes = changes
        .iter()
        .map(|change| prepare(&collection, change))
        .collect::<Result<Vec<_>>>()?;
    write_all(client, &collection, &writes)
}

/**
 * Writes edits made to `target`'s documents as Extended JSON; a field's new plain number keeps
 * the numeric type it holds (an `Int64` stays one).
 *
 * # Errors
 * As [`apply`], and a value that isn't Extended JSON.
 */
pub fn apply_documents(
    client: &Client,
    database: &str,
    target: &EditTarget,
    changes: &[DocumentChange],
) -> Result<u64> {
    let collection = client
        .database(database)
        .collection::<Document>(&target.table);
    /*
     * The documents being updated, read in one query: they tell each
     * number's type.
     */
    let ids = changes
        .iter()
        .filter_map(|change| match change {
            DocumentChange::Update { id, .. } => Some(extended(id)),
            _ => None,
        })
        .collect::<Result<Vec<_>>>()?;
    let stored: Vec<Document> = if ids.is_empty() {
        Vec::new()
    } else {
        collection
            .find(doc! { "_id": { "$in": ids } })
            .run()
            .map_err(query_error)?
            .collect::<std::result::Result<_, _>>()
            .map_err(query_error)?
    };
    let writes = changes
        .iter()
        .map(|change| prepare_document(&stored, change))
        .collect::<Result<Vec<_>>>()?;
    write_all(client, &collection, &writes)
}

/// Without transactions, one failing after others were written is [`Error::PartlySaved`].
fn write_all(client: &Client, collection: &Collection<Document>, writes: &[Write]) -> Result<u64> {
    if !has_transactions(client)? {
        check_all_there(collection, writes)?;
        return run_all(collection, writes, None)
            .map_err(|(done, error)| error.after_written(done, "this server"));
    }
    let mut session = client.start_session().run().map_err(query_error)?;
    session.start_transaction().run().map_err(query_error)?;
    match run_all(collection, writes, Some(&mut session)) {
        Ok(written) => {
            session.commit_transaction().run().map_err(query_error)?;
            Ok(written)
        }
        Err((_, error)) => {
            session.abort_transaction().run().ok();
            Err(error)
        }
    }
}

/**
 * Whether the server runs transactions: a replica set member names its
 * set, a mongos says it routes; a standalone server does neither.
 */
fn has_transactions(client: &Client) -> Result<bool> {
    let hello = client
        .database("admin")
        .run_command(doc! { "hello": 1 })
        .run()
        .map_err(query_error)?;
    Ok(hello.contains_key("setName") || hello.get_str("msg").is_ok_and(|msg| msg == "isdbgrid"))
}

fn prepare(collection: &Collection<Document>, change: &RowChange) -> Result<Write> {
    Ok(match change {
        RowChange::Insert { values } => {
            /*
             * A field left empty is left out (so the server makes the
             * `_id`), as a document has only the fields it needs.
             */
            let document = values
                .iter()
                .filter_map(|value| {
                    let text = value.value.as_deref()?;
                    Some((value.column.clone(), values::inferred(text)))
                })
                .collect();
            Write::Insert(document)
        }
        RowChange::Update { key, set } => {
            let key = key_filter(key)?;
            // The stored document tells each field's type.
            let stored = collection
                .find_one(key.clone())
                .run()
                .map_err(query_error)?
                .ok_or_else(|| stale_row(0))?;
            let mut fields = Document::new();
            for value in set {
                let bson = match &value.value {
                    None => Bson::Null,
                    Some(text) => values::typed_like(text, stored.get(&value.column))
                        .map_err(|why| Error::Query(format!("{}: {why}", value.column)))?,
                };
                fields.insert(value.column.clone(), bson);
            }
            Write::Update {
                key,
                update: doc! { "$set": fields },
            }
        }
        RowChange::Delete { key } => Write::Delete {
            key: key_filter(key)?,
        },
    })
}

fn prepare_document(stored: &[Document], change: &DocumentChange) -> Result<Write> {
    Ok(match change {
        DocumentChange::Insert { document } => match extended(document)? {
            Bson::Document(document) => Write::Insert(document),
            _ => return Err(Error::Query("A new document must be an object".into())),
        },
        DocumentChange::Delete { id } => Write::Delete {
            key: doc! { "_id": extended(id)? },
        },
        DocumentChange::Update { id, set, unset } => {
            let id = extended(id)?;
            let stored = stored
                .iter()
                .find(|doc| doc.get("_id") == Some(&id))
                .ok_or_else(|| stale_row(0))?;
            let key = doc! { "_id": id };
            let mut fields = Document::new();
            for (name, value) in set {
                let bare =
                    serde_json::from_str::<serde_json::Value>(value).is_ok_and(|v| v.is_number());
                let value =
                    extended(value).map_err(|why| Error::Query(format!("{name}: {why}")))?;
                // A type written out (`{"$numberInt": …}`) is the one asked for.
                let value = if bare {
                    numbered_like(value, stored.get(name))
                } else {
                    value
                };
                fields.insert(name.clone(), value);
            }
            let mut update = Document::new();
            if !fields.is_empty() {
                update.insert("$set", fields);
            }
            if !unset.is_empty() {
                let removed: Document = unset
                    .iter()
                    .map(|name| (name.clone(), Bson::String(String::new())))
                    .collect();
                update.insert("$unset", removed);
            }
            Write::Update { key, update }
        }
    })
}

fn extended(text: &str) -> Result<Bson> {
    let json: serde_json::Value =
        serde_json::from_str(text).map_err(|e| Error::Query(format!("Not JSON: {e}")))?;
    Bson::try_from(json).map_err(|e| Error::Query(format!("Not Extended JSON: {e}")))
}

/// Relaxed JSON writes an `Int64` or a whole `Double` as a bare number: back to the field's type.
fn numbered_like(value: Bson, stored: Option<&Bson>) -> Bson {
    match (value, stored) {
        (Bson::Int32(n), Some(Bson::Int64(_))) => Bson::Int64(i64::from(n)),
        (Bson::Int32(n), Some(Bson::Double(_))) => Bson::Double(f64::from(n)),
        #[allow(clippy::cast_precision_loss)] // The field holds a double.
        (Bson::Int64(n), Some(Bson::Double(_))) => Bson::Double(n as f64),
        (value, _) => value,
    }
}

/// An `ObjectId`, a number or text all read the same in the grid, so each is tried.
fn key_filter(key: &[ColumnValue]) -> Result<Document> {
    let Some(text) = key
        .iter()
        .find(|value| value.column == "_id")
        .and_then(|value| value.value.clone())
    else {
        return Err(Error::Query(
            "A document without an _id can't be changed".into(),
        ));
    };
    let mut candidates = vec![Bson::String(text.clone())];
    if let Ok(id) = ObjectId::parse_str(&text) {
        candidates.push(Bson::ObjectId(id));
    }
    if let Ok(int) = text.parse::<i64>() {
        candidates.push(Bson::Int64(int));
        if let Ok(small) = i32::try_from(int) {
            candidates.push(Bson::Int32(small));
        }
    }
    Ok(doc! { "_id": { "$in": candidates } })
}

/// A failure says how many went before it.
fn run_all(
    collection: &Collection<Document>,
    writes: &[Write],
    mut session: Option<&mut ClientSession>,
) -> std::result::Result<u64, (usize, Error)> {
    let mut written = 0;
    for (done, write) in writes.iter().enumerate() {
        written +=
            run_one(collection, write, session.as_deref_mut()).map_err(|error| (done, error))?;
    }
    Ok(written)
}

fn run_one(
    collection: &Collection<Document>,
    write: &Write,
    session: Option<&mut ClientSession>,
) -> Result<u64> {
    match write {
        Write::Insert(document) => {
            let insert = collection.insert_one(document.clone());
            match session {
                Some(session) => insert.session(session).run(),
                None => insert.run(),
            }
            .map_err(query_error)?;
            Ok(1)
        }
        Write::Update { key, update } => {
            let update = collection.update_one(key.clone(), update.clone());
            let result = match session {
                Some(session) => update.session(session).run(),
                None => update.run(),
            }
            .map_err(query_error)?;
            if result.matched_count != 1 {
                return Err(stale_row(result.matched_count));
            }
            Ok(1)
        }
        Write::Delete { key } => {
            let delete = collection.delete_one(key.clone());
            let result = match session {
                Some(session) => delete.session(session).run(),
                None => delete.run(),
            }
            .map_err(query_error)?;
            if result.deleted_count != 1 {
                return Err(stale_row(result.deleted_count));
            }
            Ok(1)
        }
    }
}

fn check_all_there(collection: &Collection<Document>, writes: &[Write]) -> Result<()> {
    for write in writes {
        if let Write::Update { key, .. } | Write::Delete { key } = write {
            let found = collection
                .count_documents(key.clone())
                .run()
                .map_err(query_error)?;
            if found != 1 {
                return Err(stale_row(found));
            }
        }
    }
    Ok(())
}
