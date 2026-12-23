//! `SingleStore`'s `EXPLAIN JSON`: executors, each fed by its `inputs` and `subselects`.

use serde_json::Value;

use super::{PlanStep, capitalize, count, detail, number, text};

pub(super) fn read(json: &Value) -> Vec<PlanStep> {
    executors(json.get("explain"))
}

fn executors(list: Option<&Value>) -> Vec<PlanStep> {
    match list {
        Some(Value::Array(nodes)) => nodes.iter().filter_map(step).collect(),
        _ => Vec::new(),
    }
}

fn step(node: &Value) -> Option<PlanStep> {
    let get = |key: &str| node.get(key);
    let mut label = capitalize(&words(&text(get("executor")?)));
    if let Some(table) = get("table").map(text) {
        label.push_str(" on ");
        if let Some(db) = get("db").map(text) {
            label.push_str(&db);
            label.push('.');
        }
        label.push_str(&table);
    }
    let field = |key: &str, name: &str| get(key).map(|v| format!("{name}: {}", text(v)));
    let parts = [
        field("condition", "condition"),
        field("type", "join"),
        field("groups", "group by"),
        field("order", "order by"),
        field("limit", "limit"),
        field("index", "index"),
        field("shard_key", "shard key"),
        field("partitions", "partitions"),
    ];
    let mut children = executors(get("inputs"));
    children.extend(executors(get("subselects")));
    Some(PlanStep {
        label,
        detail: detail(parts.into_iter().flatten().collect()),
        cost: number(get("est_select_cost")),
        // A scan says what it keeps after filtering; others their output.
        rows: count(get("est_rows")).or_else(|| count(get("est_filtered"))),
        children,
        ..PlanStep::default()
    })
}

fn words(name: &str) -> String {
    let mut out = String::new();
    for (at, c) in name.char_indices() {
        if c.is_uppercase() && at > 0 {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
    }
    out
}
