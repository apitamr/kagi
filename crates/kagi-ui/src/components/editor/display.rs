/*!
 * Buffer rows as display lines: soft wrap splits a row into segments, a closed fold shows its first row alone.
 * GPUI-free: wrapping counts display columns, which is exact for the monospace font.
 */

use super::doc::Doc;

/// One line on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DisplayLine {
    pub row: usize,
    /// Text offsets of the segment shown.
    pub start: usize,
    pub end: usize,
    /// Whether this is the row's first segment (it gets the line number).
    pub first: bool,
    /// The row's last segment (a selection past its end covers the newline).
    pub last: bool,
    /// For a closed fold's first line: the last row it hides.
    pub fold_end: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DisplayMap {
    pub lines: Vec<DisplayLine>,
    /// Index of each row's first display line (or of the fold line hiding it).
    row_start: Vec<usize>,
    widest: usize,
    /// What it was built from: text version, folds version, wrap columns.
    key: (usize, usize, Option<usize>, usize),
}

impl DisplayMap {
    /// Whether the map still matches `doc` wrapped at `wrap` columns.
    pub fn is_current(&self, doc: &Doc, wrap: Option<usize>) -> bool {
        self.key == (doc.version, doc.folds_version, wrap, doc.tab_size) && !self.lines.is_empty()
    }

    pub fn build(doc: &Doc, wrap: Option<usize>) -> Self {
        let b = &doc.buffer;
        let tab = doc.tab_size;
        let mut lines = Vec::with_capacity(b.line_count());
        let mut row_start = Vec::with_capacity(b.line_count());
        let folds: Vec<(usize, usize)> = doc
            .folds()
            .into_iter()
            .filter(|&(_, _, closed)| closed)
            .map(|(start, end, _)| (start, end))
            .collect();
        let mut row = 0;
        let mut widest = 0;
        while row < b.line_count() {
            let start = b.line_start(row);
            let text = b.line(row);
            if wrap.is_none() {
                widest = widest.max(columns(text, tab));
            }
            let fold_end = folds
                .iter()
                .filter(|&&(fold_start, _)| fold_start == row)
                .map(|&(_, end)| end)
                .max();
            if let Some(end) = fold_end {
                row_start.extend(std::iter::repeat_n(lines.len(), end - row + 1));
                lines.push(DisplayLine {
                    row,
                    start,
                    end: start + text.len(),
                    first: true,
                    last: true,
                    fold_end: Some(end),
                });
                row = end + 1;
                continue;
            }
            row_start.push(lines.len());
            let segments = match wrap {
                Some(cols) => wrap_line(text, cols.max(1), tab),
                None => std::iter::once(0..text.len()).collect(),
            };
            let count = segments.len();
            for (ix, segment) in segments.into_iter().enumerate() {
                lines.push(DisplayLine {
                    row,
                    start: start + segment.start,
                    end: start + segment.end,
                    first: ix == 0,
                    last: ix + 1 == count,
                    fold_end: None,
                });
            }
            row += 1;
        }
        Self {
            lines,
            row_start,
            widest,
            key: (doc.version, doc.folds_version, wrap, tab),
        }
    }

    /// Display columns of the widest line (0 when wrapping).
    pub fn widest(&self) -> usize {
        self.widest
    }

    /// The display line showing `offset`; at a wrap boundary it belongs to the next segment (where the caret is drawn).
    pub fn line_of(&self, doc: &Doc, offset: usize) -> usize {
        let row = doc.buffer.row(offset);
        let Some(&first) = self.row_start.get(row) else {
            return self.lines.len().saturating_sub(1);
        };
        let mut ix = first;
        while let Some(next) = self.lines.get(ix + 1)
            && next.row == row
            && next.fold_end.is_none()
            && next.start <= offset
        {
            ix += 1;
        }
        ix
    }

    /// Display column of `offset` within its display line.
    pub fn col_in_line(&self, doc: &Doc, line: usize, offset: usize) -> usize {
        let tab = doc.tab_size;
        let start = self.lines[line].start;
        doc.buffer.display_col(offset.max(start), tab) - doc.buffer.display_col(start, tab)
    }

    /// The offset at display column `col` of display line `line`.
    pub fn offset_at(&self, doc: &Doc, line: usize, col: usize) -> usize {
        let line = &self.lines[line];
        let tab = doc.tab_size;
        let base = doc.buffer.display_col(line.start, tab);
        let at = doc.buffer.offset_at_display_col(line.row, base + col, tab);
        // Stay on this segment: its end is the next one's start.
        if !line.last && at >= line.end {
            doc.buffer.prev_char(line.end).max(line.start)
        } else {
            at.clamp(line.start, line.end)
        }
    }
}

fn columns(text: &str, tab: usize) -> usize {
    text.chars().fold(0, |col, c| {
        col + if c == '\t' { tab - col % tab } else { 1 }
    })
}

fn wrap_line(text: &str, cols: usize, tab: usize) -> Vec<std::ops::Range<usize>> {
    let mut segments = Vec::new();
    let mut seg_start = 0;
    // Columns used in this segment, and the absolute column (for tabs).
    let mut width = 0;
    let mut col = 0;
    let mut last_break: Option<(usize, usize)> = None;
    for (ix, c) in text.char_indices() {
        let w = if c == '\t' { tab - col % tab } else { 1 };
        if width + w > cols && ix > seg_start {
            let (split, carried) = match last_break.filter(|&(at, _)| at > seg_start) {
                Some((at, width_at)) => (at, width - width_at),
                None => (ix, 0),
            };
            segments.push(seg_start..split);
            seg_start = split;
            width = carried;
            last_break = None;
        }
        width += w;
        col += w;
        if c == ' ' || c == '\t' {
            last_break = Some((ix + c.len_utf8(), width));
        }
    }
    segments.push(seg_start..text.len());
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::editor::language::Language;

    fn segments(text: &str, cols: usize) -> Vec<&str> {
        wrap_line(text, cols, 4)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }

    #[test]
    fn wraps_at_blanks_or_hard() {
        assert_eq!(segments("aaa bbb ccc", 8), vec!["aaa bbb ", "ccc"]);
        assert_eq!(segments("abcdefghij", 4), vec!["abcd", "efgh", "ij"]);
        assert_eq!(segments("", 4), vec![""]);
    }

    #[test]
    fn folds_collapse_and_rows_map() {
        let mut doc = Doc::new("a\nb\nc\nd", Language::PlainText);
        doc.add_fold(1, 2, true);
        let map = DisplayMap::build(&doc, None);
        let rows: Vec<_> = map.lines.iter().map(|line| line.row).collect();
        assert_eq!(rows, vec![0, 1, 3]);
        assert_eq!(map.lines[1].fold_end, Some(2));
        assert_eq!(
            map.line_of(&doc, 4),
            1,
            "a hidden row maps to its fold line"
        );
        assert_eq!(map.line_of(&doc, 6), 2);
    }

    #[test]
    fn offsets_and_columns_on_wrapped_lines() {
        let doc = Doc::new("aaaa bbbb\nc", Language::PlainText);
        let map = DisplayMap::build(&doc, Some(5));
        assert_eq!(map.lines.len(), 3);
        assert_eq!(
            map.line_of(&doc, 5),
            1,
            "a wrap boundary belongs to the next line"
        );
        assert_eq!(map.col_in_line(&doc, 1, 7), 2);
        assert_eq!(map.offset_at(&doc, 1, 2), 7);
        assert_eq!(map.offset_at(&doc, 0, 9), 4, "stays on its segment");
    }

    #[test]
    fn the_widest_line_counts_tabs_to_their_stop() {
        let doc = Doc::new("ab\n\tc\nlongest line", Language::PlainText);
        let tab = doc.tab_size;
        assert_eq!(DisplayMap::build(&doc, None).widest(), 12);
        assert_eq!(columns("\tc", tab), tab + 1);
        assert_eq!(columns("a\tb", 4), 5);
        assert_eq!(DisplayMap::build(&doc, Some(5)).widest(), 0, "wrapped");
    }
}
