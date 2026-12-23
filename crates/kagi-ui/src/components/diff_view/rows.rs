//! The rows a diff shows, built from an edit script. No GPUI.

use std::{collections::HashSet, ops::Range};

#[cfg(test)]
use super::pairing::positional;
use super::{myers::Op, pairing::Pair};

/// How changed lines are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Old on the left, new on the right, a block's lines paired row by row.
    Split,
    /// One column: a block's deleted lines, then its added ones.
    Unified,
}

/// One row of the diff, with the lines (0-based) it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// The same line in both versions.
    Same {
        /// Line in the old text.
        old: usize,
        /// Line in the new text.
        new: usize,
    },
    /// A changed line, or in a split layout a deleted and an added line sharing a row.
    Changed {
        /// The deleted (or replaced) line, if any.
        old: Option<usize>,
        /// The added (or replacing) line, if any.
        new: Option<usize>,
    },
}

impl Row {
    /// Whether the row differs between the versions.
    #[must_use]
    pub fn is_change(self) -> bool {
        matches!(self, Self::Changed { .. })
    }
}

/// Pairs a block's deleted lines with its added lines by position.
#[cfg(test)]
#[must_use]
pub fn by_position(deleted: &Range<usize>, added: &Range<usize>) -> Vec<Pair> {
    positional(deleted.len(), added.len())
        .into_iter()
        .map(|(old, new)| {
            (
                old.map(|ix| deleted.start + ix),
                new.map(|ix| added.start + ix),
            )
        })
        .collect()
}

/// Decides which deleted line shares a row with which added line.
pub type Pairing<'a> = dyn Fn(&Range<usize>, &Range<usize>) -> Vec<Pair> + 'a;

/// Turns an edit script into rows; `pairing` is used in a split layout (absolute line numbers, each side in order).
#[must_use]
pub fn rows(ops: &[Op], layout: Layout, pairing: &Pairing<'_>) -> Vec<Row> {
    let (mut old, mut new) = (0, 0);
    let mut out = Vec::new();
    let mut at = 0;
    while at < ops.len() {
        if ops[at] == Op::Equal {
            out.push(Row::Same { old, new });
            (old, new, at) = (old + 1, new + 1, at + 1);
            continue;
        }
        let end = ops[at..]
            .iter()
            .position(|op| *op == Op::Equal)
            .map_or(ops.len(), |len| at + len);
        let deleted = ops[at..end].iter().filter(|op| **op == Op::Delete).count();
        let added = end - at - deleted;
        match layout {
            Layout::Split => {
                let pairs = pairing(&(old..old + deleted), &(new..new + added));
                out.extend(
                    pairs
                        .into_iter()
                        .map(|(old, new)| Row::Changed { old, new }),
                );
            }
            Layout::Unified => {
                out.extend((0..deleted).map(|step| Row::Changed {
                    old: Some(old + step),
                    new: None,
                }));
                out.extend((0..added).map(|step| Row::Changed {
                    old: None,
                    new: Some(new + step),
                }));
            }
        }
        (old, new, at) = (old + deleted, new + added, end);
    }
    out
}

/// The first row of each block of changes.
#[must_use]
pub fn change_starts(rows: &[Row]) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter(|(ix, row)| row.is_change() && (*ix == 0 || !rows[ix - 1].is_change()))
        .map(|(ix, _)| ix)
        .collect()
}

/// Lines deleted and added.
#[must_use]
pub fn stats(ops: &[Op]) -> (usize, usize) {
    let deleted = ops.iter().filter(|op| **op == Op::Delete).count();
    let added = ops.iter().filter(|op| **op == Op::Insert).count();
    (deleted, added)
}

/// What the view lists: a row, or a stretch of unchanged rows folded away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    /// The row at this index.
    Row(usize),
    /// Hidden rows: `len` of them from row `start`.
    Fold {
        /// First hidden row.
        start: usize,
        /// How many rows are hidden.
        len: usize,
    },
}

/// Unchanged stretches shorter than this are shown rather than folded.
const MIN_FOLD: usize = 4;

/**
 * Hides unchanged rows more than `context` rows from a change, except
 * stretches whose first row is in `expanded` and stretches too short to be
 * worth a fold bar. With no changes at all, everything folds into one.
 */
#[must_use]
pub fn items(rows: &[Row], context: usize, expanded: &HashSet<usize>) -> Vec<Item> {
    let mut near = vec![false; rows.len()];
    for (ix, row) in rows.iter().enumerate() {
        if row.is_change() {
            let from = ix.saturating_sub(context);
            let to = (ix + context + 1).min(rows.len());
            near[from..to].fill(true);
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        if near[at] {
            out.push(Item::Row(at));
            at += 1;
            continue;
        }
        let len = near[at..]
            .iter()
            .position(|shown| *shown)
            .unwrap_or(rows.len() - at);
        if len < MIN_FOLD || expanded.contains(&at) {
            out.extend((at..at + len).map(Item::Row));
        } else {
            out.push(Item::Fold { start: at, len });
        }
        at += len;
    }
    out
}

/// The index in `items` of row `row` (or of the fold that hides it).
#[must_use]
pub fn item_of(items: &[Item], row: usize) -> Option<usize> {
    items.iter().position(|item| match *item {
        Item::Row(ix) => ix == row,
        Item::Fold { start, len } => (start..start + len).contains(&row),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(text: &str) -> Vec<Op> {
        text.chars()
            .map(|c| match c {
                '=' => Op::Equal,
                '-' => Op::Delete,
                _ => Op::Insert,
            })
            .collect()
    }

    #[test]
    fn split_pairs_deleted_and_added_lines_row_by_row() {
        let rows = rows(&script("=--+++="), Layout::Split, &by_position);
        assert_eq!(
            rows,
            [
                Row::Same { old: 0, new: 0 },
                Row::Changed {
                    old: Some(1),
                    new: Some(1)
                },
                Row::Changed {
                    old: Some(2),
                    new: Some(2)
                },
                Row::Changed {
                    old: None,
                    new: Some(3)
                },
                Row::Same { old: 3, new: 4 },
            ]
        );
    }

    #[test]
    fn unified_lists_deleted_lines_then_added_ones() {
        let rows = rows(&script("=-+-+="), Layout::Unified, &by_position);
        assert_eq!(
            rows,
            [
                Row::Same { old: 0, new: 0 },
                Row::Changed {
                    old: Some(1),
                    new: None
                },
                Row::Changed {
                    old: Some(2),
                    new: None
                },
                Row::Changed {
                    old: None,
                    new: Some(1)
                },
                Row::Changed {
                    old: None,
                    new: Some(2)
                },
                Row::Same { old: 3, new: 3 },
            ]
        );
    }

    #[test]
    fn a_lone_deletion_or_insertion_has_one_empty_side() {
        let split = rows(&script("-="), Layout::Split, &by_position);
        assert_eq!(
            split[0],
            Row::Changed {
                old: Some(0),
                new: None
            }
        );
        let split = rows(&script("="), Layout::Split, &by_position);
        assert_eq!(split, [Row::Same { old: 0, new: 0 }]);
        assert!(rows(&[], Layout::Split, &by_position).is_empty());
    }

    #[test]
    fn blocks_and_stats_are_counted() {
        let ops = script("==-+==+===-");
        let rows = rows(&ops, Layout::Split, &by_position);
        assert_eq!(change_starts(&rows), [2, 5, 9]);
        assert_eq!(stats(&ops), (2, 2));
    }

    fn changed_at(len: usize, at: &[usize]) -> Vec<Row> {
        (0..len)
            .map(|ix| {
                if at.contains(&ix) {
                    Row::Changed {
                        old: Some(ix),
                        new: Some(ix),
                    }
                } else {
                    Row::Same { old: ix, new: ix }
                }
            })
            .collect()
    }

    #[test]
    fn unchanged_stretches_far_from_changes_fold() {
        let rows = changed_at(30, &[10, 25]);
        let list = items(&rows, 2, &HashSet::new());
        assert_eq!(list[0], Item::Fold { start: 0, len: 8 });
        assert_eq!(list[1], Item::Row(8));
        assert!(list.contains(&Item::Fold { start: 13, len: 10 }));
        assert_eq!(
            list.last(),
            Some(&Item::Row(29)),
            "a 2-row tail is shown, not folded"
        );
    }

    #[test]
    fn the_tail_after_the_last_change_folds_too() {
        let rows = changed_at(30, &[10]);
        let list = items(&rows, 2, &HashSet::new());
        assert_eq!(list.last(), Some(&Item::Fold { start: 13, len: 17 }));
    }

    #[test]
    fn short_stretches_are_not_folded() {
        let rows = changed_at(20, &[5, 10]);
        let list = items(&rows, 1, &HashSet::new());
        assert!(!list.contains(&Item::Fold { start: 7, len: 2 }));
        assert!(list.contains(&Item::Row(7)) && list.contains(&Item::Row(8)));
    }

    #[test]
    fn an_expanded_fold_shows_its_rows() {
        let rows = changed_at(30, &[15]);
        let folded = items(&rows, 2, &HashSet::new());
        assert!(folded.contains(&Item::Fold { start: 0, len: 13 }));
        let open = items(&rows, 2, &HashSet::from([0]));
        assert!(
            !open
                .iter()
                .any(|i| matches!(i, Item::Fold { start: 0, .. }))
        );
        assert_eq!(
            open.iter().filter(|i| matches!(i, Item::Row(_))).count(),
            13 + 5
        );
    }

    #[test]
    fn no_changes_fold_everything_and_empty_is_empty() {
        let rows = changed_at(20, &[]);
        assert_eq!(
            items(&rows, 3, &HashSet::new()),
            [Item::Fold { start: 0, len: 20 }]
        );
        assert!(items(&[], 3, &HashSet::new()).is_empty());
        assert_eq!(
            items(&changed_at(2, &[]), 3, &HashSet::new()).len(),
            2,
            "too short to fold"
        );
    }

    #[test]
    fn items_can_be_found_by_row() {
        let rows = changed_at(30, &[15]);
        let list = items(&rows, 2, &HashSet::new());
        assert_eq!(item_of(&list, 0), Some(0), "inside the first fold");
        assert_eq!(
            item_of(&list, 15),
            Some(item_of(&list, 14).unwrap_or(0) + 1)
        );
        assert_eq!(item_of(&list, 99), None);
    }
}
