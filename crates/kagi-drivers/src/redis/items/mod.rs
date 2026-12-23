/*!
 * The value view: a table `items` (key, item, value) holding one key's hash fields,
 * list items, set members, sorted-set members or stream entries, a row each.
 * Every request names one key (`key = …` in each group of filters); its first
 * [`ITEM_CAP`] items are read and filtered, sorted and paged here, again for each
 * page and for the count. Strings have no items: `keys` edits them.
 */

mod edit;

use std::{cmp::Ordering, collections::BTreeMap};

use kagi_core::{
    BrowseRequest, ColumnDef, CompareOp, Direction, Error, Filter, Result, ResultSet, TableDef,
    TableKind, Value,
};
use redis::{Connection, Value as Reply, cmd};

pub(super) use edit::apply;

use super::{
    command::json,
    redis_error,
    shared::{columns, compares, pairs, text_or_bytes, text_passes, zset_pairs},
};

/// The value view's table name.
pub(super) const TABLE: &str = "items";
const ITEM_CAP: usize = 100_000;

/// The `items` table as the catalog lists it.
pub(super) fn table() -> TableDef {
    let column = |name: &str, nullable: bool| ColumnDef {
        name: name.into(),
        data_type: "text".into(),
        nullable,
        primary_key: name != "value",
    };
    TableDef {
        name: TABLE.into(),
        kind: TableKind::Table,
        columns: vec![
            column("key", false),
            column("item", false),
            column("value", true),
        ],
        publish: None,
        caution: None,
    }
}

type Raw = (Vec<u8>, Option<Vec<u8>>);

/// Its name is a field, index, member or entry id; no value for a set member.
struct Item {
    name: Vec<u8>,
    value: Option<Vec<u8>>,
}

#[derive(Clone, Copy)]
enum Kind {
    Hash,
    List,
    Set,
    Zset,
    Stream,
}

impl Kind {
    fn of(conn: &mut Connection, key: &str) -> Result<Self> {
        let kind: String = cmd("TYPE").arg(key).query(conn).map_err(redis_error)?;
        match kind.as_str() {
            "hash" => Ok(Self::Hash),
            "list" => Ok(Self::List),
            "set" => Ok(Self::Set),
            "zset" => Ok(Self::Zset),
            "stream" => Ok(Self::Stream),
            "none" => Err(Error::Query(format!("{key} doesn't exist"))),
            "string" => Err(Error::Query(format!(
                "{key} is a string; its value is edited in keys"
            ))),
            other => Err(Error::Query(format!(
                "{key} is a {other}; use the query tab for its items"
            ))),
        }
    }
}

/// One page of a key's items.
pub(super) fn browse(conn: &mut Connection, request: &BrowseRequest) -> Result<ResultSet> {
    let Matching {
        key,
        mut items,
        capped,
    } = matching(conn, request)?;
    sort(&mut items, &request.sort)?;
    let (items, more) = crate::shared::filter::page(items, request.offset, request.limit);
    let rows = items
        .into_iter()
        .map(|item| {
            vec![
                Value::Text(key.clone()),
                text_or_bytes(item.name),
                item.value.map_or(Value::Null, text_or_bytes),
            ]
        })
        .collect();
    Ok(ResultSet {
        hits_left_out: None,
        columns: columns(&table()),
        rows,
        truncated: more,
        rows_affected: None,
        scan_cap: capped.then_some(ITEM_CAP as u64),
        documents: None,
    })
}

/// How many of the key's items pass the filters, up to [`ITEM_CAP`].
pub(super) fn count(conn: &mut Connection, request: &BrowseRequest) -> Result<u64> {
    Ok(matching(conn, request)?.items.len() as u64)
}

struct Matching {
    key: String,
    items: Vec<Item>,
    capped: bool,
}

fn matching(conn: &mut Connection, request: &BrowseRequest) -> Result<Matching> {
    let key = named_key(&request.filters)?;
    if !request.filters.iter().flatten().all(|(c, _)| known(c)) {
        return Err(Error::Query("Filter items by key, item or value".into()));
    }
    let (items, capped) = read(conn, &key)?;
    let items = items
        .into_iter()
        .filter(|item| {
            request.filters.iter().any(|group| {
                group.iter().all(|(column, filter)| match column.as_str() {
                    "item" => passes(Some(&item.name), filter),
                    "value" => passes(item.value.as_deref(), filter),
                    // `key = …` named it; any other condition on it still holds.
                    _ => text_passes(&key, filter),
                })
            })
        })
        .collect();
    Ok(Matching { key, items, capped })
}

/// The one key every group of `filters` names with `key = …`.
fn named_key(filters: &[Vec<(String, Filter)>]) -> Result<String> {
    let open = || Error::FilterNeeded {
        column: "key".into(),
        message: "Type a key's name in the filter, or open its items from keys \
                  (the arrow by its name)"
            .into(),
    };
    let mut named: Option<&str> = None;
    for group in filters {
        let key = group
            .iter()
            .find_map(|(column, filter)| match filter {
                Filter::Compare(CompareOp::Eq, key) if column == "key" => Some(key.as_str()),
                _ => None,
            })
            .ok_or_else(open)?;
        if named.is_some_and(|named| named != key) {
            return Err(Error::Query("Show the items of one key at a time".into()));
        }
        named = Some(key);
    }
    named.map(str::to_owned).ok_or_else(open)
}

/// Whether a name or value passes `filter`: numbers compare as numbers.
fn passes(bytes: Option<&[u8]>, filter: &Filter) -> bool {
    let Some(bytes) = bytes else {
        return matches!(filter, Filter::IsNull);
    };
    let text = String::from_utf8_lossy(bytes);
    if let Some(n) = number(bytes) {
        match filter {
            Filter::Compare(op, other) => {
                if let Some(other) = number(other.as_bytes()) {
                    return compares(n.total_cmp(&other), *op);
                }
            }
            Filter::Between(low, high) => {
                if let (Some(low), Some(high)) = (number(low.as_bytes()), number(high.as_bytes())) {
                    return n >= low && n <= high;
                }
            }
            _ => {}
        }
    }
    text_passes(&text, filter)
}

fn known(column: &str) -> bool {
    matches!(column, "key" | "item" | "value")
}

/// Ties (and no sort at all) keep the key's own order, so pages are stable.
fn sort(items: &mut [Item], sort: &[(String, Direction)]) -> Result<()> {
    if !sort.iter().all(|(column, _)| known(column)) {
        return Err(Error::Query("Sort items by item or value".into()));
    }
    if sort.is_empty() {
        return Ok(());
    }
    items.sort_by(|a, b| {
        sort.iter()
            .map(|(column, direction)| {
                let order = match column.as_str() {
                    "item" => order(Some(&a.name), Some(&b.name)),
                    "value" => order(a.value.as_deref(), b.value.as_deref()),
                    _ => Ordering::Equal,
                };
                match direction {
                    Direction::Ascending => order,
                    Direction::Descending => order.reverse(),
                }
            })
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    });
    Ok(())
}

/// Numbers first and by value, then anything else by its bytes; no value last.
fn order(a: Option<&[u8]>, b: Option<&[u8]>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => match (number(a), number(b)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => a.cmp(b),
        },
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/**
 * Bytes that spell a finite number (a list index, a score): `inf` and
 * `NaN` are words here.
 */
fn number(bytes: &[u8]) -> Option<f64> {
    std::str::from_utf8(bytes)
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

fn read(conn: &mut Connection, key: &str) -> Result<(Vec<Item>, bool)> {
    let last = isize::try_from(ITEM_CAP).unwrap_or(isize::MAX);
    let mut items: Vec<Raw> = match Kind::of(conn, key)? {
        Kind::Hash => scanned(conn, key, Shape::Fields)?,
        Kind::Set => scanned(conn, key, Shape::Members)?,
        Kind::List => cmd("LRANGE")
            .arg(key)
            .arg(0)
            .arg(last)
            .query::<Vec<Vec<u8>>>(conn)
            .map_err(redis_error)?
            .into_iter()
            .enumerate()
            .map(|(index, item)| (index.to_string().into_bytes(), Some(item)))
            .collect(),
        Kind::Zset => members(
            cmd("ZRANGE")
                .arg(key)
                .arg(0)
                .arg(last)
                .arg("WITHSCORES")
                .query(conn)
                .map_err(redis_error)?,
        ),
        Kind::Stream => entries(
            cmd("XRANGE")
                .arg(key)
                .arg("-")
                .arg("+")
                .arg("COUNT")
                .arg(ITEM_CAP + 1)
                .query(conn)
                .map_err(redis_error)?,
        ),
    };
    let capped = items.len() > ITEM_CAP;
    items.truncate(ITEM_CAP);
    Ok((
        items
            .into_iter()
            .map(|(name, value)| Item { name, value })
            .collect(),
        capped,
    ))
}

#[derive(Clone, Copy)]
enum Shape {
    Fields,
    Members,
}

/**
 * By name (they come in no order of their own), up to one more than [`ITEM_CAP`]
 * distinct ones (the scan may repeat a few).
 */
fn scanned(conn: &mut Connection, key: &str, shape: Shape) -> Result<Vec<Raw>> {
    let command = match shape {
        Shape::Fields => "HSCAN",
        Shape::Members => "SSCAN",
    };
    let mut items = BTreeMap::new();
    let mut cursor: u64 = 0;
    loop {
        let (next, batch): (u64, Vec<Vec<u8>>) = cmd(command)
            .arg(key)
            .arg(cursor)
            .arg("COUNT")
            .arg(10_000)
            .query(conn)
            .map_err(redis_error)?;
        match shape {
            Shape::Fields => {
                let mut flat = batch.into_iter();
                while let (Some(field), Some(value)) = (flat.next(), flat.next()) {
                    items.insert(field, Some(value));
                }
            }
            Shape::Members => items.extend(batch.into_iter().map(|member| (member, None))),
        }
        cursor = next;
        if cursor == 0 || items.len() > ITEM_CAP {
            return Ok(items.into_iter().collect());
        }
    }
}

/// `[member, score]` pairs on RESP3, flat on RESP2.
fn members(reply: Reply) -> Vec<Raw> {
    let Reply::Array(items) = reply else {
        return Vec::new();
    };
    zset_pairs(items)
        .into_iter()
        .filter_map(|(member, score)| Some((bytes(member)?, Some(bytes(score)?))))
        .collect()
}

fn entries(reply: Reply) -> Vec<Raw> {
    let Reply::Array(entries) = reply else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter_map(|entry| {
            let Reply::Array(entry) = entry else {
                return None;
            };
            let mut entry = entry.into_iter();
            let id = bytes(entry.next()?)?;
            let fields = match entry.next()? {
                Reply::Array(flat) => json(pairs(flat)),
                other => json(other),
            };
            Some((id, Some(fields.to_string().into_bytes())))
        })
        .collect()
}

fn bytes(reply: Reply) -> Option<Vec<u8>> {
    match reply {
        Reply::BulkString(bytes) => Some(bytes),
        Reply::SimpleString(text) => Some(text.into_bytes()),
        Reply::Int(n) => Some(n.to_string().into_bytes()),
        Reply::Double(n) => Some(n.to_string().into_bytes()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
