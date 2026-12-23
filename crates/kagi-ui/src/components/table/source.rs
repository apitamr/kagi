/*!
 * A table whose rows live in a database: it holds only the pages in view
 * (the cache is in `remote.rs`) and leaves sorting and filtering to the app.
 */

use std::ops::Range;

use gpui::{Context, SharedString};

use super::{
    Table, TableEvent,
    remote::{DEFAULT_MAX_PAGES, DEFAULT_PAGE_SIZE, PageCache},
};

const PREFETCH_PAGES: usize = 1;

impl Table {
    /**
     * Makes this a table over a result of `total` rows that it does not
     * hold: it asks for the rows in view with [`TableEvent::NeedRows`] and
     * the app answers with [`Self::provide_rows`].
     *
     * Sorting and filtering report what was asked ([`TableEvent::Sort`],
     * [`TableEvent::SortChange`], [`TableEvent::FilterChange`]) but reorder
     * nothing: run the query again and call [`Self::set_row_count`].
     * Select-all does nothing.
     */
    #[must_use]
    pub fn remote_rows(mut self, total: usize) -> Self {
        self.rows = Vec::new();
        self.remote = Some(PageCache::new(total, DEFAULT_PAGE_SIZE, DEFAULT_MAX_PAGES));
        self.rearrange();
        self
    }

    /**
     * Shows the rows in the order given, for a page the database sorted and
     * filtered: sorting and filtering report what was asked but reorder and
     * hide nothing, except a find ([`Self::set_filter`]).
     */
    #[must_use]
    pub fn server_order(mut self, server_order: bool) -> Self {
        self.server_order = server_order;
        self.rearrange();
        self
    }

    /// Rows per page fetched (default 100); set before the first rows are asked for.
    #[must_use]
    pub fn page_size(mut self, rows: usize) -> Self {
        if let Some(cache) = &mut self.remote {
            cache.set_page_size(rows);
        }
        self
    }

    /// Whether the rows come from the app a page at a time.
    #[must_use]
    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    /**
     * Starts a new result of `total` rows: forgets the pages, the selection
     * and the open editor, and goes back to the top.
     */
    pub fn set_row_count(&mut self, total: usize, cx: &mut Context<Self>) {
        let Some(cache) = &mut self.remote else {
            return;
        };
        cache.reset(total);
        self.selected.clear();
        self.active = None;
        self.anchor = None;
        self.range_anchor = None;
        self.editing = None;
        self.last_commit = None;
        self.rearrange();
        self.scroll_handle.scroll_to_item_top(0);
        cx.notify();
    }

    /// Fetches the rows in view again, keeping the selection and scroll position.
    pub fn invalidate_rows(&mut self, cx: &mut Context<Self>) {
        if let Some(cache) = &mut self.remote {
            cache.invalidate();
            cx.notify();
        }
    }

    /**
     * The number a question carries and an answer must send back, so an
     * answer that arrives late for an earlier result is dropped.
     */
    #[must_use]
    pub fn rows_epoch(&self) -> u64 {
        self.remote.as_ref().map_or(0, PageCache::epoch)
    }

    /**
     * Answers a [`TableEvent::NeedRows`]: `rows` start at row `start`.
     * Pages the answer does not cover whole are asked for again; if fewer
     * rows exist than the count said, call [`Self::set_row_count`].
     */
    pub fn provide_rows(
        &mut self,
        epoch: u64,
        start: usize,
        rows: Vec<Vec<SharedString>>,
        cx: &mut Context<Self>,
    ) {
        if self
            .remote
            .as_mut()
            .is_some_and(|cache| cache.provide(epoch, start, rows))
        {
            cx.notify();
        }
    }

    /**
     * Reports that a [`TableEvent::NeedRows`] could not be answered; those
     * rows show as failed until [`Self::retry_rows`].
     */
    pub fn rows_failed(&mut self, epoch: u64, rows: Range<usize>, cx: &mut Context<Self>) {
        if let Some(cache) = &mut self.remote {
            cache.fail(epoch, rows);
            cx.notify();
        }
    }

    /// Asks again for the failed rows in view.
    pub fn retry_rows(&mut self, cx: &mut Context<Self>) {
        if let Some(cache) = &mut self.remote {
            cache.retry();
            cx.notify();
        }
    }

    /// Rows in the result.
    pub(super) fn total_rows(&self) -> usize {
        self.remote
            .as_ref()
            .map_or(self.rows.len(), PageCache::total)
    }

    /// A row's cells, if it is held.
    pub(super) fn row_cells(&self, row: usize) -> Option<&[SharedString]> {
        match &self.remote {
            Some(cache) => cache.row(row),
            None => self.rows.get(row).map(Vec::as_slice),
        }
    }

    /// The rows held: every row, or the fetched pages.
    pub(super) fn loaded_rows(&self) -> Box<dyn Iterator<Item = &[SharedString]> + '_> {
        match &self.remote {
            Some(cache) => Box::new(cache.loaded()),
            None => Box::new(self.rows.iter().map(Vec::as_slice)),
        }
    }

    /// Asks for the pages around the rows in view.
    pub(super) fn request_rows(&mut self, visible: Range<usize>, cx: &mut Context<Self>) {
        let Some(cache) = &mut self.remote else {
            return;
        };
        let epoch = cache.epoch();
        for rows in cache.missing(visible, PREFETCH_PAGES) {
            cx.emit(TableEvent::NeedRows { rows, epoch });
        }
    }

    /// Whether the row's page is on its way or failed, for the placeholder.
    pub(super) fn row_state(&self, row: usize) -> RowState {
        match &self.remote {
            None => RowState::Ready,
            Some(cache) if cache.row(row).is_some() => RowState::Ready,
            Some(cache) if cache.has_failed(row) => RowState::Failed,
            Some(_) => RowState::Loading,
        }
    }
}

/// Whether a row's cells are there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowState {
    Ready,
    Loading,
    Failed,
}

#[cfg(test)]
mod tests;
