//! Two tabs side by side; the tab in front stays the tab list's active one, the pane with focus.

/// A pane of a [`TabSplit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    /// The left one.
    Left,
    /// The right one.
    Right,
}

/// The tabs of the two panes, always two different ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabSplit {
    left: String,
    right: String,
    focus: Pane,
}

impl TabSplit {
    /// A split of two tabs with focus on the left; `None` for a tab beside itself.
    #[must_use]
    pub fn new(left: impl Into<String>, right: impl Into<String>) -> Option<Self> {
        let (left, right) = (left.into(), right.into());
        (left != right).then_some(Self {
            left,
            right,
            focus: Pane::Left,
        })
    }

    /// The left pane's tab.
    #[must_use]
    pub fn left(&self) -> &str {
        &self.left
    }

    /// The right pane's tab.
    #[must_use]
    pub fn right(&self) -> &str {
        &self.right
    }

    /// The tab of the pane without focus.
    #[must_use]
    pub fn beside(&self) -> &str {
        match self.focus {
            Pane::Left => &self.right,
            Pane::Right => &self.left,
        }
    }

    /// Whether a pane shows tab `id`.
    #[must_use]
    pub fn shows(&self, id: &str) -> bool {
        self.left == id || self.right == id
    }

    /// Shows tab `id` in the pane without focus, unless a pane shows it already.
    pub fn put_beside(&mut self, id: &str) {
        if !self.shows(id) {
            id.clone_into(self.pane_mut(self.other_pane()));
        }
    }

    /// Puts tab `id` in `pane` and focus there; a tab the other pane shows changes places.
    pub fn place(&mut self, id: &str, pane: Pane) {
        let other = match pane {
            Pane::Left => Pane::Right,
            Pane::Right => Pane::Left,
        };
        if self.pane_mut(other) == id {
            std::mem::swap(&mut self.left, &mut self.right);
        } else {
            id.clone_into(self.pane_mut(pane));
        }
        self.focus = pane;
    }

    /**
     * The split once the tabs changed, `front` the tab in front now and `open` telling which tabs are.
     * `None` with a tab gone and no other to fill its pane, or no tab in front.
     */
    #[must_use]
    pub fn follow(mut self, front: Option<&str>, open: impl Fn(&str) -> bool) -> Option<Self> {
        let front = front?;
        if self.left == front {
            self.focus = Pane::Left;
        } else if self.right == front {
            self.focus = Pane::Right;
        } else {
            front.clone_into(self.pane_mut(self.focus));
        }
        open(self.beside()).then_some(self)
    }

    fn other_pane(&self) -> Pane {
        match self.focus {
            Pane::Left => Pane::Right,
            Pane::Right => Pane::Left,
        }
    }

    fn pane_mut(&mut self, pane: Pane) -> &mut String {
        match pane {
            Pane::Left => &mut self.left,
            Pane::Right => &mut self.right,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split() -> TabSplit {
        TabSplit::new("a", "b").unwrap()
    }

    fn all_open(_: &str) -> bool {
        true
    }

    #[test]
    fn a_tab_cant_sit_beside_itself() {
        assert_eq!(TabSplit::new("a", "a"), None);
    }

    #[test]
    fn bringing_the_other_panes_tab_forward_moves_focus_there() {
        let split = split().follow(Some("b"), all_open).unwrap();
        assert_eq!((split.left(), split.right()), ("a", "b"));
        assert_eq!(split.beside(), "a");
    }

    #[test]
    fn a_tab_brought_forward_replaces_the_pane_with_focus() {
        let split = split().follow(Some("b"), all_open).unwrap();
        let split = split.follow(Some("c"), all_open).unwrap();
        assert_eq!((split.left(), split.right()), ("a", "c"));
        assert_eq!(split.beside(), "a");
    }

    #[test]
    fn a_closed_tabs_neighbour_fills_its_pane() {
        let split = split()
            .follow(Some("c"), |id| id != "a")
            .expect("b is still open");
        assert_eq!((split.left(), split.right()), ("c", "b"));
    }

    #[test]
    fn the_split_ends_when_the_other_pane_takes_over() {
        assert_eq!(split().follow(Some("b"), |id| id != "a"), None);
    }

    #[test]
    fn the_split_ends_when_the_tab_beside_closes() {
        assert_eq!(split().follow(Some("a"), |id| id != "b"), None);
    }

    #[test]
    fn the_split_ends_with_no_tab_in_front() {
        assert_eq!(split().follow(None, all_open), None);
    }

    #[test]
    fn closing_both_tabs_ends_the_split_even_with_others_left() {
        assert_eq!(split().follow(Some("c"), |id| id == "c"), None);
    }

    #[test]
    fn a_placed_tab_takes_its_pane_and_focus() {
        let mut split = split();
        split.place("c", Pane::Right);
        assert_eq!((split.left(), split.right()), ("a", "c"));
        assert_eq!(split.beside(), "a");
    }

    #[test]
    fn a_tab_placed_in_the_other_pane_changes_places() {
        let mut split = split();
        split.place("a", Pane::Right);
        assert_eq!((split.left(), split.right()), ("b", "a"));
        assert_eq!(split.beside(), "b");
    }

    #[test]
    fn a_tab_goes_beside_only_when_it_isnt_shown() {
        let mut split = split();
        split.put_beside("c");
        assert_eq!((split.left(), split.right()), ("a", "c"));
        split.put_beside("a");
        assert_eq!((split.left(), split.right()), ("a", "c"));
    }
}
