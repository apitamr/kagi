/*!
 * The editor's document model, free of GPUI: text, syntax tree, selection and undo history,
 * plus the editing commands shared by the plain editor and Vim's insert mode.
 */

use std::ops::Range;

use super::{
    buffer::Buffer,
    language::Language,
    syntax::{Span, Syntax},
    text::{closing, is_word_char, opening},
};

const HISTORY_LIMIT: usize = 500;

/// A selection; `head` is where the caret is. Empty when both are equal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(offset: usize) -> Self {
        Self {
            anchor: offset,
            head: offset,
        }
    }

    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }
}

/// One replaced piece of text, enough to apply it in either direction.
#[derive(Debug, Clone)]
struct Change {
    start: usize,
    old: String,
    new: String,
}

#[derive(Debug, Clone)]
struct Transaction {
    changes: Vec<Change>,
    before: Selection,
    after: Selection,
    /// Plain typing: the next typed text at the caret joins this step.
    typing: bool,
}

#[derive(Default)]
struct History {
    undo: Vec<Transaction>,
    redo: Vec<Transaction>,
    open: Option<Transaction>,
    depth: usize,
}

/// A position that follows the text through edits (see [`Doc::anchor`]).
pub(crate) type AnchorId = usize;

/// Offsets inside the replaced text move to its end.
fn shift(offset: usize, start: usize, old_len: usize, new_len: usize) -> usize {
    if offset <= start {
        offset
    } else if offset >= start + old_len {
        offset - old_len + new_len
    } else {
        start + new_len
    }
}

/// A fold over rows `start..=end`, anchored at their line ends so they follow edits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fold {
    start: AnchorId,
    end: AnchorId,
    pub closed: bool,
}

pub(crate) struct Doc {
    pub buffer: Buffer,
    folds: Vec<Fold>,
    /// Bumped when folds change (display maps are rebuilt).
    pub folds_version: usize,
    pub syntax: Syntax,
    /// The primary selection.
    pub sel: Selection,
    /// Secondary cursors (multi-cursor editing), unordered.
    pub others: Vec<Selection>,
    /// Anchored offsets; `None` marks a free slot.
    anchors: Vec<Option<usize>>,
    /// Sorted by start, shifted by edits (plain ranges rather than anchors: there can be thousands).
    highlights: Vec<Span>,
    /// Column `gq` wraps at.
    pub text_width: usize,
    /// Display column kept while moving up and down.
    pub goal_col: Option<usize>,
    pub tab_size: usize,
    /// Indent with tabs instead of spaces.
    pub hard_tabs: bool,
    pub auto_pairs: bool,
    /// Bumped by every edit.
    pub version: usize,
    history: History,
}

impl Doc {
    pub fn new(text: &str, language: Language) -> Self {
        Self {
            buffer: Buffer::new(text),
            folds: Vec::new(),
            folds_version: 0,
            syntax: Syntax::new(language, text),
            sel: Selection::default(),
            others: Vec::new(),
            anchors: Vec::new(),
            highlights: Vec::new(),
            text_width: 80,
            goal_col: None,
            tab_size: 4,
            hard_tabs: language.uses_tabs(),
            auto_pairs: true,
            version: 0,
            history: History::default(),
        }
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn language(&self) -> Language {
        self.syntax.language()
    }

    pub fn set_language(&mut self, language: Language) {
        self.syntax.set_language(language, self.buffer.text());
        self.hard_tabs = language.uses_tabs();
    }

    /// Replaces the whole text and forgets the history.
    pub fn set_text(&mut self, text: &str) {
        self.buffer = Buffer::new(text);
        self.syntax.reset(text);
        self.clear_folds();
        self.history = History::default();
        let caret = self.sel.head.min(text.len());
        self.sel = Selection::caret(self.clamp(caret));
        self.others.clear();
        for slot in 0..self.anchors.len() {
            if let Some(offset) = self.anchors[slot] {
                self.anchors[slot] = Some(self.clamp(offset));
            }
        }
        self.highlights.clear();
        self.goal_col = None;
        self.version += 1;
    }

    /// The nearest char boundary at or before `offset`.
    pub fn clamp(&self, offset: usize) -> usize {
        let text = self.buffer.text();
        let mut offset = offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    /// Anchors `offset` so it follows later edits.
    pub fn anchor(&mut self, offset: usize) -> AnchorId {
        if let Some(slot) = self.anchors.iter().position(Option::is_none) {
            self.anchors[slot] = Some(offset);
            slot
        } else {
            self.anchors.push(Some(offset));
            self.anchors.len() - 1
        }
    }

    pub fn anchor_offset(&self, id: AnchorId) -> Option<usize> {
        self.anchors
            .get(id)
            .copied()
            .flatten()
            .map(|offset| self.clamp(offset))
    }

    pub fn move_anchor(&mut self, id: AnchorId, offset: usize) {
        if let Some(slot) = self.anchors.get_mut(id) {
            *slot = Some(offset);
        }
    }

    pub fn drop_anchor(&mut self, id: AnchorId) {
        if let Some(slot) = self.anchors.get_mut(id) {
            *slot = None;
        }
    }

    fn shift_positions(&mut self, start: usize, old_len: usize, new_len: usize) {
        let s = |offset| shift(offset, start, old_len, new_len);
        self.sel = Selection {
            anchor: s(self.sel.anchor),
            head: s(self.sel.head),
        };
        for sel in &mut self.others {
            *sel = Selection {
                anchor: s(sel.anchor),
                head: s(sel.head),
            };
        }
        for offset in self.anchors.iter_mut().flatten() {
            *offset = s(*offset);
        }
        if !self.highlights.is_empty() {
            for span in &mut self.highlights {
                span.range = s(span.range.start)..s(span.range.end);
            }
            // An edit over a whole highlight leaves it empty.
            self.highlights.retain(|span| !span.range.is_empty());
        }
    }

    /// Replaces the app's highlights (empty ranges are dropped).
    pub fn set_highlights(&mut self, highlights: impl IntoIterator<Item = Span>) {
        self.highlights = highlights
            .into_iter()
            .map(|span| Span {
                range: self.clamp(span.range.start)..self.clamp(span.range.end),
                highlight: span.highlight,
            })
            .filter(|span| span.range.start < span.range.end)
            .collect();
        self.highlights.sort_by_key(|span| span.range.start);
    }

    /// The app's highlights overlapping `window`, in order.
    pub fn highlights_in(&self, window: Range<usize>) -> impl Iterator<Item = &Span> {
        let end = self
            .highlights
            .partition_point(|span| span.range.start < window.end);
        self.highlights[..end]
            .iter()
            .filter(move |span| span.range.end > window.start)
    }

    /// Rows of `fold`, or `None` once its lines are gone.
    fn fold_rows(&self, fold: &Fold) -> Option<(usize, usize)> {
        let start = self.buffer.row(self.anchor_offset(fold.start)?);
        let end = self.buffer.row(self.anchor_offset(fold.end)?);
        (end > start).then_some((start, end))
    }

    /// Every fold's rows and whether it's closed, outer folds first.
    pub fn folds(&self) -> Vec<(usize, usize, bool)> {
        let mut folds: Vec<_> = self
            .folds
            .iter()
            .filter_map(|fold| {
                let (start, end) = self.fold_rows(fold)?;
                Some((start, end, fold.closed))
            })
            .collect();
        folds.sort_by_key(|&(start, end, _)| (start, usize::MAX - end));
        folds
    }

    /// Adds (or reopens/closes) a fold over `start..=end`.
    pub fn add_fold(&mut self, start: usize, end: usize, closed: bool) {
        if end <= start || end > self.buffer.last_row() {
            return;
        }
        if let Some(ix) = self.fold_index(start, end) {
            self.folds[ix].closed = closed;
        } else {
            let start_at = self.buffer.line_end(start);
            let end_at = self.buffer.line_end(end);
            let fold = Fold {
                start: self.anchor(start_at),
                end: self.anchor(end_at),
                closed,
            };
            self.folds.push(fold);
        }
        self.folds_version += 1;
    }

    fn fold_index(&self, start: usize, end: usize) -> Option<usize> {
        self.folds
            .iter()
            .position(|fold| self.fold_rows(fold) == Some((start, end)))
    }

    /**
     * Closes (`Some(true)`), opens (`Some(false)`) or toggles (`None`) the innermost fold around `row`, creating one if there's none.
     * Closing skips folds already closed, so a repeated `zc` closes the enclosing one. Returns the fold's rows.
     */
    pub fn set_fold_at(&mut self, row: usize, closed: Option<bool>) -> Option<(usize, usize)> {
        let existing = self
            .folds()
            .into_iter()
            .filter(|&(start, end, _)| start <= row && row <= end)
            .filter(|&(_, _, was_closed)| closed != Some(true) || !was_closed)
            .min_by_key(|&(start, end, _)| end - start);
        let (start, end) = match existing {
            Some((start, end, was_closed)) => {
                let ix = self.fold_index(start, end)?;
                self.folds[ix].closed = closed.unwrap_or(!was_closed);
                self.folds_version += 1;
                return Some((start, end));
            }
            None => self.fold_range_at(row)?,
        };
        self.add_fold(start, end, closed.unwrap_or(true));
        Some((start, end))
    }

    /// Opens every fold, or closes them all (creating one for every foldable range first).
    pub fn set_all_folds(&mut self, closed: bool) {
        if closed {
            for (start, end) in self.foldable_ranges() {
                self.add_fold(start, end, true);
            }
        }
        for fold in &mut self.folds {
            fold.closed = closed;
        }
        self.folds_version += 1;
    }

    /// A gutter click: opens the closed fold starting at `row`, or closes the longest foldable range starting there; `false` if neither.
    pub fn toggle_fold_starting(&mut self, row: usize) -> bool {
        if let Some(end) = self.closed_fold_starting(row)
            && let Some(ix) = self.fold_index(row, end)
        {
            self.folds[ix].closed = false;
            self.folds_version += 1;
            return true;
        }
        let range = self
            .foldable_ranges()
            .into_iter()
            .filter(|&(start, _)| start == row)
            .max_by_key(|&(_, end)| end);
        match range {
            Some((start, end)) => {
                self.add_fold(start, end, true);
                true
            }
            None => false,
        }
    }

    /// Removes the innermost fold around `row`.
    pub fn delete_fold_at(&mut self, row: usize) {
        let found = self
            .folds()
            .into_iter()
            .filter(|&(start, end, _)| start <= row && row <= end)
            .min_by_key(|&(start, end, _)| end - start);
        if let Some((start, end, _)) = found
            && let Some(ix) = self.fold_index(start, end)
        {
            let fold = self.folds.remove(ix);
            self.drop_anchor(fold.start);
            self.drop_anchor(fold.end);
            self.folds_version += 1;
        }
    }

    pub fn clear_folds(&mut self) {
        for fold in std::mem::take(&mut self.folds) {
            self.drop_anchor(fold.start);
            self.drop_anchor(fold.end);
        }
        self.folds_version += 1;
    }

    /// The outermost closed fold hiding `row` (rows after its first).
    pub fn hidden_by(&self, row: usize) -> Option<(usize, usize)> {
        self.folds()
            .into_iter()
            .find(|&(start, end, closed)| closed && start < row && row <= end)
            .map(|(start, end, _)| (start, end))
    }

    /// The closed fold that `row` is the first line of (the outermost when folds nest).
    pub fn closed_fold_starting(&self, row: usize) -> Option<usize> {
        if self.hidden_by(row).is_some() {
            return None;
        }
        self.folds()
            .into_iter()
            .filter(|&(start, _, closed)| closed && start == row)
            .map(|(_, end, _)| end)
            .max()
    }

    /// Opens closed folds hiding `offset`.
    pub fn reveal(&mut self, offset: usize) {
        let row = self.buffer.row(offset);
        while let Some((start, end)) = self.hidden_by(row) {
            let Some(ix) = self.fold_index(start, end) else {
                break;
            };
            self.folds[ix].closed = false;
            self.folds_version += 1;
        }
    }

    /// An edit inside a closed fold opens it, so text never changes out of sight.
    fn open_folds_touched(&mut self, range: &Range<usize>, text: &str) {
        if self.folds.is_empty() {
            return;
        }
        let (first, last) = (self.buffer.row(range.start), self.buffer.row(range.end));
        let multi_line = last > first || text.contains('\n');
        let mut changed = false;
        for ix in 0..self.folds.len() {
            let fold = self.folds[ix];
            if !fold.closed {
                continue;
            }
            if let Some((start, end)) = self.fold_rows(&fold)
                && first <= end
                && last >= start
                && (last > start || multi_line)
            {
                self.folds[ix].closed = false;
                changed = true;
            }
        }
        if changed {
            self.folds_version += 1;
        }
    }

    /// The row `delta` visible rows away (a closed fold counts as one row), or `None` past either end.
    pub fn step_row(&self, row: usize, delta: isize) -> Option<usize> {
        let mut row = self.hidden_by(row).map_or(row, |(start, _)| start);
        for _ in 0..delta.unsigned_abs() {
            if delta > 0 {
                let skip_to = self.closed_fold_starting(row).unwrap_or(row);
                if skip_to >= self.buffer.last_row() {
                    return None;
                }
                row = skip_to + 1;
            } else {
                row = row.checked_sub(1)?;
                if let Some((start, _)) = self.hidden_by(row) {
                    row = start;
                }
            }
        }
        Some(row)
    }

    /// Grows a linewise range to cover the closed folds at its ends (an operator on a fold's line acts on the whole fold, like Vim).
    pub fn expand_to_folds(&self, range: Range<usize>) -> Range<usize> {
        let first = self.buffer.row(range.start);
        let last = if range.end > range.start {
            self.buffer.row(range.end - 1)
        } else {
            first
        };
        let first = self.hidden_by(first).map_or(first, |(start, _)| start);
        let last = self
            .hidden_by(last)
            .map(|(_, end)| end)
            .or_else(|| self.closed_fold_starting(last))
            .unwrap_or(last)
            .max(last);
        self.buffer.line_start(first)..self.buffer.next_line_start(last).max(range.end)
    }

    /// Ranges that can fold: from the syntax tree when there is one, else by indentation.
    pub fn foldable_ranges(&mut self) -> Vec<(usize, usize)> {
        let text = self.buffer.text();
        if let Some(ranges) = self.syntax.fold_ranges(text) {
            return ranges;
        }
        self.indent_folds()
    }

    /// Rows in `rows` that start a foldable range (for the gutter).
    pub fn foldable_starts_in(&mut self, rows: Range<usize>) -> std::collections::HashSet<usize> {
        let last = rows.end.saturating_sub(1).min(self.buffer.last_row());
        let bytes = self.buffer.line_start(rows.start)..self.buffer.line_end(last);
        let text = self.buffer.text();
        if let Some(starts) = self.syntax.fold_starts_in(text, rows.clone(), bytes) {
            return starts;
        }
        let b = &self.buffer;
        let width = |row: usize| super::buffer::display_width(b.indent(row), self.tab_size);
        let blank = |row: usize| b.line(row).trim().is_empty();
        rows.filter(|&row| {
            !blank(row)
                && (row + 1..b.line_count())
                    .find(|&next| !blank(next))
                    .is_some_and(|next| width(next) > width(row))
        })
        .collect()
    }

    /// The innermost foldable range containing `row`.
    pub fn fold_range_at(&mut self, row: usize) -> Option<(usize, usize)> {
        self.foldable_ranges()
            .into_iter()
            .filter(|&(start, end)| start <= row && row <= end)
            .min_by_key(|&(start, end)| end - start)
    }

    fn indent_folds(&self) -> Vec<(usize, usize)> {
        let b = &self.buffer;
        let width = |row: usize| super::buffer::display_width(b.indent(row), self.tab_size);
        let blank = |row: usize| b.line(row).trim().is_empty();
        let mut ranges = Vec::new();
        for row in 0..b.line_count() {
            if blank(row) {
                continue;
            }
            let indent = width(row);
            let mut end = row;
            for next in row + 1..b.line_count() {
                if blank(next) {
                    continue;
                }
                if width(next) <= indent {
                    break;
                }
                end = next;
            }
            if end > row {
                ranges.push((row, end));
            }
        }
        ranges
    }

    /// Runs `f` once per cursor as one undo step; each run sees its cursor as `sel`, and edits shift the others.
    pub fn each_cursor(&mut self, mut f: impl FnMut(&mut Doc)) {
        if self.others.is_empty() {
            f(self);
            return;
        }
        self.begin();
        let primary = self.others.len();
        let mut all = std::mem::take(&mut self.others);
        all.push(self.sel);
        // Keep every cursor in `others` while running so edits shift them.
        self.others = all;
        for ix in 0..self.others.len() {
            self.sel = self.others[ix];
            f(self);
            self.others[ix] = self.sel;
        }
        let mut all = std::mem::take(&mut self.others);
        self.sel = all.remove(primary);
        self.others = all;
        self.merge_cursors();
        self.end();
    }

    /// Drops cursors that landed on or inside another one.
    pub fn merge_cursors(&mut self) {
        let primary = self.sel;
        let mut others = std::mem::take(&mut self.others);
        others.retain(|sel| {
            let (range, main) = (sel.range(), primary.range());
            !(range.start == main.start || (range.start < main.end && main.start < range.end))
        });
        others.sort_by_key(|sel| sel.range().start);
        others.dedup_by(|b, a| {
            let (ra, rb) = (a.range(), b.range());
            rb.start == ra.start || rb.start < ra.end
        });
        self.others = others;
    }

    pub fn head(&self) -> usize {
        self.sel.head
    }

    pub fn set_cursor(&mut self, offset: usize) {
        self.sel = Selection::caret(offset);
    }

    pub fn select_to(&mut self, offset: usize) {
        self.sel.head = offset;
    }

    pub fn indent_unit(&self) -> String {
        if self.hard_tabs {
            "\t".into()
        } else {
            " ".repeat(self.tab_size)
        }
    }

    /// Starts a transaction: edits until the matching [`Self::end`] undo as one step. Transactions nest.
    pub fn begin(&mut self) {
        if self.history.depth == 0 {
            self.history.open = Some(Transaction {
                changes: Vec::new(),
                before: self.sel,
                after: self.sel,
                typing: false,
            });
        }
        self.history.depth += 1;
    }

    pub fn end(&mut self) {
        self.end_as(false);
    }

    fn end_as(&mut self, typing: bool) {
        if self.history.depth == 0 {
            return;
        }
        self.history.depth -= 1;
        if self.history.depth > 0 {
            return;
        }
        let Some(mut tx) = self.history.open.take() else {
            return;
        };
        if tx.changes.is_empty() {
            return;
        }
        tx.after = self.sel;
        tx.typing = typing;
        let history = &mut self.history;
        history.redo.clear();
        match history.undo.last_mut() {
            Some(last) if typing && last.typing && last.after == tx.before => {
                last.changes.append(&mut tx.changes);
                last.after = tx.after;
            }
            _ => {
                history.undo.push(tx);
                if history.undo.len() > HISTORY_LIMIT {
                    history.undo.remove(0);
                }
            }
        }
    }

    /// Stops the next typing from joining the previous undo step.
    pub fn break_undo_group(&mut self) {
        if let Some(last) = self.history.undo.last_mut() {
            last.typing = false;
        }
    }

    /// Replaces `range` with `text`, recording it for undo; selections shift to stay on the same text.
    pub fn edit(&mut self, range: Range<usize>, text: &str) {
        if range.is_empty() && text.is_empty() {
            return;
        }
        let standalone = self.history.depth == 0;
        if standalone {
            self.begin();
        }
        self.open_folds_touched(&range, text);
        let old = self.buffer.slice(range.clone()).to_owned();
        let info = self.buffer.replace(range.clone(), text);
        self.syntax.edit(&info);
        self.version += 1;
        self.shift_positions(range.start, range.len(), text.len());
        if let Some(open) = &mut self.history.open {
            open.changes.push(Change {
                start: range.start,
                old,
                new: text.to_owned(),
            });
        }
        if standalone {
            self.end();
        }
    }

    fn apply(&mut self, start: usize, remove_len: usize, insert: &str) {
        let info = self.buffer.replace(start..start + remove_len, insert);
        self.syntax.edit(&info);
        self.version += 1;
        self.shift_positions(start, remove_len, insert.len());
    }

    /// Undoes the last step. Returns the offset where it changed text.
    pub fn undo(&mut self) -> Option<usize> {
        let tx = self.history.undo.pop()?;
        for change in tx.changes.iter().rev() {
            self.apply(change.start, change.new.len(), &change.old);
        }
        self.sel = tx.before;
        self.others.clear();
        let at = tx.changes.iter().map(|c| c.start).min();
        self.history.redo.push(tx);
        self.goal_col = None;
        at
    }

    /// Redoes the last undone step. Returns the offset where it changed text.
    pub fn redo(&mut self) -> Option<usize> {
        let tx = self.history.redo.pop()?;
        for change in &tx.changes {
            self.apply(change.start, change.old.len(), &change.new);
        }
        self.sel = tx.after;
        self.others.clear();
        let at = tx.changes.iter().map(|c| c.start).min();
        let mut tx = tx;
        tx.typing = false;
        self.history.undo.push(tx);
        self.goal_col = None;
        at
    }

    /**
     * Types `text` over the selection with auto-pairs: an opener adds its partner (or wraps a selection),
     * a closer steps over the one already there, and a closing bracket typed on a blank line dedents it.
     */
    pub fn type_text(&mut self, text: &str) {
        let mut chars = text.chars();
        let single = match (chars.next(), chars.next()) {
            (Some(c), None) if self.auto_pairs => Some(c),
            _ => None,
        };
        self.begin();
        if let Some(c) = single {
            self.type_char(c);
        } else {
            let range = self.sel.range();
            self.edit(range.clone(), text);
            self.set_cursor(range.start + text.len());
        }
        self.end_as(true);
        self.goal_col = None;
    }

    fn type_char(&mut self, c: char) {
        let range = self.sel.range();
        let quotes = self.language().pair_quotes();
        let is_quote = quotes.contains(&c);
        let close = closing(c).filter(|_| c != '<').or(is_quote.then_some(c));
        let next = self.buffer.char_at(range.end);
        let prev = self.buffer.char_before(range.start);

        if !range.is_empty()
            && let Some(close) = close
        {
            let inner = self.buffer.slice(range.clone()).to_owned();
            self.edit(range.clone(), &format!("{c}{inner}{close}"));
            self.sel = Selection {
                anchor: range.start + c.len_utf8(),
                head: range.start + c.len_utf8() + inner.len(),
            };
            return;
        }
        if range.is_empty() && next == Some(c) && c != '>' && (opening(c).is_some() || is_quote) {
            self.set_cursor(range.end + c.len_utf8());
            return;
        }
        let row = self.buffer.row(range.start);
        if opening(c).is_some()
            && c != '>'
            && range.is_empty()
            && self
                .buffer
                .slice(self.buffer.line_start(row)..range.start)
                .trim()
                .is_empty()
            && !self.buffer.indent(row).is_empty()
            && row > 0
        {
            let wanted = self.matching_indent(row, c);
            let indent_end = self.buffer.first_non_blank(row);
            if let Some(wanted) = wanted
                && range.start == indent_end
            {
                let start = self.buffer.line_start(row);
                self.edit(start..indent_end, &wanted);
                let at = start + wanted.len();
                self.edit(at..at, &c.to_string());
                self.set_cursor(at + c.len_utf8());
                return;
            }
        }
        let pair = close.filter(|_| {
            let next_ok =
                next.is_none_or(|n| n.is_whitespace() || opening(n).is_some() || ",;:".contains(n));
            if is_quote {
                next_ok && prev.is_none_or(|p| !is_word_char(p) && p != c && p != '\\')
            } else {
                next_ok
            }
        });
        let inserted = pair.map_or_else(|| c.to_string(), |close| format!("{c}{close}"));
        self.edit(range.clone(), &inserted);
        self.set_cursor(range.start + c.len_utf8());
    }

    fn matching_indent(&self, row: usize, close: char) -> Option<String> {
        let open = opening(close)?;
        let text = self.buffer.text();
        let mut depth = 0usize;
        let end = self.buffer.line_start(row);
        let start = end.saturating_sub(64 * 1024);
        for (ix, c) in text[start..end].char_indices().rev() {
            if c == close {
                depth += 1;
            } else if c == open {
                if depth == 0 {
                    let open_row = self.buffer.row(start + ix);
                    return Some(self.buffer.indent(open_row).to_owned());
                }
                depth -= 1;
            }
        }
        None
    }

    /// Deletes the selection, or the grapheme before the caret; between an empty auto-pair (`(|)`) both halves go.
    pub fn backspace(&mut self) {
        let range = self.sel.range();
        if !range.is_empty() {
            self.edit(range.clone(), "");
            self.set_cursor(range.start);
            return;
        }
        let at = range.start;
        if at == 0 {
            return;
        }
        let prev = self.buffer.char_before(at);
        let next = self.buffer.char_at(at);
        let mut start = self.buffer.prev_grapheme(at);
        let mut end = at;
        if let (Some(p), Some(n)) = (prev, next)
            && self.auto_pairs
            && (closing(p) == Some(n) || (p == n && self.language().pair_quotes().contains(&p)))
        {
            end = self.buffer.next_char(at);
        } else if !self.hard_tabs && prev == Some(' ') {
            // In leading indentation, remove back to the previous tab stop.
            let row = self.buffer.row(at);
            let line_start = self.buffer.line_start(row);
            let before = self.buffer.slice(line_start..at);
            if before.chars().all(|c| c == ' ') {
                let width = before.len();
                let stop = (width - 1) / self.tab_size * self.tab_size;
                start = line_start + stop;
            }
        }
        self.edit(start..end, "");
        self.set_cursor(start);
        self.goal_col = None;
    }

    /// Deletes the selection or the grapheme after the caret.
    pub fn delete(&mut self) {
        let range = self.sel.range();
        let range = if range.is_empty() {
            range.start..self.buffer.next_grapheme(range.start)
        } else {
            range
        };
        self.edit(range.clone(), "");
        self.set_cursor(range.start);
        self.goal_col = None;
    }

    /// Deletes the selection or back to the start of the previous word.
    pub fn delete_word_back(&mut self) {
        let range = self.sel.range();
        let start = if range.is_empty() {
            self.word_left(range.start)
        } else {
            range.start
        };
        self.edit(start..range.end, "");
        self.set_cursor(start);
    }

    /**
     * Inserts a newline keeping the line's indentation, a level deeper after an opening bracket,
     * with a closing bracket right after the caret put on its own line.
     */
    pub fn newline(&mut self) {
        self.begin();
        let range = self.sel.range();
        let row = self.buffer.row(range.start);
        let line_start = self.buffer.line_start(row);
        let indent = self.buffer.indent(row).to_owned();
        let indent = &indent[..indent.len().min(range.start - line_start)];
        let before = self.buffer.slice(line_start..range.start).trim_end();
        let last = before.chars().next_back();
        let opens = last.is_some_and(|c| closing(c).is_some() && c != '<')
            || (last == Some(':') && self.language().colon_indents());
        let next = self.buffer.char_at(range.end);
        let unit = self.indent_unit();
        let trim_start = line_start + before.len().max(indent.len());
        let start = trim_start.min(range.start);
        if opens && next.is_some_and(|n| last.and_then(closing) == Some(n)) {
            let insert = format!("\n{indent}{unit}\n{indent}");
            self.edit(start..range.end, &insert);
            self.set_cursor(start + 1 + indent.len() + unit.len());
        } else {
            let extra = if opens { unit.as_str() } else { "" };
            let insert = format!("\n{indent}{extra}");
            self.edit(start..range.end, &insert);
            self.set_cursor(start + insert.len());
        }
        self.end();
        self.goal_col = None;
    }

    /// Tab: indents the selected lines when the selection spans lines, else inserts indentation up to the next tab stop.
    pub fn tab(&mut self) {
        let range = self.sel.range();
        let rows = self.buffer.row(range.start)..=self.buffer.row(range.end);
        if rows.start() != rows.end() {
            self.indent_rows(rows, false);
            return;
        }
        let insert = if self.hard_tabs {
            "\t".to_owned()
        } else {
            let col = self.buffer.display_col(range.start, self.tab_size);
            " ".repeat(self.tab_size - col % self.tab_size)
        };
        self.begin();
        self.edit(range.clone(), &insert);
        self.set_cursor(range.start + insert.len());
        self.end();
    }

    /// Indents (or outdents) every non-blank line in `rows`, keeping the selection on the same text.
    pub fn indent_rows(&mut self, rows: std::ops::RangeInclusive<usize>, outdent: bool) {
        let unit = self.indent_unit();
        self.begin();
        for row in rows.rev() {
            let start = self.buffer.line_start(row);
            if outdent {
                let indent = self.buffer.indent(row);
                let remove = if indent.starts_with('\t') {
                    1
                } else {
                    indent.len() - indent.trim_start_matches(' ').len()
                }
                .min(if indent.starts_with('\t') {
                    1
                } else {
                    self.tab_size
                });
                self.edit(start..start + remove, "");
            } else if !self.buffer.is_line_empty(row) {
                self.edit(start..start, &unit);
            }
        }
        self.end();
    }

    /// Toggles the language's line comment on `rows`: uncomments when all non-blank ones already are.
    pub fn toggle_comment(&mut self, rows: std::ops::RangeInclusive<usize>) {
        let Some(token) = self.language().line_comment() else {
            return;
        };
        let lines: Vec<usize> = rows
            .filter(|&row| !self.buffer.line(row).trim().is_empty())
            .collect();
        if lines.is_empty() {
            return;
        }
        let commented = lines
            .iter()
            .all(|&row| self.buffer.line(row).trim_start().starts_with(token));
        let column = lines
            .iter()
            .map(|&row| self.buffer.indent(row).len())
            .min()
            .unwrap_or(0);
        self.begin();
        for &row in lines.iter().rev() {
            let start = self.buffer.first_non_blank(row);
            if commented {
                let line = self.buffer.slice(start..self.buffer.line_end(row));
                let mut len = token.len();
                if line[len..].starts_with(' ') {
                    len += 1;
                }
                self.edit(start..start + len, "");
            } else {
                let at = self.buffer.line_start(row) + column;
                self.edit(at..at, &format!("{token} "));
            }
        }
        self.end();
    }

    /// A selection ending at a line's start doesn't include that line.
    fn selected_rows(&self) -> (usize, usize) {
        let range = self.sel.range();
        let first = self.buffer.row(range.start);
        let mut last = self.buffer.row(range.end);
        if last > first && range.end == self.buffer.line_start(last) {
            last -= 1;
        }
        (first, last)
    }

    /// Alt+Up/Down: swaps the selected lines with the line above/below, keeping the selection on them.
    pub fn move_lines(&mut self, up: bool) {
        let (first, last) = self.selected_rows();
        let b = &self.buffer;
        if (up && first == 0) || (!up && last == b.last_row()) {
            return;
        }
        let block = b.slice(b.line_start(first)..b.line_end(last)).to_owned();
        let (range, text, delta) = if up {
            let above = b.line(first - 1);
            (
                b.line_start(first - 1)..b.line_end(last),
                format!("{block}\n{above}"),
                -(above.len() + 1).cast_signed(),
            )
        } else {
            let below = b.line(last + 1);
            (
                b.line_start(first)..b.line_end(last + 1),
                format!("{below}\n{block}"),
                (below.len() + 1).cast_signed(),
            )
        };
        let sel = self.sel;
        self.edit(range, &text);
        self.sel = Selection {
            anchor: sel.anchor.saturating_add_signed(delta),
            head: sel.head.saturating_add_signed(delta),
        };
    }

    /// Alt+Shift+Up/Down: copies the selected lines above/below; the selection ends on the lower copy when copying down.
    pub fn duplicate_lines(&mut self, up: bool) {
        let (first, last) = self.selected_rows();
        let b = &self.buffer;
        let block = b.slice(b.line_start(first)..b.line_end(last)).to_owned();
        let sel = self.sel;
        if up {
            let at = b.line_start(first);
            self.edit(at..at, &format!("{block}\n"));
            self.sel = sel;
        } else {
            let at = b.line_end(last);
            self.edit(at..at, &format!("\n{block}"));
            let delta = block.len() + 1;
            self.sel = Selection {
                anchor: sel.anchor + delta,
                head: sel.head + delta,
            };
        }
    }

    /// Cmd/Ctrl+Shift+K: deletes the selected lines; the cursor keeps its column on the line that takes their place.
    pub fn delete_lines(&mut self) {
        let (first, last) = self.selected_rows();
        let col = self.buffer.display_col(self.sel.head, self.tab_size);
        let b = &self.buffer;
        let mut range = b.line_start(first)..b.next_line_start(last);
        if last == b.last_row() && first > 0 {
            range.start -= 1;
        }
        self.edit(range, "");
        let row = first.min(self.buffer.last_row());
        let at = self.buffer.offset_at_display_col(row, col, self.tab_size);
        self.set_cursor(at);
    }

    /// Cmd/Ctrl+L: selects the line; again, the next one too.
    pub fn select_line(&mut self) {
        let range = self.sel.range();
        let b = &self.buffer;
        let whole_lines = !range.is_empty()
            && range.start == b.line_start(b.row(range.start))
            && (range.end == b.len() || range.end == b.line_start(b.row(range.end)));
        if whole_lines {
            let row = b.row(range.end);
            self.sel = Selection {
                anchor: range.start,
                head: b.next_line_start(row).max(range.end),
            };
        } else {
            let (first, last) = (b.row(range.start), b.row(range.end));
            self.sel = Selection {
                anchor: b.line_start(first),
                head: b.next_line_start(last),
            };
        }
    }

    /**
     * The next larger range for "expand selection": the word, then enclosing syntax nodes;
     * without a tree, the line, then the paragraph, then everything.
     */
    pub fn expanded_range(&mut self, range: Range<usize>) -> Option<Range<usize>> {
        if range.is_empty() {
            let word = self.word_at(range.start);
            if !word.is_empty() && self.buffer.char_at(range.start).is_some_and(is_word_char) {
                return Some(word);
            }
        }
        let text = self.buffer.text();
        if let Some(node) = self.syntax.expand(text, range.clone()) {
            return Some(node);
        }
        let b = &self.buffer;
        let (first, last) = (b.row(range.start), b.row(range.end));
        let line = b.line_start(first)..b.line_end(last);
        if line != range && line.start <= range.start && range.end <= line.end {
            return Some(line);
        }
        let all = 0..b.len();
        (all != range).then_some(all)
    }

    pub fn left(&self, offset: usize) -> usize {
        self.buffer.prev_grapheme(offset)
    }

    pub fn right(&self, offset: usize) -> usize {
        self.buffer.next_grapheme(offset)
    }

    /// Start of the word before `offset` (skipping blanks, then a run of word chars or of punctuation).
    pub fn word_left(&self, offset: usize) -> usize {
        let text = self.buffer.text();
        let mut chars = text[..offset].char_indices().rev().peekable();
        let mut at = offset;
        while let Some(&(ix, c)) = chars.peek() {
            if !c.is_whitespace() {
                break;
            }
            at = ix;
            chars.next();
        }
        let Some(&(_, first)) = chars.peek() else {
            return at;
        };
        let word = is_word_char(first);
        for (ix, c) in chars {
            if c.is_whitespace() || is_word_char(c) != word {
                break;
            }
            at = ix;
        }
        at
    }

    /// End of the word after `offset`.
    pub fn word_right(&self, offset: usize) -> usize {
        let text = self.buffer.text();
        let mut chars = text[offset..].char_indices().peekable();
        let mut at = offset;
        while let Some(&(ix, c)) = chars.peek() {
            if !c.is_whitespace() {
                break;
            }
            at = offset + ix + c.len_utf8();
            chars.next();
        }
        let Some(&(_, first)) = chars.peek() else {
            return at;
        };
        let word = is_word_char(first);
        for (ix, c) in chars {
            if c.is_whitespace() || is_word_char(c) != word {
                break;
            }
            at = offset + ix + c.len_utf8();
        }
        at
    }

    /// The offset `delta` rows away, at the goal column (set from `offset` when there is none).
    pub fn vertical(&mut self, offset: usize, delta: isize) -> usize {
        let row = self.buffer.row(offset);
        let goal = *self
            .goal_col
            .get_or_insert_with(|| self.buffer.display_col(offset, self.tab_size));
        let target = row.saturating_add_signed(delta).min(self.buffer.last_row());
        if delta < 0 && row == 0 {
            return 0;
        }
        if delta > 0 && row == self.buffer.last_row() {
            return self.buffer.len();
        }
        self.buffer
            .offset_at_display_col(target, goal, self.tab_size)
    }

    /// Home: toggles between the first non-blank and the line start.
    pub fn smart_home(&self, offset: usize) -> usize {
        let row = self.buffer.row(offset);
        let first = self.buffer.first_non_blank(row);
        if offset == first {
            self.buffer.line_start(row)
        } else {
            first
        }
    }

    /// The word (run of word chars) around `offset`, or the single char.
    pub fn word_at(&self, offset: usize) -> Range<usize> {
        let text = self.buffer.text();
        let is_word = |c: char| is_word_char(c);
        if !self.buffer.char_at(offset).is_some_and(is_word) {
            return offset..self.buffer.next_char(offset);
        }
        let start = text[..offset]
            .char_indices()
            .rev()
            .take_while(|&(_, c)| is_word(c))
            .last()
            .map_or(offset, |(ix, _)| ix);
        let end = text[offset..]
            .char_indices()
            .find(|&(_, c)| !is_word(c))
            .map_or(text.len(), |(ix, _)| offset + ix);
        start..end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A doc from text where `|` marks the caret.
    pub(crate) fn doc(marked: &str) -> Doc {
        let caret = marked.find('|').expect("caret marker");
        let mut doc = Doc::new(&marked.replacen('|', "", 1), Language::PlainText);
        doc.set_cursor(caret);
        doc
    }

    fn show(doc: &Doc) -> String {
        let mut text = doc.text().to_owned();
        text.insert(doc.head(), '|');
        text
    }

    #[test]
    fn auto_pairs() {
        let mut d = doc("|");
        d.type_text("(");
        assert_eq!(show(&d), "(|)");
        d.type_text("a");
        d.type_text(")");
        assert_eq!(show(&d), "(a)|");

        let mut d = doc("x|");
        d.type_text("\"");
        assert_eq!(show(&d), "x\"|", "no pair after a word char");

        let mut d = doc("|");
        d.type_text("[");
        d.backspace();
        assert_eq!(show(&d), "|", "empty pair deletes both halves");
    }

    #[test]
    fn wraps_a_selection() {
        let mut d = doc("|word");
        d.select_to(4);
        d.type_text("\"");
        assert_eq!(d.text(), "\"word\"");
        assert_eq!(d.sel.range(), 1..5);
    }

    #[test]
    fn newline_between_braces_indents() {
        let mut d = doc("fn a() {|}");
        d.newline();
        assert_eq!(show(&d), "fn a() {\n    |\n}");
        d.type_text("x");
        d.newline();
        d.type_text("}");
        assert_eq!(show(&d), "fn a() {\n    x\n}|\n}");
    }

    #[test]
    fn typing_groups_into_one_undo_step() {
        let mut d = doc("|");
        for c in ["a", "b", "c"] {
            d.type_text(c);
        }
        d.undo();
        assert_eq!(show(&d), "|");
        d.redo();
        assert_eq!(show(&d), "abc|");
    }

    #[test]
    fn backspace_in_indentation_removes_a_level() {
        let mut d = doc("        |x");
        d.backspace();
        assert_eq!(show(&d), "    |x");
    }

    #[test]
    fn line_commands() {
        let mut d = doc("a\nb|b\nc");
        d.move_lines(true);
        assert_eq!(show(&d), "b|b\na\nc");
        d.move_lines(false);
        d.move_lines(false);
        assert_eq!(show(&d), "a\nc\nb|b");
        d.duplicate_lines(false);
        assert_eq!(show(&d), "a\nc\nbb\nb|b");
        d.delete_lines();
        assert_eq!(show(&d), "a\nc\nb|b");
        d.undo();
        d.set_cursor(0);
        d.select_line();
        assert_eq!(d.sel.range(), 0..2);
        d.select_line();
        assert_eq!(d.sel.range(), 0..4);
    }

    #[test]
    fn expand_selection_without_a_tree() {
        let mut d = doc("one t|wo\nthree");
        let word = d.expanded_range(5..5).unwrap();
        assert_eq!(word, 4..7);
        let line = d.expanded_range(word).unwrap();
        assert_eq!(line, 0..7);
        assert_eq!(d.expanded_range(line), Some(0..13));
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn expand_selection_by_syntax() {
        let mut d = doc("fn a() { f(x|y, z) }");
        d.set_language(Language::Rust);
        let word = d.expanded_range(12..12).unwrap();
        assert_eq!(&d.text()[word.clone()], "xy");
        let args = d.expanded_range(word).unwrap();
        assert_eq!(&d.text()[args], "(xy, z)");
    }

    #[test]
    fn comments_toggle() {
        let mut d = doc("|  a\n\n  b");
        d.set_language(Language::Python);
        d.toggle_comment(0..=2);
        assert_eq!(d.text(), "  # a\n\n  # b");
        d.toggle_comment(0..=2);
        assert_eq!(d.text(), "  a\n\n  b");
    }
}
