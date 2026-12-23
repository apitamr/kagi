//! Rows a table fetches in pages as they scroll into view. No GPUI.

use std::{collections::HashMap, ops::Range};

use gpui::SharedString;

/// Pages kept before the least recently used are dropped.
pub const DEFAULT_MAX_PAGES: usize = 400;
/// Rows per page unless the table says otherwise.
pub const DEFAULT_PAGE_SIZE: usize = 100;

enum Page {
    Loading,
    Failed,
    Ready {
        rows: Vec<Vec<SharedString>>,
        used: u64,
    },
}

/**
 * The fetched pages of a result of `total` rows. The cache never fetches:
 * [`Self::missing`] says which rows to ask the app for, and the app's
 * answer goes in with [`Self::provide`].
 */
pub struct PageCache {
    page_size: usize,
    max_pages: usize,
    total: usize,
    pages: HashMap<usize, Page>,
    clock: u64,
    /// Bumps whenever the cache is cleared, so late answers are dropped.
    epoch: u64,
}

impl PageCache {
    /// An empty cache for `total` rows.
    #[must_use]
    pub fn new(total: usize, page_size: usize, max_pages: usize) -> Self {
        Self {
            page_size: page_size.max(1),
            max_pages: max_pages.max(4),
            total,
            pages: HashMap::new(),
            clock: 0,
            epoch: 0,
        }
    }

    /// Rows in the result.
    #[must_use]
    pub fn total(&self) -> usize {
        self.total
    }

    /// Changes the page size, dropping everything fetched.
    pub fn set_page_size(&mut self, page_size: usize) {
        self.page_size = page_size.max(1);
        self.invalidate();
    }

    /**
     * The number every question carries; an answer with another number is
     * about an earlier result.
     */
    #[must_use]
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Pages held, in any state.
    #[cfg(test)]
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Drops every page; answers to earlier questions are ignored from now on.
    pub fn invalidate(&mut self) {
        self.pages.clear();
        self.epoch += 1;
    }

    /// Starts over with a result of `total` rows.
    pub fn reset(&mut self, total: usize) {
        self.total = total;
        self.invalidate();
    }

    /// The row at `ix`, if its page was fetched.
    #[must_use]
    pub fn row(&self, ix: usize) -> Option<&[SharedString]> {
        match self.pages.get(&(ix / self.page_size))? {
            Page::Ready { rows, .. } if ix < self.total => {
                rows.get(ix % self.page_size).map(Vec::as_slice)
            }
            _ => None,
        }
    }

    /// The row at `ix` for changing a cell.
    pub fn row_mut(&mut self, ix: usize) -> Option<&mut Vec<SharedString>> {
        match self.pages.get_mut(&(ix / self.page_size))? {
            Page::Ready { rows, .. } if ix < self.total => rows.get_mut(ix % self.page_size),
            _ => None,
        }
    }

    /// Every row held, page by page in no particular order.
    pub fn loaded(&self) -> impl Iterator<Item = &[SharedString]> {
        self.pages
            .values()
            .flat_map(|page| match page {
                Page::Ready { rows, .. } => rows.as_slice(),
                _ => &[],
            })
            .map(Vec::as_slice)
    }

    /// Whether the page holding `ix` was asked for and not answered.
    #[cfg(test)]
    pub fn is_loading(&self, ix: usize) -> bool {
        matches!(self.pages.get(&(ix / self.page_size)), Some(Page::Loading))
    }

    /// Whether the page holding `ix` failed.
    #[must_use]
    pub fn has_failed(&self, ix: usize) -> bool {
        matches!(self.pages.get(&(ix / self.page_size)), Some(Page::Failed))
    }

    /**
     * Notes that `visible` is in view and returns the row ranges to ask the
     * app for (`prefetch` more pages on each side), which then count as asked.
     */
    pub fn missing(&mut self, visible: Range<usize>, prefetch: usize) -> Vec<Range<usize>> {
        if self.total == 0 || visible.start >= visible.end {
            return Vec::new();
        }
        self.clock += 1;
        let first = visible.start.min(self.total - 1) / self.page_size;
        let last = (visible.end - 1).min(self.total - 1) / self.page_size;
        for page in first..=last {
            if let Some(Page::Ready { used, .. }) = self.pages.get_mut(&page) {
                *used = self.clock;
            }
        }
        let last_page = (self.total - 1) / self.page_size;
        let from = first.saturating_sub(prefetch);
        let to = last.saturating_add(prefetch).min(last_page);
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for page in from..=to {
            if self.pages.contains_key(&page) {
                continue;
            }
            self.pages.insert(page, Page::Loading);
            let rows = page * self.page_size..((page + 1) * self.page_size).min(self.total);
            match ranges.last_mut() {
                Some(last) if last.end == rows.start => last.end = rows.end,
                _ => ranges.push(rows),
            }
        }
        ranges
    }

    /**
     * Stores the rows from `start` on, and says whether any were kept. Only
     * pages covered whole (or to the result's end) are kept; any other it
     * touches is asked for again. Ignored when `epoch` is not the current one.
     */
    pub fn provide(&mut self, epoch: u64, start: usize, rows: Vec<Vec<SharedString>>) -> bool {
        if epoch != self.epoch || rows.is_empty() || start >= self.total {
            return false;
        }
        let end = (start + rows.len()).min(self.total);
        let mut stored = false;
        let mut rows = rows.into_iter();
        let mut at = start;
        while at < end {
            let page = at / self.page_size;
            let page_start = page * self.page_size;
            let page_end = (page_start + self.page_size).min(self.total);
            let take = page_end.min(end) - at;
            let chunk: Vec<_> = rows.by_ref().take(take).collect();
            if at == page_start && at + chunk.len() == page_end {
                self.pages.insert(
                    page,
                    Page::Ready {
                        rows: chunk,
                        used: self.clock,
                    },
                );
                stored = true;
            } else if matches!(self.pages.get(&page), Some(Page::Loading)) {
                self.pages.remove(&page);
            }
            at += take;
        }
        self.evict();
        stored
    }

    /// Marks the asked-for pages of `rows` as failed until [`Self::retry`].
    pub fn fail(&mut self, epoch: u64, rows: Range<usize>) {
        if epoch != self.epoch || rows.start >= rows.end {
            return;
        }
        for page in rows.start / self.page_size..=(rows.end - 1) / self.page_size {
            if matches!(self.pages.get(&page), Some(Page::Loading)) {
                self.pages.insert(page, Page::Failed);
            }
        }
    }

    /// Forgets the failed pages, so what is in view is asked for again.
    pub fn retry(&mut self) {
        self.pages.retain(|_, page| !matches!(page, Page::Failed));
    }

    fn evict(&mut self) {
        while self.pages.len() > self.max_pages {
            let oldest = self
                .pages
                .iter()
                .filter_map(|(ix, page)| match page {
                    Page::Ready { used, .. } => Some((*used, *ix)),
                    _ => None,
                })
                .min();
            match oldest {
                Some((_, ix)) => {
                    self.pages.remove(&ix);
                }
                None => return,
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)] // One range is the usual answer.
mod tests {
    use super::*;

    fn rows(range: Range<usize>) -> Vec<Vec<SharedString>> {
        range
            .map(|i| vec![SharedString::from(i.to_string())])
            .collect()
    }

    fn cache(total: usize) -> PageCache {
        PageCache::new(total, 10, 8)
    }

    fn cell(cache: &PageCache, ix: usize) -> Option<String> {
        cache.row(ix).map(|row| row[0].to_string())
    }

    #[test]
    fn what_is_in_view_and_around_it_is_asked_for_once() {
        let mut c = cache(1000);
        assert_eq!(c.missing(15..25, 0), [10..30]);
        assert!(c.is_loading(12));
        assert!(c.missing(15..25, 0).is_empty(), "already asked for");
        assert_eq!(c.missing(15..25, 1), [0..10, 30..40], "the prefetch pages");
        assert_eq!(c.page_count(), 4);
    }

    #[test]
    fn answers_fill_pages_and_rows_read_back() {
        let mut c = cache(1000);
        let epoch = c.epoch();
        c.missing(0..10, 0);
        assert_eq!(cell(&c, 3), None, "asked for, not answered");
        assert!(c.provide(epoch, 0, rows(0..10)));
        assert_eq!(
            (cell(&c, 3), cell(&c, 9), cell(&c, 10)),
            (Some("3".into()), Some("9".into()), None)
        );
        assert!(c.missing(0..10, 0).is_empty());
    }

    #[test]
    fn the_last_short_page_is_complete_at_the_end_of_the_result() {
        let mut c = cache(25);
        assert_eq!(c.missing(20..25, 0), [20..25]);
        assert!(c.provide(c.epoch(), 20, rows(20..25)));
        assert_eq!(cell(&c, 24), Some("24".into()));
        assert_eq!(cell(&c, 25), None, "past the end");
    }

    #[test]
    fn an_answer_covering_part_of_a_page_forgets_it() {
        let mut c = cache(100);
        let epoch = c.epoch();
        c.missing(0..30, 0);
        assert!(c.provide(epoch, 5, rows(5..28)), "page 1 is whole");
        assert_eq!(cell(&c, 15), Some("15".into()));
        assert_eq!(cell(&c, 7), None);
        assert!(!c.is_loading(7), "forgotten, so it is asked for again");
        assert_eq!(c.missing(0..30, 0), [0..10, 20..30]);
    }

    #[test]
    fn one_answer_can_span_many_pages() {
        let mut c = cache(100);
        let epoch = c.epoch();
        c.missing(0..50, 0);
        assert!(c.provide(epoch, 0, rows(0..50)));
        assert_eq!(cell(&c, 49), Some("49".into()));
    }

    #[test]
    fn answers_to_an_earlier_result_are_ignored() {
        let mut c = cache(100);
        let old = c.epoch();
        c.missing(0..10, 0);
        c.invalidate();
        assert!(!c.provide(old, 0, rows(0..10)));
        assert_eq!(cell(&c, 0), None);
        assert_eq!(c.missing(0..10, 0), [0..10], "asked for again");
        c.fail(old, 0..10);
        assert!(
            c.is_loading(0),
            "a late failure of the old question is ignored too"
        );
    }

    #[test]
    fn failed_pages_wait_for_a_retry() {
        let mut c = cache(100);
        let epoch = c.epoch();
        c.missing(0..10, 0);
        c.fail(epoch, 0..10);
        assert!(c.has_failed(3));
        assert!(c.missing(0..10, 0).is_empty(), "no automatic retry");
        c.retry();
        assert_eq!(c.missing(0..10, 0), [0..10]);
    }

    #[test]
    fn the_least_recently_used_pages_go_first() {
        let mut c = PageCache::new(1000, 10, 4);
        let epoch = c.epoch();
        for page in 0..4 {
            c.missing(page * 10..page * 10 + 10, 0);
            c.provide(epoch, page * 10, rows(page * 10..page * 10 + 10));
        }
        c.missing(0..10, 0);
        c.missing(50..60, 0);
        c.provide(epoch, 50, rows(50..60));
        assert_eq!(cell(&c, 5), Some("5".into()), "page 0 was just in view");
        assert_eq!(cell(&c, 15), None, "page 1 was the oldest");
        assert_eq!(c.page_count(), 4);
    }

    #[test]
    fn loaded_lists_only_what_was_fetched() {
        let mut c = cache(1000);
        c.missing(0..30, 0);
        c.provide(c.epoch(), 10, rows(10..20));
        assert_eq!(c.loaded().count(), 10);
        let mut first: Vec<String> = c.loaded().map(|row| row[0].to_string()).collect();
        first.sort();
        assert_eq!(first.first().map(String::as_str), Some("10"));
    }

    #[test]
    fn changing_a_cell_changes_the_cached_row() {
        let mut c = cache(100);
        c.missing(0..10, 0);
        c.provide(c.epoch(), 0, rows(0..10));
        if let Some(row) = c.row_mut(2) {
            row[0] = "edited".into();
        }
        assert_eq!(cell(&c, 2), Some("edited".into()));
        assert!(c.row_mut(20).is_none());
    }

    #[test]
    fn reset_changes_the_size_and_forgets_everything() {
        let mut c = cache(100);
        c.missing(0..10, 0);
        c.provide(c.epoch(), 0, rows(0..10));
        let epoch = c.epoch();
        c.reset(5);
        assert_eq!((c.total(), c.page_count()), (5, 0));
        assert!(c.epoch() > epoch);
        c.set_page_size(0);
        assert_eq!(c.missing(0..1, 0), [0..1], "a page is never empty");
    }

    #[test]
    fn nothing_to_ask_for_in_an_empty_result_or_view() {
        assert!(cache(0).missing(0..10, 1).is_empty());
        assert!(cache(10).missing(5..5, 1).is_empty());
        assert_eq!(
            cache(10).missing(40..50, 0),
            [0..10],
            "a view past the end clamps"
        );
    }

    #[test]
    fn a_million_rows_ask_for_one_page() {
        let mut c = PageCache::new(10_000_000, 100, 400);
        assert_eq!(c.missing(5_000_000..5_000_040, 1), [4_999_900..5_000_200]);
    }
}
