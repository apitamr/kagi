/*!
 * Which rows a table shows and in what order: the sort keys and the
 * filters. No GPUI.
 */

use std::cmp::Ordering;

use gpui::SharedString;

use super::{NULL_CELL, SortDirection, compare_cells, null_text};

/// Where rows holding a NULL sort in a sorted column.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NullsOrder {
    /**
     * NULL is smaller than every value: first when ascending, last when
     * descending.
     */
    #[default]
    Smallest,
    /// Always at the top, whichever way the column is sorted.
    First,
    /// Always at the bottom, whichever way the column is sorted.
    Last,
}

/**
 * The columns the rows are sorted by, most significant first, and where
 * NULLs go among them.
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SortKeys(Vec<(usize, SortDirection)>, NullsOrder);

impl SortKeys {
    /// Sets where NULLs sort.
    pub fn set_nulls(&mut self, nulls: NullsOrder) {
        self.1 = nulls;
    }

    /// The keys, most significant first.
    #[must_use]
    pub fn keys(&self) -> &[(usize, SortDirection)] {
        &self.0
    }

    /// The most significant key.
    #[must_use]
    pub fn primary(&self) -> Option<(usize, SortDirection)> {
        self.0.first().copied()
    }

    /// A column's place among the keys, from 0.
    #[must_use]
    pub fn rank(&self, column: usize) -> Option<usize> {
        self.0.iter().position(|(c, _)| *c == column)
    }

    /// Sorts by `column` alone.
    pub fn set(&mut self, column: usize, direction: SortDirection) {
        self.0.clear();
        self.0.push((column, direction));
    }

    /**
     * Adds `column` as the least significant key, or changes its direction
     * if it already is one.
     */
    pub fn add(&mut self, column: usize, direction: SortDirection) {
        match self.rank(column) {
            Some(ix) => self.0[ix].1 = direction,
            None => self.0.push((column, direction)),
        }
    }

    /// Removes every key.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /**
     * What a header click does. Plain: sort by the column alone,
     * ascending, or flip it when it is the only key. With `extend`: add it
     * as a further key, then flip it, then drop it. Returns the column's
     * direction afterwards, `None` once dropped.
     */
    pub fn click(&mut self, column: usize, extend: bool) -> Option<SortDirection> {
        let flipped = |direction| match direction {
            SortDirection::Ascending => SortDirection::Descending,
            SortDirection::Descending => SortDirection::Ascending,
        };
        if extend {
            match self.rank(column) {
                None => {
                    self.0.push((column, SortDirection::Ascending));
                    Some(SortDirection::Ascending)
                }
                Some(ix) if self.0[ix].1 == SortDirection::Ascending => {
                    self.0[ix].1 = SortDirection::Descending;
                    Some(SortDirection::Descending)
                }
                Some(ix) => {
                    self.0.remove(ix);
                    None
                }
            }
        } else {
            let direction = match self.0.as_slice() {
                [(c, direction)] if *c == column => flipped(*direction),
                _ => SortDirection::Ascending,
            };
            self.set(column, direction);
            Some(direction)
        }
    }

    fn compare(&self, rows: &[Vec<SharedString>], a: usize, b: usize) -> Ordering {
        for (column, direction) in &self.0 {
            let cell = |row: usize| rows[row].get(*column).map_or("", |s| s.as_ref());
            let (x, y) = (cell(a), cell(b));
            // A NULL against a value goes by the setting, not the direction.
            let by_setting = if self.1 == NullsOrder::Smallest {
                None
            } else {
                match (self.1, x == NULL_CELL, y == NULL_CELL) {
                    (NullsOrder::First, true, false) | (NullsOrder::Last, false, true) => {
                        Some(Ordering::Less)
                    }
                    (NullsOrder::First, false, true) | (NullsOrder::Last, true, false) => {
                        Some(Ordering::Greater)
                    }
                    _ => None,
                }
            };
            if let Some(ord) = by_setting {
                return ord;
            }
            let ord = compare_cells(x, y);
            let ord = match direction {
                SortDirection::Ascending => ord,
                SortDirection::Descending => ord.reverse(),
            };
            if ord != Ordering::Equal {
                return ord;
            }
        }
        Ordering::Equal
    }
}

/**
 * Text rows must contain: anywhere in the row, and in particular columns.
 * Matching ignores case.
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowFilter {
    any: String,
    columns: Vec<String>,
}

impl RowFilter {
    /// The text some cell of a row must contain.
    #[must_use]
    pub fn any(&self) -> &str {
        &self.any
    }

    /// The text a row's cell in `column` must contain.
    #[must_use]
    pub fn column(&self, column: usize) -> &str {
        self.columns.get(column).map_or("", String::as_str)
    }

    /// Whether any filter is set.
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.any.is_empty() || self.columns.iter().any(|text| !text.is_empty())
    }

    /// Sets the any-column text; returns whether it changed.
    pub fn set_any(&mut self, text: &str) -> bool {
        replace(&mut self.any, text)
    }

    /// Sets the text for one column; returns whether it changed.
    pub fn set_column(&mut self, column: usize, text: &str) -> bool {
        if self.columns.len() <= column {
            if text.is_empty() {
                return false;
            }
            self.columns.resize(column + 1, String::new());
        }
        replace(&mut self.columns[column], text)
    }

    /// Whether some cell of `row` contains the any-column text.
    #[must_use]
    pub fn matches_any(&self, row: &[SharedString]) -> bool {
        self.any.is_empty()
            || row
                .iter()
                .any(|c| contains_ignore_case(null_text(c), &self.any))
    }

    /// Whether `row` passes every filter.
    #[must_use]
    pub fn matches(&self, row: &[SharedString]) -> bool {
        let cell = |column: usize| row.get(column).map_or("", |s| null_text(s));
        self.matches_any(row)
            && self
                .columns
                .iter()
                .enumerate()
                .all(|(column, text)| text.is_empty() || contains_ignore_case(cell(column), text))
    }
}

fn replace(slot: &mut String, text: &str) -> bool {
    if slot == text {
        return false;
    }
    text.clone_into(slot);
    true
}

/// Plain ASCII text, the common case, is compared without allocating.
fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle.is_ascii() {
        return haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()));
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/**
 * The data indices of the rows to show, in display order: those passing
 * `filter`, sorted by `keys` (ties keep the data order).
 */
#[must_use]
pub fn arrange(rows: &[Vec<SharedString>], filter: &RowFilter, keys: &SortKeys) -> Vec<usize> {
    let mut order: Vec<usize> = if filter.is_active() {
        (0..rows.len())
            .filter(|&ix| filter.matches(&rows[ix]))
            .collect()
    } else {
        (0..rows.len()).collect()
    };
    if !keys.0.is_empty() {
        order.sort_by(|&a, &b| keys.compare(rows, a, b));
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(data: &[&[&str]]) -> Vec<Vec<SharedString>> {
        data.iter()
            .map(|row| {
                row.iter()
                    .map(|c| SharedString::from((*c).to_owned()))
                    .collect()
            })
            .collect()
    }

    const ASC: SortDirection = SortDirection::Ascending;
    const DESC: SortDirection = SortDirection::Descending;

    #[test]
    fn a_plain_click_sorts_by_one_column_and_flips_it() {
        let mut keys = SortKeys::default();
        assert_eq!(keys.click(1, false), Some(ASC));
        assert_eq!(keys.click(1, false), Some(DESC));
        assert_eq!(keys.click(1, false), Some(ASC));
        assert_eq!(keys.click(0, false), Some(ASC));
        assert_eq!(keys.keys(), [(0, ASC)]);
    }

    #[test]
    fn a_plain_click_on_one_of_several_keys_starts_over() {
        let mut keys = SortKeys::default();
        keys.click(0, false);
        keys.click(1, true);
        assert_eq!(
            keys.click(1, false),
            Some(ASC),
            "not the only key: ascending"
        );
        assert_eq!(keys.keys(), [(1, ASC)]);
    }

    #[test]
    fn extending_adds_flips_then_drops_a_key() {
        let mut keys = SortKeys::default();
        keys.click(0, false);
        assert_eq!(keys.click(2, true), Some(ASC));
        assert_eq!(keys.keys(), [(0, ASC), (2, ASC)]);
        assert_eq!(
            (keys.rank(0), keys.rank(2), keys.rank(1)),
            (Some(0), Some(1), None)
        );
        assert_eq!(keys.click(2, true), Some(DESC));
        assert_eq!(keys.click(2, true), None);
        assert_eq!(keys.keys(), [(0, ASC)]);
        assert_eq!(keys.primary(), Some((0, ASC)));
        keys.add(0, DESC);
        keys.add(3, ASC);
        assert_eq!(keys.keys(), [(0, DESC), (3, ASC)]);
        keys.clear();
        assert_eq!(keys.primary(), None);
    }

    #[test]
    fn rows_sort_by_every_key_in_turn() {
        let data = rows(&[&["b", "2"], &["a", "10"], &["b", "1"], &["a", "9"]]);
        let mut keys = SortKeys::default();
        keys.set(0, ASC);
        keys.add(1, DESC);
        let order = arrange(&data, &RowFilter::default(), &keys);
        assert_eq!(
            order,
            [1, 3, 0, 2],
            "a10 a9 b2 b1: numbers compare as numbers"
        );
    }

    #[test]
    fn ties_keep_the_data_order_and_missing_cells_sort_first() {
        let data = rows(&[&["x"], &["x", "1"], &["x"]]);
        let mut keys = SortKeys::default();
        keys.set(1, ASC);
        assert_eq!(arrange(&data, &RowFilter::default(), &keys), [0, 2, 1]);
        keys.set(0, ASC);
        assert_eq!(arrange(&data, &RowFilter::default(), &keys), [0, 1, 2]);
    }

    #[test]
    fn the_any_filter_matches_a_cell_anywhere_ignoring_case() {
        let data = rows(&[&["Ada", "Paris"], &["Bob", "ADAM"], &["Eve", "Rome"]]);
        let mut filter = RowFilter::default();
        assert!(filter.set_any("ada"));
        assert!(!filter.set_any("ada"), "unchanged");
        assert_eq!(arrange(&data, &filter, &SortKeys::default()), [0, 1]);
        filter.set_any("");
        assert!(!filter.is_active());
        assert_eq!(arrange(&data, &filter, &SortKeys::default()), [0, 1, 2]);
    }

    #[test]
    fn column_filters_all_apply_and_combine_with_the_any_filter() {
        let data = rows(&[&["Ada", "Paris"], &["Bob", "Paris"], &["Ada", "Rome"]]);
        let mut filter = RowFilter::default();
        filter.set_column(1, "par");
        assert_eq!(filter.column(1), "par");
        assert_eq!(filter.column(7), "");
        assert_eq!(arrange(&data, &filter, &SortKeys::default()), [0, 1]);
        filter.set_column(0, "ada");
        assert_eq!(arrange(&data, &filter, &SortKeys::default()), [0]);
        filter.set_any("rome");
        assert!(arrange(&data, &filter, &SortKeys::default()).is_empty());
        assert!(!filter.set_column(9, ""), "no change, nothing stored");
    }

    #[test]
    fn a_short_row_fails_a_column_filter_and_passes_an_empty_one() {
        let data = rows(&[&["only"]]);
        let mut filter = RowFilter::default();
        filter.set_column(2, "x");
        assert!(arrange(&data, &filter, &SortKeys::default()).is_empty());
        filter.set_column(2, "");
        assert_eq!(arrange(&data, &filter, &SortKeys::default()), [0]);
    }

    #[test]
    fn matching_handles_unicode_and_empty_input() {
        assert!(contains_ignore_case("Ünïcode", "ünï"));
        assert!(contains_ignore_case("STRASSE", "strasse"));
        assert!(contains_ignore_case("anything", ""));
        assert!(!contains_ignore_case("ab", "abc"));
        assert!(!contains_ignore_case("", "a"));
    }

    #[test]
    fn nothing_to_arrange() {
        assert!(arrange(&[], &RowFilter::default(), &SortKeys::default()).is_empty());
    }

    fn with_nulls(nulls: NullsOrder, direction: SortDirection) -> Vec<usize> {
        let data = rows(&[&[NULL_CELL], &["b"], &["a"], &[NULL_CELL], &["c"]]);
        let mut keys = SortKeys::default();
        keys.set_nulls(nulls);
        keys.set(0, direction);
        arrange(&data, &RowFilter::default(), &keys)
    }

    #[test]
    fn nulls_sort_as_the_smallest_by_default() {
        assert_eq!(
            with_nulls(NullsOrder::Smallest, SortDirection::Ascending),
            [0, 3, 2, 1, 4]
        );
        assert_eq!(
            with_nulls(NullsOrder::Smallest, SortDirection::Descending),
            [4, 1, 2, 0, 3]
        );
    }

    #[test]
    fn nulls_can_stay_at_one_end_either_way() {
        assert_eq!(
            with_nulls(NullsOrder::First, SortDirection::Ascending),
            [0, 3, 2, 1, 4]
        );
        assert_eq!(
            with_nulls(NullsOrder::First, SortDirection::Descending),
            [0, 3, 4, 1, 2]
        );
        assert_eq!(
            with_nulls(NullsOrder::Last, SortDirection::Ascending),
            [2, 1, 4, 0, 3]
        );
        assert_eq!(
            with_nulls(NullsOrder::Last, SortDirection::Descending),
            [4, 1, 2, 0, 3]
        );
    }
}
