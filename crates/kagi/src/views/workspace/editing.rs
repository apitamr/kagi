/*!
 * Editing a table's rows in a grid, a table tab's or a query's: the loaded
 * result and the changes waiting to be saved.
 */

use std::collections::BTreeSet;

use gpui::{App, ClickEvent, Entity, IntoElement, SharedString, Task, Window, div};
use kagi_core::{Changeset, EditTarget, Result, ResultSet, RowEdits, SafeMode, TableDef};
use ui::{Button, CellEdit, DEFAULT_CELL, IconName, PendingBar, Table, prelude::*};

use super::ddl::{Question, Warning};
use crate::state::session::{LiveSession, RunId};
use crate::views::workspace::panes::results::{cell_input, input_cell, value_cell};

/// The table a table tab shows.
#[derive(Debug, Clone)]
pub struct TableSource {
    /// The table's namespace (`main`, `public`).
    pub namespace: String,
    /// The table as the catalog describes it.
    pub table: TableDef,
}

/// An editable result and its pending changes.
pub struct Editing {
    /// Where the changes go.
    pub target: EditTarget,
    /// The result as loaded: original values and primary keys.
    pub base: ResultSet,
    /// The changes not saved yet.
    pub changes: Changeset,
    /// The running save; `Some` while the changes are being written.
    pub saving: Option<Task<()>>,
    run: Option<RunId>,
    /// Why the last save (or another action) was refused.
    pub error: Option<SharedString>,
}

impl Editing {
    /// Editing `base`, as loaded for `target`, with nothing changed yet.
    pub fn new(target: EditTarget, base: ResultSet, allowed: RowEdits) -> Self {
        Self {
            changes: Changeset::new(base.rows.len()).with_edits(allowed),
            target,
            base,
            saving: None,
            run: None,
            error: None,
        }
    }

    /// The loaded rows with their edits, then the added rows (unset cells show as DEFAULT).
    pub fn grid_rows(&self) -> Vec<Vec<SharedString>> {
        let width = self.base.columns.len();
        let mut rows: Vec<Vec<SharedString>> = self
            .base
            .rows
            .iter()
            .enumerate()
            .map(|(row, values)| {
                values
                    .iter()
                    .enumerate()
                    .map(|(col, value)| {
                        self.changes
                            .updated_value(row, col)
                            .map_or_else(|| value_cell(value), input_cell)
                    })
                    .collect()
            })
            .collect();
        for row in self.base.rows.len()..self.changes.row_count() {
            rows.push(
                (0..width)
                    .map(|col| {
                        self.changes
                            .added_value(row, col)
                            .map_or_else(|| DEFAULT_CELL.into(), input_cell)
                    })
                    .collect(),
            );
        }
        rows
    }

    /**
     * Keeps a cell edit from `grid` as a pending change, or turns it down with the
     * reason; whether it was kept.
     */
    pub fn edit_cell(
        &mut self,
        grid: &Entity<Table>,
        row: usize,
        column: usize,
        value: &SharedString,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let original = self.base.rows.get(row).and_then(|cells| cells.get(column));
        match self
            .changes
            .set_cell(row, column, cell_input(value), original)
        {
            Ok(()) => {
                self.error = None;
                let marked = self.changes.marked_cells();
                grid.update(cx, |grid, cx| {
                    grid.set_cell(row, column, value.clone(), cx);
                    grid.set_marked_cells(marked, cx);
                });
                true
            }
            Err(reason) => {
                grid.update(cx, |grid, cx| grid.reject_edit(reason, window, cx));
                false
            }
        }
    }

    /**
     * A fill, paste or clear of a cell range, each cell kept like a single edit; rows marked
     * for deletion and cells holding a column default are left as they are and said so.
     */
    pub fn edit_cells(&mut self, grid: &Entity<Table>, edits: &[CellEdit], cx: &mut App) {
        let copyable = |edit: &&CellEdit| edit.value != DEFAULT_CELL;
        let base = &self.base;
        // One step for undo, however many cells.
        let mut outcomes = self
            .changes
            .set_cells(edits.iter().filter(copyable).map(|edit| {
                let original = base
                    .rows
                    .get(edit.row)
                    .and_then(|cells| cells.get(edit.column));
                (edit.row, edit.column, cell_input(&edit.value), original)
            }))
            .into_iter();
        // The first cell left alone, in the order pasted, gives the reason.
        let mut accepted = Vec::with_capacity(edits.len());
        let mut refused = None;
        for edit in edits {
            let outcome = if copyable(&edit) {
                outcomes.next().unwrap_or(Ok(()))
            } else {
                Err("A column default has no value to copy yet")
            };
            match outcome {
                Ok(()) => accepted.push(edit.clone()),
                Err(reason) => refused = refused.or(Some(reason)),
            }
        }
        let skipped = edits.len() - accepted.len();
        self.error = refused.map(|reason| match skipped {
            1 => format!("1 cell was left as it was. {reason}").into(),
            n => format!("{n} cells were left as they were. {reason}").into(),
        });
        let marked = self.changes.marked_cells();
        grid.update(cx, |grid, cx| {
            grid.set_cells(accepted, cx);
            grid.set_marked_cells(marked, cx);
        });
    }

    /// Runs `step` (undo, redo, discard) unless a save is running; whether it changed something.
    pub fn step(&mut self, step: fn(&mut Changeset) -> bool) -> bool {
        let stepped = self.saving.is_none() && step(&mut self.changes);
        if stepped {
            self.error = None;
        }
        stepped
    }

    /**
     * Takes the edits `before` still held past its first `done` changes (a save that stopped
     * partway), moved onto this reloaded result; nothing when it edits another table.
     */
    pub fn carry_from(&mut self, before: &Editing, done: usize) {
        if before.target == self.target {
            self.changes = before
                .changes
                .carried(done, &before.target, &before.base, &self.base);
        }
    }

    /// Rewrites every row of `grid` from the loaded result and the changes.
    pub fn show(&self, grid: &Entity<Table>, cx: &mut App) {
        let rows = self.grid_rows();
        grid.update(cx, |grid, cx| grid.set_rows(rows, cx));
        self.show_marks(grid, cx);
    }

    /// Shows in `grid` which cells and rows hold pending changes.
    pub fn show_marks(&self, grid: &Entity<Table>, cx: &mut App) {
        let marked = self.changes.marked_cells();
        let deleted: Vec<usize> = self.changes.deleted_rows().collect();
        grid.update(cx, |grid, cx| {
            grid.set_marked_cells(marked, cx);
            grid.set_deleted_rows(deleted, cx);
        });
    }

    /**
     * Starts saving every pending change in one transaction; `None` when there is nothing to
     * save, a save is running, or the changes can't be written (the reason kept in `error`).
     */
    pub fn start_saving(&mut self, session: &LiveSession, cx: &App) -> Option<Task<Result<u64>>> {
        if self.saving.is_some() {
            return None;
        }
        match self.changes.changes(&self.target, &self.base) {
            Ok(changes) if changes.is_empty() => None,
            Ok(changes) => {
                self.error = None;
                let (run, task) = session.apply(self.target.clone(), changes, cx);
                self.run = Some(run);
                Some(task)
            }
            Err(reason) => {
                self.error = Some(reason.into());
                None
            }
        }
    }

    /// The running save's run, for [`stop_run`] to stop.
    pub fn saving_run(&self) -> Option<RunId> {
        self.saving.as_ref().and(self.run)
    }

    /**
     * For Review: the touched rows as loaded, those rows as saving leaves them with the
     * added rows, and the primary key's columns, which match them up.
     */
    pub fn review_rows(&self) -> (ui::ResultSet, ui::ResultSet, Vec<SharedString>) {
        let columns: Vec<SharedString> = self
            .base
            .columns
            .iter()
            .map(|column| column.name.clone().into())
            .collect();
        let key = self
            .target
            .key_columns()
            .filter_map(|ix| columns.get(ix).cloned())
            .collect();
        let edited = self.changes.edited_rows();
        let grid = self.grid_rows();
        let before = edited
            .iter()
            .copied()
            .chain(self.changes.deleted_rows())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|row| self.base.rows.get(row))
            .map(|values| values.iter().map(value_cell).collect())
            .collect();
        let after = edited
            .into_iter()
            .chain(self.changes.kept_added())
            .filter_map(|row| grid.get(row).cloned())
            .collect();
        (
            ui::ResultSet::new(columns.clone(), before),
            ui::ResultSet::new(columns, after),
            key,
        )
    }

    /// The pending changes for a pending bar, its buttons left to the tab.
    pub fn pending_bar(&self) -> PendingBar {
        PendingBar::new("pending-changes")
            .changes(self.changes.change_count())
            .rows(self.changes.changed_row_count())
            .applying(self.saving.is_some())
    }
}

/**
 * What to ask before `count` changes to `table` are saved: the safe mode's question where
 * it asks, else Settings' "Save edits" warning, unless already `asked`.
 */
pub fn save_question(mode: SafeMode, count: usize, table: &str, asked: bool) -> Option<Question> {
    let warning = if mode.asks() {
        Warning::SafeMode(mode)
    } else if asked {
        return None;
    } else {
        Warning::SaveEdits
    };
    let noun = if count == 1 { "change" } else { "changes" };
    Some(Question {
        warning,
        title: format!("Apply {count} {noun} to \u{201c}{table}\u{201d}?").into(),
        description: if mode.asks() {
            "This connection asks before anything that changes data."
        } else {
            "Settings' Warnings can stop this question."
        }
        .into(),
        sql: None,
        action: "Apply",
        destructive: false,
    })
}

/**
 * Asks `session` to stop run `id`; a request that can't be sent says so in a toast
 * titled `failed`.
 */
pub fn stop_run(
    session: &LiveSession,
    id: RunId,
    failed: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    let task = session.cancel(id, cx);
    window
        .spawn(cx, async move |cx| {
            if let Err(error) = task.await {
                cx.update(|window, cx| {
                    window.push_toast(
                        cx,
                        Toast::new(failed)
                            .description(error.to_string())
                            .variant(ToastVariant::Destructive),
                    );
                })
                .ok();
            }
        })
        .detach();
}

/// The pending bar's Review button, which opens [`crate::views::workspace::panes::review`].
pub fn review_button(
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div().debug_selector(|| "review-changes".into()).child(
        Button::new("review-changes")
            .label("Review")
            .icon(IconName::Eye)
            .ghost()
            .xsmall()
            .tooltip("See the rows before and after, and the statements Apply runs")
            .on_click(on_click),
    )
}

#[cfg(test)]
mod tests {
    use kagi_core::{Column, ColumnDef, TableKind, Value};

    use super::*;

    #[test]
    fn saving_asks_the_safe_mode_s_question_else_the_warning_once() {
        let warning = |mode, asked| save_question(mode, 2, "users", asked).map(|q| q.warning);
        assert_eq!(warning(SafeMode::Off, false), Some(Warning::SaveEdits));
        assert_eq!(warning(SafeMode::Off, true), None);
        for mode in [SafeMode::Ask, SafeMode::Approve] {
            assert_eq!(warning(mode, false), Some(Warning::SafeMode(mode)));
            assert_eq!(warning(mode, true), Some(Warning::SafeMode(mode)));
        }
        let question = save_question(SafeMode::Off, 1, "users", false).unwrap();
        assert_eq!(
            question.title.as_ref(),
            "Apply 1 change to \u{201c}users\u{201d}?"
        );
        assert_eq!(
            save_question(SafeMode::Ask, 3, "users", false)
                .unwrap()
                .title
                .as_ref(),
            "Apply 3 changes to \u{201c}users\u{201d}?"
        );
    }

    fn editing() -> Editing {
        let column = |name: &str, key: bool| ColumnDef {
            name: name.into(),
            data_type: if key { "integer" } else { "text" }.into(),
            nullable: !key,
            primary_key: key,
        };
        let table = TableDef {
            name: "users".into(),
            kind: TableKind::Table,
            columns: vec![column("id", true), column("name", false)],
            publish: None,
            caution: None,
        };
        let base = ResultSet {
            columns: ["id", "name"]
                .map(|name| Column {
                    name: name.into(),
                    data_type: None,
                })
                .to_vec(),
            rows: (1..=3)
                .map(|id| vec![Value::Int(id), Value::Text(format!("user {id}"))])
                .collect(),
            ..ResultSet::default()
        };
        let target = EditTarget::for_result(None, &table, &base).expect("keyed by id");
        Editing::new(target, base, RowEdits::All)
    }

    fn cells(rows: &[Vec<SharedString>]) -> Vec<Vec<&str>> {
        rows.iter()
            .map(|row| row.iter().map(SharedString::as_ref).collect())
            .collect()
    }

    #[test]
    fn edits_not_yet_written_come_back_on_the_reloaded_page() {
        let mut before = editing();
        before.changes.toggle_deleted(&[0]);
        before
            .changes
            .set_cell(2, 1, Some("third".into()), None)
            .unwrap();
        // The delete stayed written; reloaded, user 3 is the second row.
        let mut after = editing();
        after.base.rows.remove(0);
        after.changes = Changeset::new(2);
        after.carry_from(&before, 1);
        assert_eq!(
            cells(&after.grid_rows()),
            [vec!["2", "user 2"], vec!["3", "third"]]
        );
        assert_eq!(after.changes.marked_cells(), [(1, 1)]);
    }

    #[test]
    fn review_rows_hold_only_the_rows_the_changes_touch() {
        let mut editing = editing();
        let original = Value::Text("user 1".into());
        editing
            .changes
            .set_cell(0, 1, Some("anna".into()), Some(&original))
            .unwrap();
        editing.changes.toggle_deleted(&[1]);
        let added = editing.changes.add_row().unwrap();
        editing
            .changes
            .set_cell(added, 1, Some("cy".into()), None)
            .unwrap();

        let (before, after, key) = editing.review_rows();
        assert_eq!(key, ["id"]);
        assert_eq!(
            cells(&before.rows),
            [["1", "user 1"], ["2", "user 2"]],
            "the edited row and the deleted one, as loaded; row 3 is untouched"
        );
        assert_eq!(
            cells(&after.rows),
            [["1", "anna"], [DEFAULT_CELL, "cy"]],
            "the edited row as saved, then the added one"
        );
    }

    #[test]
    fn an_added_row_marked_for_deletion_is_left_out() {
        let mut editing = editing();
        let added = editing.changes.add_row().unwrap();
        editing.changes.toggle_deleted(&[added]);
        let (before, after, _) = editing.review_rows();
        assert_eq!(before.rows, Vec::<Vec<SharedString>>::new());
        assert_eq!(after.rows, Vec::<Vec<SharedString>>::new());
    }
}
