//! Format SQL: the selection, or the whole text, laid out a clause a line, as one undo step.

use gpui::{Context, Window};
use kagi_core::format_range;
use ui::TextEdit;

use super::{QueryTab, RunState, refuse};
use crate::state::app_settings;

impl QueryTab {
    /// Formats the selection, or the whole text; says in a toast why it can't.
    pub fn format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const CANT: &str = "Can't format";
        let Some(dialect) = self.dialect else {
            refuse(CANT, "Only SQL is formatted.", window, cx);
            return;
        };
        if self.state == RunState::Running {
            refuse(CANT, "Wait for the query to finish.", window, cx);
            return;
        }
        let indent = app_settings::editor(cx).tab_size();
        let editor = self.editor.read(cx);
        match format_range(dialect, editor.text(), editor.selection(), indent) {
            Ok(Some((range, formatted))) => {
                let edit = TextEdit {
                    start: editor.offset_to_position(range.start),
                    end: editor.offset_to_position(range.end),
                    new_text: formatted.into(),
                };
                self.editor
                    .update(cx, |editor, cx| editor.apply_edits(vec![edit], cx));
            }
            // Already formatted, or nothing but blanks.
            Ok(None) => {}
            Err(error) => refuse(CANT, error.to_string(), window, cx),
        }
    }
}
