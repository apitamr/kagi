//! Comparing two result sets row by row. No GPUI.

use std::collections::{HashMap, VecDeque};

use gpui::SharedString;

/**
 * A result set: column names and rows of cell text. A SQL NULL is the cell
 * text [`NULL_CELL`](crate::NULL_CELL), which differs from the empty
 * string.
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResultSet {
    /// The column names.
    pub columns: Vec<SharedString>,
    /// The rows, each with a cell per column.
    pub rows: Vec<Vec<SharedString>>,
}

impl ResultSet {
    /// A result set.
    #[must_use]
    pub fn new(columns: Vec<SharedString>, rows: Vec<Vec<SharedString>>) -> Self {
        Self { columns, rows }
    }

    fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.as_ref() == name)
    }
}

/// What happened to a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowChange {
    /// The row is in both and every shared column is equal.
    Same {
        /// Row in the old set.
        old: usize,
        /// Row in the new set.
        new: usize,
    },
    /// The row is in both and some shared cell differs.
    Changed {
        /// Row in the old set.
        old: usize,
        /// Row in the new set.
        new: usize,
    },
    /// The row is only in the new set.
    Added {
        /// Row in the new set.
        new: usize,
    },
    /// The row is only in the old set.
    Removed {
        /// Row in the old set.
        old: usize,
    },
}

impl RowChange {
    /// Whether the row differs.
    #[must_use]
    pub fn is_change(self) -> bool {
        !matches!(self, Self::Same { .. })
    }
}

/// A column of the comparison, with where it is in each set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnInfo {
    /// The column's name.
    pub name: SharedString,
    /// Its place in the old set, if it is there.
    pub old: Option<usize>,
    /// Its place in the new set, if it is there.
    pub new: Option<usize>,
}

impl ColumnInfo {
    /// Whether the column is in both sets.
    #[must_use]
    pub fn shared(&self) -> bool {
        self.old.is_some() && self.new.is_some()
    }
}

/// How two result sets compare.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comparison {
    /**
     * Every column of either set: the old set's in order, then those only
     * the new set has.
     */
    pub columns: Vec<ColumnInfo>,
    /**
     * The rows, in the new set's order with removed rows placed after the
     * row that came before them in the old set.
     */
    pub rows: Vec<RowChange>,
    /**
     * Whether rows were matched by key (`false`: by position, because no
     * key was given or a key column is missing from a set).
     */
    pub keyed: bool,
}

/// How many rows of each kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowStats {
    /// Rows only in the new set.
    pub added: usize,
    /// Rows only in the old set.
    pub removed: usize,
    /// Rows in both that differ.
    pub changed: usize,
    /// Rows in both that are equal.
    pub same: usize,
}

impl Comparison {
    /// Counts the rows of each kind.
    #[must_use]
    pub fn stats(&self) -> RowStats {
        let mut stats = RowStats::default();
        for row in &self.rows {
            match row {
                RowChange::Same { .. } => stats.same += 1,
                RowChange::Changed { .. } => stats.changed += 1,
                RowChange::Added { .. } => stats.added += 1,
                RowChange::Removed { .. } => stats.removed += 1,
            }
        }
        stats
    }
}

/**
 * The cell of `column` in `row`, as (old text, new text): `None` for the
 * side the row or the column is missing from.
 */
#[must_use]
pub fn cell<'a>(
    old: &'a ResultSet,
    new: &'a ResultSet,
    row: RowChange,
    column: &ColumnInfo,
) -> (Option<&'a str>, Option<&'a str>) {
    let text = |set: &'a ResultSet, row: Option<usize>, column: Option<usize>| {
        set.rows
            .get(row?)
            .and_then(|cells| cells.get(column?))
            .map(SharedString::as_ref)
    };
    let (old_row, new_row) = match row {
        RowChange::Same { old, new } | RowChange::Changed { old, new } => (Some(old), Some(new)),
        RowChange::Added { new } => (None, Some(new)),
        RowChange::Removed { old } => (Some(old), None),
    };
    (
        text(old, old_row, column.old),
        text(new, new_row, column.new),
    )
}

/**
 * Compares `new` with `old`, matching rows by the values of the `key`
 * columns (by name). Rows with the same key are matched in order, so
 * duplicates pair up first with first. Without a key, or if a key column
 * is missing from either set, rows are matched by position.
 */
#[must_use]
pub fn compare(old: &ResultSet, new: &ResultSet, key: &[SharedString]) -> Comparison {
    let mut columns: Vec<ColumnInfo> = old
        .columns
        .iter()
        .enumerate()
        .map(|(ix, name)| ColumnInfo {
            name: name.clone(),
            old: Some(ix),
            new: new.column(name),
        })
        .collect();
    columns.extend(
        new.columns
            .iter()
            .enumerate()
            .filter(|(_, name)| old.column(name).is_none())
            .map(|(ix, name)| ColumnInfo {
                name: name.clone(),
                old: None,
                new: Some(ix),
            }),
    );

    let key_columns: Option<Vec<(usize, usize)>> = key
        .iter()
        .map(|name| Some((old.column(name)?, new.column(name)?)))
        .collect();
    let keyed = !key.is_empty() && key_columns.is_some();
    let key_columns = key_columns.unwrap_or_default();

    let matches = if keyed {
        match_by_key(old, new, &key_columns)
    } else {
        (0..new.rows.len())
            .map(|ix| (ix < old.rows.len()).then_some(ix))
            .collect()
    };
    let shared: Vec<(usize, usize)> = columns
        .iter()
        .filter_map(|c| Some((c.old?, c.new?)))
        .collect();
    let differs = |old_row: usize, new_row: usize| {
        shared
            .iter()
            .any(|&(o, n)| old.rows[old_row].get(o) != new.rows[new_row].get(n))
    };

    /*
     * Removed rows follow the matched row that precedes them in the old
     * set; `after[j]` holds those that follow new row `j`.
     */
    let mut matched_new = vec![None; old.rows.len()];
    for (new_ix, old_ix) in matches.iter().enumerate() {
        if let Some(old_ix) = old_ix {
            matched_new[*old_ix] = Some(new_ix);
        }
    }
    let mut first: Vec<usize> = Vec::new();
    let mut after: Vec<Vec<usize>> = vec![Vec::new(); new.rows.len()];
    let mut last_matched: Option<usize> = None;
    for (old_ix, matched) in matched_new.iter().enumerate() {
        match (matched, last_matched) {
            (Some(new_ix), _) => last_matched = Some(*new_ix),
            (None, None) => first.push(old_ix),
            (None, Some(new_ix)) => after[new_ix].push(old_ix),
        }
    }

    let mut rows: Vec<RowChange> = first
        .into_iter()
        .map(|old| RowChange::Removed { old })
        .collect();
    for (new_ix, matched) in matches.iter().enumerate() {
        rows.push(match matched {
            Some(old_ix) if differs(*old_ix, new_ix) => RowChange::Changed {
                old: *old_ix,
                new: new_ix,
            },
            Some(old_ix) => RowChange::Same {
                old: *old_ix,
                new: new_ix,
            },
            None => RowChange::Added { new: new_ix },
        });
        rows.extend(
            after[new_ix]
                .iter()
                .map(|old| RowChange::Removed { old: *old }),
        );
    }
    Comparison {
        columns,
        rows,
        keyed,
    }
}

/// For each new row, the old row with the same key, if any.
fn match_by_key(old: &ResultSet, new: &ResultSet, key: &[(usize, usize)]) -> Vec<Option<usize>> {
    let row_key = |cells: &[SharedString], column_of: fn(&(usize, usize)) -> usize| {
        key.iter()
            .map(|pair| cells.get(column_of(pair)).map_or("", SharedString::as_ref))
            .collect::<Vec<_>>()
            .join("\u{1}")
    };
    let mut waiting: HashMap<String, VecDeque<usize>> = HashMap::new();
    for (ix, cells) in old.rows.iter().enumerate() {
        waiting
            .entry(row_key(cells, |pair| pair.0))
            .or_default()
            .push_back(ix);
    }
    new.rows
        .iter()
        .map(|cells| waiting.get_mut(&row_key(cells, |pair| pair.1))?.pop_front())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NULL_CELL;

    fn set(columns: &[&str], rows: &[&[&str]]) -> ResultSet {
        ResultSet::new(
            columns
                .iter()
                .map(|c| SharedString::from((*c).to_owned()))
                .collect(),
            rows.iter()
                .map(|row| {
                    row.iter()
                        .map(|c| SharedString::from((*c).to_owned()))
                        .collect()
                })
                .collect(),
        )
    }

    fn id() -> Vec<SharedString> {
        vec!["id".into()]
    }

    #[test]
    fn rows_are_matched_by_key_not_by_position() {
        let old = set(
            &["id", "name"],
            &[&["1", "ann"], &["2", "bob"], &["3", "cy"]],
        );
        let new = set(
            &["id", "name"],
            &[&["3", "cy"], &["1", "anna"], &["4", "dee"]],
        );
        let result = compare(&old, &new, &id());
        assert!(result.keyed);
        assert_eq!(
            result.rows,
            [
                RowChange::Same { old: 2, new: 0 },
                RowChange::Changed { old: 0, new: 1 },
                RowChange::Removed { old: 1 },
                RowChange::Added { new: 2 },
            ],
            "new order, a removed row after the row that preceded it"
        );
    }

    #[test]
    fn a_removed_row_before_any_match_comes_first() {
        let old = set(&["id"], &[&["1"], &["2"]]);
        let new = set(&["id"], &[&["2"]]);
        assert_eq!(
            compare(&old, &new, &id()).rows,
            [
                RowChange::Removed { old: 0 },
                RowChange::Same { old: 1, new: 0 }
            ]
        );
    }

    #[test]
    fn duplicate_keys_pair_up_in_order() {
        let old = set(&["id", "v"], &[&["1", "a"], &["1", "b"]]);
        let new = set(&["id", "v"], &[&["1", "a"], &["1", "c"], &["1", "d"]]);
        assert_eq!(
            compare(&old, &new, &id()).rows,
            [
                RowChange::Same { old: 0, new: 0 },
                RowChange::Changed { old: 1, new: 1 },
                RowChange::Added { new: 2 },
            ]
        );
    }

    #[test]
    fn a_composite_key_needs_every_part_to_match() {
        let old = set(&["a", "b", "v"], &[&["1", "x", "p"], &["1", "y", "q"]]);
        let new = set(&["a", "b", "v"], &[&["1", "y", "q2"], &["1", "z", "r"]]);
        let result = compare(&old, &new, &["a".into(), "b".into()]);
        assert_eq!(
            result.rows,
            [
                RowChange::Removed { old: 0 },
                RowChange::Changed { old: 1, new: 0 },
                RowChange::Added { new: 1 },
            ]
        );
    }

    #[test]
    fn columns_are_the_union_by_name() {
        let old = set(&["id", "name"], &[&["1", "ann"]]);
        let new = set(&["id", "email"], &[&["1", "a@x"]]);
        let result = compare(&old, &new, &id());
        let names: Vec<&str> = result.columns.iter().map(|c| c.name.as_ref()).collect();
        assert_eq!(names, ["id", "name", "email"]);
        assert!(result.columns[0].shared());
        assert_eq!(
            (result.columns[1].old, result.columns[1].new),
            (Some(1), None)
        );
        assert_eq!(
            (result.columns[2].old, result.columns[2].new),
            (None, Some(1))
        );
        assert_eq!(
            result.rows,
            [RowChange::Same { old: 0, new: 0 }],
            "only shared columns count"
        );
    }

    #[test]
    fn null_is_not_the_empty_string() {
        let old = set(&["id", "v"], &[&["1", NULL_CELL], &["2", NULL_CELL]]);
        let new = set(&["id", "v"], &[&["1", ""], &["2", NULL_CELL]]);
        assert_eq!(
            compare(&old, &new, &id()).rows,
            [
                RowChange::Changed { old: 0, new: 0 },
                RowChange::Same { old: 1, new: 1 }
            ]
        );
    }

    #[test]
    fn without_a_key_rows_match_by_position() {
        let old = set(&["v"], &[&["a"], &["b"], &["c"]]);
        let new = set(&["v"], &[&["a"], &["x"]]);
        let result = compare(&old, &new, &[]);
        assert!(!result.keyed);
        assert_eq!(
            result.rows,
            [
                RowChange::Same { old: 0, new: 0 },
                RowChange::Changed { old: 1, new: 1 },
                RowChange::Removed { old: 2 },
            ]
        );
    }

    #[test]
    fn a_key_column_missing_from_a_set_falls_back_to_position() {
        let old = set(&["id", "v"], &[&["1", "a"]]);
        let new = set(&["v"], &[&["a"]]);
        let result = compare(&old, &new, &id());
        assert!(!result.keyed);
        assert_eq!(result.rows, [RowChange::Same { old: 0, new: 0 }]);
    }

    #[test]
    fn cells_report_both_sides() {
        let old = set(&["id", "name"], &[&["1", "ann"], &["2", "bob"]]);
        let new = set(&["id", "name", "email"], &[&["1", "anna", "a@x"]]);
        let result = compare(&old, &new, &id());
        let [id_col, name, email] = [&result.columns[0], &result.columns[1], &result.columns[2]];
        let changed = result.rows[0];
        assert_eq!(cell(&old, &new, changed, name), (Some("ann"), Some("anna")));
        assert_eq!(cell(&old, &new, changed, email), (None, Some("a@x")));
        let removed = result.rows[1];
        assert_eq!(cell(&old, &new, removed, id_col), (Some("2"), None));
    }

    #[test]
    fn rows_are_counted() {
        let old = set(&["id", "v"], &[&["1", "a"], &["2", "b"], &["3", "c"]]);
        let new = set(
            &["id", "v"],
            &[&["1", "a"], &["2", "B"], &["4", "d"], &["5", "e"]],
        );
        assert_eq!(
            compare(&old, &new, &id()).stats(),
            RowStats {
                added: 2,
                removed: 1,
                changed: 1,
                same: 1
            }
        );
    }

    #[test]
    fn empty_sets_compare_to_nothing() {
        let result = compare(&ResultSet::default(), &ResultSet::default(), &id());
        assert_eq!((result.rows.len(), result.columns.len()), (0, 0));
        let new = set(&["id"], &[&["1"]]);
        assert_eq!(
            compare(&ResultSet::default(), &new, &[]).rows,
            [RowChange::Added { new: 0 }]
        );
    }

    #[test]
    fn short_rows_do_not_panic() {
        let old = set(&["id", "v"], &[&["1"]]);
        let new = set(&["id", "v"], &[&["1", "x"]]);
        let result = compare(&old, &new, &id());
        assert_eq!(result.rows, [RowChange::Changed { old: 0, new: 0 }]);
    }

    #[test]
    fn twenty_thousand_rows_compare_at_once() {
        let rows = |edit: bool| -> Vec<Vec<SharedString>> {
            (0..20_000)
                .map(|i| {
                    let v = if edit && i % 1000 == 0 {
                        "changed".to_owned()
                    } else {
                        format!("v{i}")
                    };
                    vec![SharedString::from(i.to_string()), SharedString::from(v)]
                })
                .collect()
        };
        let cols = vec![SharedString::from("id"), SharedString::from("v")];
        let result = compare(
            &ResultSet::new(cols.clone(), rows(false)),
            &ResultSet::new(cols, rows(true)),
            &id(),
        );
        assert_eq!(result.stats().changed, 20);
        assert_eq!(result.stats().same, 19_980);
    }
}
