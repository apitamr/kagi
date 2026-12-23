//! Rows held by the driver rather than a database, filtered, sorted and paged as a table tab asks.

use std::cmp::Ordering;

use kagi_core::{BrowseRequest, Column, Direction, Result, ResultSet, TableDef, Value};

use crate::shared::filter::{column_index, passes};

/// The result's columns, typed as `def` says.
pub(crate) fn columns(def: &TableDef) -> Vec<Column> {
    def.columns
        .iter()
        .map(|c| Column {
            name: c.name.clone(),
            data_type: Some(c.data_type.clone()),
        })
        .collect()
}

/**
 * One page of `items` as `request` filters, sorts and pages them; neither filtered nor sorted,
 * only the page's rows are made.
 *
 * # Errors
 * [`kagi_core::Error::Query`] for a column `def` doesn't have.
 */
pub(crate) fn page<T>(
    def: &TableDef,
    items: impl Iterator<Item = T>,
    row: impl Fn(T) -> Vec<Value>,
    request: &BrowseRequest,
) -> Result<ResultSet> {
    let (rows, more) = if is_plain(request) {
        let mut page: Vec<_> = items
            .skip(request.offset)
            .take(request.limit.saturating_add(1))
            .map(row)
            .collect();
        let more = page.len() > request.limit;
        page.truncate(request.limit);
        (page, more)
    } else {
        let mut rows = matching(def, items.map(row), request)?;
        if !request.sort.is_empty() {
            let keys = request
                .sort
                .iter()
                .map(|(name, direction)| Ok((column_index(def, name)?, *direction)))
                .collect::<Result<Vec<_>>>()?;
            let directions: Vec<Direction> = keys.iter().map(|(_, d)| *d).collect();
            rows = crate::shared::filter::sorted(
                rows,
                &directions,
                |row| keys.iter().map(|&(ix, _)| row[ix].clone()).collect(),
                crate::shared::filter::compare,
                |_, _| Ordering::Equal,
            );
        }
        crate::shared::filter::page(rows, request.offset, request.limit)
    };
    Ok(ResultSet {
        columns: columns(def),
        rows,
        truncated: more,
        ..ResultSet::default()
    })
}

/**
 * How many of `items` pass `request`'s filters; no row is made without a filter.
 *
 * # Errors
 * As [`page`]'s.
 */
pub(crate) fn count<T>(
    def: &TableDef,
    items: impl Iterator<Item = T>,
    row: impl Fn(T) -> Vec<Value>,
    request: &BrowseRequest,
) -> Result<u64> {
    if request.filters.iter().all(Vec::is_empty) {
        return Ok(items.count() as u64);
    }
    Ok(matching(def, items.map(row), request)?.len() as u64)
}

/// Whether `request` neither filters nor sorts.
pub(crate) fn is_plain(request: &BrowseRequest) -> bool {
    request.filters.iter().all(Vec::is_empty) && request.sort.is_empty()
}

fn matching(
    def: &TableDef,
    rows: impl Iterator<Item = Vec<Value>>,
    request: &BrowseRequest,
) -> Result<Vec<Vec<Value>>> {
    let groups = request
        .filters
        .iter()
        .filter(|group| !group.is_empty())
        .map(|group| {
            group
                .iter()
                .map(|(name, filter)| Ok((column_index(def, name)?, filter)))
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(rows
        .filter(|row| {
            groups.is_empty()
                || groups.iter().any(|group| {
                    group
                        .iter()
                        .all(|&(ix, filter)| row.get(ix).is_some_and(|v| passes(v, filter)))
                })
        })
        .collect())
}

/// A payload as text when it reads as text (as `Value::bytes_as_text` says), else its bytes.
pub(crate) fn payload(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(text)
            if !text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r')) =>
        {
            Value::Text(text.to_owned())
        }
        _ => Value::Bytes(bytes.to_vec()),
    }
}

/// Header fields as one JSON object, NULL without any; a repeated name keeps its last value.
pub(crate) fn headers(fields: &[(String, String)]) -> Value {
    if fields.is_empty() {
        return Value::Null;
    }
    let object: serde_json::Map<String, serde_json::Value> = fields
        .iter()
        .map(|(key, value)| (key.clone(), value.clone().into()))
        .collect();
    Value::Text(serde_json::Value::Object(object).to_string())
}

/// `at` in this machine's time zone, to the millisecond, as sortable text.
pub(crate) fn when(at: jiff::Timestamp) -> String {
    at.to_zoned(jiff::tz::TimeZone::system())
        .strftime("%Y-%m-%d %H:%M:%S%.3f")
        .to_string()
}

/// `n` as a cell.
pub(crate) fn int(n: u64) -> Value {
    Value::Int(i64::try_from(n).unwrap_or(i64::MAX))
}

/// A result of untyped `columns` and `rows`: a command's answer.
pub(crate) fn result(columns: &[&str], rows: Vec<Vec<Value>>) -> ResultSet {
    ResultSet {
        columns: columns
            .iter()
            .map(|name| Column {
                name: (*name).into(),
                data_type: None,
            })
            .collect(),
        rows,
        ..ResultSet::default()
    }
}

#[cfg(test)]
mod tests {
    use kagi_core::{ColumnDef, CompareOp, Filter, TableKind};

    use super::*;

    fn def() -> TableDef {
        TableDef {
            name: "t".into(),
            kind: TableKind::Table,
            columns: ["n", "s"]
                .iter()
                .map(|name| ColumnDef {
                    name: (*name).into(),
                    data_type: "text".into(),
                    nullable: true,
                    primary_key: false,
                })
                .collect(),
            publish: None,
            caution: None,
        }
    }

    fn rows() -> impl Iterator<Item = Vec<Value>> {
        (1..=5).map(|n| vec![Value::Int(n), Value::Text(format!("row {n}"))])
    }

    fn request() -> BrowseRequest {
        BrowseRequest {
            namespace: None,
            table: def(),
            sort: Vec::new(),
            filters: Vec::new(),
            offset: 1,
            limit: 2,
        }
    }

    #[test]
    fn pages_filter_and_sort() {
        let page1 = page(&def(), rows(), |r| r, &request()).unwrap();
        assert_eq!(page1.rows[0][0], Value::Int(2));
        assert!(page1.truncated);
        let mut sorted = request();
        sorted.offset = 0;
        sorted.sort = vec![("n".into(), Direction::Descending)];
        sorted.filters = vec![vec![(
            "n".into(),
            Filter::Compare(CompareOp::Lt, "4".into()),
        )]];
        let set = page(&def(), rows(), |r| r, &sorted).unwrap();
        assert_eq!(set.rows.len(), 2);
        assert_eq!(set.rows[0][0], Value::Int(3));
        assert_eq!(count(&def(), rows(), |r| r, &sorted).unwrap(), 3);
        sorted.filters = vec![vec![("x".into(), Filter::NotNull)]];
        assert!(page(&def(), rows(), |r| r, &sorted).is_err());
    }

    #[test]
    fn payloads_and_headers_read_as_text_where_they_can() {
        assert_eq!(payload(b"hi"), Value::Text("hi".into()));
        assert_eq!(payload(&[0xFF, 0]), Value::Bytes(vec![0xFF, 0]));
        assert_eq!(payload(b""), Value::Text(String::new()));
        assert_eq!(payload(b"a\tb\n"), Value::Text("a\tb\n".into()));
        assert_eq!(payload(b"a\x01"), Value::Bytes(b"a\x01".to_vec()));
        assert_eq!(
            headers(&[("a".into(), "1".into())]),
            Value::Text("{\"a\":\"1\"}".into())
        );
        assert_eq!(headers(&[]), Value::Null);
    }
}
