use super::*;
use crate::{ColumnDef, Namespace, TableDef, TableKind};

fn catalog() -> Catalog {
    let index = |name: &str, fields: &[(&str, &str)]| TableDef {
        name: name.into(),
        kind: TableKind::Collection,
        columns: fields
            .iter()
            .map(|(name, kind)| ColumnDef {
                name: (*name).into(),
                data_type: (*kind).into(),
                nullable: true,
                primary_key: false,
            })
            .collect(),
        publish: None,
        caution: None,
    };
    Catalog {
        namespaces: vec![Namespace {
            name: "cluster".into(),
            tables: vec![
                index(
                    "orders",
                    &[
                        ("status", "keyword"),
                        ("total", "double"),
                        ("customer.name", "text"),
                    ],
                ),
                index(
                    "logs-2026.11",
                    &[("message", "text"), ("@timestamp", "date")],
                ),
            ],
            ..Namespace::default()
        }],
        ..Catalog::default()
    }
}

fn labels(before: &str) -> Vec<String> {
    complete_elastic(&catalog(), before)
        .items
        .into_iter()
        .map(|c| c.label)
        .collect()
}

fn has(before: &str, wanted: &[&str]) {
    let offered = labels(before);
    for word in wanted {
        assert!(
            offered.iter().any(|o| o == word),
            "{word} at {before:?}: {offered:?}"
        );
    }
}

#[test]
fn the_request_line_offers_methods_indices_and_endpoints() {
    has("G", &["GET"]);
    has("get /", &["orders", "logs-2026.11", "_search", "_cat"]);
    has("GET /orders/_s", &["_search", "_stats", "_settings"]);
    has("GET _cat/", &["indices", "health"]);
    assert_eq!(labels("GET /orders/_search "), Vec::<String>::new());
    let typed = "GET /logs-2026.11";
    let offered = complete_elastic(&catalog(), typed);
    assert_eq!(offered.from, Some("GET /".len()));
    let logs = offered.items.iter().find(|c| c.label == "logs-2026.11");
    assert_eq!(
        logs.expect("the index").insert_text,
        None,
        "the label as it is"
    );
    let body = "GET /orders/_search\n{\"query\": {\"match\": {\"customer.na";
    let at = complete_elastic(&catalog(), body)
        .from
        .expect("in a string");
    assert_eq!(&body[at..], "customer.na");
}

#[test]
fn a_search_body_offers_its_keys_queries_and_fields() {
    let request = "GET /orders/_search\n";
    has(
        &format!("{request}{{\""),
        &["query", "aggs", "size", "sort"],
    );
    has(
        &format!("{request}{{\"query\": {{\""),
        &["match", "bool", "range", "term"],
    );
    has(
        &format!("{request}{{\"query\": {{\"match\": {{\""),
        &["status", "customer.name"],
    );
    has(
        &format!("{request}{{\"query\": {{\"range\": {{\"total\": {{\""),
        &["gte", "lt"],
    );
    has(
        &format!(
            "{request}{{\"query\": {{\"bool\": {{\"filter\": [{{\"term\": {{\"status\": \"a\"}}}}, {{\""
        ),
        &["exists", "terms"],
    );
    let count = labels("POST orders/_count\n{\"");
    assert_eq!(count, ["query"], "a count takes a query only");
}

#[test]
fn aggregations_sorts_and_values_name_fields() {
    let request = "GET /orders/_search\n";
    has(
        &format!("{request}{{\"aggs\": {{\"by_status\": {{\""),
        &["terms", "avg", "aggs"],
    );
    has(
        &format!("{request}{{\"aggs\": {{\"by_status\": {{\"terms\": {{\""),
        &["field", "size"],
    );
    has(
        &format!("{request}{{\"aggs\": {{\"by_status\": {{\"terms\": {{\"field\": \""),
        &["status", "total"],
    );
    has(&format!("{request}{{\"sort\": [{{\""), &["total"]);
    has(
        &format!("{request}{{\"sort\": [{{\"total\": {{\"order\": \""),
        &["asc", "desc"],
    );
    has(&format!("{request}{{\"_source\": [\""), &["status"]);
    has(
        &format!("{request}{{\"query\": {{\"multi_match\": {{\"type\": \""),
        &["best_fields", "phrase"],
    );
}

#[test]
fn a_pattern_unites_its_indices_fields_and_documents_take_them_as_keys() {
    has(
        "GET /logs-*/_search\n{\"query\": {\"match\": {\"",
        &["message", "@timestamp"],
    );
    has("PUT /orders/_doc/1\n{\"", &["status", "total"]);
    has("POST /orders/_update/1\n{\"doc\": {\"", &["total"]);
    has("POST /orders/_update/1\n{\"", &["doc", "upsert"]);
}

#[test]
fn only_the_last_request_counts() {
    let text = "GET /logs-*/_search\n{\"query\": {\"match_all\": {}}}\n\nGET /orders/_search\n{\"query\": {\"match\": {\"";
    let offered = labels(text);
    assert!(offered.contains(&"status".into()) && !offered.contains(&"message".into()));
    assert!(glob("logs-*", "logs-2026.11") && glob("*.11", "logs-2026.11"));
    assert!(!glob("logs-*", "orders") && glob("orders", "orders") && !glob("order", "orders"));
}
