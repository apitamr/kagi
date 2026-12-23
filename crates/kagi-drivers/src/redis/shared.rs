/*!
 * What the key browser and the value view share: filters, saving under
 * `WATCH`, and replies as cells.
 */

use kagi_core::{Column, ColumnValue, Result, TableDef, Value, stale_row};
use redis::{Connection, Pipeline, Value as Reply, cmd};

pub(super) use crate::shared::filter::{compares, number_passes, text_passes};

use super::redis_error;

/**
 * Runs `queue`, then the commands it queued as one `MULTI`: all of `count`
 * changes are saved, or, if a watched key changed meanwhile, none.
 */
pub(super) fn save_watched(
    conn: &mut Connection,
    count: usize,
    queue: impl FnOnce(&mut Connection) -> Result<Pipeline>,
) -> Result<u64> {
    let queued = match queue(conn) {
        Ok(queued) => queued,
        Err(error) => {
            // A check that failed leaves keys watched; EXEC would have cleared them.
            let _ = cmd("UNWATCH").exec(conn);
            return Err(error);
        }
    };
    let done: Option<()> = queued.query(conn).map_err(redis_error)?;
    match done {
        Some(()) => Ok(count as u64),
        // EXEC answered nil: a watched key changed since it was checked.
        None => Err(stale_row(0)),
    }
}

/// Watches `key` once.
pub(super) fn watch(conn: &mut Connection, watched: &mut Vec<String>, key: &str) -> Result<()> {
    if !watched.iter().any(|w| w == key) {
        cmd("WATCH").arg(key).exec(conn).map_err(redis_error)?;
        watched.push(key.to_owned());
    }
    Ok(())
}

/// The text given for `column`, if any.
pub(super) fn text_of(values: &[ColumnValue], column: &str) -> Option<String> {
    values
        .iter()
        .find(|v| v.column == column)
        .and_then(|v| v.value.clone())
}

/// A table's columns as a result's.
pub(super) fn columns(table: &TableDef) -> Vec<Column> {
    table
        .columns
        .iter()
        .map(|c| Column {
            name: c.name.clone(),
            data_type: Some(c.data_type.clone()),
        })
        .collect()
}

/// Bytes as text when they are UTF-8.
pub(super) fn text_or_bytes(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(text) => Value::Text(text),
        Err(error) => Value::Bytes(error.into_bytes()),
    }
}

/// A flat `[k, v, k, v]` reply as a map.
pub(super) fn pairs(flat: Vec<Reply>) -> Reply {
    let mut items = flat.into_iter();
    let mut pairs = Vec::new();
    while let (Some(key), Some(value)) = (items.next(), items.next()) {
        pairs.push((key, value));
    }
    Reply::Map(pairs)
}

/**
 * A sorted set's members with their scores, from `[member, score]` pairs
 * (RESP3) or flat (RESP2).
 */
pub(super) fn zset_pairs(items: Vec<Reply>) -> Vec<(Reply, Reply)> {
    let flat = items
        .into_iter()
        .flat_map(|item| match item {
            Reply::Array(pair) => pair,
            other => vec![other],
        })
        .collect();
    match pairs(flat) {
        Reply::Map(pairs) => pairs,
        _ => Vec::new(),
    }
}
