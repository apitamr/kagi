//! Editing a query's rows, when the query reads one table plainly (`kagi_core::editable_target`).

use gpui::{Context, Entity, SharedString, Window};
use kagi_core::{Changeset, Error, editable_target};
use ui::{CellEdit, PendingBar, Table, TableEvent, Toast, ToastVariant, WindowExt as _};

use super::{QueryTab, RunState, ended, refuse};
use crate::views::workspace::{
    ddl::confirm_statement,
    editing::{Editing, review_button, save_question},
    panes::{json_rows::Applied, review::review, values},
};

impl QueryTab {
    /// Whether edits to the rows wait to be saved.
    pub fn has_pending_changes(&self) -> bool {
        self.editing.as_ref().is_some_and(|e| !e.changes.is_empty())
    }

    /// Refuses (saying so) to replace rows whose edits aren't saved.
    pub(super) fn refuses_while_editing(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pending = self.has_pending_changes();
        if pending {
            refuse(
                "The rows have unsaved changes",
                "Apply or discard them first.",
                window,
                cx,
            );
        }
        pending
    }

    /// Makes the rows `result` shows editable, when `sql` allows it, else keeps why not.
    pub(super) fn follow_editing(
        &mut self,
        sql: Option<&str>,
        result: &kagi_core::ResultSet,
        cx: &mut Context<Self>,
    ) -> Option<kagi_core::EditTarget> {
        self.editing = None;
        self.read_only = None;
        self.shown_sql = sql.map(str::to_owned);
        // Only SQL can be told apart; another engine's commands just show.
        let sql = sql.filter(|_| self.dialect.is_some())?;
        let target = if self.session.refuses_changes() {
            Err("This connection is read only")
        } else {
            editable_target(self.catalog.read(cx), sql, result)
        };
        match target {
            Ok(target) => {
                self.editing = Some(Editing::new(
                    target.clone(),
                    result.clone(),
                    kagi_core::RowEdits::All,
                ));
                Some(target)
            }
            Err(reason) => {
                self.read_only = Some(reason);
                None
            }
        }
    }

    /// The grid's edits; any other event moves the viewers along.
    pub(super) fn on_grid_event(
        &mut self,
        grid: &Entity<Table>,
        event: &TableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TableEvent::CellEdited { row, column, value } => {
                self.on_cell_edited(grid, *row, *column, value, window, cx);
            }
            TableEvent::CellsEdited { edits } => self.on_cells_edited(grid, edits, cx),
            TableEvent::SortChange | TableEvent::FilterChange => {
                self.follow_chart(cx);
                cx.notify();
            }
            event if values::moves_cursor(event) => {
                self.maps.follow(grid, cx);
                self.follow_values(cx);
                self.follow_rows(window, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_cell_edited(
        &mut self,
        grid: &Entity<Table>,
        row: usize,
        column: usize,
        value: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editing) = self.editing.as_mut() {
            editing.edit_cell(grid, row, column, value, window, cx);
            self.json.invalidate();
            cx.notify();
        }
    }

    fn on_cells_edited(
        &mut self,
        grid: &Entity<Table>,
        edits: &[CellEdit],
        cx: &mut Context<Self>,
    ) {
        if let Some(editing) = self.editing.as_mut() {
            editing.edit_cells(grid, edits, cx);
            self.json.invalidate();
            cx.notify();
        }
    }

    /// Saves every pending change in one transaction, then runs the query again, once the user agrees.
    pub(super) fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_after(false, window, cx);
    }

    /// [`Self::apply`] from Review, where the changes were just shown.
    fn apply_reviewed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_after(true, window, cx);
    }

    /// `asked` when the user already saw the changes.
    fn apply_after(&mut self, asked: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.as_ref().filter(|e| e.saving.is_none()) else {
            return;
        };
        let question = save_question(
            self.session.safe_mode(),
            editing.changes.change_count(),
            &editing.target.table,
            asked,
        );
        let Some(question) = question else {
            self.apply_now(window, cx);
            return;
        };
        let this = cx.weak_entity();
        confirm_statement(
            question,
            move |window, cx| {
                this.update(cx, |this, cx| this.apply_now(window, cx)).ok();
            },
            window,
            cx,
        );
    }

    /// Shows the pending changes before and after, and as statements, with Apply at hand.
    pub(super) fn review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        review(
            self.editing.as_mut(),
            self.dialect,
            Self::apply_reviewed,
            window,
            cx,
        );
    }

    /// [`Self::apply`] without asking.
    fn apply_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        let Some(task) = editing.start_saving(&self.session, cx) else {
            cx.notify();
            return;
        };
        editing.saving = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = task.await;
            this.update_in(cx, |this, window, cx| {
                match outcome {
                    Ok(written) => {
                        this.editing = None;
                        this.show_saved(written, window, cx);
                    }
                    // Changes before the failure stay (CrateDB): show what is.
                    Err(error @ Error::PartlySaved { .. }) => {
                        this.editing = None;
                        window.push_toast(
                            cx,
                            Toast::new("Not every change was saved")
                                .description(error.to_string())
                                .variant(ToastVariant::Destructive),
                        );
                        this.run_shown_again("Not every change was saved".into(), window, cx);
                    }
                    Err(error) => {
                        if let Some(editing) = this.editing.as_mut() {
                            editing.saving = None;
                            editing.error = Some(error.to_string().into());
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn show_saved(&mut self, written: u64, window: &mut Window, cx: &mut Context<Self>) {
        let plural = if written == 1 { "" } else { "s" };
        self.run_shown_again(format!("Saved {written} row{plural}").into(), window, cx);
    }

    /// Runs the shown query again, outside the history, then `saved` in the status.
    fn run_shown_again(
        &mut self,
        saved: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sql) = self.shown_sql.clone() else {
            self.state = RunState::Done(saved);
            return;
        };
        let request = self.request(sql.clone(), cx);
        self.start(
            request,
            None,
            window,
            cx,
            move |this, outcome, window, cx| match outcome {
                Ok((result, _)) => {
                    this.show_result(&result, Some(&sql), window, cx);
                    RunState::Done(saved)
                }
                Err(error) => ended(error),
            },
        );
    }

    /// Drops every pending change; undo brings them back.
    fn discard(&mut self, cx: &mut Context<Self>) {
        self.step(Changeset::discard, cx);
    }

    /// Takes the latest change back.
    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) {
        self.step(Changeset::undo, cx);
    }

    /// Takes the latest undone change again.
    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        self.step(Changeset::redo, cx);
    }

    fn step(&mut self, step: fn(&mut Changeset) -> bool, cx: &mut Context<Self>) {
        let (Some(editing), Some(grid)) = (self.editing.as_mut(), self.results.as_ref()) else {
            return;
        };
        if editing.step(step) {
            editing.show(grid, cx);
            self.json.invalidate();
            cx.notify();
        }
    }

    /// Apply to rows: the edited JSON becomes the grid's pending changes, or says what is wrong with it.
    pub(crate) fn apply_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.json.edited(cx) else {
            return;
        };
        let (Some(editing), Some(grid)) = (self.editing.as_mut(), self.results.clone()) else {
            return;
        };
        if editing.saving.is_some() || self.state == RunState::Running {
            window.push_toast(
                cx,
                Toast::new("Still busy with the rows: try again when it ends"),
            );
            return;
        }
        match editing.apply_json(&grid, &text, cx) {
            Applied::Nothing => {
                window.push_toast(cx, Toast::new("The JSON changes nothing"));
            }
            Applied::Refused => cx.notify(),
            Applied::Changed => {
                self.json.invalidate();
                self.follow_json(Some(window), true, cx);
                cx.notify();
            }
        }
    }

    /// Revert: drops the typing and shows the rows again.
    pub(crate) fn revert_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.json.invalidate();
        self.follow_json(Some(window), true, cx);
        cx.notify();
    }

    /// The pending changes with Apply and Discard, once there are some.
    pub(super) fn render_pending_bar(&self, cx: &mut Context<Self>) -> Option<PendingBar> {
        let editing = self
            .editing
            .as_ref()
            .filter(|e| !e.changes.is_empty() || e.changes.can_undo())?;
        let bar = editing
            .pending_bar()
            .trailing(review_button(cx.listener(|this, _, window, cx| {
                this.review(window, cx);
            })))
            .on_apply(cx.listener(|this, _, window, cx| this.apply(window, cx)))
            .on_discard(cx.listener(|this, _, _, cx| this.discard(cx)));
        Some(if editing.changes.can_undo() {
            bar.on_undo(cx.listener(|this, _, _, cx| this.undo(cx)))
        } else {
            bar
        })
    }

    /// Why a save or an edit was refused, if the last one was.
    pub(super) fn edit_error(&self) -> Option<SharedString> {
        self.editing.as_ref().and_then(|e| e.error.clone())
    }
}

/// Hooks for the workspace tests, which drive editing without a pointer.
#[cfg(test)]
impl QueryTab {
    pub fn grid(&self) -> Option<Entity<Table>> {
        self.results.clone()
    }

    pub fn is_editable(&self) -> bool {
        self.editing.is_some()
    }

    pub fn read_only_reason(&self) -> Option<&'static str> {
        self.read_only
    }

    pub fn pending(&self) -> usize {
        self.editing
            .as_ref()
            .map_or(0, |e| e.changes.change_count())
    }

    pub fn test_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply(window, cx);
    }
}
