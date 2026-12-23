//! The Snippets section: the user's own SQL snippets, written in a dialog.

use std::rc::Rc;

use gpui::{App, AppContext as _, Entity, Focusable, Window, div, px};
use kagi_core::SqlSnippet;
use ui::{InputEvent, TextInput, prelude::*};

use crate::{
    state::{keymap, snippets},
    views::{connection_form::wide, workspace::text_editor},
};

const DIALOG_WIDTH: f32 = 520.;
const BODY_HEIGHT: f32 = 160.;

/// The section's rows: New snippet, then one per snippet of the user's.
pub(super) fn snippets(form: Form, cx: &App) -> Form {
    let form = form.field(
        Field::new(
            div().debug_selector(|| "new-snippet".into()).child(
                Button::new("new-snippet")
                    .icon(IconName::Plus)
                    .label("New snippet")
                    .outline()
                    .xsmall()
                    .on_click(|_, window, cx| open(None, window, cx)),
            ),
        )
        .label("Your snippets")
        .description(
            "Type a trigger in a query tab, then Tab. The built-in ones (sel, cnt, ins, \
             upd…) are there already; one of yours with the same trigger takes its place.",
        ),
    );
    let own = snippets::own(cx);
    if own.is_empty() {
        return form.field(Field::new(div()).label("None of your own yet").description(
            "Make one here, or select SQL in a query tab and pick Save as a snippet in the \
             palette.",
        ));
    }
    own.iter().enumerate().fold(form, |form, (ix, snippet)| {
        let first_line = snippet
            .plain_body()
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned();
        let (edited, trigger) = (snippet.clone(), snippet.trigger.clone());
        let selector = |action: &str| {
            let selector = format!("{action}-snippet-{}", snippet.trigger);
            move || selector.clone()
        };
        form.field(
            Field::new(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        div().debug_selector(selector("edit")).child(
                            Button::new(("edit-snippet", ix))
                                .icon(IconName::Pencil)
                                .ghost()
                                .xsmall()
                                .tooltip("Edit")
                                .on_click(move |_, window, cx| {
                                    open(Some(edited.clone()), window, cx);
                                }),
                        ),
                    )
                    .child(
                        div().debug_selector(selector("delete")).child(
                            Button::new(("delete-snippet", ix))
                                .icon(IconName::Trash)
                                .ghost()
                                .xsmall()
                                .tooltip("Delete")
                                .on_click(move |_, window, cx| delete(&trigger, window, cx)),
                        ),
                    ),
            )
            .label(format!("{} \u{2014} {}", snippet.trigger, snippet.label))
            .description(first_line),
        )
    })
}

/// The dialog writing a new snippet, or `editing` one of the user's.
pub(super) fn open(editing: Option<SqlSnippet>, window: &mut Window, cx: &mut App) {
    let input = |text: String, placeholder: &'static str, window: &mut Window, cx: &mut App| {
        cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder(placeholder)
                .small()
                .default_text(text)
        })
    };
    let (trigger_text, label_text, body_text) =
        editing.as_ref().map_or_else(Default::default, |s| {
            (s.trigger.clone(), s.label.clone(), s.editable_body())
        });
    let trigger = input(trigger_text, "Trigger, e.g. recent", window, cx);
    let label = input(label_text, "Label, e.g. Recent orders", window, cx);
    let body = text_editor(Language::Sql, body_text, window, cx);
    let was = editing.map(|s| s.trigger);
    let title = if was.is_some() {
        "Edit snippet"
    } else {
        "New snippet"
    };
    let save = {
        let (trigger, label, body) = (trigger.clone(), label.clone(), body.clone());
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let snippet = SqlSnippet::from_form(
                trigger.read(cx).text().as_ref(),
                label.read(cx).text().as_ref(),
                body.read(cx).text(),
            );
            snippets::keep(snippet, was.as_deref(), window, cx);
        })
    };
    // Enter in the one-line boxes saves; the SQL box takes Enter as a line.
    let submits = [&trigger, &label].map(|input| {
        let save = save.clone();
        window.subscribe(input, cx, move |_, event: &InputEvent, window, cx| {
            if let InputEvent::Submit(_) = event {
                save(window, cx);
            }
        })
    });
    // The SQL box keeps Tab and Enter, so the editor's Run key saves from it.
    let save_keys = keymap::hint("run-statement", cx).unwrap_or_default();
    let shown = (trigger.clone(), label.clone(), body);
    window.open_dialog(cx, move |dialog, _, cx| {
        let _held = &submits;
        let save = save.clone();
        let run = save.clone();
        dialog
            .title(title)
            .description("$0 marks where the cursor goes when it is inserted.")
            .width(px(DIALOG_WIDTH))
            .child(
                Form::new()
                    .field(Field::new(shown.0.clone()).label("Trigger"))
                    .field(Field::new(shown.1.clone()).label("Label"))
                    .field(
                        Field::new(sql_box(&shown.2, cx).capture_action(
                            move |_: &RunStatement, window, cx| {
                                cx.stop_propagation();
                                run(window, cx);
                            },
                        ))
                        .label("SQL"),
                    ),
            )
            .footer(
                Button::new("cancel-snippet")
                    .label("Cancel")
                    .outline()
                    .xsmall()
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .footer(
                Button::new("save-snippet")
                    .label("Save")
                    .xsmall()
                    .tooltip_keys("Save the snippet", save_keys.clone())
                    .on_click(move |_, window, cx| save(window, cx)),
            )
    });
    let focus = trigger.read(cx).focus_handle(cx);
    focus.focus(window, cx);
}

/// The SQL's editor, framed as the boxes over it are.
fn sql_box(editor: &Entity<Editor>, cx: &App) -> gpui::Div {
    div()
        .debug_selector(|| "snippet-sql".into())
        .h(wide(BODY_HEIGHT))
        .overflow_hidden()
        .radius(Radius::Md, cx)
        .border_1()
        .border_color(cx.theme().colors.input)
        .child(editor.clone())
}

fn delete(trigger: &str, window: &mut Window, cx: &mut App) {
    if let Err(error) = snippets::delete(trigger, cx) {
        window.push_toast(
            cx,
            Toast::new("Could not delete the snippet")
                .description(format!("{error}. It's gone until you quit."))
                .variant(ToastVariant::Warning),
        );
    }
}
