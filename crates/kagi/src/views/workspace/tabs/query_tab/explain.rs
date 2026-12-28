//! Explain: the plan of a statement, read without running it and drawn where the results go.

use gpui::{Context, Window, prelude::*};
use kagi_core::{
    FailedRun, PlanStep, Planner, QueryRequest, duration_text, explain_sql, read_plan,
};
use ui::{PlanNode, QueryPlan};

use super::{QueryTab, RunState, ended, refuse};

/// Most rows an answer may have (SQLite's plan comes a step a row).
const PLAN_ROWS: usize = 10_000;

impl QueryTab {
    /// Whether the engine can explain a statement.
    pub fn can_explain(&self) -> bool {
        self.dialect.is_some()
    }

    /// Reads the plan of the selection, or of the statement at the cursor, and shows it.
    pub fn explain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(statement) = self.statement_to_run(cx) else {
            refuse(
                "Nothing to explain",
                "Put the cursor in a statement, or select one.",
                window,
                cx,
            );
            return;
        };
        self.explain_statement(&statement, window, cx);
    }

    /// Reads the plan of `statement` and shows it.
    pub fn explain_statement(
        &mut self,
        statement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialect) = self.dialect else {
            return;
        };
        if self.state == RunState::Running || self.refuses_while_editing(window, cx) {
            return;
        }
        let planner = self.session.server(dialect);
        let Ok(text) = explain_sql(planner, statement) else {
            refuse(
                "Nothing to explain",
                "Select one statement at a time.",
                window,
                cx,
            );
            return;
        };
        let statement = statement.to_owned();
        // A value goes in as one literal, so the EXPLAIN is still the one statement.
        self.with_params(
            vec![text],
            window,
            cx,
            move |this, mut bound, window, cx| {
                if let Some(bound) = bound.pop() {
                    this.explain_bound(planner, statement, bound.run, window, cx);
                }
            },
        );
    }

    fn explain_bound(
        &mut self,
        planner: Planner,
        statement: String,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = QueryRequest {
            text,
            row_limit: Some(PLAN_ROWS),
        };
        self.script = None;
        self.failed = None;
        self.start(
            request,
            None,
            window,
            cx,
            move |this, outcome, _, cx| match outcome
                .and_then(|(answer, elapsed)| Ok((read_plan(planner, &answer)?, elapsed)))
            {
                Ok((steps, elapsed)) => {
                    this.plan =
                        Some(cx.new(|cx| QueryPlan::new(cx).plan(plan_nodes(&steps, ""), cx)));
                    RunState::Done(format!("Plan \u{b7} {}", duration_text(elapsed)).into())
                }
                Err(error) => {
                    this.failed = FailedRun::new(statement, &error);
                    ended(error)
                }
            },
        );
    }

    fn statement_to_run(&self, cx: &Context<Self>) -> Option<String> {
        let text = if let Some(selected) = self.selected_text(cx) {
            selected
        } else {
            let editor = self.editor.read(cx);
            editor.text().get(editor.current_statement()?)?.to_owned()
        };
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    #[cfg(test)]
    pub fn plan_labels(&self, cx: &gpui::App) -> Option<Vec<String>> {
        fn walk(nodes: &[PlanNode], out: &mut Vec<String>) {
            for node in nodes {
                out.push(node.label.to_string());
                walk(&node.children, out);
            }
        }
        let plan = self.plan.as_ref()?;
        let mut labels = Vec::new();
        walk(plan.read(cx).nodes(), &mut labels);
        Some(labels)
    }
}

/// Each id is its path (`0`, `0.1`…), so ids are unique.
fn plan_nodes(steps: &[PlanStep], parent: &str) -> Vec<PlanNode> {
    steps
        .iter()
        .enumerate()
        .map(|(n, step)| {
            let id = if parent.is_empty() {
                n.to_string()
            } else {
                format!("{parent}.{n}")
            };
            let mut node = PlanNode::new(id.clone(), step.label.clone());
            if let Some(detail) = &step.detail {
                node = node.detail(detail.clone());
            }
            if let Some(cost) = step.cost {
                node = node.cost(cost);
            }
            if let Some(rows) = step.rows {
                node = node.rows(rows);
            }
            if let Some(time) = step.time {
                node = node.time(time);
            }
            for child in plan_nodes(&step.children, &id) {
                node = node.child(child);
            }
            node
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_ids_are_paths() {
        let step = |label: &str, children| PlanStep {
            label: label.into(),
            children,
            ..PlanStep::default()
        };
        let nodes = plan_nodes(
            &[step(
                "a",
                vec![step("b", vec![]), step("c", vec![step("d", vec![])])],
            )],
            "",
        );
        let ids = |nodes: &[PlanNode]| nodes.iter().map(|n| n.id.to_string()).collect::<Vec<_>>();
        assert_eq!(ids(&nodes), ["0"]);
        assert_eq!(ids(&nodes[0].children), ["0.0", "0.1"]);
        assert_eq!(ids(&nodes[0].children[1].children), ["0.1.0"]);
    }
}
