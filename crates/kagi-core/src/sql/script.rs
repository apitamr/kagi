//! A script: statements run one after another, and what each did.

use std::time::Duration;

use crate::{ScriptErrors, duration_text, grouped};

/// How a statement of a script went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    /// It gave rows: how many ("3 rows").
    Rows(String),
    /// It ran without rows (a write, DDL): what it did ("2 rows affected").
    Done(String),
    /// It failed: the database's message.
    Failed(String),
    /// Stop ended it.
    Stopped,
}

/// Where a statement of a script stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepState {
    /// Not reached yet.
    Waiting,
    /// Running now.
    Running,
    /// It ran, and how that went.
    Finished(StepOutcome),
    /// An earlier statement failed or was stopped, so it never ran.
    Skipped,
}

/// Statements to run in turn, and where each stands.
#[derive(Debug, Clone)]
pub struct Script {
    statements: Vec<String>,
    states: Vec<StepState>,
    on_error: ScriptErrors,
    elapsed: Duration,
}

impl Script {
    /// `statements`, none run yet; a failure does as `on_error` says.
    #[must_use]
    pub fn new(statements: Vec<String>, on_error: ScriptErrors) -> Self {
        Self {
            states: vec![StepState::Waiting; statements.len()],
            statements,
            on_error,
            elapsed: Duration::ZERO,
        }
    }

    /// How many statements it has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.statements.len()
    }

    /// Whether it has none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.statements.is_empty()
    }

    /// Statement `ix`'s text.
    #[must_use]
    pub fn statement(&self, ix: usize) -> Option<&str> {
        self.statements.get(ix).map(String::as_str)
    }

    /// Where statement `ix` stands.
    #[must_use]
    pub fn state(&self, ix: usize) -> Option<&StepState> {
        self.states.get(ix)
    }

    /// Marks statement `ix` running and returns its text.
    pub fn start(&mut self, ix: usize) -> Option<&str> {
        *self.states.get_mut(ix)? = StepState::Running;
        self.statement(ix)
    }

    /// Records how statement `ix` went and says which runs next; with none, the rest are skipped.
    pub fn finish(
        &mut self,
        ix: usize,
        outcome: StepOutcome,
        elapsed: Option<Duration>,
    ) -> Option<usize> {
        self.elapsed += elapsed.unwrap_or_default();
        let go_on = match &outcome {
            StepOutcome::Rows(_) | StepOutcome::Done(_) => true,
            StepOutcome::Failed(_) => self.on_error == ScriptErrors::Continue,
            StepOutcome::Stopped => false,
        };
        if let Some(state) = self.states.get_mut(ix) {
            *state = StepState::Finished(outcome);
        }
        let next = ix + 1;
        if go_on && next < self.len() {
            return Some(next);
        }
        for state in self.states.iter_mut().skip(next) {
            *state = StepState::Skipped;
        }
        None
    }

    /// Statement `ix`'s tab label: "2 · 3 rows", "3 · failed".
    #[must_use]
    pub fn label(&self, ix: usize) -> String {
        let how = match self.states.get(ix) {
            Some(StepState::Running) => "running",
            Some(StepState::Finished(StepOutcome::Rows(what) | StepOutcome::Done(what))) => what,
            Some(StepState::Finished(StepOutcome::Failed(_))) => "failed",
            Some(StepState::Finished(StepOutcome::Stopped)) => "stopped",
            Some(StepState::Skipped) => "skipped",
            Some(StepState::Waiting) | None => "waiting",
        };
        format!("{} \u{b7} {how}", ix + 1)
    }

    /// Every statement's label, in order.
    #[must_use]
    pub fn labels(&self) -> Vec<String> {
        (0..self.len()).map(|ix| self.label(ix)).collect()
    }

    /// How it went, in a line: "3 of 4 ran · 1 failed · 12 ms".
    #[must_use]
    pub fn summary(&self) -> String {
        let finished = |pick: fn(&StepOutcome) -> bool| {
            self.states
                .iter()
                .filter(|state| matches!(state, StepState::Finished(outcome) if pick(outcome)))
                .count() as u64
        };
        let ran = finished(|o| matches!(o, StepOutcome::Rows(_) | StepOutcome::Done(_)));
        let failed = match finished(|o| matches!(o, StepOutcome::Failed(_))) {
            0 => String::new(),
            n => format!(" \u{b7} {} failed", grouped(n)),
        };
        format!(
            "{} of {} ran{failed} \u{b7} {}",
            grouped(ran),
            grouped(self.len() as u64),
            duration_text(self.elapsed)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(on_error: ScriptErrors) -> Script {
        Script::new(
            ["SELECT 1", "UPDATE t SET a = 1", "SELECT nope", "SELECT 2"]
                .map(str::to_owned)
                .to_vec(),
            on_error,
        )
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_failure_stops_the_rest() {
        let mut script = script(ScriptErrors::Stop);
        assert_eq!(script.start(0), Some("SELECT 1"));
        assert_eq!(script.label(0), "1 \u{b7} running");
        assert_eq!(
            script.finish(0, StepOutcome::Rows("1 row".into()), Some(ms(2))),
            Some(1)
        );
        assert_eq!(
            script.finish(1, StepOutcome::Done("1 row affected".into()), Some(ms(3))),
            Some(2)
        );
        assert_eq!(
            script.finish(2, StepOutcome::Failed("no such column".into()), None),
            None
        );
        assert_eq!(
            script.labels(),
            [
                "1 \u{b7} 1 row",
                "2 \u{b7} 1 row affected",
                "3 \u{b7} failed",
                "4 \u{b7} skipped"
            ]
        );
        assert_eq!(script.summary(), "2 of 4 ran \u{b7} 1 failed \u{b7} 5 ms");
    }

    #[test]
    fn going_on_past_a_failure_runs_every_statement() {
        let mut script = script(ScriptErrors::Continue);
        script.finish(0, StepOutcome::Rows("1 row".into()), Some(ms(1)));
        script.finish(1, StepOutcome::Done("1 row affected".into()), Some(ms(1)));
        assert_eq!(
            script.finish(2, StepOutcome::Failed("x".into()), None),
            Some(3)
        );
        assert_eq!(
            script.finish(3, StepOutcome::Rows("1 row".into()), Some(ms(1))),
            None
        );
        assert_eq!(script.summary(), "3 of 4 ran \u{b7} 1 failed \u{b7} 3 ms");
    }

    #[test]
    fn a_stop_ends_the_script_whatever_the_settings() {
        let mut script = script(ScriptErrors::Continue);
        assert_eq!(script.finish(0, StepOutcome::Stopped, None), None);
        assert_eq!(script.label(0), "1 \u{b7} stopped");
        assert_eq!(script.state(3), Some(&StepState::Skipped));
        assert_eq!(script.summary(), "0 of 4 ran \u{b7} 0 ms");
    }

    #[test]
    fn edges() {
        let mut empty = Script::new(Vec::new(), ScriptErrors::Stop);
        assert!(empty.is_empty());
        assert_eq!(empty.start(0), None);
        assert_eq!(empty.finish(0, StepOutcome::Stopped, None), None);
        let mut one = Script::new(vec!["SELECT 1".into()], ScriptErrors::Stop);
        assert_eq!(one.label(0), "1 \u{b7} waiting");
        assert_eq!(
            one.finish(0, StepOutcome::Rows("1 row".into()), Some(ms(1))),
            None,
            "the last"
        );
        assert_eq!(one.label(7), "8 \u{b7} waiting", "out of range");
    }
}
