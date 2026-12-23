/*!
 * Key-value buckets: streams named `KV_<bucket>` whose subjects are
 * `$KV.<bucket>.<key>`, each key's last message its value or a `KV-Operation`
 * marker. A save writes only over the revision it read.
 */

use kagi_core::{ColumnValue, Error, Result, RowChange, Value};

use super::{
    jetstream::{From, JetStream, KV_PREFIX, PubAck, Stored},
    proto::{Headers, subject_problem},
    rows,
};

/// Most keys read from a bucket: past it, a filter may find keys not shown.
pub(super) const KEY_CAP: usize = 100_000;
const OPERATION: &str = "KV-Operation";
const EXPECTED: &str = "Nats-Expected-Last-Subject-Sequence";

/// A bucket's keys as listed when its stream stood at `mark`.
pub(super) struct Listed {
    pub(super) bucket: String,
    pub(super) mark: super::jetstream::StreamMark,
    pub(super) entries: Vec<Entry>,
    pub(super) capped: bool,
}

/// A key's latest value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) key: String,
    pub(super) value: Vec<u8>,
    pub(super) revision: u64,
    pub(super) updated: Option<jiff::Timestamp>,
}

impl Entry {
    /// Its row, as the bucket's table lists its columns.
    pub(super) fn row(&self) -> Vec<Value> {
        vec![
            Value::Text(self.key.clone()),
            rows::payload(&self.value),
            rows::int(self.revision),
            self.updated
                .map_or(Value::Null, |at| Value::Text(rows::when(at))),
        ]
    }

    fn of(bucket: &str, stored: Stored) -> Option<Self> {
        if is_marker(&stored) {
            return None;
        }
        Some(Self {
            key: key_of(bucket, &stored.subject)?.to_owned(),
            value: stored.payload,
            revision: stored.seq,
            updated: stored.time,
        })
    }
}

fn is_marker(stored: &Stored) -> bool {
    stored
        .header(OPERATION)
        .is_some_and(|op| op.eq_ignore_ascii_case("DEL") || op.eq_ignore_ascii_case("PURGE"))
}

/// The stream holding `bucket`.
pub(super) fn stream_of(bucket: &str) -> String {
    format!("{KV_PREFIX}{bucket}")
}

fn subject_of(bucket: &str, key: &str) -> Result<String> {
    if let Some(problem) = subject_problem(key, false) {
        return Err(Error::Query(format!("Key {key}: {problem}")));
    }
    Ok(format!("$KV.{bucket}.{key}"))
}

fn key_of<'a>(bucket: &str, subject: &'a str) -> Option<&'a str> {
    subject
        .strip_prefix("$KV.")?
        .strip_prefix(bucket)?
        .strip_prefix('.')
}

/**
 * `bucket`'s live keys with their values, from up to `max` subjects, and whether that cap left some out.
 *
 * # Errors
 * As [`JetStream::read`]'s.
 */
pub(super) fn entries(js: &JetStream, bucket: &str, max: usize) -> Result<(Vec<Entry>, bool)> {
    let stored = js.read(
        &stream_of(bucket),
        From::LastPerSubject,
        Some(&format!("$KV.{bucket}.>")),
        max,
    )?;
    let capped = stored.len() >= max;
    let mut entries: Vec<Entry> = stored
        .into_iter()
        .filter_map(|s| Entry::of(bucket, s))
        .collect();
    entries.sort_by(|a, b| a.key.cmp(&b.key));
    Ok((entries, capped))
}

/**
 * `key`'s value in `bucket`; `None` when it isn't there.
 *
 * # Errors
 * As [`JetStream::message`]'s.
 */
pub(super) fn get(js: &JetStream, bucket: &str, key: &str) -> Result<Option<Entry>> {
    let query = serde_json::json!({ "last_by_subj": subject_of(bucket, key)? });
    Ok(js
        .message(&stream_of(bucket), &query)?
        .and_then(|s| Entry::of(bucket, s)))
}

/**
 * Every revision `bucket` keeps of `key`, oldest first, deletes too.
 *
 * # Errors
 * As [`JetStream::read`]'s.
 */
pub(super) fn history(js: &JetStream, bucket: &str, key: &str) -> Result<Vec<Stored>> {
    js.read(
        &stream_of(bucket),
        From::Seq(1),
        Some(&subject_of(bucket, key)?),
        KEY_CAP,
    )
}

/**
 * Writes `value` to `key`, only over `revision` where given (0: only where the key isn't there).
 *
 * # Errors
 * As [`JetStream::publish`]'s: the stream refuses a revision that isn't the key's last.
 */
pub(super) fn put(
    js: &JetStream,
    bucket: &str,
    key: &str,
    value: &[u8],
    revision: Option<u64>,
) -> Result<PubAck> {
    let subject = subject_of(bucket, key)?;
    let expected = revision.map(|r| r.to_string());
    let headers = expected
        .as_deref()
        .map(|rev| Headers::of(&[(EXPECTED, rev)]));
    js.publish(&subject, headers.as_ref(), value)
}

/**
 * Writes `value` to `key` where it isn't there; a deleted key's marker revision is then expected.
 *
 * # Errors
 * [`Error::Query`] when the key is there, or as [`put`]'s.
 */
pub(super) fn create(js: &JetStream, bucket: &str, key: &str, value: &[u8]) -> Result<PubAck> {
    match put(js, bucket, key, value, Some(0)) {
        Ok(ack) => Ok(ack),
        Err(error) => {
            let query = serde_json::json!({ "last_by_subj": subject_of(bucket, key)? });
            match js.message(&stream_of(bucket), &query)? {
                Some(last) if is_marker(&last) => put(js, bucket, key, value, Some(last.seq)),
                Some(_) => Err(Error::Query(format!("Key {key} is there already"))),
                None => Err(error),
            }
        }
    }
}

/**
 * Deletes `key` (history kept) or purges it, only over `revision` where given.
 *
 * # Errors
 * As [`JetStream::publish`]'s.
 */
pub(super) fn delete(
    js: &JetStream,
    bucket: &str,
    key: &str,
    purge: bool,
    revision: Option<u64>,
) -> Result<PubAck> {
    let subject = subject_of(bucket, key)?;
    let expected = revision.map(|r| r.to_string());
    let mut fields = vec![(OPERATION, if purge { "PURGE" } else { "DEL" })];
    if purge {
        fields.push(("Nats-Rollup", "sub"));
    }
    if let Some(rev) = expected.as_deref() {
        fields.push((EXPECTED, rev));
    }
    js.publish(&subject, Some(&Headers::of(&fields)), b"")
}

/**
 * Saves a grid's changes one write each, in order; writes stay done up to a failure.
 *
 * # Errors
 * [`Error::PartlySaved`] once any were written, else the first failure.
 */
pub(super) fn apply(js: &JetStream, bucket: &str, changes: &[RowChange]) -> Result<u64> {
    for (done, change) in changes.iter().enumerate() {
        if (js.cancelled)() {
            return Err(Error::Cancelled.after_written(done, "NATS"));
        }
        apply_one(js, bucket, change).map_err(|error| error.after_written(done, "NATS"))?;
    }
    Ok(changes.len() as u64)
}

fn apply_one(js: &JetStream, bucket: &str, change: &RowChange) -> Result<()> {
    match change {
        RowChange::Insert { values } => {
            let key = text(values, "key")
                .ok_or_else(|| Error::Query("A new row needs its key".into()))?;
            let value = text(values, "value").unwrap_or_default();
            create(js, bucket, &key, value.as_bytes())?;
        }
        RowChange::Update { key, set } => {
            if set.iter().any(|c| c.column != "value") {
                return Err(Error::Query(
                    "Only a value changes: a key is renamed by adding the new one and deleting \
                     the old, and the revision is the server's"
                        .into(),
                ));
            }
            let (name, revision) = identity(key)?;
            // A key holds bytes, maybe none, never NULL.
            let value = text(set, "value").ok_or_else(|| {
                Error::Query(format!(
                    "Key {name} can't hold NULL: empty its value instead, or delete the row"
                ))
            })?;
            put(js, bucket, &name, value.as_bytes(), Some(revision)).map_err(stale)?;
        }
        RowChange::Delete { key } => {
            let (name, revision) = identity(key)?;
            delete(js, bucket, &name, false, Some(revision)).map_err(stale)?;
        }
    }
    Ok(())
}

fn identity(key: &[ColumnValue]) -> Result<(String, u64)> {
    let name = text(key, "key").ok_or_else(|| Error::Query("The row has no key".into()))?;
    let revision = text(key, "revision")
        .and_then(|r| r.parse().ok())
        .ok_or_else(|| Error::Query(format!("Key {name} has no revision")))?;
    Ok((name, revision))
}

fn stale(error: Error) -> Error {
    match error {
        Error::Query(why) if why.contains("wrong last sequence") => {
            Error::Query("The key changed since it was read: reload, then edit it again".into())
        }
        other => other,
    }
}

fn text(values: &[ColumnValue], column: &str) -> Option<String> {
    values
        .iter()
        .find(|c| c.column == column)
        .and_then(|c| c.value.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_subjects() {
        assert_eq!(key_of("config", "$KV.config.app.theme"), Some("app.theme"));
        assert_eq!(key_of("config", "$KV.configs.x"), None);
        assert_eq!(subject_of("b", "a.b").unwrap(), "$KV.b.a.b");
        assert!(subject_of("b", "a b").is_err());
        assert!(subject_of("b", "a.*").is_err());
    }

    #[test]
    fn markers_are_left_out() {
        let marker = Stored {
            seq: 3,
            subject: "$KV.b.k".into(),
            headers: vec![("KV-Operation".into(), "DEL".into())],
            ..Stored::default()
        };
        assert_eq!(Entry::of("b", marker), None);
        let live = Stored {
            seq: 4,
            subject: "$KV.b.k".into(),
            payload: b"v".to_vec(),
            ..Stored::default()
        };
        let entry = Entry::of("b", live).unwrap();
        assert_eq!(entry.key, "k");
        assert_eq!(entry.row()[2], Value::Int(4));
    }

    #[test]
    fn a_row_is_its_key_at_its_revision() {
        let column = |column: &str, value: &str| ColumnValue {
            column: column.into(),
            data_type: "text".into(),
            value: Some(value.into()),
            binary: false,
        };
        assert_eq!(
            identity(&[column("key", "a"), column("revision", "7")]).unwrap(),
            ("a".into(), 7)
        );
        assert!(identity(&[column("key", "a")]).is_err());
        assert_eq!(
            stale(Error::Query(
                "JetStream refused: wrong last sequence: 9".into()
            )),
            Error::Query("The key changed since it was read: reload, then edit it again".into())
        );
    }
}
