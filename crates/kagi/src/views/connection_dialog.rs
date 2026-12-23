//! The connection page's content: choose an engine, then fill in the form for it.

use gpui::{
    App, Context, Entity, EventEmitter, Focusable, IntoElement, Pixels, Render, SharedString,
    Subscription, Window, div, prelude::*,
};
use kagi_core::{DATABASE_TYPES, DatabaseType, Engine, UrlDraft, database_type_of};

use super::{
    connection_form::{ConnectionForm, ConnectionFormEvent, wide},
    engine_picker::{EnginePicker, EnginePickerEvent},
};

/// Width of the connection form, and of the dialogs on saved profiles.
pub const FORM_WIDTH: f32 = 480.;
/// The form's width where the SSH tunnel sits beside the database.
const WIDE_FORM_WIDTH: f32 = 900.;

enum Step {
    Choose(Entity<EnginePicker>),
    Fill(Entity<ConnectionForm>),
}

/// Hosts the engine choice and the form, passing the form's events on (except `Back`).
pub struct ConnectionDialog {
    step: Step,
    groups: Vec<String>,
    subscription: Subscription,
}

impl ConnectionDialog {
    /// Starts at the engine choice, with `selected`'s own type highlighted.
    pub fn choose_engine(selected: Engine, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let selected = database_type_of(selected).unwrap_or(&DATABASE_TYPES[0]);
        Self::choose_type(selected, window, cx)
    }

    fn choose_type(
        selected: &'static DatabaseType,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let picker = cx.new(|cx| EnginePicker::new(selected, window, cx));
        let subscription =
            cx.subscribe_in(&picker, window, |this, _, event, window, cx| match event {
                EnginePickerEvent::Chosen(database) => this.fill(database, window, cx),
                EnginePickerEvent::FromUrl(url) => this.fill_from_url(url, window, cx),
            });
        Self {
            step: Step::Choose(picker),
            groups: Vec::new(),
            subscription,
        }
    }

    /// Offers `groups` (the existing ones) in the form.
    #[must_use]
    pub fn with_groups(mut self, groups: Vec<String>) -> Self {
        self.groups = groups;
        self
    }

    /// Shows `form` directly, without the engine choice.
    pub fn with_form(
        form: Entity<ConnectionForm>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = Self::forward(&form, window, cx);
        Self {
            step: Step::Fill(form),
            groups: Vec::new(),
            subscription,
        }
    }

    /// Lays the current step out for a page `page` wide; the width it keeps to, or none where it fills the page.
    pub fn fit(&self, page: Pixels, cx: &mut App) -> Option<Pixels> {
        match &self.step {
            Step::Choose(picker) => picker.update(cx, |picker, _| picker.fit(page)),
            Step::Fill(form) => form.update(cx, |form, _| {
                let tabbed = if form.takes_ssh() {
                    WIDE_FORM_WIDTH
                } else {
                    FORM_WIDTH
                };
                Some(form.fit(page).unwrap_or(wide(tabbed)))
            }),
        }
    }

    /// The form, once its type is picked.
    pub fn form(&self) -> Option<&Entity<ConnectionForm>> {
        match &self.step {
            Step::Choose(_) => None,
            Step::Fill(form) => Some(form),
        }
    }

    /// The page's title for the current step.
    pub fn title(&self, cx: &App) -> SharedString {
        match &self.step {
            Step::Choose(_) => "New connection".into(),
            Step::Fill(form) => form.read(cx).title(),
        }
    }

    /// Focuses the current step. Call once it shows.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match &self.step {
            Step::Choose(picker) => {
                let handle = picker.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
            Step::Fill(form) => form.update(cx, |form, cx| form.focus(window, cx)),
        }
    }

    /// Goes on to the form for `database`.
    pub fn fill(
        &mut self,
        database: &'static DatabaseType,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = database.engine;
        let groups = self.groups.clone();
        let form = cx.new(|cx| {
            ConnectionForm::new(engine, window, cx)
                .for_type(database, cx)
                .with_back()
                .with_groups(groups)
        });
        self.show_form(form, window, cx);
    }

    /// Goes on to the form filled in from `url`.
    pub fn fill_from_url(&mut self, url: &UrlDraft, window: &mut Window, cx: &mut Context<Self>) {
        let groups = self.groups.clone();
        let form = cx.new(|cx| {
            ConnectionForm::from_url(url, window, cx)
                .with_back()
                .with_groups(groups)
        });
        self.show_form(form, window, cx);
    }

    fn show_form(
        &mut self,
        form: Entity<ConnectionForm>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.subscription = Self::forward(&form, window, cx);
        self.step = Step::Fill(form);
        self.changed(window, cx);
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Fill(form) = &self.step else {
            return;
        };
        let selected = form.read(cx).database_type().unwrap_or(&DATABASE_TYPES[0]);
        *self =
            Self::choose_type(selected, window, cx).with_groups(std::mem::take(&mut self.groups));
        self.changed(window, cx);
    }

    /// Redraws the window, as the title lives in the page's bar, outside this view.
    fn changed(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.refresh();
        self.focus(window, cx);
        cx.notify();
    }

    fn forward(
        form: &Entity<ConnectionForm>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            form,
            window,
            |this, _, event: &ConnectionFormEvent, window, cx| {
                if *event == ConnectionFormEvent::Back {
                    this.back(window, cx);
                } else {
                    cx.emit(event.clone());
                }
            },
        )
    }
}

impl EventEmitter<ConnectionFormEvent> for ConnectionDialog {}

impl Render for ConnectionDialog {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let step = match &self.step {
            Step::Choose(picker) => picker.clone().into_any_element(),
            Step::Fill(form) => form.clone().into_any_element(),
        };
        div().size_full().min_h_0().flex().flex_col().child(step)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn choose_then_fill_then_back_keeps_the_engine(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ui::init(cx);
        });
        let (dialog, cx) = cx.add_window_view(|window, cx| {
            ConnectionDialog::choose_engine(Engine::Sqlite, window, cx)
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        cx.update(|window, cx| {
            dialog.update(cx, |dialog, cx| dialog.focus(window, cx));
            let events = events.clone();
            cx.subscribe(&dialog, move |_, event: &ConnectionFormEvent, _| {
                events.borrow_mut().push(event.clone());
            })
            .detach();
        });
        let title =
            |cx: &mut gpui::VisualTestContext| dialog.read_with(cx, ConnectionDialog::title);
        assert_eq!(title(cx), "New connection");

        let pick = |name: &'static str, cx: &mut gpui::VisualTestContext| {
            dialog.update(cx, |d, cx| {
                if let Step::Choose(picker) = &d.step {
                    picker.update(cx, |p, cx| p.select(name, cx));
                }
            });
        };
        pick("SQLite", cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(title(cx), "New SQLite connection");

        let form = dialog.read_with(cx, |d, _| match &d.step {
            Step::Fill(form) => form.clone(),
            Step::Choose(_) => panic!("expected the form"),
        });
        form.update(cx, |_, cx| cx.emit(ConnectionFormEvent::Back));
        assert_eq!(title(cx), "New connection");
        dialog.read_with(cx, |d, cx| {
            let Step::Choose(picker) = &d.step else {
                panic!("expected the picker");
            };
            assert_eq!(picker.read(cx).selected().engine, Engine::Sqlite);
        });
        assert_eq!(*events.borrow(), vec![], "Back is handled, not forwarded");
    }
}
