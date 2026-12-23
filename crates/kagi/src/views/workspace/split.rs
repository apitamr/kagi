/*!
 * Two tabs side by side over `kagi_core::TabSplit`. The tab in front is the pane with focus,
 * so whatever acts on the front tab acts on that pane.
 */

use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*, px};
use kagi_core::{Pane, TabSplit};
use ui::prelude::*;

use super::{FocusOtherPane, KEY_CONTEXT, ToggleSplit, Workspace};
use crate::state::keymap::Shortcut;

/// The smallest a pane gets, in percent of the tab area.
const PANE_MIN: f32 = 30.;

/// The split's shortcuts (see [`crate::state::keymap`]).
pub(super) fn shortcuts() -> [Shortcut; 2] {
    let ctx = Some(KEY_CONTEXT);
    [
        Shortcut::new(
            "split-view",
            "Split the view",
            "Tabs",
            "secondary-\\",
            ctx,
            || Box::new(ToggleSplit),
        ),
        Shortcut::new(
            "focus-other-pane",
            "Focus the other pane",
            "Tabs",
            "secondary-alt-\\",
            ctx,
            || Box::new(FocusOtherPane),
        ),
    ]
}

impl Workspace {
    /// The tab in the pane without focus, while split.
    pub fn beside_tab(&self) -> Option<&str> {
        self.split.as_ref().map(TabSplit::beside)
    }

    /// What the split command does now.
    pub fn split_label(&self) -> &'static str {
        if self.split.is_some() {
            "Close the split"
        } else {
            "Split the view"
        }
    }

    /// Whether there is something to split or a split to close.
    pub fn can_split(&self) -> bool {
        let tabs = self.tabs.items().len();
        tabs > 1 || (tabs == 1 && self.takes_queries())
    }

    /// Closes the split, else shows a neighbour of the tab in front beside it, or a new query tab.
    pub fn toggle_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.split.take().is_some() {
            self.split_changed(window, cx);
            return;
        }
        let Some(front) = self.tabs.active().cloned() else {
            return;
        };
        if let Some(neighbour) = self.tabs.neighbour(&front) {
            self.split = TabSplit::new(front.as_ref(), neighbour.as_ref());
        } else if self.takes_queries() {
            self.new_query_tab(window, cx);
            let new = self.tabs.active().cloned();
            self.split = new
                .and_then(|new| TabSplit::new(front.as_ref(), new.as_ref()))
                .and_then(|split| self.followed(split));
        }
        self.split_changed(window, cx);
    }

    /// Shows tab `id` beside the one in front, splitting if need be.
    pub(super) fn show_beside(
        &mut self,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let front = self.tabs.active().cloned();
        match &mut self.split {
            Some(split) => split.put_beside(id),
            None if front.as_ref() == Some(id) => return self.toggle_split(window, cx),
            None => {
                self.split = front.and_then(|front| TabSplit::new(front.as_ref(), id.as_ref()));
            }
        }
        self.split_changed(window, cx);
    }

    /// Puts dropped tab `id` in `pane`, splitting if need be, the tab in front in the other.
    pub(super) fn drop_beside(
        &mut self,
        id: &SharedString,
        pane: Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(split) = &mut self.split {
            split.place(id, pane);
        } else {
            let front = self.tabs.active().cloned();
            let other = front
                .filter(|front| front != id)
                .or_else(|| self.tabs.neighbour(id).cloned());
            let Some(other) = other else {
                return self.toggle_split(window, cx);
            };
            self.split = match pane {
                Pane::Left => TabSplit::new(id.as_ref(), other.as_ref()),
                Pane::Right => TabSplit::new(other.as_ref(), id.as_ref()),
            };
        }
        self.activate_tab(id);
        self.focus_active(window, cx);
        self.split_changed(window, cx);
    }

    /// How much of the width the left pane takes, 0 to 1.
    pub fn left_share(&self) -> f32 {
        self.split
            .as_ref()
            .and(self.split_sizes.first())
            .map_or(0.5, |percent| percent / 100.)
    }

    /// Goes back to the pane of tab `from`, where a tab read in the background was asked for.
    pub(super) fn back_to_pane(&mut self, from: Option<&SharedString>) {
        if let Some(from) = from
            && self.split.as_ref().is_some_and(|split| split.shows(from))
        {
            self.activate_tab(from);
        }
    }

    /// Focus came into pane `pane`: its tab comes to the front, leaving focus where it went.
    pub(super) fn pane_focused(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let Some(split) = &self.split else {
            return;
        };
        let id = match pane {
            Pane::Left => split.left(),
            Pane::Right => split.right(),
        }
        .to_owned();
        if self.tabs.active().is_some_and(|front| front.as_ref() != id) {
            self.activate_tab(&id);
            self.save_tabs_soon(window, cx);
            cx.notify();
        }
    }

    /// Moves focus to the other pane.
    pub(super) fn focus_other_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(beside) = self.beside_tab().map(str::to_owned) {
            self.bring_pane_forward(&beside, window, cx);
        }
    }

    /// Brings the split in line with the tabs after they changed.
    pub(super) fn sync_split(&mut self) {
        self.split = self.split.take().and_then(|split| self.followed(split));
    }

    fn followed(&self, split: TabSplit) -> Option<TabSplit> {
        split.follow(self.tabs.active().map(AsRef::as_ref), |id| {
            self.tabs.get(id).is_some()
        })
    }

    fn split_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_tabs_soon(window, cx);
        cx.notify();
    }

    fn bring_pane_forward(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.active().is_some_and(|front| front.as_ref() == id) {
            return;
        }
        self.activate_tab(id);
        self.focus_active(window, cx);
        self.save_tabs_soon(window, cx);
        cx.notify();
    }

    /// The two panes, while split.
    pub(super) fn render_split(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let split = self.split.as_ref()?;
        let left = self.render_pane(Pane::Left, split.left(), cx)?;
        let right = self.render_pane(Pane::Right, split.right(), cx)?;
        Some(
            ResizablePanelGroup::horizontal("tab-split")
                .initial_sizes(&self.split_sizes)
                .on_resize(cx.listener(|this, sizes: &[f32], _, _| {
                    this.split_sizes = sizes.to_vec();
                }))
                .child(ResizablePanel::new().min_size(PANE_MIN).child(left))
                .child(ResizablePanel::new().min_size(PANE_MIN).child(right))
                .into_any_element(),
        )
    }

    /// A press anywhere in the pane brings its tab forward before the press lands.
    fn render_pane(&self, pane: Pane, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.tab_view(id)?.view();
        let focused = self.tabs.active().is_some_and(|front| front.as_ref() == id);
        let line = cx.theme().colors.primary;
        let press = id.to_owned();
        Some(
            div()
                .id(match pane {
                    Pane::Left => "pane-left",
                    Pane::Right => "pane-right",
                })
                .track_focus(&self.pane_focus[pane_index(pane)])
                .relative()
                .size_full()
                .capture_any_mouse_down(cx.listener(move |this, _, window, cx| {
                    this.bring_pane_forward(&press, window, cx);
                }))
                .child(tab)
                .when(focused, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(px(1.))
                            .bg(line),
                    )
                })
                .into_any_element(),
        )
    }

    /// Restores a kept split of tabs `left` and `right`.
    pub(super) fn restore_split(&mut self, left: &str, right: &str) {
        self.split = TabSplit::new(left, right).and_then(|split| self.followed(split));
    }
}

/// `pane`'s place in the panes' focus handles.
pub(super) fn pane_index(pane: Pane) -> usize {
    match pane {
        Pane::Left => 0,
        Pane::Right => 1,
    }
}
