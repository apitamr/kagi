//! A table tab's table, read a page at a time: sorting and paging ask the database again.

use gpui::{Context, Entity, Window};
use kagi_core::{BrowseRequest, Direction};
use ui::prelude::*;

use super::TableTab;

impl TableTab {
    /// A header click changed the sort: read the first page in the new order.
    pub(super) fn on_sort_change(
        &mut self,
        table: &Entity<Table>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sort: Vec<(String, Direction)> = table
            .read(cx)
            .sorts()
            .iter()
            .filter_map(|&(ix, direction)| {
                Some((self.grid_columns.get(ix)?.clone(), from_grid(direction)))
            })
            .collect();
        if sort == self.browse.sort {
            return;
        }
        if self.refuse_while_pending(cx) {
            self.show_browse_in_grid(cx);
            return;
        }
        self.leave_place();
        self.browse.sort = sort;
        self.browse.page = 0;
        self.load(window, cx);
    }

    /// Shows `page` (from 0) of the table.
    pub(super) fn go_to_page(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_while_pending(cx) {
            return;
        }
        if page != self.browse.page {
            self.leave_place();
        }
        self.browse.page = page;
        self.load(window, cx);
    }

    /// Counts the rows passing the filters, for the pager; a failed count leaves the total out.
    pub(super) fn count_rows(
        &mut self,
        request: BrowseRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self.session.count(request, cx);
        self.count_task = Some(cx.spawn_in(window, async move |this, cx| {
            let total = task.await;
            this.update(cx, |this, cx| {
                this.count_task = None;
                if let Ok(total) = total {
                    this.total = Some(total);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Drops the total (and a count still running), after the filters or the rows changed.
    pub(super) fn forget_total(&mut self) {
        self.total = None;
        self.count_task = None;
    }

    /// Puts the grid's sort back to what the shown page was read with.
    pub(super) fn show_browse_in_grid(&self, cx: &mut Context<Self>) {
        let Some(table) = self.grid.clone() else {
            return;
        };
        let position = |name: &str| self.grid_columns.iter().position(|c| c == name);
        let keys: Vec<_> = self
            .browse
            .sort
            .iter()
            .filter_map(|(name, direction)| Some((position(name)?, to_grid(*direction))))
            .collect();
        table.update(cx, |table, cx| {
            if table.sorts() != keys.as_slice() {
                table.set_sorts(&keys, cx);
            }
        });
    }
}

fn from_grid(direction: SortDirection) -> Direction {
    match direction {
        SortDirection::Ascending => Direction::Ascending,
        SortDirection::Descending => Direction::Descending,
    }
}

fn to_grid(direction: Direction) -> SortDirection {
    match direction {
        Direction::Ascending => SortDirection::Ascending,
        Direction::Descending => SortDirection::Descending,
    }
}

/// Hooks for the workspace tests, which page and filter without a pointer.
#[cfg(test)]
impl TableTab {
    pub fn rows_label(&self) -> Option<String> {
        let shown = self.shown_browse.as_ref()?;
        Some(shown.rows_label(self.page_size, self.page_rows, self.total))
    }

    /// The shown page's rows as loaded (an editable table's).
    pub fn page(&self) -> Vec<Vec<kagi_core::Value>> {
        self.editing
            .as_ref()
            .map_or_default(|e| e.base.rows.clone())
    }

    pub fn has_more(&self) -> bool {
        self.has_more
    }

    pub fn browse_error(&self) -> Option<gpui::SharedString> {
        self.browse_error.clone()
    }
}
