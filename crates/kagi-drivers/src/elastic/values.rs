//! Answers as rows: a search's hits, its aggregations, `_cat`'s and the SQL endpoints' tables, any other reply one row of its fields.

use std::collections::HashSet;

use kagi_core::{Column, ResultSet, Value};
use serde_json::{Map, Value as Json};

/// `json` as a cell: lists and objects as JSON text, numbers past `i64` as their text.
pub(super) fn cell(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(flag) => Value::Bool(*flag),
        Json::Number(number) => number
            .as_i64()
            .map(Value::Int)
            .or_else(|| {
                number
                    .as_f64()
                    .filter(|_| number.is_f64())
                    .map(Value::Float)
            })
            .unwrap_or_else(|| Value::Text(number.to_string())),
        Json::String(text) => Value::Text(text.clone()),
        other => Value::Text(other.to_string()),
    }
}

/// A key holding the dots itself comes first, as a document may be written so; a list of objects gives the list of what its objects hold.
fn lookup(source: &Map<String, Json>, path: &str) -> Option<Json> {
    if let Some(value) = source.get(path) {
        return Some(value.clone());
    }
    let (head, rest) = path.split_once('.')?;
    match source.get(head)? {
        Json::Object(inner) => lookup(inner, rest),
        Json::Array(items) => {
            let found: Vec<Json> = items
                .iter()
                .filter_map(Json::as_object)
                .filter_map(|item| lookup(item, rest))
                .collect();
            (!found.is_empty()).then_some(Json::Array(found))
        }
        _ => None,
    }
}

fn source_of(hit: &Json) -> Option<&Map<String, Json>> {
    hit.get("_source").and_then(Json::as_object)
}

fn covered(key: &str, known: &[Column]) -> bool {
    known.iter().any(|column| {
        column
            .name
            .strip_prefix(key)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    })
}

fn hit_columns(hits: &[Json]) -> Vec<Column> {
    let meta = |name: &str| Column {
        name: name.to_owned(),
        data_type: None,
    };
    let mut columns = vec![meta("_id")];
    let first = hits.first().and_then(|hit| hit.get("_index"));
    if hits.iter().any(|hit| hit.get("_index") != first) {
        columns.push(meta("_index"));
    }
    if hits
        .iter()
        .any(|hit| hit.get("_score").is_some_and(|score| !score.is_null()))
    {
        columns.push(meta("_score"));
    }
    columns
}

fn document(hit: &Json) -> String {
    let mut document = Map::new();
    if let Some(id) = hit.get("_id") {
        document.insert("_id".to_owned(), id.clone());
    }
    if let Some(source) = source_of(hit) {
        document.extend(source.clone());
    }
    Json::Object(document).to_string()
}

/// `hits` as rows: the `known` columns (a table's, kept even with no hits), or its own for a typed search, then any other top-level field.
pub(super) fn hits_result(hits: &[Json], known: Vec<Column>, truncated: bool) -> ResultSet {
    let mut columns = if known.is_empty() {
        hit_columns(hits)
    } else {
        known
    };
    let mut seen = HashSet::new();
    let keys: Vec<&String> = hits
        .iter()
        .filter_map(source_of)
        .flat_map(|source| source.keys())
        .filter(|key| seen.insert(key.as_str()))
        .collect();
    for key in keys {
        if !covered(key, &columns) {
            columns.push(Column {
                name: key.clone(),
                data_type: None,
            });
        }
    }
    let rows = hits
        .iter()
        .map(|hit| {
            columns
                .iter()
                .map(|column| {
                    let meta = matches!(column.name.as_str(), "_id" | "_index" | "_score");
                    let found = if meta {
                        hit.get(&column.name).cloned()
                    } else {
                        source_of(hit).and_then(|source| lookup(source, &column.name))
                    };
                    found.as_ref().map_or(Value::Null, cell)
                })
                .collect()
        })
        .collect();
    ResultSet {
        columns,
        rows,
        truncated,
        documents: Some(hits.iter().map(document).collect()),
        ..ResultSet::default()
    }
}

fn named(names: impl IntoIterator<Item = String>) -> Vec<Column> {
    names
        .into_iter()
        .map(|name| Column {
            name,
            data_type: None,
        })
        .collect()
}

fn metric(aggregation: &Json) -> Value {
    cell(aggregation.get("value").unwrap_or(aggregation))
}

/// The first with buckets a row each, its metrics beside them; with none, the metrics as one row.
fn aggregations_result(aggregations: &Map<String, Json>) -> ResultSet {
    let buckets = aggregations
        .values()
        .find_map(|aggregation| aggregation.get("buckets")?.as_array());
    let Some(buckets) = buckets else {
        return ResultSet {
            columns: named(aggregations.keys().cloned()),
            rows: vec![aggregations.values().map(metric).collect()],
            ..ResultSet::default()
        };
    };
    let mut metrics: Vec<String> = Vec::new();
    for key in buckets
        .iter()
        .filter_map(Json::as_object)
        .flat_map(|bucket| bucket.keys())
    {
        if !matches!(key.as_str(), "key" | "key_as_string" | "doc_count") && !metrics.contains(key)
        {
            metrics.push(key.clone());
        }
    }
    let rows = buckets
        .iter()
        .map(|bucket| {
            let key = bucket.get("key_as_string").or_else(|| bucket.get("key"));
            let mut row = vec![
                key.map_or(Value::Null, cell),
                bucket.get("doc_count").map_or(Value::Null, cell),
            ];
            row.extend(
                metrics
                    .iter()
                    .map(|name| bucket.get(name).map_or(Value::Null, metric)),
            );
            row
        })
        .collect();
    let mut names = vec!["key".to_owned(), "doc_count".to_owned()];
    names.extend(metrics);
    ResultSet {
        columns: named(names),
        rows,
        ..ResultSet::default()
    }
}

fn objects_result(objects: &[Json]) -> ResultSet {
    let mut names: Vec<String> = Vec::new();
    for key in objects
        .iter()
        .filter_map(Json::as_object)
        .flat_map(|object| object.keys())
    {
        if !names.contains(key) {
            names.push(key.clone());
        }
    }
    let rows = objects
        .iter()
        .map(|object| {
            names
                .iter()
                .map(|name| object.get(name).map_or(Value::Null, cell))
                .collect()
        })
        .collect();
    ResultSet {
        columns: named(names),
        rows,
        ..ResultSet::default()
    }
}

/// Elasticsearch's `columns` with `rows` or, ES|QL's, `values`; `OpenSearch`'s `schema` with `datarows`.
fn table_result(reply: &Map<String, Json>) -> Option<ResultSet> {
    let columns = reply
        .get("columns")
        .or_else(|| reply.get("schema"))?
        .as_array()?;
    let rows = ["rows", "values", "datarows"]
        .iter()
        .find_map(|key| reply.get(*key))?
        .as_array()?;
    let text = |column: &Json, key: &str| column.get(key).and_then(Json::as_str).map(str::to_owned);
    Some(ResultSet {
        columns: columns
            .iter()
            .map(|column| Column {
                name: text(column, "name").unwrap_or_default(),
                data_type: text(column, "type"),
            })
            .collect(),
        rows: rows
            .iter()
            .filter_map(Json::as_array)
            .map(|row| row.iter().map(cell).collect())
            .collect(),
        ..ResultSet::default()
    })
}

/// What a typed request answered, as rows.
pub(super) fn reply_result(reply: &Json) -> ResultSet {
    let object = match reply {
        Json::Array(items) => return objects_result(items),
        Json::Object(object) => object,
        other => {
            return ResultSet {
                columns: named(["reply".to_owned()]),
                rows: vec![vec![cell(other)]],
                ..ResultSet::default()
            };
        }
    };
    let hits = reply.pointer("/hits/hits").and_then(Json::as_array);
    if let Some(aggregations) = object.get("aggregations").and_then(Json::as_object) {
        return ResultSet {
            hits_left_out: hits
                .map(|hits| hits.len() as u64)
                .filter(|left_out| *left_out > 0),
            ..aggregations_result(aggregations)
        };
    }
    if let Some(hits) = hits {
        return hits_result(hits, Vec::new(), false);
    }
    if let Some(table) = table_result(object) {
        return table;
    }
    ResultSet {
        columns: named(object.keys().cloned()),
        rows: vec![object.values().map(cell).collect()],
        ..ResultSet::default()
    }
}

/// `result` cut to `limit` rows, saying so.
pub(super) fn limited(mut result: ResultSet, limit: Option<usize>) -> ResultSet {
    if let Some(limit) = limit.filter(|limit| result.rows.len() > *limit) {
        result.rows.truncate(limit);
        if let Some(documents) = &mut result.documents {
            documents.truncate(limit);
        }
        result.truncated = true;
    }
    result
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn names(result: &ResultSet) -> Vec<&str> {
        result.columns.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn values_become_cells() {
        assert_eq!(cell(&json!(null)), Value::Null);
        assert_eq!(cell(&json!(true)), Value::Bool(true));
        assert_eq!(cell(&json!(7)), Value::Int(7));
        assert_eq!(cell(&json!(1.5)), Value::Float(1.5));
        assert_eq!(cell(&json!("é")), Value::Text("é".into()));
        assert_eq!(cell(&json!([1, 2])), Value::Text("[1,2]".into()));
        assert_eq!(
            cell(&json!(u64::MAX)),
            Value::Text("18446744073709551615".into())
        );
    }

    #[test]
    fn a_path_reads_through_objects_lists_and_dotted_keys() {
        let source = json!({
            "a": {"b": {"c": 1}},
            "x.y": 2,
            "lines": [{"sku": "p"}, {"qty": 1}, {"sku": "q"}],
        });
        let source = source.as_object().unwrap();
        assert_eq!(lookup(source, "a.b.c"), Some(json!(1)));
        assert_eq!(lookup(source, "x.y"), Some(json!(2)));
        assert_eq!(lookup(source, "lines.sku"), Some(json!(["p", "q"])));
        assert_eq!(lookup(source, "a.nope"), None);
        assert_eq!(lookup(source, "lines.nope"), None);
    }

    #[test]
    fn a_page_keeps_its_columns_and_adds_fields_the_mapping_lacks() {
        let hits = [json!({"_index": "o", "_id": "1", "_source": {
            "address": {"city": "Bandung"}, "extra": 1,
        }})];
        let known = named([
            "_id".to_owned(),
            "address.city".to_owned(),
            "gone".to_owned(),
        ]);
        let result = hits_result(&hits, known, true);
        assert_eq!(names(&result), ["_id", "address.city", "gone", "extra"]);
        assert_eq!(
            result.rows[0],
            [
                Value::Text("1".into()),
                Value::Text("Bandung".into()),
                Value::Null,
                Value::Int(1),
            ]
        );
        assert!(result.truncated);
        assert_eq!(
            result.documents.unwrap()[0],
            r#"{"_id":"1","address":{"city":"Bandung"},"extra":1}"#
        );
    }

    #[test]
    fn a_typed_search_shows_scores_and_indices_when_they_tell() {
        let reply = json!({"hits": {"hits": [
            {"_index": "a", "_id": "1", "_score": 1.5, "_source": {"n": 1}},
            {"_index": "b", "_id": "2", "_score": 0.5, "_source": {"n": 2}},
        ]}});
        let result = reply_result(&reply);
        assert_eq!(names(&result), ["_id", "_index", "_score", "n"]);
        let reply = json!({"hits": {"hits": [
            {"_index": "a", "_id": "1", "_score": null, "_source": {"n": 1}},
        ]}});
        assert_eq!(names(&reply_result(&reply)), ["_id", "n"]);
    }

    #[test]
    fn buckets_are_rows_with_their_metrics() {
        let reply = json!({"hits": {"hits": []}, "aggregations": {"by": {"buckets": [
            {"key": "paid", "doc_count": 2, "sum": {"value": 3.5}},
            {"key": 1, "key_as_string": "2026-01-01", "doc_count": 1},
        ]}}});
        let result = reply_result(&reply);
        assert_eq!(names(&result), ["key", "doc_count", "sum"]);
        assert_eq!(
            result.rows,
            [
                vec![Value::Text("paid".into()), Value::Int(2), Value::Float(3.5)],
                vec![Value::Text("2026-01-01".into()), Value::Int(1), Value::Null],
            ]
        );
    }

    #[test]
    fn hits_left_out_for_aggregations_are_counted() {
        let reply = json!({"hits": {"hits": [{"_id": "1"}, {"_id": "2"}]},
            "aggregations": {"total": {"value": 9}}});
        assert_eq!(reply_result(&reply).hits_left_out, Some(2));
    }

    #[test]
    fn metrics_alone_are_one_row() {
        let reply = json!({"aggregations": {"total": {"value": 9}, "avg": {"value": 3}}});
        let result = reply_result(&reply);
        assert_eq!(names(&result), ["total", "avg"]);
        assert_eq!(result.rows, [vec![Value::Int(9), Value::Int(3)]]);
    }

    #[test]
    fn a_list_of_objects_is_a_table() {
        let reply = json!([{"index": "a", "docs": "1"}, {"index": "b", "health": "green"}]);
        let result = reply_result(&reply);
        assert_eq!(names(&result), ["index", "docs", "health"]);
        assert_eq!(result.rows[1][1], Value::Null);
    }

    #[test]
    fn sql_endpoints_are_tables() {
        let elastic = json!({"columns": [{"name": "n", "type": "long"}], "rows": [[1], [2]]});
        let result = reply_result(&elastic);
        assert_eq!(result.columns[0].data_type.as_deref(), Some("long"));
        assert_eq!(result.rows.len(), 2);
        let esql = json!({"columns": [{"name": "n", "type": "long"}], "values": [[1]]});
        assert_eq!(reply_result(&esql).rows.len(), 1);
        let open = json!({"schema": [{"name": "n", "type": "long"}], "datarows": [[1]]});
        assert_eq!(reply_result(&open).rows.len(), 1);
    }

    #[test]
    fn any_other_reply_is_a_row_of_its_fields() {
        let result = reply_result(&json!({"acknowledged": true, "shards": {"total": 1}}));
        assert_eq!(names(&result), ["acknowledged", "shards"]);
        assert_eq!(result.rows[0][0], Value::Bool(true));
        assert_eq!(result.rows[0][1], Value::Text(r#"{"total":1}"#.into()));
    }

    #[test]
    fn the_row_limit_cuts_and_says_so() {
        let hits = [
            json!({"_id": "1", "_source": {}}),
            json!({"_id": "2", "_source": {}}),
        ];
        let result = limited(hits_result(&hits, Vec::new(), false), Some(1));
        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.documents.as_ref().map(Vec::len), Some(1));
        assert!(result.truncated);
        let result = limited(hits_result(&hits, Vec::new(), false), Some(2));
        assert!(!result.truncated);
    }
}
