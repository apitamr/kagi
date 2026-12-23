/*!
 * The list of unsaved cell edits behind a [`PendingBar`](super::PendingBar).
 * GPUI-free: the app records each edit the table reports, shows the count
 * and, on Apply, sends the entries to its database.
 */

use std::collections::{BTreeMap, HashMap};

use gpui::SharedString;

/// One cell whose text differs from what the database holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingEdit {
    /// Row index in the table's original `rows` order.
    pub row: usize,
    /// Column index.
    pub column: usize,
    /// The text before the first unsaved edit.
    pub original: SharedString,
    /// The text now.
    pub value: SharedString,
}

/// An edit and when its cell was first edited.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Slot {
    seq: u64,
    edit: PendingEdit,
}

/**
 * Unsaved edits, in the order their cells were first edited. A cell appears
 * once however often it is edited, and an edit that puts the original text
 * back leaves the list. Recording, looking up and reverting a cell are
 * constant time (a paste of 100,000 cells is 100,000 `record`s), and the
 * counts are kept, not recomputed.
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingList {
    by_cell: HashMap<(usize, usize), Slot>,
    order: BTreeMap<u64, (usize, usize)>,
    per_row: HashMap<usize, usize>,
    next_seq: u64,
}

impl PendingList {
    /// An empty list.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /**
     * Records that a cell now reads `value`. `original` is the cell's text
     * before this edit and is used only the first time the cell is edited.
     * Returns whether the list changed.
     */
    pub fn record(
        &mut self,
        row: usize,
        column: usize,
        original: impl Into<SharedString>,
        value: impl Into<SharedString>,
    ) -> bool {
        let value = value.into();
        let key = (row, column);
        match self.by_cell.get_mut(&key) {
            Some(slot) if slot.edit.original == value => {
                self.take_slot(key);
                true
            }
            Some(slot) if slot.edit.value == value => false,
            Some(slot) => {
                slot.edit.value = value;
                true
            }
            None => {
                let original = original.into();
                if original == value {
                    return false;
                }
                let seq = self.next_seq;
                self.next_seq += 1;
                self.order.insert(seq, key);
                *self.per_row.entry(row).or_default() += 1;
                self.by_cell.insert(
                    key,
                    Slot {
                        seq,
                        edit: PendingEdit {
                            row,
                            column,
                            original,
                            value,
                        },
                    },
                );
                true
            }
        }
    }

    /// Number of edited cells.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_cell.len()
    }

    /// Whether nothing is pending.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_cell.is_empty()
    }

    /// Number of rows with at least one edited cell.
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.per_row.len()
    }

    /// The pending edits, in the order their cells were first edited.
    #[must_use]
    pub fn edits(&self) -> Vec<PendingEdit> {
        self.order
            .values()
            .filter_map(|key| self.by_cell.get(key))
            .map(|slot| slot.edit.clone())
            .collect()
    }

    /// The pending edit of a cell, if it has one.
    #[must_use]
    pub fn get(&self, row: usize, column: usize) -> Option<&PendingEdit> {
        self.by_cell.get(&(row, column)).map(|slot| &slot.edit)
    }

    /**
     * The edited cells as (row, column), in the order they were first
     * edited, for `Table::set_marked_cells`.
     */
    pub fn cells(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.order.values().copied()
    }

    /**
     * Removes a cell's edit and returns it; write its `original` back to
     * the table.
     */
    pub fn revert_cell(&mut self, row: usize, column: usize) -> Option<PendingEdit> {
        self.take_slot((row, column))
    }

    /// Removes every edit of a row and returns them, oldest first.
    pub fn revert_row(&mut self, row: usize) -> Vec<PendingEdit> {
        if !self.per_row.contains_key(&row) {
            return Vec::new();
        }
        let mut keys: Vec<((usize, usize), u64)> = self
            .by_cell
            .iter()
            .filter(|(key, _)| key.0 == row)
            .map(|(key, slot)| (*key, slot.seq))
            .collect();
        keys.sort_unstable_by_key(|(_, seq)| *seq);
        keys.into_iter()
            .filter_map(|(key, _)| self.take_slot(key))
            .collect()
    }

    /// Removes the edit whose cell was first edited last and returns it.
    pub fn revert_last(&mut self) -> Option<PendingEdit> {
        let key = *self.order.last_key_value()?.1;
        self.take_slot(key)
    }

    /**
     * Empties the list and returns what it held, oldest first (after Apply
     * or Discard).
     */
    pub fn take(&mut self) -> Vec<PendingEdit> {
        let edits = self.edits();
        *self = Self {
            next_seq: self.next_seq,
            ..Self::default()
        };
        edits
    }

    fn take_slot(&mut self, key: (usize, usize)) -> Option<PendingEdit> {
        let slot = self.by_cell.remove(&key)?;
        self.order.remove(&slot.seq);
        if let Some(count) = self.per_row.get_mut(&key.0) {
            *count -= 1;
            if *count == 0 {
                self.per_row.remove(&key.0);
            }
        }
        Some(slot.edit)
    }
}

#[cfg(test)]
mod tests;
