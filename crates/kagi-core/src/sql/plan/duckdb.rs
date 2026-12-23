/*!
 * DuckDB's `EXPLAIN (FORMAT JSON)`: a list of operators, each with its `name`, `children` and
 * `extra_info` (an object of text, or older versions' one string).
 */

use serde_json::Value;

use super::{PlanStep, capitalize, count, detail, text};

pub(super) fn read(json: &Value) -> Vec<PlanStep> {
    match json {
        Value::Array(roots) => roots.iter().filter_map(step).collect(),
        Value::Object(_) => step(json).into_iter().collect(),
        _ => Vec::new(),
    }
}

fn step(node: &Value) -> Option<PlanStep> {
    let name = text(node.get("name")?).trim().replace('_', " ");
    let info = node.get("extra_info");
    let field = |key: &str| info.and_then(|info| info.get(key));
    let mut label = capitalize(&name.to_lowercase());
    if let Some(table) = field("Table").map(text) {
        label.push_str(" on ");
        label.push_str(&table);
    }
    let parts = match info {
        Some(Value::Object(fields)) => fields
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "Table" | "Type" | "Estimated Cardinality"))
            .map(|(key, value)| format!("{key}: {}", text(value)))
            .collect(),
        Some(Value::String(info)) => vec![info.trim().replace('\n', " ")],
        _ => Vec::new(),
    };
    Some(PlanStep {
        label,
        detail: detail(parts),
        rows: count(field("Estimated Cardinality")).or_else(|| count(node.get("cardinality"))),
        time: node
            .get("timing")
            .and_then(Value::as_f64)
            .map(|seconds| seconds * 1000.0),
        children: match node.get("children") {
            Some(Value::Array(children)) => children.iter().filter_map(step).collect(),
            _ => Vec::new(),
        },
        ..PlanStep::default()
    })
}
