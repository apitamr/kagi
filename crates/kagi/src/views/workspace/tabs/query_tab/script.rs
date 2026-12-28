//! Run script: every statement of the selection (or the whole editor) in turn, by `kagi_core::Script`.

use std::{sync::Arc, time::Duration};

use gpui::{AnyElement, Context, Entity, SharedString, Window, div, prelude::*};
use kagi_core::{Error, Result, ResultSet, Script, StepOutcome, StepState};
use ui::{Table, Tabs, TabsVariant, prelude::*, sql_statements};

use super::{
    QueryTab, QueryTabEvent, RunState, failure_alert, params::Bound, refuse, results_table,
};
use crate::state::app_settings;
use crate::views::workspace::panes::results::loaded_rows;

/// A script being run or last run, with its statements' grids.
pub(super) struct ScriptRun {
    script: Script,
    /// Each statement as it runs, its parameters given values; the history keeps them as written.
    run: Vec<String>,
    grids: Vec<Option<Entity<Table>>>,
    shown: usize,
}

impl QueryTab {
    /// Runs every statement of the selection, or of the whole editor, in turn.
    pub fn run_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialect.is_none()
            || self.state == RunState::Running
            || self.refuses_while_editing(window, cx)
        {
            return;
        }
        let statements = self.script_statements(cx);
        if statements.is_empty() {
            refuse(
                "Nothing to run",
                "Type a statement, or select some.",
                window,
                cx,
            );
            return;
        }
        self.with_guard(statements, window, cx, |this, statements, window, cx| {
            this.with_params(statements, window, cx, Self::start_script);
        });
    }

    fn start_script(&mut self, bound: Vec<Bound>, window: &mut Window, cx: &mut Context<Self>) {
        let (written, run): (Vec<String>, Vec<String>) =
            bound.into_iter().map(|b| (b.written, b.run)).unzip();
        let script = Script::new(written, app_settings::query(cx).script_errors);
        // A script's tabs are read only: the rows shown before are gone.
        self.follow_editing(None, &ResultSet::default(), cx);
        self.failed = None;
        self.script = Some(ScriptRun {
            grids: vec![None; script.len()],
            script,
            run,
            shown: 0,
        });
        self.run_step(0, window, cx);
    }

    fn script_statements(&self, cx: &Context<Self>) -> Vec<String> {
        let text = self
            .selected_text(cx)
            .unwrap_or_else(|| self.editor.read(cx).text().to_owned());
        sql_statements(&text)
            .into_iter()
            .filter_map(|range| text.get(range))
            .map(str::to_owned)
            .collect()
    }

    fn run_step(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((written, sql)) = self.script.as_mut().and_then(|run| {
            run.shown = ix;
            let written = run.script.start(ix)?.to_owned();
            Some((written, run.run.get(ix)?.clone()))
        }) else {
            return;
        };
        let request = self.request(sql, cx);
        self.start(
            request,
            Some(written),
            window,
            cx,
            move |this, outcome, window, cx| this.step_done(ix, outcome, window, cx),
        );
    }

    /// Records how statement `ix` went and runs the next, if the script goes on.
    fn step_done(
        &mut self,
        ix: usize,
        outcome: Result<(ResultSet, Duration)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RunState {
        let ran = self
            .script
            .as_ref()
            .and_then(|run| run.run.get(ix))
            .map(String::as_str);
        let result = outcome.as_ref().ok().map(|(result, _)| result);
        if ran.is_some_and(|text| self.may_change_schema(result, text)) {
            cx.emit(QueryTabEvent::SchemaMayHaveChanged);
        }
        let (outcome, elapsed, grid) = match outcome {
            Ok((result, elapsed)) if result.columns.is_empty() => {
                (StepOutcome::Done(result.outcome()), Some(elapsed), None)
            }
            Ok((result, elapsed)) => {
                let rows = loaded_rows(&result);
                let outcome = StepOutcome::Rows(result.outcome());
                let result = Arc::new(result);
                let copy = self.copy_source(result.clone());
                let grid = cx.new(|cx| results_table(&result, rows, None, None, copy, cx));
                (outcome, Some(elapsed), Some(grid))
            }
            Err(Error::Cancelled) => (StepOutcome::Stopped, None, None),
            Err(error) => (StepOutcome::Failed(error.to_string()), None, None),
        };
        let Some(run) = &mut self.script else {
            return RunState::Idle;
        };
        if let Some(slot) = run.grids.get_mut(ix) {
            *slot = grid;
        }
        match run.script.finish(ix, outcome, elapsed) {
            Some(next) => {
                self.run_step(next, window, cx);
                RunState::Running
            }
            None => RunState::Done(run.script.summary().into()),
        }
    }

    /// The script's tabs over the shown statement's rows or outcome.
    pub(super) fn render_script(&self, run: &ScriptRun, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.theme().colors;
        let script = &run.script;
        let not_run = (0..script.len()).filter(|ix| {
            matches!(
                script.state(*ix),
                Some(StepState::Waiting | StepState::Skipped)
            )
        });
        let tabs = Tabs::new("script-steps")
            .variant(TabsVariant::Line)
            .small()
            .tabs(script.labels())
            .disabled_tabs(not_run)
            .selected(run.shown)
            .on_change(cx.listener(|this, ix: &usize, _, cx| {
                if let Some(run) = &mut this.script {
                    run.shown = *ix;
                    cx.notify();
                }
            }));
        let sql = script.statement(run.shown).unwrap_or_default();
        let note = |text: String| {
            div()
                .p_3()
                .text_xs()
                .text_color(c.muted_foreground)
                .child(SharedString::from(text))
                .into_any_element()
        };
        let body = match (script.state(run.shown), run.grids.get(run.shown)) {
            (_, Some(Some(grid))) => grid.clone().into_any_element(),
            (Some(StepState::Finished(StepOutcome::Failed(message))), _) => {
                failure_alert("Statement failed", format!("{message}\n\n{sql}"))
            }
            (Some(StepState::Finished(StepOutcome::Done(what))), _) => {
                note(format!("{what}\n\n{sql}"))
            }
            (Some(StepState::Finished(StepOutcome::Stopped)), _) => {
                note(format!("Stopped\n\n{sql}"))
            }
            (Some(StepState::Running), _) => note("Running\u{2026}".into()),
            _ => note("Not run".into()),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(Size::Small.control_height())
                    .px_2()
                    .border_b_1()
                    .border_color(c.border)
                    .child(tabs),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    #[cfg(test)]
    pub fn script_labels(&self) -> Option<Vec<String>> {
        self.script.as_ref().map(|run| run.script.labels())
    }
}
