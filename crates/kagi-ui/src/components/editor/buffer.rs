/*!
 * The editor's text and its line index.
 *
 * A plain `String` with every line's start offset: edits are O(n), fine for an embedded editor's files.
 * Offsets are byte offsets on char boundaries; a "column" is a byte offset within its line unless named `display_col`.
 */

use std::ops::Range;

use unicode_segmentation::GraphemeCursor;

/// Where an edit happened, in the shape tree-sitter's `InputEdit` wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditInfo {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
    pub start_point: (usize, usize),
    pub old_end_point: (usize, usize),
    pub new_end_point: (usize, usize),
}

#[derive(Debug, Clone, Default)]
pub struct Buffer {
    text: String,
    line_starts: Vec<usize>,
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        let mut buffer = Self {
            text: text.to_owned(),
            line_starts: Vec::new(),
        };
        buffer.reindex();
        buffer
    }

    fn reindex(&mut self) {
        self.line_starts.clear();
        self.line_starts.push(0);
        self.line_starts
            .extend(self.text.match_indices('\n').map(|(ix, _)| ix + 1));
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn slice(&self, range: Range<usize>) -> &str {
        &self.text[range]
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    pub fn last_row(&self) -> usize {
        self.line_starts.len() - 1
    }

    pub fn line_start(&self, row: usize) -> usize {
        self.line_starts[row.min(self.last_row())]
    }

    /// End of the line's text, before its `\n`.
    pub fn line_end(&self, row: usize) -> usize {
        let row = row.min(self.last_row());
        match self.line_starts.get(row + 1) {
            Some(&next) => next - 1,
            None => self.text.len(),
        }
    }

    /// The line's text without its `\n`.
    pub fn line(&self, row: usize) -> &str {
        &self.text[self.line_start(row)..self.line_end(row)]
    }

    /// Start of the line after `row`, or the end of the text.
    pub fn next_line_start(&self, row: usize) -> usize {
        self.line_starts
            .get(row + 1)
            .copied()
            .unwrap_or(self.text.len())
    }

    pub fn row(&self, offset: usize) -> usize {
        self.line_starts
            .partition_point(|&start| start <= offset)
            .saturating_sub(1)
    }

    /// `(row, byte column)` of `offset`.
    pub fn point(&self, offset: usize) -> (usize, usize) {
        let row = self.row(offset);
        (row, offset - self.line_starts[row])
    }

    pub fn is_line_empty(&self, row: usize) -> bool {
        self.line_start(row) == self.line_end(row)
    }

    /// Leading whitespace of the line.
    pub fn indent(&self, row: usize) -> &str {
        let line = self.line(row);
        &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
    }

    pub fn first_non_blank(&self, row: usize) -> usize {
        self.line_start(row) + self.indent(row).len()
    }

    pub fn char_at(&self, offset: usize) -> Option<char> {
        self.text.get(offset..)?.chars().next()
    }

    pub fn char_before(&self, offset: usize) -> Option<char> {
        self.text.get(..offset)?.chars().next_back()
    }

    /// Offset of the char after the one at `offset` (clamped to the end).
    pub fn next_char(&self, offset: usize) -> usize {
        self.char_at(offset)
            .map_or(self.text.len(), |c| offset + c.len_utf8())
    }

    pub fn prev_char(&self, offset: usize) -> usize {
        self.char_before(offset)
            .map_or(0, |c| offset - c.len_utf8())
    }

    pub fn next_grapheme(&self, offset: usize) -> usize {
        let mut cursor = GraphemeCursor::new(offset, self.text.len(), true);
        cursor
            .next_boundary(&self.text, 0)
            .ok()
            .flatten()
            .unwrap_or(self.text.len())
    }

    pub fn prev_grapheme(&self, offset: usize) -> usize {
        let mut cursor = GraphemeCursor::new(offset, self.text.len(), true);
        cursor
            .prev_boundary(&self.text, 0)
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    /// Display column of `offset` within its line: chars, tabs expanded to the next multiple of `tab_size`.
    pub fn display_col(&self, offset: usize, tab_size: usize) -> usize {
        let row = self.row(offset);
        display_width(&self.text[self.line_start(row)..offset], tab_size)
    }

    /// The offset in `row` at display column `col`, clamped to the line end; a column inside a tab resolves to the tab.
    pub fn offset_at_display_col(&self, row: usize, col: usize, tab_size: usize) -> usize {
        let start = self.line_start(row);
        let mut width = 0;
        for (ix, c) in self.line(row).char_indices() {
            let next = advance(width, c, tab_size);
            if next > col {
                return start + ix;
            }
            width = next;
        }
        self.line_end(row)
    }

    /// Replaces `range` with `new_text` and says where the edit happened.
    pub fn replace(&mut self, range: Range<usize>, new_text: &str) -> EditInfo {
        let start_point = self.point(range.start);
        let old_end_point = self.point(range.end);
        self.text.replace_range(range.clone(), new_text);
        let new_end = range.start + new_text.len();
        // Only lines from the edit on move; rebuild that tail of the index.
        let row = start_point.0;
        self.line_starts.truncate(row + 1);
        let tail = self.line_starts[row];
        self.line_starts.extend(
            self.text[tail..]
                .match_indices('\n')
                .map(|(ix, _)| tail + ix + 1),
        );
        EditInfo {
            start: range.start,
            old_end: range.end,
            new_end,
            start_point,
            old_end_point,
            new_end_point: self.point(new_end),
        }
    }
}

/// Display width of `text` starting at column 0.
pub fn display_width(text: &str, tab_size: usize) -> usize {
    text.chars().fold(0, |width, c| advance(width, c, tab_size))
}

fn advance(width: usize, c: char, tab_size: usize) -> usize {
    if c == '\t' {
        (width / tab_size + 1) * tab_size
    } else {
        width + 1
    }
}

/// `text` with tabs expanded, and each display byte's source byte; `None` when the line has no tab.
pub fn expand_tabs(text: &str, tab_size: usize) -> Option<(String, Vec<usize>)> {
    if !text.contains('\t') {
        return None;
    }
    let mut out = String::with_capacity(text.len() + tab_size * 2);
    let mut map = Vec::with_capacity(text.len() + tab_size * 2);
    let mut width = 0;
    for (ix, c) in text.char_indices() {
        if c == '\t' {
            let next = advance(width, c, tab_size);
            for _ in width..next {
                out.push(' ');
                map.push(ix);
            }
            width = next;
        } else {
            out.push(c);
            map.extend(std::iter::repeat_n(ix, c.len_utf8()));
            width += 1;
        }
    }
    map.push(text.len());
    Some((out, map))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_points() {
        let b = Buffer::new("ab\n\ncd");
        assert_eq!(b.line_count(), 3);
        assert_eq!(b.line(0), "ab");
        assert_eq!(b.line(1), "");
        assert_eq!(b.line(2), "cd");
        assert_eq!(b.point(5), (2, 1));
        assert_eq!(b.line_end(0), 2);
        assert_eq!(b.next_line_start(2), 6);
    }

    #[test]
    fn replace_reindexes_the_tail() {
        let mut b = Buffer::new("one\ntwo\nthree");
        let info = b.replace(4..7, "2\n2");
        assert_eq!(b.text(), "one\n2\n2\nthree");
        assert_eq!(b.line_count(), 4);
        assert_eq!(b.line(3), "three");
        assert_eq!(info.start_point, (1, 0));
        assert_eq!(info.old_end_point, (1, 3));
        assert_eq!(info.new_end_point, (2, 1));
    }

    #[test]
    fn display_columns_expand_tabs() {
        let b = Buffer::new("\tab\tc");
        assert_eq!(b.display_col(1, 4), 4);
        assert_eq!(b.display_col(4, 4), 8);
        assert_eq!(b.offset_at_display_col(0, 2, 4), 0);
        assert_eq!(b.offset_at_display_col(0, 5, 4), 2);
        let (text, map) = expand_tabs(b.line(0), 4).unwrap();
        assert_eq!(text, "    ab  c");
        assert_eq!(map[4], 1);
        assert_eq!(map[7], 3);
        assert_eq!(map[9], 5);
    }
}
