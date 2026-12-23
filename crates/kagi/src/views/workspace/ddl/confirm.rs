//! The warning before a drop or truncate, in the system's alert.

use gpui::{AnyElement, App, IntoElement, PromptLevel, SharedString, Window, div, prelude::*, px};
use kagi_core::SafeMode;
use ui::{Toast, ToastVariant, prelude::*};

use crate::{platform::approval, state::app_settings, windows::confirm};

/// Which of Settings' Warnings a statement's question is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Warning {
    /// Dropping or emptying an object.
    Drop,
    /// An `UPDATE` or `DELETE` with no `WHERE`.
    EveryRow,
    /// Saving a grid's edits.
    SaveEdits,
    /// A change on a connection whose safe mode (this one) asks first: always asked.
    SafeMode(SafeMode),
    /// Statements shown to check before they run: always, as a review, not a warning.
    Review,
}

impl Warning {
    fn asks(self, cx: &App) -> bool {
        let confirm = app_settings::confirm(cx);
        match self {
            Self::Drop => confirm.drop_objects,
            Self::EveryRow => confirm.unbounded_writes,
            Self::SaveEdits => confirm.save_edits,
            Self::SafeMode(_) | Self::Review => true,
        }
    }
}

/// A question before a statement runs.
pub struct Question {
    /// Which of Settings' Warnings it is.
    pub warning: Warning,
    /// What is asked.
    pub title: SharedString,
    /// What follows from it.
    pub description: SharedString,
    /// The statements as they will run, if there are some to show.
    pub sql: Option<String>,
    /// The button that runs them.
    pub action: &'static str,
    /// Whether the alert warns: what it runs can't be undone.
    pub destructive: bool,
}

/// Asks `question` and runs `on_confirm` when agreed; at once with its warning turned off.
pub fn confirm_statement(
    question: Question,
    on_confirm: impl FnOnce(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    confirm_choice(
        question,
        None,
        move |_, window, cx| on_confirm(window, cx),
        window,
        cx,
    );
}

/// [`confirm_statement`] with a second action: `on_choice` gets 0 for its own, 1 for `other`.
pub fn confirm_choice(
    question: Question,
    other: Option<&'static str>,
    on_choice: impl FnOnce(usize, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    if let Warning::SafeMode(mode) = question.warning
        && mode.approves()
    {
        let approved = move |choice: usize, window: &mut Window, cx: &mut App| {
            once_approved(move |window, cx| on_choice(choice, window, cx), window, cx);
        };
        ask(question, other, approved, window, cx);
    } else {
        ask(question, other, on_choice, window, cx);
    }
}

fn ask(
    question: Question,
    other: Option<&'static str>,
    on_choice: impl FnOnce(usize, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    if !question.warning.asks(cx) {
        // Out of the caller's update, which `on_choice` goes back into.
        window.defer(cx, move |window, cx| on_choice(0, window, cx));
        return;
    }
    let Question {
        title,
        description,
        sql,
        action,
        destructive,
        ..
    } = question;
    let level = if destructive {
        PromptLevel::Warning
    } else {
        PromptLevel::Info
    };
    let detail = confirm::with_statements(&description, sql.as_slice());
    let actions: Vec<&str> = std::iter::once(action).chain(other).collect();
    confirm::choose(level, &title, &detail, &actions, on_choice, window, cx);
}

fn once_approved(
    on_confirm: impl FnOnce(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let handle = window.window_handle();
    let approval = approval::approve(cx);
    cx.spawn(async move |cx| {
        let approved = approval.await;
        handle
            .update(cx, |_, window, cx| match approved {
                Ok(()) => on_confirm(window, cx),
                Err(refusal) => {
                    window.push_toast(
                        cx,
                        Toast::new("Not approved")
                            .description(format!("{refusal} Nothing ran."))
                            .variant(ToastVariant::Warning),
                    );
                }
            })
            .ok();
    })
    .detach();
}

/// A dialog's Cancel, which closes it.
pub fn cancel_button(id: &'static str) -> Button {
    Button::new(id)
        .label("Cancel")
        .outline()
        .xsmall()
        .on_click(|_, window, cx| window.close_dialog(cx))
}

/// What a form makes, and so how its preview shows it.
#[derive(Clone, Copy)]
pub enum Made {
    /// A statement, run as shown.
    Statement,
    /// A key (object storage's folder), shown as it is: no statement.
    Key,
}

/// What a form makes as it will be made, or why nothing yet, under it.
pub fn preview(
    id: &'static str,
    made: Made,
    statement: &Result<String, String>,
    cx: &App,
) -> AnyElement {
    match statement {
        Ok(text) => {
            let line = match made {
                Made::Statement => format!("{text};"),
                Made::Key => text.clone(),
            };
            statements_block(id, vec![line.into()], cx).into_any_element()
        }
        Err(why) => div()
            .text_xs()
            .text_color(cx.theme().colors.muted_foreground)
            .child(SharedString::from(why.clone()))
            .into_any_element(),
    }
}

/// Statements as they will run, in a muted scrolling box.
pub fn statements_block(
    id: &'static str,
    sql: Vec<SharedString>,
    cx: &App,
) -> impl IntoElement + use<> {
    let c = cx.theme().colors;
    div()
        .id(id)
        .max_h(px(320.))
        .overflow_y_scroll()
        .p_2()
        .rounded(cx.theme().radius(Radius::Md))
        .bg(c.muted)
        .flex()
        .flex_col()
        .gap_1()
        .text_xs()
        .children(sql)
}
