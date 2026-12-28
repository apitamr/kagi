//! A query tab opened on an object's definition can save its text back in place of the object.

use gpui::{App, Context, SharedString, Window};
use kagi_core::{DbObject, FailedRun, Replacement, replace_plan, saves_back};
use ui::prelude::*;

use super::{QueryTab, QueryTabEvent, RunState, refuse, tool};
use crate::state::session::READ_ONLY;
use crate::views::workspace::ddl::{Question, Warning, confirm_statement, failed};

impl QueryTab {
    /// Marks the tab as holding `object`'s definition, which Save to database writes back.
    pub fn set_definition(&mut self, object: DbObject, cx: &mut Context<Self>) {
        self.object = Some(object);
        cx.notify();
    }

    /// The statements that save the text back, and the object's name; or why it can't be.
    fn plan_definition(&self, cx: &App) -> Option<Result<(Replacement, SharedString), String>> {
        let (object, dialect) = (self.object.as_ref()?, self.dialect?);
        if self.session.refuses_changes() {
            return Some(Err(READ_ONLY.into()));
        }
        let text = self.editor.read(cx).text();
        let server = self.session.server(dialect);
        Some(replace_plan(server, object, text).map(|plan| (plan, object.name().to_owned().into())))
    }

    fn save_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (replacement, name) = match self.plan_definition(cx) {
            Some(Ok(planned)) => planned,
            Some(Err(why)) => return refuse("This can't be saved back", why, window, cx),
            None => return,
        };
        let Replacement { plan, warning } = replacement;
        let question = Question {
            warning: Warning::Review,
            title: format!("Save \u{201c}{name}\u{201d} to the database?").into(),
            description: warning
                .unwrap_or("It replaces what the database has now.")
                .into(),
            sql: Some(plan.statements.join(";\n")),
            action: "Save",
            destructive: warning.is_some(),
        };
        let this = cx.weak_entity();
        confirm_statement(
            question,
            move |window, cx| {
                this.update(cx, |this, cx| this.run_plan(plan, name, window, cx))
                    .ok();
            },
            window,
            cx,
        );
    }

    fn run_plan(
        &mut self,
        plan: kagi_core::AlterPlan,
        name: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self.session.alter(plan, cx);
        self.state = RunState::Running;
        self.failed = None;
        let text = self.text(cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let saved = task.await;
            this.update_in(cx, |this, window, cx| {
                match saved {
                    Ok(()) => {
                        let saved: SharedString = format!("Saved \u{201c}{name}\u{201d}").into();
                        this.state = RunState::Done(saved.clone());
                        window.push_toast(cx, Toast::new(saved).variant(ToastVariant::Success));
                        cx.emit(QueryTabEvent::SchemaMayHaveChanged);
                    }
                    Err(error) => {
                        this.state = RunState::Failed(error.to_string().into());
                        this.failed = FailedRun::new(text, &error);
                        window.push_toast(cx, failed(&error));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Save to database, on a tab holding a definition that saves back.
    pub(super) fn render_save_definition(&self, cx: &mut Context<Self>) -> Option<Button> {
        let object = self
            .object
            .as_ref()
            .filter(|o| saves_back(o) && self.dialect.is_some())?;
        let tip = match object {
            DbObject::View { .. } => "Save this view's definition to the database",
            _ => "Save this routine's definition to the database",
        };
        Some(
            tool(
                "save-definition",
                "Save to database",
                IconName::Upload,
                tip,
                "",
            )
            .disabled(self.state == RunState::Running)
            .on_click(cx.listener(|this, _, window, cx| this.save_definition(window, cx))),
        )
    }
}

/// Hooks for the workspace tests, which save without the pointer.
#[cfg(test)]
impl QueryTab {
    /// The object whose definition the tab holds.
    pub fn definition(&self) -> Option<&DbObject> {
        self.object.as_ref()
    }

    /// Saves the definition back as the dialog's Save would; why not, if it can't be.
    pub fn test_save_definition(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        match self.plan_definition(cx)? {
            Ok((replacement, name)) => {
                self.run_plan(replacement.plan, name, window, cx);
                None
            }
            Err(why) => Some(why),
        }
    }
}
