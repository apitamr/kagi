/*!
 * Back and Forward between the tabs, over `kagi_core::TabTrail`. A table tab in front steps
 * through its own filters, sort and pages first, as a browser does a page's history.
 */

use gpui::{App, Context, Entity, Window};

use super::{TabShown, Workspace};
use crate::views::workspace::tabs::{tab::TabView, table_tab::TableTab};

impl Workspace {
    /// Brings tab `id` forward and notes the visit; `false` when no tab has that id.
    pub(super) fn activate_tab(&mut self, id: &str) -> bool {
        let activated = self.tabs.activate(id);
        if activated {
            self.note_front_tab();
        }
        activated
    }

    /// Brings tab `id` forward with focus, as a command asked; `false` when no tab has that id.
    pub(super) fn show_tab(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let shown = self.activate_tab(id);
        if shown {
            self.focus_active(window, cx);
            cx.emit(TabShown);
            cx.notify();
        }
        shown
    }

    /// Notes the tab in front as visited, and the split follows it.
    pub(super) fn note_front_tab(&mut self) {
        if let Some(id) = self.tabs.active() {
            self.trail.visit(id);
        }
        self.sync_split();
    }

    /// Whether Back would show something: the table in front's earlier rows, or another tab.
    pub(super) fn can_go_back(&self, cx: &App) -> bool {
        self.front_table()
            .is_some_and(|tab| tab.read(cx).can_step_place(true))
            || self.trail.can_go_back(|id| self.tabs.get(id).is_some())
    }

    /// Whether Forward would show something.
    pub(super) fn can_go_forward(&self, cx: &App) -> bool {
        self.front_table()
            .is_some_and(|tab| tab.read(cx).can_step_place(false))
            || self.trail.can_go_forward(|id| self.tabs.get(id).is_some())
    }

    /// Shows the table in front's earlier filters, sort or page, else the tab visited before.
    pub(super) fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step_front_table(true, window, cx) {
            return;
        }
        let id = self.trail.back(|id| self.tabs.get(id).is_some());
        self.bring_forward(id, window, cx);
    }

    /// Undoes Back: in the table in front, else between the tabs.
    pub(super) fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step_front_table(false, window, cx) {
            return;
        }
        let id = self.trail.forward(|id| self.tabs.get(id).is_some());
        self.bring_forward(id, window, cx);
    }

    /// The table tab in front, if one is.
    pub(super) fn front_table(&self) -> Option<&Entity<TableTab>> {
        match self.active_tab()? {
            TabView::Table(tab) => Some(tab),
            _ => None,
        }
    }

    /// Steps the table in front back or forward; whether it had a step.
    fn step_front_table(
        &mut self,
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.front_table().cloned() else {
            return false;
        };
        tab.update(cx, |tab, cx| tab.step_place(back, window, cx))
    }

    fn bring_forward(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = id
            && self.tabs.activate(&id)
        {
            self.sync_split();
            self.focus_active(window, cx);
            // The tab in front is kept for the next start.
            self.save_tabs_soon(window, cx);
            cx.notify();
        }
    }
}
