//! The editor's SQL checked as it is typed (`kagi_core::check_sql`), off the UI thread.

use std::{sync::Arc, time::Duration};

use gpui::Context;
use kagi_core::{Catalog, Dialect, Finding, Severity, check_sql};
use ui::{Diagnostic, DiagnosticSeverity, sql_statements};

use super::QueryTab;
use crate::state::app_settings;

const PAUSE: Duration = Duration::from_millis(300);

impl QueryTab {
    /// Checks the text once typing pauses, or clears what was found where it isn't checked.
    pub(super) fn schedule_check(&mut self, cx: &mut Context<Self>) {
        let Some(dialect) = self.dialect.filter(|_| app_settings::editor(cx).check_sql) else {
            self.check_task = None;
            self.editor
                .update(cx, |editor, cx| editor.set_diagnostics([], cx));
            return;
        };
        let text = self.editor.read(cx).text().to_owned();
        let schema = self.checked_schema.clone();
        self.check_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let (found, text) = cx
                .background_executor()
                .spawn(async move { (findings(dialect, &text, &schema), text) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.editor.update(cx, |editor, cx| {
                    // Typed on since: the next check shows its own.
                    if editor.text() != text {
                        return;
                    }
                    let diagnostics: Vec<Diagnostic> = found
                        .into_iter()
                        .map(|finding| {
                            Diagnostic::new(
                                editor.offset_to_position(finding.range.start),
                                editor.offset_to_position(finding.range.end),
                                match finding.severity {
                                    Severity::Error => DiagnosticSeverity::Error,
                                    Severity::Warning => DiagnosticSeverity::Warning,
                                },
                                finding.message,
                            )
                        })
                        .collect();
                    editor.set_diagnostics(diagnostics, cx);
                });
            });
        }));
    }

    /// Checks names against the schema as it now is.
    pub(super) fn follow_schema(&mut self, cx: &mut Context<Self>) {
        self.checked_schema = Arc::new(self.catalog.read(cx).clone());
        self.schedule_check(cx);
    }
}

fn findings(dialect: Dialect, text: &str, schema: &Catalog) -> Vec<Finding> {
    sql_statements(text)
        .into_iter()
        .flat_map(|range| {
            let start = range.start;
            text.get(range)
                .map_or_default(|statement| check_sql(dialect, statement, schema))
                .into_iter()
                .map(move |finding| Finding {
                    range: finding.range.start + start..finding.range.end + start,
                    ..finding
                })
        })
        .collect()
}
