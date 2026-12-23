//! Find in the page: the shared find bar over a table tab's rows, without asking the database.

use gpui::{AnyElement, Context, Focusable, Window, actions};
use ui::WindowExt as _;

use super::{KEY_CONTEXT, Mode, TableTab};
use crate::{state::keymap::Shortcut, views::workspace::panes::find_bar::FindBar};

actions!(table_tab, [FindInPage]);

/// Find in the rows read, in a table tab.
pub(super) fn find_shortcut() -> Shortcut {
    Shortcut::new(
        "find-in-page",
        "Find in the page",
        "Tables",
        "secondary-alt-f",
        Some(KEY_CONTEXT),
        || Box::new(FindInPage),
    )
}

impl TableTab {
    /// Opens the find bar, or puts the cursor back in it.
    pub(crate) fn open_page_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.grid.is_none() || self.mode != Mode::Data {
            let why = if self.mode == Mode::Data {
                "No rows read yet to find in"
            } else {
                "Find in the page looks in the rows: switch to Data"
            };
            window.push_toast(cx, ui::Toast::new(why));
            return;
        }
        if self.page_find.is_none() {
            self.page_find = Some(FindBar::new(
                "Find in this page",
                |this: &mut Self, cx| this.apply_page_find(cx),
                window,
                cx,
            ));
        }
        if let Some(find) = &self.page_find {
            find.focus(window, cx);
        }
        cx.notify();
    }

    /// Closes the find bar and shows every row of the page again.
    pub(super) fn close_page_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page_find.take().is_none() {
            return;
        }
        if let Some(grid) = &self.grid {
            grid.update(cx, |grid, cx| grid.set_filter("", cx));
            grid.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Keeps the page's rows holding the text typed.
    pub(crate) fn apply_page_find(&self, cx: &mut Context<Self>) {
        let (Some(find), Some(grid)) = (&self.page_find, &self.grid) else {
            return;
        };
        find.apply(grid, cx);
        cx.notify();
    }

    /// The find bar over the rows, while it is open.
    pub(super) fn render_page_find(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let find = self.page_find.as_ref()?;
        let grid = self.grid.as_ref()?;
        Some(find.render(grid, Self::close_page_find, cx))
    }

    /// The find bar, for tests.
    #[cfg(test)]
    pub fn page_find(&self) -> Option<&FindBar> {
        self.page_find.as_ref()
    }
}
