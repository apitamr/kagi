//! The order a table shows its rows in. No GPUI.

use std::ops::Range;

/**
 * The data row shown at each display position. A table that sorts and
 * filters itself keeps an explicit list; one whose rows come from a
 * database is already in order, and a list of millions of positions would
 * be waste, so it only keeps the count.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// Display position `n` shows data row `n`, for `len` rows.
    Identity(usize),
    /// `rows[n]` is the data row at display position `n`.
    Mapped(Vec<usize>),
}

impl Default for Order {
    fn default() -> Self {
        Self::Identity(0)
    }
}

impl Order {
    /// Number of rows shown.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Identity(len) => *len,
            Self::Mapped(rows) => rows.len(),
        }
    }

    /// Whether no row is shown.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether every position shows its own row.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        matches!(self, Self::Identity(_))
    }

    /// The data row at display position `display`.
    #[must_use]
    pub fn get(&self, display: usize) -> Option<usize> {
        match self {
            Self::Identity(len) => (display < *len).then_some(display),
            Self::Mapped(rows) => rows.get(display).copied(),
        }
    }

    /// The data row at the top.
    #[must_use]
    pub fn first(&self) -> Option<usize> {
        self.get(0)
    }

    /// Where data row `data` shows, if it does.
    #[must_use]
    pub fn position(&self, data: usize) -> Option<usize> {
        match self {
            Self::Identity(len) => (data < *len).then_some(data),
            Self::Mapped(rows) => rows.iter().position(|&row| row == data),
        }
    }

    /// The data rows at display positions `range`, clamped to what is shown.
    pub fn range(&self, range: Range<usize>) -> impl Iterator<Item = usize> + '_ {
        let end = range.end.min(self.len());
        (range.start..end).filter_map(|display| self.get(display))
    }

    /// Every data row shown, in display order.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.range(0..self.len())
    }
}

impl PartialEq<Vec<usize>> for Order {
    fn eq(&self, other: &Vec<usize>) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter().copied())
    }
}

impl<const N: usize> PartialEq<[usize; N]> for Order {
    fn eq(&self, other: &[usize; N]) -> bool {
        self.len() == N && self.iter().eq(other.iter().copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_maps_every_position_to_itself() {
        let order = Order::Identity(3);
        assert_eq!(
            (order.len(), order.is_empty(), order.is_identity()),
            (3, false, true)
        );
        assert_eq!((order.get(2), order.get(3)), (Some(2), None));
        assert_eq!(
            (order.first(), order.position(1), order.position(3)),
            (Some(0), Some(1), None)
        );
        assert_eq!(order, [0, 1, 2]);
    }

    #[test]
    fn mapped_follows_the_list() {
        let order = Order::Mapped(vec![2, 0, 1]);
        assert_eq!((order.get(0), order.get(3)), (Some(2), None));
        assert_eq!((order.position(0), order.position(5)), (Some(1), None));
        assert_eq!(order, vec![2, 0, 1]);
        assert!(order != [2, 0]);
        assert_eq!(order.range(1..9).collect::<Vec<_>>(), [0, 1], "clamped");
    }

    #[test]
    fn nothing_is_empty_either_way() {
        for order in [Order::default(), Order::Mapped(Vec::new())] {
            assert!(order.is_empty());
            assert_eq!((order.first(), order.iter().count()), (None, 0));
        }
    }

    #[test]
    fn a_huge_identity_costs_nothing() {
        let order = Order::Identity(usize::MAX / 2);
        assert_eq!(order.get(1_000_000_000), Some(1_000_000_000));
        assert_eq!(order.range(5..8).collect::<Vec<_>>(), [5, 6, 7]);
    }
}
