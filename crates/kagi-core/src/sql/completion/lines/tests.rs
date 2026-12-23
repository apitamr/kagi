use super::*;
use crate::{Namespace, TableDef, TableKind};

fn namespace(name: &str, tables: &[&str]) -> Namespace {
    Namespace {
        name: name.into(),
        tables: tables
            .iter()
            .map(|table| TableDef {
                name: (*table).into(),
                kind: TableKind::Table,
                columns: Vec::new(),
                publish: None,
                caution: None,
            })
            .collect(),
        ..Namespace::default()
    }
}

fn catalog() -> Catalog {
    Catalog {
        namespaces: vec![
            namespace("Overview", &["topics", "groups", "queues"]),
            namespace("Topics", &["orders.v1", "payments"]),
            namespace("Consumer groups", &["billing"]),
            namespace("Queues", &["emails", "jobs"]),
            namespace("Exchanges", &["amq.default", "events"]),
            namespace("Streams", &["ORDERS"]),
            namespace("Key-value", &["config"]),
        ],
        ..Catalog::default()
    }
}

fn labels(grammar: LineGrammar, line: &str) -> Vec<String> {
    complete_line(&catalog(), grammar, line)
        .items
        .into_iter()
        .map(|c| c.label)
        .collect()
}

fn insert(grammar: LineGrammar, line: &str, label: &str) -> String {
    let found = complete_line(&catalog(), grammar, line)
        .items
        .into_iter()
        .find(|c| c.label == label)
        .unwrap_or_else(|| panic!("{label} offered after {line:?}"));
    found.insert_text.unwrap_or(found.label)
}

#[test]
fn the_first_word_is_a_command() {
    let kafka = labels(LineGrammar::Kafka, "");
    assert_eq!(
        kafka,
        ["TOPICS", "GROUPS", "BROKERS", "LAG", "CONSUME", "PRODUCE"]
    );
    assert!(labels(LineGrammar::Redis, "hg").contains(&"HGETALL".into()));
    assert!(labels(LineGrammar::Rabbitmq, "PEEK emails 5\nP").contains(&"PURGE".into()));
}

#[test]
fn arguments_name_what_the_sidebar_lists() {
    assert_eq!(
        labels(LineGrammar::Kafka, "CONSUME "),
        ["orders.v1", "payments"]
    );
    assert_eq!(labels(LineGrammar::Kafka, "lag b"), ["billing"], "any case");
    assert_eq!(labels(LineGrammar::Rabbitmq, "PURGE "), ["emails", "jobs"]);
    assert_eq!(
        labels(LineGrammar::Rabbitmq, "PUBLISH "),
        ["amq.default", "events"]
    );
    assert_eq!(labels(LineGrammar::Nats, "STREAM "), ["ORDERS"]);
    assert_eq!(labels(LineGrammar::Mqtt, "PUBLISH "), Vec::<String>::new());
}

#[test]
fn options_follow_the_first_argument_once_each() {
    let after = labels(LineGrammar::Kafka, "CONSUME payments ");
    assert_eq!(after, ["PARTITION", "FROM", "LIMIT"]);
    let left = labels(LineGrammar::Kafka, "CONSUME payments LIMIT 5 ");
    assert_eq!(left, ["PARTITION", "FROM"]);
    assert_eq!(
        labels(LineGrammar::Kafka, "CONSUME payments LIMIT "),
        Vec::<String>::new(),
        "a value of the user's"
    );
    assert_eq!(
        labels(LineGrammar::Mqtt, "PUBLISH a/b 1 QOS "),
        ["0", "1", "2"]
    );
    let set = labels(LineGrammar::Redis, "SET user:1 Ana ");
    assert!(set.contains(&"EX".into()) && set.contains(&"NX".into()));
}

#[test]
fn two_word_commands_complete_a_word_at_a_time() {
    let first = complete_line(&catalog(), LineGrammar::Nats, "K");
    let kv = first.items.iter().find(|c| c.label == "KV").expect("KV");
    assert!(kv.detail.as_deref().unwrap_or_default().contains("GET"));
    let second = labels(LineGrammar::Nats, "KV ");
    assert!(second.contains(&"GET".into()) && second.contains(&"BUCKETS".into()));
    assert_eq!(labels(LineGrammar::Nats, "kv get "), ["config"]);
    assert!(labels(LineGrammar::Redis, "CONFIG ").contains(&"GET".into()));
}

#[test]
fn a_name_with_dots_is_replaced_whole_from_its_start() {
    let typed = "CONSUME orders.v";
    let offered = complete_line(&catalog(), LineGrammar::Kafka, typed);
    assert_eq!(offered.from, Some("CONSUME ".len()), "the whole token");
    assert_eq!(insert(LineGrammar::Kafka, typed, "orders.v1"), "orders.v1");
    let fresh = complete_line(&catalog(), LineGrammar::Kafka, "CONSUME ");
    assert_eq!(
        fresh.from,
        Some("CONSUME ".len()),
        "an empty token at the cursor"
    );
}
