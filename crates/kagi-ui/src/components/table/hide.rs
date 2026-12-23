//! Showing and hiding columns. The rules are in `columns.rs`.

use gpui::{Context, SharedString};

use super::{Table, TableEvent, range::Rect};

impl Table {
    /**
     * Starts with `columns` hidden (builder form of
     * [`Self::set_column_visible`]). The last visible column always stays.
     */
    #[must_use]
    pub fn hidden_columns(mut self, columns: impl IntoIterator<Item = usize>) -> Self {
        for column in columns {
            self.visibility.set(column, false);
        }
        self
    }

    /// Whether `column` shows.
    #[must_use]
    pub fn column_visible(&self, column: usize) -> bool {
        self.visibility.is_visible(column)
    }

    /**
     * Each column's title and whether it shows, in column order: what a
     * column chooser lists.
     */
    #[must_use]
    pub fn column_titles(&self) -> Vec<(SharedString, bool)> {
        self.columns
            .iter()
            .enumerate()
            .map(|(ix, column)| (column.title.clone(), self.visibility.is_visible(ix)))
            .collect()
    }

    /**
     * Shows or hides `column`; the last visible column can't be hidden.
     *
     * A hidden column keeps its data and its index: events, `set_cell`,
     * sort keys and the like still use it. The cell cursor moves to the
     * nearest visible column, an open editor or range in the column
     * closes, and the column's filter is cleared so rows are never hidden
     * by something that can't be seen. Cell ranges copy, fill, paste into
     * and clear only visible columns.
     */
    pub fn set_column_visible(&mut self, column: usize, visible: bool, cx: &mut Context<Self>) {
        if self.visibility.set(column, visible) {
            if !visible {
                self.set_column_filter(column, "", cx);
            }
            self.columns_changed(cx);
        }
    }

    /// Shows every column.
    pub fn show_all_columns(&mut self, cx: &mut Context<Self>) {
        if self.visibility.show_all() {
            self.columns_changed(cx);
        }
    }

    fn columns_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(column) = self.active_column {
            let nearest = self.visibility.nearest(column);
            self.set_active_column(nearest, cx);
        }
        if self
            .range_anchor
            .is_some_and(|(_, column)| !self.visibility.is_visible(column))
        {
            self.range_anchor = None;
        }
        if self
            .editing
            .as_ref()
            .is_some_and(|edit| !self.visibility.is_visible(edit.column))
        {
            self.editing = None;
        }
        cx.emit(TableEvent::ColumnsChange);
        cx.notify();
    }

    /// `rect` with its columns counted among the visible ones; `None` if it holds none.
    pub(super) fn rank_rect(&self, rect: Rect) -> Option<Rect> {
        let mut inside = self.visibility.within(rect.left, rect.right);
        let first = self.visibility.rank(inside.next()?)?;
        let last = self.visibility.rank(
            inside
                .last()
                .unwrap_or_else(|| self.visibility.shown()[first]),
        )?;
        Some(Rect {
            left: first,
            right: last,
            ..rect
        })
    }

    /// The column at `rank` among the visible ones.
    pub(super) fn unrank(&self, rank: usize) -> Option<usize> {
        self.visibility.shown().get(rank).copied()
    }
}
