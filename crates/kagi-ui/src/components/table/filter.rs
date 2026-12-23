/*!
 * Row filters: one text for every column and, optionally, a box under each
 * header. The rules are in `query.rs`.
 */

use gpui::{Context, Focusable, IntoElement, Window, div, prelude::*, px};

use super::{Order, Table, TableEvent, cell, row_divider};
use crate::{
    components::{TextInput, input::InputEvent},
    styled::Sizable,
    theme::ActiveTheme,
};

impl Table {
    /**
     * Shows a row of filter boxes under the header, one per column. A row
     * shows when each box's text is in its cell, ignoring case.
     */
    #[must_use]
    pub fn filter_row(mut self, show: bool) -> Self {
        self.filter_row = show;
        self
    }

    /**
     * Shows or hides the filter boxes. Showing them puts the cursor in the
     * first visible one; hiding them clears their filters, so no filter
     * goes on hiding rows unseen.
     */
    pub fn set_filter_row(&mut self, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_row == show {
            return;
        }
        self.filter_row = show;
        if show {
            self.ensure_filter_inputs(window, cx);
            let first = self.visibility.shown().first().copied();
            if let Some(input) = first.and_then(|ix| self.filter_inputs.get(ix)) {
                let handle = input.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
        } else {
            let mut cleared = false;
            for column in 0..self.columns.len() {
                cleared |= self.filter.set_column(column, "");
            }
            self.filter_inputs.clear();
            self.filter_subscriptions.clear();
            if cleared {
                self.filtered(cx);
            }
        }
        cx.notify();
    }

    /// Whether the filter boxes show.
    #[must_use]
    pub fn has_filter_row(&self) -> bool {
        self.filter_row
    }

    /**
     * Shows only rows with some cell containing `text`, ignoring case; the
     * empty text shows every row. Combines with the column filters and
     * keeps the sort. Hidden rows stay selected but are not reported
     * until they show again.
     */
    pub fn set_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.filter.set_any(text) {
            self.filtered(cx);
        }
    }

    /// The text set with [`Self::set_filter`].
    #[must_use]
    pub fn filter(&self) -> &str {
        self.filter.any()
    }

    /**
     * Shows only rows whose cell in `column` contains `text`, and fills
     * that column's filter box.
     */
    pub fn set_column_filter(&mut self, column: usize, text: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.filter_inputs.get(column) {
            input.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
        }
        self.apply_column_filter(column, text, cx);
    }

    /// The text a column's cells must contain.
    #[must_use]
    pub fn column_filter(&self, column: usize) -> &str {
        self.filter.column(column)
    }

    /**
     * The rows as shown, when they aren't the rows given in their order:
     * indices into those rows, sorted and with what the filters hide left
     * out, so what reads them (a chart) can follow the grid.
     */
    #[must_use]
    pub fn shown_rows(&self) -> Option<&[usize]> {
        match &self.order {
            Order::Identity(_) => None,
            Order::Mapped(rows) => Some(rows),
        }
    }

    /// Number of rows that pass the filters.
    #[must_use]
    pub fn visible_row_count(&self) -> usize {
        self.order.len()
    }

    fn apply_column_filter(&mut self, column: usize, text: &str, cx: &mut Context<Self>) {
        if column < self.columns.len() && self.filter.set_column(column, text) {
            self.filtered(cx);
        }
    }

    fn filtered(&mut self, cx: &mut Context<Self>) {
        self.rearrange();
        self.editing = None;
        self.range_anchor = None;
        if !self.order.is_empty() {
            self.scroll_handle.scroll_to_item_top(0);
        }
        cx.emit(TableEvent::FilterChange);
        cx.notify();
    }

    /// Made on first render: the boxes need a window, which the builders don't have.
    pub(super) fn ensure_filter_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.filter_row || self.filter_inputs.len() == self.columns.len() {
            return;
        }
        self.filter_inputs.clear();
        self.filter_subscriptions.clear();
        for column in 0..self.columns.len() {
            let text = self.filter.column(column).to_owned();
            let size = self.size;
            let input = cx.new(|cx| {
                TextInput::new(window, cx)
                    .placeholder("Filter")
                    .plain(true)
                    .default_text(text)
                    .with_size(size)
            });
            let subscription = cx.subscribe(&input, move |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change(text) = event {
                    this.apply_column_filter(column, text, cx);
                }
            });
            self.filter_inputs.push(input);
            self.filter_subscriptions.push(subscription);
        }
    }

    pub(super) fn render_filter_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = cx.theme().colors;
        let cells = self
            .visibility
            .shown()
            .iter()
            .filter_map(|&ix| Some((ix, self.filter_inputs.get(ix)?, self.columns.get(ix)?)))
            .map(|(ix, input, column)| {
                cell(column, self.cell_width(ix), self.size, true)
                    .debug_selector(move || format!("table-filter-{ix}"))
                    .child(div().flex_1().min_w_0().child(input.clone()))
                    .into_any_element()
            })
            .collect();
        let row = div()
            .flex()
            .flex_none()
            .h(self.row_height())
            .relative()
            .pb(px(1.))
            .child(row_divider(c.border_variant));
        let gutter = self.gutter_cell(None, cx);
        self.with_frozen(row, gutter, cells, c.background, None, px(1.), cx)
    }
}
