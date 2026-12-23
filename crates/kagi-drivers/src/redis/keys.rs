/*!
 * The key browser: a table `keys` (key, type, TTL, size, value) a table tab
 * pages through like any other.
 */

use std::{cmp::Ordering, collections::BTreeSet};

use kagi_core::{
    BrowseRequest, ColumnDef, ColumnValue, CompareOp, Direction, Error, Filter, Result, ResultSet,
    RowChange, TableDef, TableKind, Value, stale_row,
};
use redis::{Connection, Pipeline, Value as Reply, cmd, pipe};

use super::{
    command::{cell, json},
    redis_error,
    shared::{
        columns, number_passes, pairs, save_watched, text_of, text_or_bytes, text_passes, watch,
        zset_pairs,
    },
};

/// The key browser's table name.
pub(super) const TABLE: &str = "keys";
const NAME_CAP: usize = 1_000_000;
const DESCRIBED_CAP: usize = 100_000;
const ITEMS_SHOWN: usize = 100;
/// Largest string shown (and editable) in full, in bytes.
const STRING_SHOWN: i64 = 1 << 20;

/// The `keys` table as the catalog lists it.
pub(super) fn table() -> TableDef {
    let column = |name: &str, data_type: &str, nullable: bool| ColumnDef {
        name: name.into(),
        data_type: data_type.into(),
        nullable,
        primary_key: name == "key",
    };
    TableDef {
        name: TABLE.into(),
        kind: TableKind::Table,
        columns: vec![
            column("key", "text", false),
            column("type", "text", false),
            column("ttl", "integer", true),
            column("size", "integer", true),
            column("value", "text", true),
        ],
        publish: None,
        caution: None,
    }
}

struct Key {
    name: Vec<u8>,
    kind: String,
    /// Seconds to live; `None` for no expiry.
    ttl: Option<i64>,
}

impl Key {
    fn named(name: Vec<u8>) -> Self {
        Self {
            name,
            kind: String::new(),
            ttl: None,
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.name).into_owned()
    }
}

/// One page of keys.
pub(super) fn browse(conn: &mut Connection, request: &BrowseRequest) -> Result<ResultSet> {
    let describe = needs_description(request);
    let Matching { mut keys, capped } = matching(conn, request, describe)?;
    sort(&mut keys, &request.sort)?;
    let (page, more) = crate::shared::filter::page(keys, request.offset, request.limit);
    let page = if describe {
        page
    } else {
        described(conn, page.into_iter().map(|key| key.name).collect())?
    };
    let rows = page
        .iter()
        .map(|key| {
            let (size, value) = size_and_value(conn, key)?;
            Ok(vec![
                text_or_bytes(key.name.clone()),
                Value::Text(key.kind.clone()),
                key.ttl.map_or(Value::Null, Value::Int),
                size.map_or(Value::Null, Value::Int),
                value,
            ])
        })
        .collect::<Result<_>>()?;
    Ok(ResultSet {
        hits_left_out: None,
        columns: columns(&table()),
        rows,
        truncated: more,
        rows_affected: None,
        scan_cap: capped.then_some(cap(describe) as u64),
        documents: None,
    })
}

/**
 * How many keys pass the filters, up to the scan's cap, so the pager never
 * goes past the keys a browse can list.
 */
pub(super) fn count(conn: &mut Connection, request: &BrowseRequest) -> Result<u64> {
    let describe = needs_description(request);
    if request.filters.iter().all(Vec::is_empty) {
        let keys: u64 = cmd("DBSIZE").query(conn).map_err(redis_error)?;
        return Ok(keys.min(cap(describe) as u64));
    }
    Ok(matching(conn, request, describe)?.keys.len() as u64)
}

fn needs_description(request: &BrowseRequest) -> bool {
    request
        .filters
        .iter()
        .flatten()
        .map(|(column, _)| column)
        .chain(request.sort.iter().map(|(column, _)| column))
        .any(|column| column != "key")
}

const fn cap(describe: bool) -> usize {
    if describe { DESCRIBED_CAP } else { NAME_CAP }
}

struct Matching {
    keys: Vec<Key>,
    capped: bool,
}

fn matching(conn: &mut Connection, request: &BrowseRequest, describe: bool) -> Result<Matching> {
    let groups: Vec<&Vec<(String, Filter)>> =
        request.filters.iter().filter(|g| !g.is_empty()).collect();
    for (column, _) in groups.iter().flat_map(|g| g.iter()) {
        if !matches!(column.as_str(), "key" | "type" | "ttl") {
            return Err(Error::Query("Filter keys by key, type or TTL".into()));
        }
    }
    // One group of filters can narrow the scan itself.
    let (pattern, kind) = match groups.as_slice() {
        [only] => (scan_pattern(only), scan_type(only)),
        _ => ("*".to_owned(), None),
    };
    let (names, capped) = scan(conn, &pattern, kind, cap(describe))?;
    let keys = if describe {
        described(conn, names)?
    } else {
        names.into_iter().map(Key::named).collect()
    };
    let keys = keys
        .into_iter()
        .filter(|key| {
            groups.is_empty()
                || groups.iter().any(|group| {
                    group
                        .iter()
                        .all(|(column, filter)| passes(key, column, filter))
                })
        })
        .collect();
    Ok(Matching { keys, capped })
}

fn scan_pattern(group: &[(String, Filter)]) -> String {
    for (column, filter) in group {
        if column != "key" {
            continue;
        }
        match filter {
            Filter::Contains(text) => return format!("*{}*", glob_escape(text)),
            Filter::StartsWith(text) => return format!("{}*", glob_escape(text)),
            Filter::EndsWith(text) => return format!("*{}", glob_escape(text)),
            Filter::Compare(CompareOp::Eq, text) => return glob_escape(text),
            _ => {}
        }
    }
    "*".into()
}

fn scan_type(group: &[(String, Filter)]) -> Option<&str> {
    group.iter().find_map(|(column, filter)| match filter {
        Filter::Compare(CompareOp::Eq, kind) if column == "type" => Some(kind.as_str()),
        _ => None,
    })
}

fn glob_escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

fn scan(
    conn: &mut Connection,
    pattern: &str,
    kind: Option<&str>,
    cap: usize,
) -> Result<(Vec<Vec<u8>>, bool)> {
    // SCAN may return a key twice: only distinct ones count.
    let mut names = BTreeSet::new();
    let mut cursor: u64 = 0;
    loop {
        let mut scan = cmd("SCAN");
        scan.arg(cursor)
            .arg("MATCH")
            .arg(pattern)
            /*
             * Fewer round trips; each call still holds the server only
             * milliseconds.
             */
            .arg("COUNT")
            .arg(10_000);
        if let Some(kind) = kind {
            scan.arg("TYPE").arg(kind);
        }
        let (next, batch): (u64, Vec<Vec<u8>>) = scan.query(conn).map_err(redis_error)?;
        names.extend(batch);
        cursor = next;
        // Past the cap, not at it: exactly `cap` keys is every key.
        if cursor == 0 || names.len() > cap {
            break;
        }
    }
    let capped = names.len() > cap;
    let names = names.into_iter().take(cap).collect();
    Ok((names, capped))
}

fn described(conn: &mut Connection, names: Vec<Vec<u8>>) -> Result<Vec<Key>> {
    let mut keys = Vec::with_capacity(names.len());
    for chunk in names.chunks(1000) {
        let mut asked = pipe();
        for name in chunk {
            asked.cmd("TYPE").arg(name).cmd("TTL").arg(name);
        }
        let answers: Vec<Reply> = asked.query(conn).map_err(redis_error)?;
        for (name, pair) in chunk.iter().zip(answers.chunks(2)) {
            let [kind, ttl] = pair else { continue };
            let Value::Text(kind) = cell(kind.clone()) else {
                continue;
            };
            // Gone between the scan and now.
            if kind == "none" {
                continue;
            }
            let ttl = match ttl {
                Reply::Int(seconds) if *seconds >= 0 => Some(*seconds),
                _ => None,
            };
            keys.push(Key {
                name: name.clone(),
                kind,
                ttl,
            });
        }
    }
    Ok(keys)
}

fn passes(key: &Key, column: &str, filter: &Filter) -> bool {
    match column {
        "ttl" => number_passes(key.ttl, filter),
        "type" => text_passes(&key.kind, filter),
        _ => text_passes(&key.text(), filter),
    }
}

/// By name last, so pages are stable. No TTL sorts after every TTL.
fn sort(keys: &mut [Key], sort: &[(String, Direction)]) -> Result<()> {
    for (column, _) in sort {
        if !matches!(column.as_str(), "key" | "type" | "ttl") {
            return Err(Error::Query("Sort keys by key, type or TTL".into()));
        }
    }
    keys.sort_by(|a, b| {
        sort.iter()
            .map(|(column, direction)| {
                let order = match column.as_str() {
                    "type" => a.kind.cmp(&b.kind),
                    "ttl" => match (a.ttl, b.ttl) {
                        (Some(a), Some(b)) => a.cmp(&b),
                        (Some(_), None) => Ordering::Less,
                        (None, Some(_)) => Ordering::Greater,
                        (None, None) => Ordering::Equal,
                    },
                    _ => a.name.cmp(&b.name),
                };
                match direction {
                    Direction::Ascending => order,
                    Direction::Descending => order.reverse(),
                }
            })
            .find(|order| order.is_ne())
            .unwrap_or_else(|| a.name.cmp(&b.name))
    });
    Ok(())
}

fn size_and_value(conn: &mut Connection, key: &Key) -> Result<(Option<i64>, Value)> {
    let name = key.name.as_slice();
    let last = isize::try_from(ITEMS_SHOWN).unwrap_or(isize::MAX) - 1;
    let size = |conn: &mut Connection, command: &str| -> Result<Option<i64>> {
        cmd(command).arg(name).query(conn).map_err(redis_error)
    };
    let (size, reply): (Option<i64>, Reply) = match key.kind.as_str() {
        "string" => {
            let length = size(conn, "STRLEN")?;
            let value = if length.unwrap_or_default() <= STRING_SHOWN {
                cmd("GET").arg(name).query(conn)
            } else {
                cmd("GETRANGE")
                    .arg(name)
                    .arg(0)
                    .arg(STRING_SHOWN - 1)
                    .query(conn)
            };
            return Ok((length, cell(value.map_err(redis_error)?)));
        }
        "hash" => (
            size(conn, "HLEN")?,
            cmd("HSCAN")
                .arg(name)
                .arg(0)
                .arg("COUNT")
                .arg(ITEMS_SHOWN)
                .query::<(u64, Reply)>(conn)
                .map_err(redis_error)?
                .1,
        ),
        "list" => (
            size(conn, "LLEN")?,
            cmd("LRANGE")
                .arg(name)
                .arg(0)
                .arg(last)
                .query(conn)
                .map_err(redis_error)?,
        ),
        "set" => (
            size(conn, "SCARD")?,
            cmd("SSCAN")
                .arg(name)
                .arg(0)
                .arg("COUNT")
                .arg(ITEMS_SHOWN)
                .query::<(u64, Reply)>(conn)
                .map_err(redis_error)?
                .1,
        ),
        "zset" => (
            size(conn, "ZCARD")?,
            cmd("ZRANGE")
                .arg(name)
                .arg(0)
                .arg(last)
                .arg("WITHSCORES")
                .query(conn)
                .map_err(redis_error)?,
        ),
        "stream" => (
            size(conn, "XLEN")?,
            cmd("XRANGE")
                .arg(name)
                .arg("-")
                .arg("+")
                .arg("COUNT")
                .arg(ITEMS_SHOWN)
                .query(conn)
                .map_err(redis_error)?,
        ),
        // A module's type (JSON, a Bloom filter…): its own commands read it.
        _ => return Ok((None, Value::Null)),
    };
    let value = match (key.kind.as_str(), reply) {
        // RESP2 sends a hash's fields flat: field, value, field, value.
        ("hash", Reply::Array(flat)) => json(pairs(flat)),
        ("zset", Reply::Array(items)) => json(scores(Reply::Map(zset_pairs(items)))),
        (_, reply) => json(reply),
    };
    Ok((size, Value::Text(value.to_string())))
}

/// RESP2 sends a sorted set's scores as text.
fn scores(members: Reply) -> Reply {
    let Reply::Map(pairs) = members else {
        return members;
    };
    Reply::Map(
        pairs
            .into_iter()
            .map(|(member, score)| {
                let number = match &score {
                    Reply::BulkString(text) => std::str::from_utf8(text)
                        .ok()
                        .and_then(|t| t.parse::<f64>().ok()),
                    _ => None,
                };
                (member, number.map_or(score, Reply::Double))
            })
            .collect(),
    )
}

/**
 * Saves `changes` in one `MULTI` under `WATCH`: all of them or, if a watched
 * key changed meanwhile, none.
 */
pub(super) fn apply(conn: &mut Connection, changes: &[RowChange]) -> Result<u64> {
    save_watched(conn, changes.len(), |conn| queue(conn, changes))
}

fn queue(conn: &mut Connection, changes: &[RowChange]) -> Result<Pipeline> {
    let mut watched: Vec<String> = Vec::new();
    let mut queued = pipe();
    queued.atomic();
    for change in changes {
        match change {
            RowChange::Insert { values } => {
                let key = text_of(values, "key")
                    .ok_or_else(|| Error::Query("A new key needs a name".into()))?;
                if let Some(kind) = text_of(values, "type")
                    && kind != "string"
                {
                    return Err(Error::Query(
                        "Only string keys can be added here; use the query tab for others".into(),
                    ));
                }
                watch(conn, &mut watched, &key)?;
                if exists(conn, &key)? {
                    return Err(Error::Query(format!("{key} already exists")));
                }
                queued
                    .cmd("SET")
                    .arg(&key)
                    .arg(text_of(values, "value").unwrap_or_default())
                    .ignore();
                if let Some(ttl) = ttl_of(values)? {
                    queued.cmd("EXPIRE").arg(&key).arg(ttl).ignore();
                }
            }
            RowChange::Update { key, set } => {
                let name = text_of(key, "key").ok_or_else(|| stale_row(0))?;
                watch(conn, &mut watched, &name)?;
                if !exists(conn, &name)? {
                    return Err(stale_row(0));
                }
                let mut renamed = None;
                for column in set {
                    match column.column.as_str() {
                        "value" => {
                            check_string(conn, &name)?;
                            // SET drops the TTL (KEEPTTL is Redis 6+): set it again.
                            let ttl: i64 =
                                cmd("PTTL").arg(&name).query(conn).map_err(redis_error)?;
                            queued
                                .cmd("SET")
                                .arg(&name)
                                .arg(column.value.clone().unwrap_or_default())
                                .ignore();
                            if ttl > 0 {
                                queued.cmd("PEXPIRE").arg(&name).arg(ttl).ignore();
                            }
                        }
                        "ttl" => match ttl_of(std::slice::from_ref(column))? {
                            Some(ttl) => {
                                queued.cmd("EXPIRE").arg(&name).arg(ttl).ignore();
                            }
                            None => {
                                queued.cmd("PERSIST").arg(&name).ignore();
                            }
                        },
                        "key" => {
                            let to = column.value.clone().unwrap_or_default();
                            if to.is_empty() {
                                return Err(Error::Query("A key needs a name".into()));
                            }
                            watch(conn, &mut watched, &to)?;
                            if exists(conn, &to)? {
                                return Err(Error::Query(format!("{to} already exists")));
                            }
                            renamed = Some(to);
                        }
                        other => {
                            return Err(Error::Query(format!("A key's {other} can't be edited")));
                        }
                    }
                }
                // Last, so the edits above reach the key by its old name.
                if let Some(to) = renamed {
                    queued.cmd("RENAME").arg(&name).arg(to).ignore();
                }
            }
            RowChange::Delete { key } => {
                let name = text_of(key, "key").ok_or_else(|| stale_row(0))?;
                watch(conn, &mut watched, &name)?;
                if !exists(conn, &name)? {
                    return Err(stale_row(0));
                }
                queued.cmd("DEL").arg(&name).ignore();
            }
        }
    }
    Ok(queued)
}

fn exists(conn: &mut Connection, key: &str) -> Result<bool> {
    let n: i64 = cmd("EXISTS").arg(key).query(conn).map_err(redis_error)?;
    Ok(n > 0)
}

fn check_string(conn: &mut Connection, key: &str) -> Result<()> {
    let kind: String = cmd("TYPE").arg(key).query(conn).map_err(redis_error)?;
    if kind != "string" {
        return Err(Error::Query(format!(
            "{key} is a {kind}; only strings are edited here, use the query tab"
        )));
    }
    let length: i64 = cmd("STRLEN").arg(key).query(conn).map_err(redis_error)?;
    if length > STRING_SHOWN {
        return Err(Error::Query(format!(
            "{key} is too long to edit here; use the query tab"
        )));
    }
    Ok(())
}

fn ttl_of(values: &[ColumnValue]) -> Result<Option<i64>> {
    match text_of(values, "ttl") {
        None => Ok(None),
        Some(text) if text.trim().is_empty() => Ok(None),
        Some(text) => match text.trim().parse::<i64>() {
            Ok(ttl) if ttl > 0 => Ok(Some(ttl)),
            _ => Err(Error::Query(format!(
                "A TTL is a number of seconds above 0, not {text}"
            ))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str, kind: &str, ttl: Option<i64>) -> Key {
        Key {
            name: name.as_bytes().to_vec(),
            kind: kind.into(),
            ttl,
        }
    }

    #[test]
    fn filters_narrow_the_scan_and_escape_globs() {
        let group = vec![
            ("key".to_owned(), Filter::StartsWith("user:[1]".into())),
            (
                "type".to_owned(),
                Filter::Compare(CompareOp::Eq, "hash".into()),
            ),
        ];
        assert_eq!(scan_pattern(&group), "user:\\[1\\]*");
        assert_eq!(scan_type(&group), Some("hash"));
        assert_eq!(scan_pattern(&[]), "*");
    }

    #[test]
    fn keys_pass_filters_on_name_type_and_ttl() {
        let session = key("Session:42", "string", Some(30));
        assert!(passes(&session, "key", &Filter::Contains("session".into())));
        assert!(passes(
            &session,
            "ttl",
            &Filter::Compare(CompareOp::Lt, "60".into())
        ));
        assert!(!passes(&session, "ttl", &Filter::IsNull));
        let forever = key("config", "hash", None);
        assert!(passes(&forever, "ttl", &Filter::IsNull));
        assert!(!passes(
            &forever,
            "ttl",
            &Filter::Compare(CompareOp::Gt, "0".into())
        ));
        assert!(passes(
            &forever,
            "type",
            &Filter::Compare(CompareOp::Ne, "string".into())
        ));
    }

    #[test]
    fn sorting_puts_no_ttl_last_and_breaks_ties_by_name() {
        let mut keys = vec![
            key("b", "string", None),
            key("a", "string", Some(10)),
            key("c", "string", Some(5)),
        ];
        sort(&mut keys, &[("ttl".into(), Direction::Ascending)]).unwrap();
        let names: Vec<_> = keys.iter().map(Key::text).collect();
        assert_eq!(names, ["c", "a", "b"]);
        assert!(sort(&mut keys, &[("value".into(), Direction::Ascending)]).is_err());
    }

    #[test]
    fn only_type_and_ttl_need_every_key_read() {
        let request =
            |filters: Vec<Vec<(String, Filter)>>, sort: Vec<(String, Direction)>| BrowseRequest {
                namespace: None,
                table: table(),
                sort,
                filters,
                offset: 0,
                limit: 50,
            };
        let filter = |column: &str| (column.to_owned(), Filter::NotNull);
        let on = |column: &str| vec![vec![filter(column)]];
        let by = |column: &str| vec![(column.to_owned(), Direction::Descending)];
        assert!(!needs_description(&request(Vec::new(), Vec::new())));
        assert!(!needs_description(&request(on("key"), by("key"))));
        assert!(needs_description(&request(on("ttl"), Vec::new())));
        assert!(needs_description(&request(
            vec![vec![filter("key")], vec![filter("type")]],
            Vec::new()
        )));
        assert!(needs_description(&request(Vec::new(), by("ttl"))));
        assert_eq!((cap(false), cap(true)), (NAME_CAP, DESCRIBED_CAP));
    }

    /// Against a real server; works in database 15.
    #[test]
    #[ignore = "needs a Redis server: see the module docs"]
    fn a_scan_stops_at_its_cap_and_says_so() {
        let url = std::env::var("KAGI_TEST_REDIS")
            .expect("set KAGI_TEST_REDIS to run the Redis integration tests");
        let mut conn = redis::Client::open(format!("{}/15", url.trim_end_matches('/')))
            .and_then(|client| client.get_connection())
            .unwrap();
        let mut fill = pipe();
        fill.cmd("FLUSHDB").ignore();
        for n in 0..50 {
            fill.cmd("SET").arg(format!("k{n:02}")).arg(n).ignore();
        }
        fill.query::<()>(&mut conn).unwrap();

        let (names, capped) = scan(&mut conn, "*", None, 10).unwrap();
        assert_eq!((names.len(), capped), (10, true));
        assert!(names.is_sorted());
        let (names, capped) = scan(&mut conn, "*", None, 50).unwrap();
        assert_eq!((names.len(), capped), (50, false), "exactly the cap is all");
        let (names, capped) = scan(&mut conn, "*", None, 51).unwrap();
        assert_eq!((names.len(), capped), (50, false));
        let (names, capped) = scan(&mut conn, "k4*", None, 100).unwrap();
        assert_eq!((names.len(), capped), (10, false));
        cmd("FLUSHDB").query::<()>(&mut conn).unwrap();
    }

    #[test]
    fn ttls_must_be_positive_seconds() {
        let ttl = |text: Option<&str>| {
            ttl_of(&[ColumnValue {
                column: "ttl".into(),
                data_type: "integer".into(),
                value: text.map(str::to_owned),
                binary: false,
            }])
        };
        assert_eq!(ttl(Some("60")).unwrap(), Some(60));
        assert_eq!(ttl(None).unwrap(), None);
        assert!(ttl(Some("0")).is_err());
        assert!(ttl(Some("soon")).is_err());
    }
}
