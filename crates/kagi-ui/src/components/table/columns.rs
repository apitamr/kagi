/*!
 * Which columns of a table show, and in what order. No GPUI.
 *
 * Hidden columns keep their place in the data: indexes everywhere (events,
 * `set_cell`, sort keys) stay the column's own, and so do moved columns:
 * reordering changes only where a column is drawn and where the cell
 * cursor and range operations walk. Only drawing, the cursor and ranges go
 * through this type.
 */

/**
 * The place in the display order a column ends at when it is dropped on
 * the `before` or after side of the column at place `target`, having been
 * at place `from`. Taking the column out first shifts everything after it
 * down one, which the result accounts for.
 */
#[must_use]
pub fn drop_place(from: usize, target: usize, after: bool) -> usize {
    let wanted = target + usize::from(after);
    if from < wanted { wanted - 1 } else { wanted }
}

/**
 * The visible columns of a table of `len` columns, and the order the
 * columns are drawn in. At least one column always shows.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnVisibility {
    hidden: Vec<bool>,
    /// Every column, in display order (hidden ones keep their place).
    order: Vec<usize>,
    position: Vec<usize>,
    shown: Vec<usize>,
    rank: Vec<Option<usize>>,
}

impl ColumnVisibility {
    /// Every one of `len` columns visible, in their own order.
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            hidden: vec![false; len],
            order: (0..len).collect(),
            position: (0..len).collect(),
            shown: (0..len).collect(),
            rank: (0..len).map(Some).collect(),
        }
    }

    fn refresh(&mut self) {
        self.shown = self
            .order
            .iter()
            .copied()
            .filter(|&c| !self.hidden[c])
            .collect();
        for (at, &column) in self.order.iter().enumerate() {
            self.position[column] = at;
        }
        self.rank = vec![None; self.hidden.len()];
        for (at, &column) in self.shown.iter().enumerate() {
            self.rank[column] = Some(at);
        }
    }

    /// The visible columns, in display order.
    #[must_use]
    pub fn shown(&self) -> &[usize] {
        &self.shown
    }

    /// Every column, hidden ones too, in display order.
    #[must_use]
    pub fn order(&self) -> &[usize] {
        &self.order
    }

    /// Whether `column` shows (`false` for a column that doesn't exist).
    #[must_use]
    pub fn is_visible(&self, column: usize) -> bool {
        self.hidden.get(column) == Some(&false)
    }

    /// Whether every column shows.
    #[must_use]
    pub fn all_visible(&self) -> bool {
        self.shown.len() == self.hidden.len()
    }

    /**
     * Shows or hides `column`. The last visible column can't be hidden.
     * Returns whether anything changed.
     */
    pub fn set(&mut self, column: usize, visible: bool) -> bool {
        let Some(hidden) = self.hidden.get(column).copied() else {
            return false;
        };
        if hidden != visible {
            return false;
        }
        if !visible && self.shown.len() == 1 {
            return false;
        }
        self.hidden[column] = !visible;
        self.refresh();
        true
    }

    /**
     * Shows every column (in the order they have now); returns whether
     * anything changed.
     */
    pub fn show_all(&mut self) -> bool {
        let changed = !self.all_visible();
        self.hidden.fill(false);
        self.refresh();
        changed
    }

    /**
     * Moves `column` to place `to` in the display order (counting hidden
     * columns, clamped to the last place). Returns whether anything
     * changed.
     */
    pub fn move_to(&mut self, column: usize, to: usize) -> bool {
        let Some(&from) = self.position.get(column) else {
            return false;
        };
        let to = to.min(self.order.len() - 1);
        if from == to {
            return false;
        }
        self.order.remove(from);
        self.order.insert(to, column);
        self.refresh();
        true
    }

    /**
     * Whether moving `column` to place `to` would change the order of the
     * shown columns, i.e. a shown column lies in the way.
     */
    #[must_use]
    pub fn moves_shown(&self, column: usize, to: usize) -> bool {
        let Some(&from) = self.position.get(column) else {
            return false;
        };
        let to = to.min(self.order.len() - 1);
        self.order[from.min(to)..=from.max(to)]
            .iter()
            .any(|&other| other != column && !self.hidden[other])
    }

    /**
     * Puts the columns back in their own order; returns whether anything
     * changed.
     */
    pub fn reset_order(&mut self) -> bool {
        let natural: Vec<usize> = (0..self.order.len()).collect();
        if self.order == natural {
            return false;
        }
        self.order = natural;
        self.refresh();
        true
    }

    /// Where `column` is among the visible ones, from 0.
    #[must_use]
    pub fn rank(&self, column: usize) -> Option<usize> {
        self.rank.get(column).copied().flatten()
    }

    /// The first visible column.
    #[must_use]
    pub fn first(&self) -> usize {
        self.shown.first().copied().unwrap_or(0)
    }

    /// The last visible column.
    #[must_use]
    pub fn last(&self) -> usize {
        self.shown.last().copied().unwrap_or(0)
    }

    /**
     * The visible column `by` places from `column` (negative: to the
     * left), stopping at the first or last. A hidden `column` counts from
     * the nearest visible one.
     */
    #[must_use]
    pub fn step(&self, column: usize, by: isize) -> usize {
        let at = self.nearest_rank(column);
        let to = at
            .saturating_add_signed(by)
            .min(self.shown.len().saturating_sub(1));
        self.shown.get(to).copied().unwrap_or(0)
    }

    /**
     * `column` if it shows, else the closest visible one (the next to the
     * right first).
     */
    #[must_use]
    pub fn nearest(&self, column: usize) -> usize {
        self.shown
            .get(self.nearest_rank(column))
            .copied()
            .unwrap_or(0)
    }

    /**
     * The rank of `column`, or of the first visible column at or after its
     * place (the last if there is none).
     */
    fn nearest_rank(&self, column: usize) -> usize {
        let last = self.shown.len().saturating_sub(1);
        if let Some(rank) = self.rank(column) {
            return rank;
        }
        let Some(&at) = self.position.get(column) else {
            return last;
        };
        self.shown
            .iter()
            .position(|&c| self.position[c] >= at)
            .unwrap_or(last)
    }

    /// Where `column` is in the display order, hidden columns counted.
    #[must_use]
    pub fn position(&self, column: usize) -> Option<usize> {
        self.position.get(column).copied()
    }

    /**
     * The visible columns between the places `low` and `high` of the
     * display order, both included, in that order. Ranges work in places,
     * not column indexes, so they follow a dragged column.
     */
    pub fn within(&self, low: usize, high: usize) -> impl Iterator<Item = usize> + '_ {
        self.shown
            .iter()
            .copied()
            .filter(move |&column| (low..=high).contains(&self.position[column]))
    }

    /// The visible columns drawn before `column`.
    pub fn before(&self, column: usize) -> impl Iterator<Item = usize> + '_ {
        self.shown.iter().copied().take_while(move |&c| c != column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hide(visibility: &mut ColumnVisibility, columns: &[usize]) {
        for &column in columns {
            assert!(visibility.set(column, false));
        }
    }

    #[test]
    fn every_column_shows_at_first() {
        let visibility = ColumnVisibility::new(4);
        assert_eq!(visibility.shown(), [0, 1, 2, 3]);
        assert!(visibility.all_visible() && visibility.is_visible(3));
        assert!(!visibility.is_visible(4), "no such column");
    }

    #[test]
    fn hiding_and_showing_report_changes() {
        let mut visibility = ColumnVisibility::new(3);
        assert!(visibility.set(1, false));
        assert!(!visibility.set(1, false), "already hidden");
        assert_eq!(visibility.shown(), [0, 2]);
        assert!(visibility.set(1, true));
        assert!(!visibility.set(1, true));
        assert!(!visibility.set(9, false), "no such column");
        assert!(visibility.all_visible());
    }

    #[test]
    fn the_last_visible_column_stays() {
        let mut visibility = ColumnVisibility::new(3);
        hide(&mut visibility, &[0, 2]);
        assert!(!visibility.set(1, false));
        assert_eq!(visibility.shown(), [1]);
        let mut one = ColumnVisibility::new(1);
        assert!(!one.set(0, false));
        let mut none = ColumnVisibility::new(0);
        assert!(!none.set(0, false));
        assert_eq!((none.first(), none.last()), (0, 0));
    }

    #[test]
    fn show_all_restores_everything() {
        let mut visibility = ColumnVisibility::new(4);
        hide(&mut visibility, &[0, 3]);
        assert!(visibility.show_all());
        assert!(!visibility.show_all());
        assert_eq!(visibility.shown(), [0, 1, 2, 3]);
    }

    #[test]
    fn stepping_skips_hidden_columns_and_stops_at_the_ends() {
        let mut visibility = ColumnVisibility::new(6);
        hide(&mut visibility, &[1, 2, 5]);
        assert_eq!(visibility.shown(), [0, 3, 4]);
        assert_eq!(visibility.step(0, 1), 3);
        assert_eq!(visibility.step(3, 1), 4);
        assert_eq!(visibility.step(4, 1), 4, "the last stays");
        assert_eq!(visibility.step(3, -1), 0);
        assert_eq!(visibility.step(0, -1), 0);
        assert_eq!(visibility.step(0, 99), 4);
        assert_eq!(
            visibility.step(2, 1),
            4,
            "from a hidden column: from the next visible"
        );
        assert_eq!(
            visibility.step(5, -1),
            3,
            "from past the end: from the last visible"
        );
    }

    #[test]
    fn the_nearest_visible_column_prefers_the_right() {
        let mut visibility = ColumnVisibility::new(5);
        hide(&mut visibility, &[1, 2, 4]);
        assert_eq!(visibility.nearest(0), 0);
        assert_eq!(visibility.nearest(1), 3);
        assert_eq!(visibility.nearest(4), 3, "nothing to the right: the left");
        assert_eq!(visibility.nearest(9), 3);
    }

    #[test]
    fn ranks_and_ranges_count_only_visible_columns() {
        let mut visibility = ColumnVisibility::new(5);
        hide(&mut visibility, &[1, 3]);
        assert_eq!(
            (visibility.rank(0), visibility.rank(2), visibility.rank(4)),
            (Some(0), Some(1), Some(2))
        );
        assert_eq!(visibility.rank(1), None);
        assert_eq!(visibility.within(1, 4).collect::<Vec<_>>(), [2, 4]);
        assert_eq!(visibility.within(1, 1).count(), 0);
        assert_eq!((visibility.first(), visibility.last()), (0, 4));
    }

    #[test]
    fn moving_a_column_changes_the_order_and_not_the_indexes() {
        let mut visibility = ColumnVisibility::new(4);
        assert!(visibility.move_to(3, 0));
        assert_eq!(visibility.order(), [3, 0, 1, 2]);
        assert_eq!(visibility.shown(), [3, 0, 1, 2]);
        assert_eq!(visibility.rank(3), Some(0));
        assert_eq!(visibility.rank(2), Some(3));
        assert!(!visibility.move_to(3, 0), "already there");
        assert!(visibility.move_to(0, 99), "past the end clamps");
        assert_eq!(visibility.order(), [3, 1, 2, 0]);
        assert!(!visibility.move_to(9, 0), "no such column");
        assert_eq!((visibility.first(), visibility.last()), (3, 0));
    }

    #[test]
    fn hidden_columns_keep_their_place_when_others_move() {
        let mut visibility = ColumnVisibility::new(5);
        hide(&mut visibility, &[1]);
        visibility.move_to(4, 1);
        assert_eq!(visibility.order(), [0, 4, 1, 2, 3]);
        assert_eq!(visibility.shown(), [0, 4, 2, 3]);
        assert!(visibility.set(1, true));
        assert_eq!(visibility.shown(), [0, 4, 1, 2, 3], "back where it was");
    }

    #[test]
    fn stepping_and_ranges_follow_the_display_order() {
        let mut visibility = ColumnVisibility::new(4);
        visibility.move_to(3, 1);
        // Display order: 0, 3, 1, 2.
        assert_eq!(visibility.step(0, 1), 3);
        assert_eq!(visibility.step(3, 1), 1);
        assert_eq!(visibility.step(2, 1), 2);
        assert_eq!(visibility.step(1, -1), 3);
        assert_eq!(visibility.within(0, 2).collect::<Vec<_>>(), [0, 3, 1]);
        assert_eq!(visibility.within(1, 1).collect::<Vec<_>>(), [3]);
        assert_eq!(visibility.position(3), Some(1));
        assert_eq!(visibility.position(9), None);
        assert_eq!(visibility.before(1).collect::<Vec<_>>(), [0, 3]);
        assert_eq!(visibility.before(0).count(), 0);
    }

    #[test]
    fn the_nearest_column_to_a_hidden_one_follows_the_order_too() {
        let mut visibility = ColumnVisibility::new(5);
        visibility.move_to(4, 1);
        // Display order: 0, 4, 1, 2, 3.
        hide(&mut visibility, &[1]);
        assert_eq!(visibility.nearest(1), 2, "the next visible to its right");
        hide(&mut visibility, &[3]);
        assert_eq!(visibility.nearest(3), 2, "nothing to the right: the left");
    }

    #[test]
    fn show_all_keeps_the_order_and_reset_order_undoes_it() {
        let mut visibility = ColumnVisibility::new(4);
        hide(&mut visibility, &[0]);
        visibility.move_to(2, 0);
        assert!(visibility.show_all());
        assert_eq!(visibility.shown(), [2, 0, 1, 3]);
        assert!(visibility.reset_order());
        assert_eq!(visibility.shown(), [0, 1, 2, 3]);
        assert!(!visibility.reset_order());
    }

    #[test]
    fn dropping_on_a_side_of_a_column_gives_the_final_place() {
        assert_eq!(drop_place(0, 2, false), 1, "before 2: ends between 1 and 2");
        assert_eq!(drop_place(0, 2, true), 2, "after 2");
        assert_eq!(drop_place(3, 1, false), 1);
        assert_eq!(drop_place(3, 1, true), 2);
        assert_eq!(drop_place(2, 2, false), 2);
        assert_eq!(drop_place(2, 2, true), 2);
        assert_eq!(drop_place(2, 1, true), 2, "after the one before it");
        assert_eq!(drop_place(2, 3, false), 2, "before the one after it");
    }
}
