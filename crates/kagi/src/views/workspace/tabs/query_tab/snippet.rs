//! Snippets in a query tab: inserting one at the cursor and keeping the selection as one.

use std::rc::Rc;

use gpui::{App, Context, Entity, Focusable, Window, div, prelude::*, px};
use kagi_core::SqlSnippet;
use ui::{InputEvent, TextInput, prelude::*};

use super::{KEY_CONTEXT, QueryTab, SaveSnippet, refuse, save::WIDTH};
use crate::state::{keymap::Shortcut, snippets};

/// Save as a snippet; no keys of its own.
pub(super) fn shortcut() -> Shortcut {
    Shortcut::new(
        "save-snippet",
        "Save as a snippet",
        "Queries",
        "",
        Some(KEY_CONTEXT),
        || Box::new(SaveSnippet),
    )
}

impl QueryTab {
    /// Whether it holds SQL, not MongoDB's or Redis's commands.
    pub fn is_sql(&self) -> bool {
        self.dialect.is_some()
    }

    /// The snippets the editor expands, the user's first; none without SQL.
    pub fn snippets(&self, cx: &App) -> Vec<SqlSnippet> {
        self.dialect
            .map_or_default(|dialect| snippets::for_dialect(dialect, cx))
    }

    /// Inserts the snippet of `trigger` in place of the selection.
    pub fn insert_snippet(&mut self, trigger: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snippet) = self.snippets(cx).into_iter().find(|s| s.takes(trigger)) else {
            refuse(
                "That snippet is gone",
                "It was deleted in Settings.",
                window,
                cx,
            );
            return;
        };
        let snippet = snippets::to_editor(&snippet);
        self.editor
            .update(cx, |editor, cx| editor.insert_snippet(&snippet, cx));
        let focus = self.editor.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    }

    /// Asks for a trigger and a label and keeps the selection, or the whole text, as a snippet.
    pub fn save_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_sql() {
            refuse("No snippets here", "Snippets are for SQL.", window, cx);
            return;
        }
        let text = self
            .selected_text(cx)
            .unwrap_or_else(|| self.editor.read(cx).text().to_owned());
        if SqlSnippet::body_from(&text).is_empty() {
            refuse(
                "Nothing to keep",
                "Type the snippet's SQL first.",
                window,
                cx,
            );
            return;
        }
        let trigger = input(window, cx, "Trigger, e.g. recent");
        let label = input(window, cx, "Label, e.g. Recent orders");
        let save = {
            let (trigger, label) = (trigger.clone(), label.clone());
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let word = trigger.read(cx).text().trim().to_owned();
                let name = label.read(cx).text().trim().to_owned();
                snippets::keep(SqlSnippet::from_form(&word, &name, &text), None, window, cx);
            })
        };
        // Held by the dialog, so they go with it.
        let submits = [&trigger, &label].map(|input| {
            let save = save.clone();
            window.subscribe(input, cx, move |_, event: &InputEvent, window, cx| {
                if let InputEvent::Submit(_) = event {
                    save(window, cx);
                }
            })
        });
        let (shown_trigger, shown_label) = (trigger.clone(), label.clone());
        window.open_dialog(cx, move |dialog, _, _| {
            let _held = &submits;
            let save = save.clone();
            dialog
                .title("Save as snippet")
                .description(
                    "Typing its trigger then Tab inserts it in any query tab; \
                     a trigger already used takes this snippet instead.",
                )
                .width(px(WIDTH))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(shown_trigger.clone())
                        .child(shown_label.clone()),
                )
                .footer(
                    Button::new("cancel-save-snippet")
                        .label("Cancel")
                        .outline()
                        .xsmall()
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .footer(
                    Button::new("save-snippet")
                        .label("Save")
                        .xsmall()
                        .on_click(move |_, window, cx| save(window, cx)),
                )
        });
        let focus = trigger.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    }
}

fn input(window: &mut Window, cx: &mut App, placeholder: &'static str) -> Entity<TextInput> {
    cx.new(|cx| TextInput::new(window, cx).placeholder(placeholder).small())
}
