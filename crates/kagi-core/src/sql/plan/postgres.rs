//! PostgreSQL's `EXPLAIN (FORMAT JSON)`: each node with its children under `Plans`.

use serde_json::{Map, Value};

use super::{PlanStep, count, detail, number, text};

const DETAIL: [&str; 11] = [
    "Join Type",
    "Strategy",
    "Hash Cond",
    "Merge Cond",
    "Index Cond",
    "Recheck Cond",
    "Join Filter",
    "Filter",
    "Sort Key",
    "Group Key",
    "Subplan Name",
];

pub(super) fn read(json: &Value) -> Vec<PlanStep> {
    let Value::Array(statements) = json else {
        return Vec::new();
    };
    statements
        .iter()
        .filter_map(|statement| match statement.get("Plan")? {
            Value::Object(plan) => Some(step(plan)),
            _ => None,
        })
        .collect()
}

fn step(node: &Map<String, Value>) -> PlanStep {
    let get = |key: &str| node.get(key);
    let mut label = get("Node Type").map_or_else(|| "Step".into(), text);
    if let Some(relation) = get("Relation Name").map(text) {
        label.push_str(" on ");
        label.push_str(&relation);
        if let Some(alias) = get("Alias").map(text).filter(|alias| *alias != relation) {
            label.push(' ');
            label.push_str(&alias);
        }
    } else if let Some(name) = ["CTE Name", "Function Name"]
        .iter()
        .find_map(|key| get(key).map(text))
    {
        label.push_str(" on ");
        label.push_str(&name);
    }
    if let Some(index) = get("Index Name").map(text) {
        label.push_str(" using ");
        label.push_str(&index);
    }
    // A plan that ran (ANALYZE): rows and time per loop, times the loops.
    let loops = number(get("Actual Loops")).unwrap_or(1.0);
    let rows = number(get("Actual Rows"))
        .map(|rows| (rows * loops).round() as u64)
        .or_else(|| count(get("Plan Rows")));
    PlanStep {
        label,
        detail: detail(
            DETAIL
                .iter()
                .filter_map(|key| get(key).map(|value| format!("{key}: {}", text(value))))
                .collect(),
        ),
        cost: number(get("Total Cost")),
        rows,
        time: number(get("Actual Total Time")).map(|time| time * loops),
        children: match get("Plans") {
            Some(Value::Array(plans)) => plans
                .iter()
                .filter_map(|plan| match plan {
                    Value::Object(plan) => Some(step(plan)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
    }
}
