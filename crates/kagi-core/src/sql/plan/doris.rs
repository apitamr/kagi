/*!
 * Apache Doris's `EXPLAIN SHAPE PLAN`: a step a row, each child two dashes further in
 * (`hashJoin[INNER_JOIN] hashCondition=((o.id = i.order_id))`). It has no estimates.
 */

use crate::{ResultSet, Value};

use super::PlanStep;

pub(super) fn read(result: &ResultSet) -> Vec<PlanStep> {
    let mut open: Vec<(usize, PlanStep)> = Vec::new();
    let mut top = Vec::new();
    let lines = result.rows.iter().filter_map(|row| match row.first() {
        Some(Value::Text(text)) => Some(text.as_str()),
        _ => None,
    });
    for line in lines {
        let step = line.trim_start_matches('-').trim();
        if step.is_empty() {
            continue;
        }
        let depth = line.len() - line.trim_start_matches('-').len();
        super::close_to(&mut open, &mut top, depth);
        open.push((depth, read_step(step)));
    }
    super::close_to(&mut open, &mut top, 0);
    top
}

/// One line's step: `name[detail] key=value …` or `name(detail)`.
fn read_step(line: &str) -> PlanStep {
    let found = [('[', ']'), ('(', ')')]
        .into_iter()
        .filter_map(|(open, close)| Some((line.find(open)?, open, close)))
        .min_by_key(|(at, _, _)| *at)
        .and_then(|(_, open, close)| super::bracketed(line, open, close));
    let Some((name, detail, tail)) = found else {
        return PlanStep {
            label: line.to_owned(),
            ..PlanStep::default()
        };
    };
    // Conditions left empty (`otherCondition=()`) say nothing.
    let conditions = super::split_top_level(tail, ' ')
        .into_iter()
        .filter(|part| !part.ends_with("=()") && !part.ends_with("=[]"));
    PlanStep {
        label: name.to_owned(),
        detail: super::detail(
            std::iter::once(detail.to_owned())
                .chain(conditions.map(str::to_owned))
                .collect(),
        ),
        ..PlanStep::default()
    }
}
