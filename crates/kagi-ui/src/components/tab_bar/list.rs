//! The tabs a [`super::TabBar`] shows, and the rules for changing them.

use gpui::SharedString;

use crate::icon::IconName;

/**
 * One open tab: an id that stays the same while the tab lives (a path, a
 * buffer id), what it shows and its flags.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabBarItem {
    pub(super) id: SharedString,
    pub(super) label: SharedString,
    pub(super) icon: Option<IconName>,
    pub(super) detail: Option<SharedString>,
    pub(super) tooltip: Option<SharedString>,
    pub(super) dirty: bool,
    pub(super) pinned: bool,
    pub(super) preview: bool,
}

impl TabBarItem {
    /// Creates a tab with an id and a label.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            detail: None,
            tooltip: None,
            dirty: false,
            pinned: false,
            preview: false,
        }
    }

    /// Shows an icon before the label.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /**
     * Muted text after the label, e.g. the parent folder of files that
     * share a name.
     */
    #[must_use]
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Tooltip shown on hover, e.g. the full path.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /**
     * Marks unsaved changes: a dot shows in place of the close button
     * until the tab is hovered.
     */
    #[must_use]
    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    /**
     * Pinned tabs sit before the others, show a pin instead of a close
     * button and are left alone by "close others/all".
     */
    #[must_use]
    pub fn pinned(mut self, pinned: bool) -> Self {
        self.pinned = pinned;
        self
    }

    /**
     * A preview tab (italic label) is replaced by the next preview opened
     * with [`TabList::open`], until it is kept open.
     */
    #[must_use]
    pub fn preview(mut self, preview: bool) -> Self {
        self.preview = preview;
        self
    }

    /// The tab's id.
    #[must_use]
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// The tab's label.
    #[must_use]
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// The icon, if any.
    #[must_use]
    pub fn icon_name(&self) -> Option<IconName> {
        self.icon
    }

    /// The detail text, if any.
    #[must_use]
    pub fn detail_text(&self) -> Option<&SharedString> {
        self.detail.as_ref()
    }

    /// The tooltip, if any.
    #[must_use]
    pub fn tooltip_text(&self) -> Option<&SharedString> {
        self.tooltip.as_ref()
    }

    /// Whether the tab has unsaved changes.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Whether the tab is pinned.
    #[must_use]
    pub fn is_pinned(&self) -> bool {
        self.pinned
    }

    /// Whether the tab is a preview.
    #[must_use]
    pub fn is_preview(&self) -> bool {
        self.preview
    }
}

/**
 * What the user did to a [`super::TabBar`]. The bar never changes its
 * tabs itself: apply the event to your [`TabList`] (or your own model),
 * or drop it, e.g. to ask before closing a tab with unsaved changes.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabBarEvent {
    /// Make this tab the active one.
    Activate(SharedString),
    /**
     * Close these tabs (the close button, a middle click, the menu or the
     * close shortcut).
     */
    Close(Vec<SharedString>),
    /**
     * Move a tab to this index (a drag onto another tab takes that tab's
     * place).
     */
    Move {
        /// The dragged tab.
        id: SharedString,
        /// Index to move it to.
        to: usize,
    },
    /// Pin or unpin a tab.
    Pin {
        /// The tab.
        id: SharedString,
        /// Its new state.
        pinned: bool,
    },
    /// Turn a preview tab into a normal one (double-click, or "Keep Open").
    KeepOpen(SharedString),
    /**
     * Show this tab beside the one in front ("Show Beside", with
     * [`super::TabBar::offers_beside`]). A [`TabList`] holds one active tab,
     * so what a split shows is the caller's.
     */
    Beside(SharedString),
    /**
     * A tab dropped on one side of the content, with
     * [`super::TabBar::offers_beside`].
     */
    DropBeside {
        /// The dragged tab.
        id: SharedString,
        /// The side it landed on.
        side: TabSide,
    },
}

/// A side of the content a tab can be dropped on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabSide {
    /// The left of the content.
    Left,
    /// The right of the content.
    Right,
}

/**
 * Open tabs and the active one, with the tab rules of an editor: pinned
 * tabs first, one preview tab that the next preview replaces, closing the
 * active tab activates its neighbor. Hand it to [`super::TabBar::list`]
 * and feed the bar's events back through [`Self::apply`].
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabList {
    items: Vec<TabBarItem>,
    active: Option<SharedString>,
}

impl TabList {
    /// An empty list.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The tabs, in order.
    #[must_use]
    pub fn items(&self) -> &[TabBarItem] {
        &self.items
    }

    /// The active tab's id.
    #[must_use]
    pub fn active(&self) -> Option<&SharedString> {
        self.active.as_ref()
    }

    /// The active tab.
    #[must_use]
    pub fn active_item(&self) -> Option<&TabBarItem> {
        self.active.as_ref().and_then(|id| self.get(id))
    }

    /// The tab with this id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&TabBarItem> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Index of the tab with this id.
    #[must_use]
    pub fn position(&self, id: &str) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }

    fn pinned_count(&self) -> usize {
        self.items.iter().filter(|item| item.pinned).count()
    }

    /**
     * Opens a tab and activates it. An id that is already open is just
     * activated (and kept open, unless `item` is itself a preview). A new
     * preview replaces the current preview tab in place; any other new
     * tab goes right after the active one, after the pinned tabs.
     */
    pub fn open(&mut self, mut item: TabBarItem) {
        if let Some(ix) = self.position(&item.id) {
            if !item.preview {
                self.items[ix].preview = false;
            }
            self.active = Some(item.id);
            return;
        }
        if item.pinned {
            item.preview = false;
        }
        let id = item.id.clone();
        if item.preview
            && let Some(ix) = self.items.iter().position(|item| item.preview)
        {
            self.items[ix] = item;
        } else if item.pinned {
            let ix = self.pinned_count();
            self.items.insert(ix, item);
        } else {
            let after_active = self
                .active
                .as_ref()
                .and_then(|id| self.position(id))
                .map_or(self.items.len(), |ix| ix + 1);
            let ix = after_active.max(self.pinned_count());
            self.items.insert(ix, item);
        }
        self.active = Some(id);
    }

    /// Activates a tab. Returns false if no tab has that id.
    pub fn activate(&mut self, id: &str) -> bool {
        match self.get(id) {
            Some(item) => {
                self.active = Some(item.id.clone());
                true
            }
            None => false,
        }
    }

    /**
     * Closes these tabs. If the active one goes, the next open tab after
     * it becomes active, or else the one before it.
     */
    pub fn close(&mut self, ids: &[SharedString]) {
        let closes = |item: &TabBarItem| ids.contains(&item.id);
        if let Some(active_ix) = self.active.as_ref().and_then(|id| self.position(id))
            && closes(&self.items[active_ix])
        {
            let (before, after) = self.items.split_at(active_ix);
            self.active = after
                .iter()
                .find(|item| !closes(item))
                .or_else(|| before.iter().rev().find(|item| !closes(item)))
                .map(|item| item.id.clone());
        }
        self.items.retain(|item| !closes(item));
    }

    /// The tab after `id`, else the one before: where closing it goes.
    #[must_use]
    pub fn neighbour(&self, id: &str) -> Option<&SharedString> {
        let at = self.position(id)?;
        self.items
            .get(at + 1)
            .or_else(|| self.items.get(at.checked_sub(1)?))
            .map(|item| &item.id)
    }

    /**
     * Moves a tab to `to`, kept within its own section (pinned tabs stay
     * before the others).
     */
    pub fn move_tab(&mut self, id: &str, to: usize) {
        let Some(from) = self.position(id) else {
            return;
        };
        let pinned = self.pinned_count();
        let (lo, hi) = if self.items[from].pinned {
            (0, pinned - 1)
        } else {
            (pinned, self.items.len() - 1)
        };
        let item = self.items.remove(from);
        self.items.insert(to.clamp(lo, hi), item);
    }

    /**
     * Pins a tab (moving it to the end of the pinned tabs and keeping it
     * open) or unpins it (to the start of the others).
     */
    pub fn set_pinned(&mut self, id: &str, pinned: bool) {
        let Some(ix) = self.position(id) else {
            return;
        };
        if self.items[ix].pinned == pinned {
            return;
        }
        let mut item = self.items.remove(ix);
        item.pinned = pinned;
        if pinned {
            item.preview = false;
        }
        let at = self.pinned_count();
        self.items.insert(at, item);
    }

    /// Turns a preview tab into a normal one.
    pub fn keep_open(&mut self, id: &str) {
        if let Some(ix) = self.position(id) {
            self.items[ix].preview = false;
        }
    }

    /**
     * Marks a tab as having unsaved changes or not. An edited preview is
     * kept open, as the next preview would otherwise replace it.
     */
    pub fn set_dirty(&mut self, id: &str, dirty: bool) {
        if let Some(ix) = self.position(id) {
            let item = &mut self.items[ix];
            item.dirty = dirty;
            if dirty {
                item.preview = false;
            }
        }
    }

    /// Renames a tab (a document saved under a new name).
    pub fn set_label(&mut self, id: &str, label: impl Into<SharedString>) {
        if let Some(ix) = self.position(id) {
            self.items[ix].label = label.into();
        }
    }

    /// Applies an event from the tab bar.
    pub fn apply(&mut self, event: &TabBarEvent) {
        match event {
            TabBarEvent::Activate(id) => {
                self.activate(id);
            }
            TabBarEvent::Close(ids) => self.close(ids),
            TabBarEvent::Move { id, to } => self.move_tab(id, *to),
            TabBarEvent::Pin { id, pinned } => self.set_pinned(id, *pinned),
            TabBarEvent::KeepOpen(id) => self.keep_open(id),
            TabBarEvent::Beside(_) | TabBarEvent::DropBeside { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tabs_neighbour_is_the_next_else_the_one_before() {
        let mut tabs = TabList::new();
        assert_eq!(tabs.neighbour("a"), None);
        tabs.open(TabBarItem::new("a", "A"));
        assert_eq!(tabs.neighbour("a"), None);
        tabs.open(TabBarItem::new("b", "B"));
        assert_eq!(tabs.neighbour("a").map(AsRef::as_ref), Some("b"));
        assert_eq!(tabs.neighbour("b").map(AsRef::as_ref), Some("a"));
    }

    fn ids(list: &TabList) -> Vec<&str> {
        list.items().iter().map(|item| item.id.as_ref()).collect()
    }

    fn list(names: &[&'static str]) -> TabList {
        let mut list = TabList::new();
        for name in names {
            list.open(TabBarItem::new(*name, *name));
        }
        list
    }

    #[test]
    fn opens_after_the_active_tab() {
        let mut tabs = list(&["a", "b", "c"]);
        tabs.activate("a");
        tabs.open(TabBarItem::new("d", "d"));
        assert_eq!(ids(&tabs), ["a", "d", "b", "c"]);
        assert_eq!(tabs.active().map(AsRef::as_ref), Some("d"));
        tabs.open(TabBarItem::new("b", "b"));
        assert_eq!(ids(&tabs), ["a", "d", "b", "c"]);
        assert_eq!(tabs.active().map(AsRef::as_ref), Some("b"));
    }

    #[test]
    fn a_preview_replaces_the_previous_preview() {
        let mut tabs = list(&["a", "b"]);
        tabs.open(TabBarItem::new("p1", "p1").preview(true));
        tabs.activate("a");
        tabs.open(TabBarItem::new("p2", "p2").preview(true));
        assert_eq!(ids(&tabs), ["a", "b", "p2"]);
        tabs.open(TabBarItem::new("p2", "p2"));
        tabs.open(TabBarItem::new("p3", "p3").preview(true));
        assert_eq!(ids(&tabs), ["a", "b", "p2", "p3"]);
        tabs.set_dirty("p3", true);
        assert!(!tabs.get("p3").unwrap().is_preview());
    }

    #[test]
    fn closing_the_active_tab_activates_a_neighbor() {
        let mut tabs = list(&["a", "b", "c", "d"]);
        tabs.activate("b");
        tabs.close(&["b".into(), "c".into()]);
        assert_eq!(ids(&tabs), ["a", "d"]);
        assert_eq!(tabs.active().map(AsRef::as_ref), Some("d"));
        tabs.close(&["d".into()]);
        assert_eq!(tabs.active().map(AsRef::as_ref), Some("a"));
        tabs.close(&["a".into()]);
        assert_eq!(tabs.active(), None);
    }

    #[test]
    fn pinned_tabs_stay_first() {
        let mut tabs = list(&["a", "b", "c"]);
        tabs.set_pinned("c", true);
        assert_eq!(ids(&tabs), ["c", "a", "b"]);
        tabs.set_pinned("b", true);
        assert_eq!(ids(&tabs), ["c", "b", "a"]);
        tabs.move_tab("a", 0);
        assert_eq!(ids(&tabs), ["c", "b", "a"]);
        tabs.move_tab("c", 9);
        assert_eq!(ids(&tabs), ["b", "c", "a"]);
        tabs.activate("b");
        tabs.open(TabBarItem::new("d", "d"));
        assert_eq!(ids(&tabs), ["b", "c", "d", "a"]);
        tabs.set_pinned("b", false);
        assert_eq!(ids(&tabs), ["c", "b", "d", "a"]);
    }

    #[test]
    fn a_move_takes_the_target_place() {
        let mut tabs = list(&["a", "b", "c", "d"]);
        tabs.apply(&TabBarEvent::Move {
            id: "a".into(),
            to: 2,
        });
        assert_eq!(ids(&tabs), ["b", "c", "a", "d"]);
        tabs.apply(&TabBarEvent::Move {
            id: "d".into(),
            to: 0,
        });
        assert_eq!(ids(&tabs), ["d", "b", "c", "a"]);
    }
}
