//! SQLite's `EXPLAIN QUERY PLAN`: rows of id, parent (0 for the top) and the step.

use std::collections::HashSet;

use crate::{ResultSet, Value};

use super::PlanStep;

pub(super) fn read(result: &ResultSet) -> Vec<PlanStep> {
    let rows: Vec<(i64, i64, String)> = result
        .rows
        .iter()
        .filter_map(|row| match row.as_slice() {
            [Value::Int(id), Value::Int(parent), _, Value::Text(detail)] => {
                Some((*id, *parent, detail.clone()))
            }
            _ => None,
        })
        .collect();
    children(&rows, 0, &mut HashSet::new())
}

/// Each row is used once, so a broken answer (a loop, a repeated id) can't grow the tree.
fn children(rows: &[(i64, i64, String)], parent: i64, used: &mut HashSet<usize>) -> Vec<PlanStep> {
    let mut steps = Vec::new();
    for (ix, (id, of, detail)) in rows.iter().enumerate() {
        if *of != parent || !used.insert(ix) {
            continue;
        }
        steps.push(PlanStep {
            label: detail.clone(),
            children: children(rows, *id, used),
            ..PlanStep::default()
        });
    }
    steps
}
