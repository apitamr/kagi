//! Find in results: a bar over a query's rows keeping those with a cell containing the text typed.

use gpui::{AnyElement, Context, Focusable, Window, actions};

use super::QueryTab;
use crate::{state::keymap::Shortcut, views::workspace::panes::find_bar::FindBar};

actions!(query_tab, [FindInResults]);

/// The results' key context, where Cmd+F finds in them.
pub(super) const RESULTS_CONTEXT: &str = "QueryResults";

/// Find in the results, while they have focus.
pub(super) fn find_shortcut() -> Shortcut {
    Shortcut::new(
        "find-in-results",
        "Find in the results",
        "Queries",
        "secondary-f",
        Some(RESULTS_CONTEXT),
        || Box::new(FindInResults),
    )
}

impl QueryTab {
    /// Opens the find bar, or puts the cursor back in it.
    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.results.is_none() {
            return;
        }
        if self.find.is_none() {
            self.find = Some(FindBar::new(
                "Find in results",
                |this: &mut Self, cx| this.apply_find(cx),
                window,
                cx,
            ));
        }
        if let Some(find) = &self.find {
            find.focus(window, cx);
        }
        cx.notify();
    }

    /// Closes the find bar and shows every row again.
    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_none() {
            return;
        }
        if let Some(grid) = &self.results {
            grid.update(cx, |grid, cx| grid.set_filter("", cx));
            grid.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Shows only the rows with a cell containing the text typed.
    pub(super) fn apply_find(&self, cx: &mut Context<Self>) {
        let (Some(find), Some(grid)) = (&self.find, &self.results) else {
            return;
        };
        find.apply(grid, cx);
        cx.notify();
    }

    /// The find bar over the rows, while it is open and they show.
    pub(super) fn render_find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let find = self.find.as_ref()?;
        let grid = self.results.as_ref()?;
        Some(find.render(grid, Self::close_find, cx))
    }
}
