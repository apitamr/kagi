/*!
 * MySQL's and MariaDB's `EXPLAIN FORMAT=JSON`: a `query_block` whose keys nest the operations.
 * Each object under a key is a step; a list's objects belong to the step holding the list.
 */

use serde_json::{Map, Value};

use super::{PlanStep, capitalize, count, detail, number, text};

pub(super) fn read(json: &Value) -> Vec<PlanStep> {
    match json {
        Value::Object(root) => children(root),
        _ => Vec::new(),
    }
}

/// A nested loop of several tables is a step of its own, its tables under it.
fn children(node: &Map<String, Value>) -> Vec<PlanStep> {
    let mut steps = Vec::new();
    for (key, value) in node {
        match value {
            // Its costs describe the holder; they don't feed it.
            Value::Object(child) if key != "cost_info" => {
                steps.push(step(key, child));
            }
            Value::Array(items) => {
                let inner: Vec<PlanStep> = items
                    .iter()
                    .filter_map(Value::as_object)
                    .flat_map(children)
                    .collect();
                if key == "nested_loop" && inner.len() > 1 {
                    steps.push(PlanStep {
                        label: "Nested loop".into(),
                        // The last table's cost includes the ones before it.
                        cost: inner.last().and_then(|last| last.cost),
                        children: inner,
                        ..PlanStep::default()
                    });
                } else {
                    steps.extend(inner);
                }
            }
            _ => {}
        }
    }
    steps
}

fn step(key: &str, node: &Map<String, Value>) -> PlanStep {
    let get = |name: &str| node.get(name);
    let cost_info = |name: &str| get("cost_info").and_then(|info| info.get(name));
    let (label, parts) = if key == "table" {
        table(node)
    } else {
        let mut label = operation(key);
        if key == "query_block"
            && let Some(id) = get("select_id").map(text)
        {
            label = format!("Query block #{id}");
        }
        let mut parts: Vec<String> = get("sort_key").map(text).into_iter().collect();
        if get("using_filesort").and_then(Value::as_bool) == Some(true) {
            parts.push("filesort".to_owned());
        }
        if get("using_temporary_table").and_then(Value::as_bool) == Some(true) {
            parts.push("temporary table".to_owned());
        }
        if let Some(message) = get("message").map(text) {
            parts.push(message);
        }
        (label, parts)
    };
    PlanStep {
        label,
        detail: detail(parts),
        cost: number(cost_info("prefix_cost"))
            .or_else(|| number(cost_info("query_cost")))
            .or_else(|| number(cost_info("sort_cost")))
            .or_else(|| number(get("cost"))),
        rows: count(get("rows_examined_per_scan")).or_else(|| count(get("rows"))),
        time: number(get("r_total_time_ms")),
        children: children(node),
    }
}

/// A table step's label ("Full scan on orders") and detail.
fn table(node: &Map<String, Value>) -> (String, Vec<String>) {
    let get = |name: &str| node.get(name).map(text);
    let name = get("table_name").unwrap_or_else(|| "table".into());
    let access = get("access_type").unwrap_or_default();
    let verb = match access.as_str() {
        "ALL" => "Full scan on".to_owned(),
        "index" => "Index scan on".to_owned(),
        "range" => "Range scan on".to_owned(),
        "ref" | "ref_or_null" => "Lookup on".to_owned(),
        "eq_ref" => "Unique lookup on".to_owned(),
        "const" | "system" => "Constant row of".to_owned(),
        "fulltext" => "Full-text search on".to_owned(),
        "" => "Table".to_owned(),
        other => format!("{other} on"),
    };
    let mut parts = Vec::new();
    if let Some(key) = get("key") {
        parts.push(format!("key: {key}"));
    }
    if let Some(condition) = get("attached_condition") {
        parts.push(format!("where: {condition}"));
    }
    if node.get("using_index").and_then(Value::as_bool) == Some(true) {
        parts.push("index only".to_owned());
    }
    if let Some(message) = get("message") {
        parts.push(message);
    }
    (format!("{verb} {name}"), parts)
}

fn operation(key: &str) -> String {
    match key {
        "ordering_operation" | "filesort" => "Sort".into(),
        "grouping_operation" => "Group".into(),
        "duplicates_removal" => "Distinct".into(),
        "union_result" => "Union".into(),
        "windowing" => "Window".into(),
        "materialized_from_subquery" => "Materialized subquery".into(),
        "temporary_table" => "Temporary table".into(),
        "read_sorted_file" => "Read sorted".into(),
        "block-nl-join" => "Block nested loop".into(),
        other => capitalize(&other.replace(['_', '-'], " ")),
    }
}
