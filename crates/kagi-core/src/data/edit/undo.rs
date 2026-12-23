//! Undo and redo for a [`Changeset`]: each action keeps the state before it.

use super::{Changeset, Edits};

const UNDO_LIMIT: usize = 200;

impl Changeset {
    /// Drops every change, as one step undo can take back; false when there was none.
    pub fn discard(&mut self) -> bool {
        let before = std::mem::take(&mut self.edits);
        let dropped = before != self.edits;
        self.record(before);
        dropped
    }

    /// Takes the latest step back. False when there is none.
    pub fn undo(&mut self) -> bool {
        let Some(earlier) = self.past.pop_back() else {
            return false;
        };
        self.future
            .push(std::mem::replace(&mut self.edits, earlier));
        true
    }

    /// Takes the latest undone step again. False when there is none.
    pub fn redo(&mut self) -> bool {
        let Some(later) = self.future.pop() else {
            return false;
        };
        self.past
            .push_back(std::mem::replace(&mut self.edits, later));
        true
    }

    /// Whether [`Changeset::undo`] has a step to take back.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    /// Keeps `before` as an undo step when the action since changed something.
    pub(super) fn record(&mut self, before: Edits) {
        if before == self.edits {
            return;
        }
        if self.past.len() == UNDO_LIMIT {
            self.past.pop_front();
        }
        self.past.push_back(before);
        self.future.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellInput, Value};

    #[allow(clippy::unnecessary_wraps)] // Reads like the cell value it builds.
    fn text(s: &str) -> CellInput {
        Some(s.into())
    }

    #[test]
    fn undo_takes_each_edit_back_and_redo_takes_it_again() {
        let one = Value::Text("one".into());
        let mut changes = Changeset::new(2);
        assert!(!changes.can_undo());
        changes.set_cell(0, 0, text("a"), Some(&one)).unwrap();
        changes.set_cell(0, 0, text("b"), Some(&one)).unwrap();

        assert!(changes.undo());
        assert_eq!(changes.updated_value(0, 0), Some(&text("a")));
        assert!(changes.undo());
        assert_eq!(changes.updated_value(0, 0), None);
        assert!(!changes.undo(), "nothing left to undo");

        assert!(changes.redo());
        assert!(changes.redo());
        assert_eq!(changes.updated_value(0, 0), Some(&text("b")));
        assert!(!changes.redo(), "nothing left to redo");
    }

    #[test]
    fn a_paste_is_one_step_and_its_refused_cells_are_reported() {
        let mut changes = Changeset::new(2);
        changes.toggle_deleted(&[1]);
        let results = changes.set_cells([
            (0, 0, text("x"), None),
            (0, 1, text("y"), None),
            (1, 0, text("z"), None),
        ]);
        assert_eq!(results.len(), 3);
        assert!(results[0].is_ok() && results[1].is_ok() && results[2].is_err());
        assert_eq!(changes.marked_cells().len(), 2);

        assert!(changes.undo());
        assert!(changes.marked_cells().is_empty(), "both cells in one step");
        assert_eq!(changes.deleted_rows().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn what_changes_nothing_is_no_step() {
        let one = Value::Text("one".into());
        let mut changes = Changeset::new(1);
        changes.set_cell(0, 0, text("one"), Some(&one)).unwrap();
        assert!(changes.set_cell(5, 0, text("x"), None).is_err());
        changes.toggle_deleted(&[9]);
        changes.discard();
        assert!(!changes.can_undo());
    }

    #[test]
    fn added_rows_deletions_and_a_discard_are_undone() {
        let mut changes = Changeset::new(1);
        let row = changes.add_row().unwrap();
        changes.set_cell(row, 0, text("new"), None).unwrap();
        changes.toggle_deleted(&[0]);
        changes.discard();
        assert!(changes.is_empty());

        assert!(changes.undo(), "the discard");
        assert_eq!(changes.change_count(), 2);
        assert!(changes.undo(), "the deletion");
        assert_eq!(changes.deleted_rows().count(), 0);
        assert!(changes.undo(), "the value");
        assert_eq!(changes.blank_last_row(), Some(row));
        assert!(changes.undo(), "the row");
        assert_eq!(changes.row_count(), 1);
    }

    #[test]
    fn a_new_change_forgets_what_was_undone() {
        let mut changes = Changeset::new(1);
        changes.set_cell(0, 0, text("a"), None).unwrap();
        changes.undo();
        changes.set_cell(0, 0, text("b"), None).unwrap();
        assert!(!changes.redo(), "the undone \"a\" is forgotten");
    }

    #[test]
    fn undo_reaches_back_a_limited_number_of_steps() {
        let mut changes = Changeset::new(1);
        for n in 0..UNDO_LIMIT + 5 {
            changes.set_cell(0, 0, text(&n.to_string()), None).unwrap();
        }
        let mut undone = 0;
        while changes.undo() {
            undone += 1;
        }
        assert_eq!(undone, UNDO_LIMIT);
        assert_eq!(changes.updated_value(0, 0), Some(&text("4")));
    }
}
