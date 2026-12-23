//! Editing the shown table's rows: cell edits, added and deleted rows, saving or discarding them.

use gpui::{Context, Div, Entity, SharedString, Window, div, prelude::*};
use kagi_core::{Changeset, Dialect, Error, deleted_folders};
use ui::prelude::*;

use super::TableTab;
use crate::views::workspace::{
    ddl::{Question, Warning, confirm_statement},
    editing::{Editing, review_button, save_question, stop_run},
    panes::review::review,
};

impl TableTab {
    /// A cell edit from the grid: kept as a pending change, or turned down with the reason.
    pub(super) fn on_cell_edited(
        &mut self,
        table: &Entity<Table>,
        row: usize,
        column: usize,
        value: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        if editing.edit_cell(table, row, column, value, window, cx) {
            self.notice = None;
        }
        cx.notify();
    }

    /// A fill, paste or clear of a cell range (see `Editing::edit_cells`).
    pub(super) fn on_cells_edited(
        &mut self,
        table: &Entity<Table>,
        edits: &[CellEdit],
        cx: &mut Context<Self>,
    ) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        editing.edit_cells(table, edits, cx);
        self.notice = None;
        cx.notify();
    }

    /// Appends an empty row and returns its index; `None` when the table can't be edited or is busy.
    fn add_row(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        if self.is_busy() {
            return None;
        }
        let editing = self.editing.as_mut()?;
        let row = editing.changes.add_row()?;
        editing.error = None;
        self.notice = None;
        self.refresh_grid(cx);
        Some(row)
    }

    /// A double-click past the last row opens `column` of a new row; an untouched new row is reused.
    pub(super) fn start_new_row(
        &mut self,
        grid: &Entity<Table>,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        let blank = self
            .editing
            .as_ref()
            .and_then(|editing| editing.changes.blank_last_row());
        let Some(row) = blank.or_else(|| self.add_row(cx)) else {
            return;
        };
        grid.update(cx, |grid, cx| grid.edit_cell(row, column, window, cx));
    }

    /// Marks the selected cells' rows for deletion, or keeps them again when they all are.
    fn toggle_deleted(&mut self, cx: &mut Context<Self>) {
        let rows = self
            .grid
            .as_ref()
            .and_then(|table| table.read(cx).selected_range())
            .map_or_default(|range| range.rows);
        self.delete_rows(&rows, cx);
    }

    fn delete_rows(&mut self, rows: &[usize], cx: &mut Context<Self>) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        if rows.is_empty() {
            editing.error = Some("Select the rows to delete first".into());
        } else {
            editing.changes.toggle_deleted(rows);
            editing.error = None;
            self.notice = None;
        }
        self.sync_marks(cx);
        cx.notify();
    }

    /// Saves every pending change in one transaction, then reloads the rows, once the user agrees.
    pub(super) fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_after(false, window, cx);
    }

    /// [`Self::apply`] from Review, where the changes were just shown.
    fn apply_reviewed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_after(true, window, cx);
    }

    /// Asks about deleted folders first; `asked` when the user already saw the changes.
    fn apply_after(&mut self, asked: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = self.folder_question() else {
            self.apply_asked(asked, window, cx);
            return;
        };
        let this = cx.weak_entity();
        confirm_statement(
            question,
            move |window, cx| {
                this.update(cx, |this, cx| this.apply_asked(true, window, cx))
                    .ok();
            },
            window,
            cx,
        );
    }

    fn folder_question(&self) -> Option<Question> {
        let editing = self.editing.as_ref().filter(|e| e.saving.is_none())?;
        let changes = editing
            .changes
            .changes(&editing.target, &editing.base)
            .ok()?;
        let folders = deleted_folders(&changes).count();
        let noun = if folders == 1 { "folder" } else { "folders" };
        (folders > 0).then(|| Question {
            warning: Warning::Drop,
            title: format!("Delete {folders} {noun} and everything in them?").into(),
            description: "Every object under them is deleted, in their folders too. \
                          This can't be undone."
                .into(),
            sql: None,
            action: "Delete",
            destructive: true,
        })
    }

    /// [`Self::apply`] once any folder's delete was agreed to.
    fn apply_asked(&mut self, asked: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.as_ref().filter(|e| e.saving.is_none()) else {
            return;
        };
        let question = save_question(
            self.session.safe_mode(),
            editing.changes.change_count(),
            &self.source.table.name,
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
            Dialect::of(self.engine),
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
                        // Rows were added or deleted: count them again.
                        this.forget_total();
                        let plural = if written == 1 { "" } else { "s" };
                        this.notice = Some(format!("Saved {written} row{plural}").into());
                        this.load(window, cx);
                    }
                    // Some changes may be done (object storage can't tell, CrateDB says): show what is.
                    Err(error)
                        if !this.engine.saves_whole()
                            || matches!(error, Error::PartlySaved { .. }) =>
                    {
                        // What wasn't written yet comes back once the page shows what was.
                        let left = this.editing.take();
                        if let (Error::PartlySaved { done, .. }, Some(mut left)) = (&error, left) {
                            left.saving = None;
                            this.carried = Some((left, *done));
                        }
                        this.forget_total();
                        let toast = if matches!(error, Error::Cancelled) {
                            Toast::new("Stopped")
                                .description(
                                    "What was saved before it stays: the rows show what is there now.",
                                )
                                .variant(ToastVariant::Warning)
                        } else {
                            let rest = if this.carried.is_some() {
                                " The rest are still pending."
                            } else {
                                ""
                            };
                            Toast::new("Not every change was saved")
                                .description(format!("{error}{rest}"))
                                .variant(ToastVariant::Destructive)
                        };
                        window.push_toast(cx, toast);
                        this.load(window, cx);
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

    /// Stops the running save part way, where what it did stays done (object storage's deletes).
    fn stop_saving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.editing.as_ref().and_then(Editing::saving_run) {
            stop_run(&self.session, id, "Could not stop", window, cx);
        }
    }

    /// Drops every pending change; undo brings them back.
    fn discard(&mut self, cx: &mut Context<Self>) {
        if let Some(editing) = self.editing.as_mut().filter(|e| e.saving.is_none()) {
            editing.error = None;
            cx.notify();
        }
        self.step(Changeset::discard, cx);
    }

    /// Takes the latest change back; ignored while saving.
    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) {
        self.step(Changeset::undo, cx);
    }

    /// Takes the latest undone change again.
    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        self.step(Changeset::redo, cx);
    }

    fn step(&mut self, step: fn(&mut Changeset) -> bool, cx: &mut Context<Self>) {
        if self
            .editing
            .as_mut()
            .is_some_and(|editing| editing.step(step))
        {
            self.notice = None;
            self.refresh_grid(cx);
        }
    }

    /// Rewrites every grid row from the loaded result and the changes.
    pub(super) fn refresh_grid(&mut self, cx: &mut Context<Self>) {
        if let (Some(editing), Some(table)) = (self.editing.as_ref(), self.grid.as_ref()) {
            editing.show(table, cx);
            cx.notify();
        }
        self.json.invalidate();
        self.follow_json(None, false, cx);
    }

    fn sync_marks(&mut self, cx: &mut Context<Self>) {
        if let (Some(editing), Some(table)) = (self.editing.as_ref(), self.grid.as_ref()) {
            editing.show_marks(table, cx);
        }
        self.json.invalidate();
        self.follow_json(None, false, cx);
    }

    /// Add row (where rows aren't only deleted) and Delete rows, for an editable grid.
    pub(super) fn render_edit_actions(&self, busy: bool, cx: &mut Context<Self>) -> Option<Div> {
        let adds = self.editing.as_ref()?.changes.edits_cells();
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                .when(adds, |actions| {
                    actions.child(
                        Button::new("add-row")
                            .label("Add row")
                            .icon(IconName::Plus)
                            .outline()
                            .xsmall()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.add_row(cx);
                            })),
                    )
                })
                .child(
                    Button::new("delete-rows")
                        .label("Delete rows")
                        .icon(IconName::Trash)
                        .outline()
                        .xsmall()
                        .disabled(busy)
                        .tooltip("Mark the selected rows for deletion, or keep them again")
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_deleted(cx))),
                ),
        )
    }

    /// The pending changes with Apply and Discard, for an editable grid.
    pub(super) fn render_pending_bar(&self, cx: &mut Context<Self>) -> Option<PendingBar> {
        let editing = self.editing.as_ref()?;
        let bar = editing
            .pending_bar()
            .trailing(review_button(cx.listener(|this, _, window, cx| {
                this.review(window, cx);
            })))
            .on_apply(cx.listener(|this, _, window, cx| this.apply(window, cx)))
            .on_discard(cx.listener(|this, _, _, cx| this.discard(cx)));
        // A save that keeps what it did (a long delete) can stop between steps.
        let bar = if self.session.saves_whole(self.engine) {
            bar
        } else {
            bar.on_stop(cx.listener(|this, _, window, cx| this.stop_saving(window, cx)))
        };
        Some(if editing.changes.can_undo() {
            bar.on_undo(cx.listener(|this, _, _, cx| this.undo(cx)))
        } else {
            bar
        })
    }
}

/// Hooks for the workspace tests, which drive editing without a pointer.
#[cfg(test)]
impl TableTab {
    pub fn grid(&self) -> Option<Entity<Table>> {
        self.grid.clone()
    }

    pub fn is_editable(&self) -> bool {
        self.editing.is_some()
    }

    pub fn pending(&self) -> usize {
        self.editing
            .as_ref()
            .map_or(0, |e| e.changes.change_count())
    }

    pub fn edit_error(&self) -> Option<SharedString> {
        self.editing.as_ref().and_then(|e| e.error.clone())
    }

    pub fn notice(&self) -> Option<SharedString> {
        self.notice.clone()
    }

    pub fn test_add_row(&mut self, cx: &mut Context<Self>) {
        self.add_row(cx);
    }

    pub fn test_delete_rows(&mut self, rows: &[usize], cx: &mut Context<Self>) {
        self.delete_rows(rows, cx);
    }

    pub fn test_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply(window, cx);
    }

    pub fn is_saving(&self) -> bool {
        self.editing.as_ref().is_some_and(|e| e.saving.is_some())
    }

    /// Its session, to stop a save from another thread as Stop does.
    pub fn live_session(&self) -> crate::state::session::LiveSession {
        self.session.clone()
    }

    pub fn test_discard(&mut self, cx: &mut Context<Self>) {
        self.discard(cx);
    }
}
