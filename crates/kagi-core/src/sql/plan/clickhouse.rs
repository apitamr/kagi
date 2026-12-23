/*!
 * ClickHouse's `EXPLAIN json = 1, description = 1, indexes = 1`: a list holding one `Plan` of
 * nested steps, a table read's with the `Indexes` it used. No costs or row estimates.
 */

use serde_json::Value;

use super::{PlanStep, count, detail, text, unreadable};
use crate::{Result, ResultSet, Value as Cell};

/// The answer's JSON, which ClickHouse may give over several rows.
pub(super) fn json(result: &ResultSet) -> Result<Value> {
    let joined: String = result
        .rows
        .iter()
        .filter_map(|row| match row.first() {
            Some(Cell::Text(line)) => Some(line.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_str(&joined).map_err(|_| unreadable())
}

pub(super) fn read(json: &Value) -> Vec<PlanStep> {
    let roots = match json {
        Value::Array(roots) => roots.iter().collect(),
        other => vec![other],
    };
    roots
        .into_iter()
        .filter_map(|root| step(root.get("Plan")?))
        .collect()
}

fn step(node: &Value) -> Option<PlanStep> {
    let label = text(node.get("Node Type")?);
    let mut parts: Vec<String> = node.get("Description").map(text).into_iter().collect();
    if let Some(Value::Array(indexes)) = node.get("Indexes") {
        parts.extend(indexes.iter().map(index));
    }
    Some(PlanStep {
        label,
        detail: detail(parts),
        children: match node.get("Plans") {
            Some(Value::Array(children)) => children.iter().filter_map(step).collect(),
            _ => Vec::new(),
        },
        ..PlanStep::default()
    })
}

/// An index a read used: `PrimaryKey (id): 2/10 granules`.
fn index(index: &Value) -> String {
    let kind = index.get("Type").map_or_default(text);
    let keys = match index.get("Keys") {
        Some(keys) => format!(" ({})", text(keys)),
        None => String::new(),
    };
    let granules = match (
        count(index.get("Selected Granules")),
        count(index.get("Initial Granules")),
    ) {
        (Some(kept), Some(of)) => format!(": {kept}/{of} granules"),
        _ => String::new(),
    };
    format!("{kind}{keys}{granules}")
}
