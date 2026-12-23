/*!
 * Saving the value view's edits: each change checked against the key's type and
 * items first, then all in one `MULTI` under `WATCH`, or none if a watched key
 * changed meanwhile. A list's deleted item is marked, then the marks removed, so
 * indexes don't shift while the changes are queued.
 */

use std::collections::{BTreeMap, BTreeSet};

use kagi_core::{ColumnValue, Error, Result, RowChange, stale_row};
use redis::{Connection, Pipeline, cmd, pipe};

use super::{
    super::{
        redis_error,
        shared::{save_watched, text_of, watch},
    },
    Kind,
};

/// Saves `changes` (rows of `items`) all together or not at all.
pub(in crate::redis) fn apply(conn: &mut Connection, changes: &[RowChange]) -> Result<u64> {
    save_watched(conn, changes.len(), |conn| queue(conn, changes))
}

struct Queue {
    commands: Pipeline,
    watched: Vec<String>,
    kinds: BTreeMap<String, Kind>,
    marked: BTreeSet<String>,
    mark: String,
}

fn queue(conn: &mut Connection, changes: &[RowChange]) -> Result<Pipeline> {
    let mut queue = Queue {
        commands: pipe(),
        watched: Vec::new(),
        kinds: BTreeMap::new(),
        marked: BTreeSet::new(),
        mark: deleted_mark(),
    };
    queue.commands.atomic();
    for change in changes {
        match change {
            RowChange::Insert { values } => insert(conn, &mut queue, values)?,
            RowChange::Update { key, set } => update(conn, &mut queue, key, set)?,
            RowChange::Delete { key } => delete(conn, &mut queue, key)?,
        }
    }
    // Last, so every index above still named the item it was loaded with.
    for list in &queue.marked {
        queue
            .commands
            .cmd("LREM")
            .arg(list)
            .arg(0)
            .arg(&queue.mark)
            .ignore();
    }
    Ok(queue.commands)
}

/// A list item no one else has, put where a deleted item was until the marks are removed.
fn deleted_mark() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("\u{0}kagi-deleted-{}-{nanos}", std::process::id())
}

/// Its type is read once per save: the watch keeps it.
fn key_of(
    conn: &mut Connection,
    queue: &mut Queue,
    values: &[ColumnValue],
) -> Result<(String, Kind)> {
    let key = text_of(values, "key").ok_or_else(|| Error::Query("Name the item's key".into()))?;
    if let Some(kind) = queue.kinds.get(&key) {
        return Ok((key, *kind));
    }
    watch(conn, &mut queue.watched, &key)?;
    let kind = Kind::of(conn, &key)?;
    queue.kinds.insert(key.clone(), kind);
    Ok((key, kind))
}

fn insert(conn: &mut Connection, queue: &mut Queue, values: &[ColumnValue]) -> Result<()> {
    let (key, kind) = key_of(conn, queue, values)?;
    let item = text_of(values, "item").filter(|item| !item.is_empty());
    let value = text_of(values, "value");
    let commands = &mut queue.commands;
    match kind {
        Kind::Hash => {
            let field = item.ok_or_else(|| Error::Query("A new field needs a name".into()))?;
            let value = value.ok_or_else(|| Error::Query("A hash field needs a value".into()))?;
            if has(conn, "HEXISTS", &key, &field)? {
                return Err(Error::Query(format!("{key} already has {field}")));
            }
            commands
                .cmd("HSET")
                .arg(&key)
                .arg(field)
                .arg(value)
                .ignore();
        }
        Kind::List => {
            if item.is_some() {
                return Err(Error::Query(
                    "New list items go at the end; leave item empty".into(),
                ));
            }
            let value = value.ok_or_else(|| Error::Query("A list item needs a value".into()))?;
            commands.cmd("RPUSH").arg(&key).arg(value).ignore();
        }
        Kind::Set => {
            let member = item.ok_or_else(|| Error::Query("Name the new member".into()))?;
            no_value(value.as_deref())?;
            if has(conn, "SISMEMBER", &key, &member)? {
                return Err(Error::Query(format!("{member} is already in {key}")));
            }
            commands.cmd("SADD").arg(&key).arg(member).ignore();
        }
        Kind::Zset => {
            let member = item.ok_or_else(|| Error::Query("Name the new member".into()))?;
            let score = score(value.as_deref())?;
            if zscore(conn, &key, &member)?.is_some() {
                return Err(Error::Query(format!("{member} is already in {key}")));
            }
            commands
                .cmd("ZADD")
                .arg(&key)
                .arg(score)
                .arg(member)
                .ignore();
        }
        Kind::Stream => {
            let fields = stream_fields(value.as_deref())?;
            let add = commands
                .cmd("XADD")
                .arg(&key)
                .arg(item.as_deref().unwrap_or("*"));
            for (field, value) in fields {
                add.arg(field).arg(value);
            }
            add.ignore();
        }
    }
    Ok(())
}

struct Change {
    key: String,
    item: String,
    renamed: Option<String>,
    value: Option<ColumnValue>,
}

fn update(
    conn: &mut Connection,
    queue: &mut Queue,
    row: &[ColumnValue],
    set: &[ColumnValue],
) -> Result<()> {
    if set.iter().any(|column| column.column == "key") {
        return Err(Error::Query("An item can't move to another key".into()));
    }
    let (key, kind) = key_of(conn, queue, row)?;
    let item = text_of(row, "item").ok_or_else(|| stale_row(0))?;
    let change = Change {
        key,
        renamed: set
            .iter()
            .find(|column| column.column == "item")
            .map(|column| column.value.clone().unwrap_or_default())
            .filter(|to| *to != item),
        item,
        value: set.iter().find(|column| column.column == "value").cloned(),
    };
    if change.renamed.as_deref() == Some("") {
        return Err(Error::Query("An item needs a name".into()));
    }
    let commands = &mut queue.commands;
    match kind {
        Kind::Hash => update_hash(conn, commands, &change),
        Kind::List => {
            if change.renamed.is_some() {
                return Err(Error::Query("A list item's index can't change".into()));
            }
            let index = list_index(conn, &change.key, &change.item)?;
            if let Some(value) = change.value {
                let value = value
                    .value
                    .ok_or_else(|| Error::Query("A list item needs a value".into()))?;
                commands
                    .cmd("LSET")
                    .arg(&change.key)
                    .arg(index)
                    .arg(value)
                    .ignore();
            }
            Ok(())
        }
        Kind::Set => update_set(conn, commands, &change),
        Kind::Zset => update_zset(conn, commands, &change),
        Kind::Stream => Err(Error::Query(
            "A stream entry can't change; add a new one and delete this one".into(),
        )),
    }
}

fn update_hash(conn: &mut Connection, commands: &mut Pipeline, change: &Change) -> Result<()> {
    let Change {
        key,
        item,
        renamed,
        value,
    } = change;
    if !has(conn, "HEXISTS", key, item)? {
        return Err(stale_row(0));
    }
    let value: String = match value {
        Some(value) => value
            .value
            .clone()
            .ok_or_else(|| Error::Query("A hash field needs a value".into()))?,
        None => cmd("HGET")
            .arg(key)
            .arg(item)
            .query(conn)
            .map_err(redis_error)?,
    };
    let field = match renamed {
        Some(to) => {
            if has(conn, "HEXISTS", key, to)? {
                return Err(Error::Query(format!("{key} already has {to}")));
            }
            commands.cmd("HDEL").arg(key).arg(item).ignore();
            to
        }
        None => item,
    };
    commands.cmd("HSET").arg(key).arg(field).arg(value).ignore();
    Ok(())
}

fn update_set(conn: &mut Connection, commands: &mut Pipeline, change: &Change) -> Result<()> {
    let Change {
        key,
        item,
        renamed,
        value,
    } = change;
    if let Some(value) = &value {
        no_value(value.value.as_deref())?;
    }
    if !has(conn, "SISMEMBER", key, item)? {
        return Err(stale_row(0));
    }
    if let Some(to) = renamed {
        if has(conn, "SISMEMBER", key, to)? {
            return Err(Error::Query(format!("{to} is already in {key}")));
        }
        commands.cmd("SREM").arg(key).arg(item).ignore();
        commands.cmd("SADD").arg(key).arg(to).ignore();
    }
    Ok(())
}

fn update_zset(conn: &mut Connection, commands: &mut Pipeline, change: &Change) -> Result<()> {
    let Change {
        key,
        item,
        renamed,
        value,
    } = change;
    let old = zscore(conn, key, item)?.ok_or_else(|| stale_row(0))?;
    let score = match value {
        Some(value) => score(value.value.as_deref())?,
        None => old,
    };
    let member = match renamed {
        Some(to) => {
            if zscore(conn, key, to)?.is_some() {
                return Err(Error::Query(format!("{to} is already in {key}")));
            }
            commands.cmd("ZREM").arg(key).arg(item).ignore();
            to
        }
        None => item,
    };
    commands
        .cmd("ZADD")
        .arg(key)
        .arg(score)
        .arg(member)
        .ignore();
    Ok(())
}

fn delete(conn: &mut Connection, queue: &mut Queue, row: &[ColumnValue]) -> Result<()> {
    let (key, kind) = key_of(conn, queue, row)?;
    let item = text_of(row, "item").ok_or_else(|| stale_row(0))?;
    let (there, command) = match kind {
        Kind::Hash => (has(conn, "HEXISTS", &key, &item)?, "HDEL"),
        Kind::Set => (has(conn, "SISMEMBER", &key, &item)?, "SREM"),
        Kind::Zset => (zscore(conn, &key, &item)?.is_some(), "ZREM"),
        Kind::Stream => {
            let found: Vec<redis::Value> = cmd("XRANGE")
                .arg(&key)
                .arg(&item)
                .arg(&item)
                .query(conn)
                .map_err(redis_error)?;
            (!found.is_empty(), "XDEL")
        }
        Kind::List => {
            let index = list_index(conn, &key, &item)?;
            queue
                .commands
                .cmd("LSET")
                .arg(&key)
                .arg(index)
                .arg(&queue.mark)
                .ignore();
            queue.marked.insert(key);
            return Ok(());
        }
    };
    if !there {
        return Err(stale_row(0));
    }
    queue.commands.cmd(command).arg(&key).arg(&item).ignore();
    Ok(())
}

fn has(conn: &mut Connection, command: &str, key: &str, item: &str) -> Result<bool> {
    let found: i64 = cmd(command)
        .arg(key)
        .arg(item)
        .query(conn)
        .map_err(redis_error)?;
    Ok(found > 0)
}

fn zscore(conn: &mut Connection, key: &str, member: &str) -> Result<Option<f64>> {
    cmd("ZSCORE")
        .arg(key)
        .arg(member)
        .query(conn)
        .map_err(redis_error)
}

fn list_index(conn: &mut Connection, key: &str, item: &str) -> Result<i64> {
    let index: i64 = item.trim().parse().map_err(|_| stale_row(0))?;
    let length: i64 = cmd("LLEN").arg(key).query(conn).map_err(redis_error)?;
    if (0..length).contains(&index) {
        Ok(index)
    } else {
        Err(stale_row(0))
    }
}

fn no_value(value: Option<&str>) -> Result<()> {
    match value {
        None | Some("") => Ok(()),
        Some(_) => Err(Error::Query("A set member has no value".into())),
    }
}

fn score(value: Option<&str>) -> Result<f64> {
    value
        .and_then(|text| text.trim().parse::<f64>().ok())
        .filter(|score| !score.is_nan())
        .ok_or_else(|| Error::Query("A sorted-set member's value is its score, a number".into()))
}

fn stream_fields(value: Option<&str>) -> Result<Vec<(String, String)>> {
    const SHAPE: &str = r#"A stream entry's value is its fields as JSON, e.g. {"event": "login"}"#;
    let Some(serde_json::Value::Object(fields)) =
        value.and_then(|text| serde_json::from_str(text).ok())
    else {
        return Err(Error::Query(SHAPE.into()));
    };
    if fields.is_empty() {
        return Err(Error::Query(SHAPE.into()));
    }
    fields
        .into_iter()
        .map(|(field, value)| match value {
            serde_json::Value::String(text) => Ok((field, text)),
            serde_json::Value::Number(n) => Ok((field, n.to_string())),
            serde_json::Value::Bool(b) => Ok((field, b.to_string())),
            _ => Err(Error::Query(SHAPE.into())),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_values_and_stream_fields_are_checked() {
        assert_eq!(score(Some(" 2.5 ")).unwrap(), 2.5);
        assert!(score(Some("high")).is_err());
        assert!(score(Some("NaN")).is_err());
        assert!(score(None).is_err());
        assert!(no_value(None).is_ok());
        assert!(no_value(Some("")).is_ok());
        assert!(no_value(Some("x")).is_err());
        assert_eq!(
            stream_fields(Some(r#"{"event": "login", "n": 3, "ok": true}"#)).unwrap(),
            [
                ("event".to_owned(), "login".to_owned()),
                ("n".to_owned(), "3".to_owned()),
                ("ok".to_owned(), "true".to_owned()),
            ]
        );
        for bad in [
            None,
            Some("{}"),
            Some("[1]"),
            Some(r#"{"a": {"b": 1}}"#),
            Some("x"),
        ] {
            assert!(stream_fields(bad).is_err(), "{bad:?}");
        }
    }
}
