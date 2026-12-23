//! Query parameters: a dialog asks for the values of `:name` or `$1` before the statements run.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui::{App, Context, Entity, Focusable, Subscription, Window, prelude::*, px};
use kagi_core::{bind_params, find_params};
use ui::{Field, Form, InputEvent, TextInput, prelude::*};

use super::QueryTab;

/// A statement as written (what the history keeps: typed values may be secrets) and as it runs.
pub(super) struct Bound {
    pub written: String,
    pub run: String,
}

impl Bound {
    fn as_written(statement: String) -> Self {
        Self {
            run: statement.clone(),
            written: statement,
        }
    }
}

type Then = Box<dyn FnOnce(&mut QueryTab, Vec<Bound>, &mut Window, &mut Context<QueryTab>)>;

const WIDTH: f32 = 420.;

impl QueryTab {
    /// Runs `then` with `statements`: at once without parameters, else once the user gives them.
    pub(super) fn with_params(
        &mut self,
        statements: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Vec<Bound>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let names = self
            .dialect
            .map_or_default(|dialect| find_params(dialect, &statements));
        let Some(dialect) = self.dialect.filter(|_| !names.is_empty()) else {
            let bound = statements.into_iter().map(Bound::as_written).collect();
            then(self, bound, window, cx);
            return;
        };
        let inputs: Vec<(String, Entity<TextInput>)> = names
            .into_iter()
            .map(|name| {
                let last = self.param_values.get(&name).cloned().unwrap_or_default();
                let input = cx.new(|cx| {
                    let mut input = TextInput::new(window, cx)
                        .placeholder("NULL, 42 or text")
                        .small();
                    input.set_text(last, cx);
                    input
                });
                (name, input)
            })
            .collect();
        let then: Rc<Cell<Option<Then>>> = Rc::new(Cell::new(Some(Box::new(then))));
        let tab = cx.entity().downgrade();
        let run = {
            let inputs = inputs.clone();
            move |window: &mut Window, cx: &mut App| {
                let Some(then) = then.take() else {
                    return;
                };
                let values: HashMap<String, String> = inputs
                    .iter()
                    .map(|(name, input)| (name.clone(), input.read(cx).text().to_string()))
                    .collect();
                window.close_dialog(cx);
                let _ = tab.update(cx, |tab, cx| {
                    let bound = statements
                        .iter()
                        .map(|statement| Bound {
                            run: bind_params(dialect, statement, &values),
                            written: statement.clone(),
                        })
                        .collect();
                    tab.param_values.extend(values);
                    then(tab, bound, window, cx);
                });
            }
        };
        let run = Rc::new(run);
        // Held by the dialog, so they go with it.
        let submits: Vec<Subscription> = inputs
            .iter()
            .map(|(_, input)| {
                let run = run.clone();
                window.subscribe(input, cx, move |_, event: &InputEvent, window, cx| {
                    if let InputEvent::Submit(_) = event {
                        run(window, cx);
                    }
                })
            })
            .collect();
        let shown = inputs.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let _held = &submits;
            let run = run.clone();
            let form = shown.iter().fold(Form::new(), |form, (name, input)| {
                form.field(Field::new(input.clone()).label(name.clone()))
            });
            dialog
                .title("Parameters")
                .description(
                    "Numbers, NULL, true and false go in as typed; anything else, or \
                     anything in 'quotes', as text.",
                )
                .width(px(WIDTH))
                .child(form)
                .footer(
                    Button::new("cancel-params")
                        .label("Cancel")
                        .outline()
                        .xsmall()
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .footer(
                    Button::new("run-params")
                        .label("Run")
                        .xsmall()
                        .on_click(move |_, window, cx| run(window, cx)),
                )
        });
        if let Some((_, first)) = inputs.first() {
            let focus = first.read(cx).focus_handle(cx);
            focus.focus(window, cx);
        }
    }
}
