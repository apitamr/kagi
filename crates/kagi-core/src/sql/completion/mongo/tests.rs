use super::*;
use crate::{ColumnDef, Namespace, TableDef};

fn catalog() -> Catalog {
    let collection = |name: &str, fields: &[&str]| TableDef {
        name: name.into(),
        kind: TableKind::Collection,
        columns: fields
            .iter()
            .map(|field| ColumnDef {
                name: (*field).into(),
                data_type: "string".into(),
                nullable: true,
                primary_key: *field == "_id",
            })
            .collect(),
        publish: None,
        caution: None,
    };
    Catalog {
        namespaces: vec![Namespace {
            name: "shop".into(),
            tables: vec![
                collection("users", &["_id", "name", "age"]),
                collection("orders", &["_id", "total", "user_id"]),
            ],
            ..Namespace::default()
        }],
        ..Catalog::default()
    }
}

fn labels(before: &str) -> Vec<String> {
    complete_mongo(&catalog(), before)
        .items
        .into_iter()
        .map(|c| c.label)
        .collect()
}

fn none() -> Vec<String> {
    Vec::new()
}

fn insert(before: &str, label: &str) -> String {
    let found = complete_mongo(&catalog(), before)
        .items
        .into_iter()
        .find(|c| c.label == label)
        .unwrap_or_else(|| panic!("{label} offered at {before:?}"));
    found.insert_text.unwrap_or(found.label)
}

#[test]
fn the_first_key_is_a_command_and_later_ones_its_options() {
    let first = labels(r#"{"fi"#);
    assert!(first.contains(&"find".into()) && first.contains(&"dropDatabase".into()));
    let options = labels(r#"{"find": "users", "#);
    assert!(options.contains(&"filter".into()) && options.contains(&"limit".into()));
    assert!(!options.contains(&"find".into()), "not a second command");
    assert!(labels(r#"{"delete": "users", "de"#).contains(&"deletes".into()));
}

#[test]
fn a_commands_value_is_a_collection() {
    assert_eq!(labels(r#"{"find": "u"#), ["users", "orders"]);
    assert_eq!(labels(r#"{"drop": ""#), ["users", "orders"]);
    assert_eq!(labels(r#"{"create": ""#), none(), "a new name");
    assert_eq!(labels(r#"{"find": "users", "limit": "#), none());
}

#[test]
fn a_filter_offers_the_collections_fields_then_operators() {
    let filter = labels(r#"{"find": "users", "filter": {"#);
    assert!(filter.contains(&"name".into()) && filter.contains(&"$or".into()));
    assert!(!filter.contains(&"total".into()), "users' own fields");
    let condition = labels(r#"{"find": "users", "filter": {"age": {"$"#);
    assert!(condition.contains(&"$gt".into()) && condition.contains(&"$in".into()));
    let after = labels(r#"{"find": "users", "filter": {"age": {"$gt": 3}, "#);
    assert!(
        after.contains(&"name".into()),
        "the next key is a field again"
    );
    let either = labels(r#"{"find": "users", "filter": {"$or": [{"age": 1}, {"#);
    assert!(
        either.contains(&"name".into()),
        "an $or's elements are filters"
    );
    let nested = labels(r#"{"find": "orders", "projection": {"#);
    assert!(nested.contains(&"total".into()));
}

#[test]
fn pipelines_offer_stages_and_their_insides() {
    let stage = labels(r#"{"aggregate": "orders", "pipeline": [{"$"#);
    assert!(stage.contains(&"$match".into()) && stage.contains(&"$group".into()));
    let next = labels(r#"{"aggregate": "orders", "pipeline": [{"$match": {}}, {"#);
    assert!(next.contains(&"$sort".into()));
    let matched = labels(r#"{"aggregate": "orders", "pipeline": [{"$match": {"#);
    assert!(matched.contains(&"total".into()));
    let group =
        labels(r#"{"aggregate": "orders", "pipeline": [{"$group": {"_id": "$user_id", "sum": {"#);
    assert!(group.contains(&"$sum".into()));
    let lookup = labels(r#"{"aggregate": "orders", "pipeline": [{"$lookup": {"from": ""#);
    assert_eq!(lookup, ["users", "orders"]);
}

#[test]
fn updates_deletes_and_indexes_offer_their_parts() {
    let update = labels(r#"{"update": "users", "updates": [{"#);
    assert!(update.contains(&"q".into()) && update.contains(&"upsert".into()));
    let change = labels(r#"{"update": "users", "updates": [{"q": {}, "u": {"$"#);
    assert!(change.contains(&"$set".into()));
    let set = labels(r#"{"update": "users", "updates": [{"q": {}, "u": {"$set": {"#);
    assert!(set.contains(&"age".into()));
    let delete = labels(r#"{"delete": "users", "deletes": [{"q": {"#);
    assert!(delete.contains(&"name".into()));
    let index = labels(r#"{"createIndexes": "users", "indexes": [{"key": {"#);
    assert!(index.contains(&"age".into()));
}

#[test]
fn what_is_inserted_fits_the_quotes_and_dollar_typed() {
    assert_eq!(
        insert(r#"{"fi"#, "find"),
        "find",
        "inside the opened quotes"
    );
    assert_eq!(
        insert("{fi", "find"),
        "\"find\"",
        "quoted where none was opened"
    );
    let typed = r#"{"find": "users", "filter": {"age": {"$g"#;
    assert_eq!(insert(typed, "$gt"), "$gt");
    let at = complete_mongo(&catalog(), typed).from.expect("in a string");
    assert_eq!(&typed[at..], "$g");
    assert_eq!(
        insert(r#"{"find": "users", "filter": {"age": {""#, "$gt"),
        "$gt"
    );
}

#[test]
fn strings_with_braces_and_escapes_dont_confuse_it() {
    let after = labels(r#"{"find": "users", "filter": {"name": "a {\"quoted\" [brace"}, "#);
    assert!(after.contains(&"limit".into()), "{after:?}");
    assert_eq!(labels(""), none());
    assert_eq!(labels("not json"), none());
    assert_eq!(labels(r#"{"find": "users"}"#), none(), "closed");
}
