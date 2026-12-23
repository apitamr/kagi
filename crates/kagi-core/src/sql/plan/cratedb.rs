/*!
 * `CrateDB`'s `EXPLAIN`: one text cell holding a tree, a step a line
 * (`Collect[doc.users | [id, name] | (id > 1)] (rows=10)`), each child two columns further right.
 */

use crate::{ResultSet, Value};

use super::PlanStep;

/// Characters that draw the tree before a step's name.
const TREE: [char; 4] = [' ', '\u{2502}', '\u{251c}', '\u{2514}'];

pub(super) fn read(result: &ResultSet) -> Vec<PlanStep> {
    let mut open: Vec<(usize, PlanStep)> = Vec::new();
    let mut top = Vec::new();
    let lines = result
        .rows
        .iter()
        .filter_map(|row| match row.first() {
            Some(Value::Text(text)) => Some(text.as_str()),
            _ => None,
        })
        .flat_map(str::lines);
    for line in lines {
        let step = line.trim_start_matches(TREE);
        if step.trim().is_empty() {
            continue;
        }
        let column = line.chars().count() - step.chars().count();
        super::close_to(&mut open, &mut top, column);
        open.push((column, read_step(step.trim_end())));
    }
    super::close_to(&mut open, &mut top, 0);
    top
}

/// One line's step: `Name[detail] tail (rows=N)`.
fn read_step(line: &str) -> PlanStep {
    let (line, rows) = match line.rsplit_once(" (rows=") {
        Some((before, after)) => (before, after.trim_end_matches(')').parse().ok()),
        None => (line, None),
    };
    let Some((name, detail, tail)) = super::bracketed(line, '[', ']') else {
        return PlanStep {
            label: line.trim().to_owned(),
            rows,
            ..PlanStep::default()
        };
    };
    let label = if tail.is_empty() {
        name.to_owned()
    } else {
        format!("{name} {tail}")
    };
    PlanStep {
        label,
        detail: super::detail(
            super::split_top_level(detail, '|')
                .into_iter()
                .map(str::to_owned)
                .collect(),
        ),
        rows,
        ..PlanStep::default()
    }
}
