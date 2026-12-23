/*!
 * `CockroachDB`'s `EXPLAIN`: a line a row, a tree of `• step` lines (a child's `•` further right)
 * each followed by its `key: value` lines. Lines before the first step and after the tree go.
 */

use crate::{ResultSet, Value};

use super::PlanStep;

pub(super) fn read(result: &ResultSet) -> Vec<PlanStep> {
    let lines = result.rows.iter().filter_map(|row| match row.first() {
        Some(Value::Text(line)) => Some(line.as_str()),
        _ => None,
    });
    // Outermost first.
    let mut open: Vec<Open> = Vec::new();
    let mut top = Vec::new();
    let mut started = false;
    for line in lines {
        if let Some((column, name)) = step_line(line) {
            started = true;
            close_to(&mut open, &mut top, column);
            open.push(Open {
                column,
                step: PlanStep {
                    label: name.to_owned(),
                    ..PlanStep::default()
                },
                details: Vec::new(),
            });
        } else if started && line.trim().is_empty() {
            break;
        } else if let Some(step) = open.last_mut() {
            step.add_detail(line);
        }
    }
    close_to(&mut open, &mut top, 0);
    top
}

fn step_line(line: &str) -> Option<(usize, &str)> {
    let at = line.find('\u{2022}')?;
    let before = &line[..at];
    before
        .chars()
        .all(|c| matches!(c, ' ' | '\u{2502}' | '\u{251c}' | '\u{2514}' | '\u{2500}'))
        .then(|| {
            (
                before.chars().count(),
                line[at + '\u{2022}'.len_utf8()..].trim(),
            )
        })
}

struct Open {
    column: usize,
    step: PlanStep,
    details: Vec<String>,
}

impl Open {
    /// The table goes into its label, the estimated rows out, the rest into its detail.
    fn add_detail(&mut self, line: &str) {
        let text = line.trim_start_matches([' ', '\u{2502}']).trim();
        let Some((key, value)) = text.split_once(": ") else {
            return;
        };
        match key {
            "table" => self.step.label = format!("{} on {value}", self.step.label),
            "estimated row count" => {
                let digits: String = value
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == ',')
                    .filter(char::is_ascii_digit)
                    .collect();
                self.step.rows = digits.parse().ok();
            }
            _ => self.details.push(text.to_owned()),
        }
    }

    fn done(self) -> PlanStep {
        PlanStep {
            detail: super::detail(self.details),
            ..self.step
        }
    }
}

fn close_to(open: &mut Vec<Open>, top: &mut Vec<PlanStep>, column: usize) {
    while open.last().is_some_and(|step| step.column >= column) {
        let Some(step) = open.pop() else {
            break;
        };
        match open.last_mut() {
            Some(parent) => parent.step.children.push(step.done()),
            None => top.push(step.done()),
        }
    }
}
