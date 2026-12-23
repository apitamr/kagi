//! Trino's `EXPLAIN (TYPE LOGICAL, FORMAT JSON)`: a tree of nodes, its inputs under `children`.

use serde_json::Value as Json;

use super::PlanStep;

/// The tree's root, or each fragment's where the answer maps fragments to trees.
pub(super) fn read(plan: &Json) -> Vec<PlanStep> {
    if plan.get("name").is_some() {
        return step(plan).into_iter().collect();
    }
    plan.as_object()
        .into_iter()
        .flat_map(|fragments| fragments.values())
        .filter_map(step)
        .collect()
}

fn step(node: &Json) -> Option<PlanStep> {
    let label = node.get("name")?.as_str()?.to_owned();
    let mut detail: Vec<String> = node
        .get("descriptor")
        .and_then(Json::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let value = value.as_str()?.trim();
            (!value.is_empty()).then(|| format!("{key}: {value}"))
        })
        .collect();
    detail.extend(
        node.get("details")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(|line| Some(line.as_str()?.trim().to_owned()))
            .filter(|line| !line.is_empty()),
    );
    let estimate = node
        .get("estimates")
        .and_then(Json::as_array)
        .and_then(|estimates| estimates.first());
    let number = |key: &str| {
        estimate
            .and_then(|estimate| estimate.get(key))
            .and_then(Json::as_f64)
            .filter(|n| n.is_finite())
    };
    Some(PlanStep {
        label,
        detail: (!detail.is_empty()).then(|| detail.join("\n")),
        cost: number("cpuCost"),
        // Whole rows, from an estimate that is a fraction.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        rows: number("outputRowCount").map(|rows| rows.max(0.).round() as u64),
        time: None,
        children: node
            .get("children")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(step)
            .collect(),
    })
}
