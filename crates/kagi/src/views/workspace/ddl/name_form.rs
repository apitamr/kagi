//! A dialog that asks for a name and shows what it makes as it is typed.

use std::rc::Rc;

use gpui::{App, Context, Entity, Focusable, SharedString, Window, div, prelude::*, px};
use ui::{Field, Form, InputEvent, TextInput, prelude::*};

use super::confirm::{Made, cancel_button, preview};

const WIDTH: f32 = 420.;

type Statement = dyn Fn(&str) -> Result<String, String>;

struct NameForm {
    input: Entity<TextInput>,
    made: Made,
    statement: Rc<Statement>,
    /// The statement for the name typed, or why there is none.
    preview: Result<String, String>,
}

impl NameForm {
    fn update_preview(&mut self, cx: &mut Context<Self>) {
        self.preview = (self.statement)(self.input.read(cx).text());
        cx.notify();
    }
}

impl Render for NameForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let below = preview("name-sql", self.made, &self.preview, cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Form::new().field(Field::new(self.input.clone()).label("Name")))
            .child(below)
    }
}

/// Asks for a name; Create hands what `statement` makes of it, and the name, to `on_create`.
pub fn ask_name(
    title: SharedString,
    noun: &'static str,
    made: Made,
    statement: impl Fn(&str) -> Result<String, String> + 'static,
    on_create: impl Fn(String, String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let input = cx.new(|cx| {
        TextInput::new(window, cx)
            .small()
            .placeholder(format!("new_{noun}"))
    });
    let statement: Rc<Statement> = Rc::new(statement);
    let form = cx.new(|_| NameForm {
        input: input.clone(),
        made,
        preview: statement(""),
        statement,
    });
    let create = Rc::new({
        let form = form.clone();
        move |window: &mut Window, cx: &mut App| {
            let (preview, name) = {
                let form = form.read(cx);
                (
                    form.preview.clone(),
                    form.input.read(cx).text().trim().to_owned(),
                )
            };
            if let Ok(text) = preview {
                window.close_dialog(cx);
                on_create(text, name, window, cx);
            }
        }
    });
    // Held by the dialog, so it goes with it.
    let typed = {
        let (form, create) = (form.clone(), create.clone());
        window.subscribe(
            &input,
            cx,
            move |_, event: &InputEvent, window, cx| match event {
                InputEvent::Change(_) => form.update(cx, NameForm::update_preview),
                InputEvent::Submit(_) => create(window, cx),
                _ => {}
            },
        )
    };
    window.open_dialog(cx, move |dialog, _, cx| {
        let _held = &typed;
        let create = create.clone();
        let ready = form.read(cx).preview.is_ok();
        dialog
            .title(title.clone())
            .width(px(WIDTH))
            .child(form.clone())
            .footer(cancel_button("cancel-name"))
            .footer(
                Button::new("create-name")
                    .label("Create")
                    .xsmall()
                    .disabled(!ready)
                    .on_click(move |_, window, cx| create(window, cx)),
            )
    });
    let focus = input.read(cx).focus_handle(cx);
    focus.focus(window, cx);
}
