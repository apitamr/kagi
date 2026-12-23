//! Save query: the selection, or the whole text, kept under a name in the connection's history.

use gpui::{App, Context, Focusable, Window, prelude::*, px};
use kagi_core::SaveOutcome;
use ui::{InputEvent, TextInput, prelude::*};

use super::{super::history_tab::unix_now, QueryTab, refuse};

/// The width of a dialog naming what it saves.
pub(super) const WIDTH: f32 = 380.;

impl QueryTab {
    /// Asks for a name and saves the selection, or the whole text, as a query under it.
    pub fn save_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sql = self
            .selected_text(cx)
            .unwrap_or_else(|| self.editor.read(cx).text().to_owned());
        let sql = sql.trim().to_owned();
        if sql.is_empty() {
            refuse("Nothing to save", "Type a query first.", window, cx);
            return;
        }
        let known = self
            .history
            .read(cx)
            .saved_name(&sql)
            .unwrap_or_default()
            .to_owned();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).placeholder("Name").small();
            input.set_text(known, cx);
            input
        });
        let history = self.history.clone();
        let save = {
            let input = input.clone();
            move |window: &mut Window, cx: &mut App| {
                let name = input.read(cx).text().to_string();
                let saved = history.update(cx, |history, cx| {
                    let saved = history.save_query(&name, &sql, unix_now());
                    cx.notify();
                    saved
                });
                match saved {
                    Ok((item, outcome)) => {
                        window.close_dialog(cx);
                        let name = item.name.unwrap_or_default();
                        let done = match outcome {
                            SaveOutcome::Saved => "Saved",
                            SaveOutcome::Replaced => "Replaced",
                        };
                        window.push_toast(cx, Toast::new(format!("{done} \u{201c}{name}\u{201d}")));
                    }
                    Err(error) => refuse("Could not save the query", error.to_string(), window, cx),
                }
            }
        };
        let save = std::rc::Rc::new(save);
        // Held by the dialog, so it goes with it.
        let submit = {
            let save = save.clone();
            window.subscribe(&input, cx, move |_, event: &InputEvent, window, cx| {
                if let InputEvent::Submit(_) = event {
                    save(window, cx);
                }
            })
        };
        let shown = input.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let _held = &submit;
            let save = save.clone();
            dialog
                .title("Save query")
                .description(
                    "Saved queries are listed in the History tab and the palette. \
                     A name already used takes this query instead.",
                )
                .width(px(WIDTH))
                .child(shown.clone())
                .footer(
                    Button::new("cancel-save-query")
                        .label("Cancel")
                        .outline()
                        .xsmall()
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .footer(
                    Button::new("save-query")
                        .label("Save")
                        .xsmall()
                        .on_click(move |_, window, cx| save(window, cx)),
                )
        });
        let focus = input.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    }
}
