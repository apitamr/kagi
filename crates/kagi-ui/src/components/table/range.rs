/*!
 * The rules behind spreadsheet-style cell ranges, free of GPUI. Positions
 * are *display* rows, so a sorted table reads like the screen.
 */

use std::ops::RangeInclusive;

use gpui::Pixels;
#[cfg(test)]
use gpui::SharedString;

/// A rectangle of cells, both ends inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rect {
    pub top: usize,
    pub bottom: usize,
    pub left: usize,
    pub right: usize,
}

impl Rect {
    /// The rectangle with `a` and `b` (display row, column) as opposite corners.
    pub fn spanning(a: (usize, usize), b: (usize, usize)) -> Self {
        Self {
            top: a.0.min(b.0),
            bottom: a.0.max(b.0),
            left: a.1.min(b.1),
            right: a.1.max(b.1),
        }
    }

    pub fn contains(&self, row: usize, column: usize) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&column)
    }

    pub fn is_cell(&self) -> bool {
        self.top == self.bottom && self.left == self.right
    }

    pub fn rows(&self) -> RangeInclusive<usize> {
        self.top..=self.bottom
    }

    pub fn columns(&self) -> RangeInclusive<usize> {
        self.left..=self.right
    }
}

/// Which way a fill copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fill {
    /// The top row's values go down through the range.
    Down,
    /// The left column's values go right through the range.
    Right,
}

/**
 * The cells a fill writes, as (display row, column, source row, source
 * column). A range one cell thick copies from the cell before it.
 */
pub(super) fn fill_sources(rect: Rect, fill: Fill) -> Vec<(usize, usize, usize, usize)> {
    let mut cells = Vec::new();
    match fill {
        Fill::Down => {
            let source = if rect.top == rect.bottom {
                let Some(above) = rect.top.checked_sub(1) else {
                    return cells;
                };
                above
            } else {
                rect.top
            };
            for column in rect.columns() {
                for row in rect.rows().filter(|&row| row != source) {
                    cells.push((row, column, source, column));
                }
            }
        }
        Fill::Right => {
            let source = if rect.left == rect.right {
                let Some(before) = rect.left.checked_sub(1) else {
                    return cells;
                };
                before
            } else {
                rect.left
            };
            for row in rect.rows() {
                for column in rect.columns().filter(|&column| column != source) {
                    cells.push((row, column, row, source));
                }
            }
        }
    }
    cells
}

/// The range as clipboard text, which [`parse_block`] reads back.
#[cfg(test)]
pub(super) fn to_text(rect: Rect, value_at: impl Fn(usize, usize) -> SharedString) -> String {
    join_rows(
        rect.rows()
            .map(|row| rect.columns().map(move |column| (row, column)))
            .map(|cells| cells.map(|(row, column)| value_at(row, column))),
    )
}

/**
 * Rows of values as clipboard text: tabs between cells, newlines between
 * rows, a value holding one of them or a quote quoted (quotes doubled).
 */
pub(super) fn join_rows<R, V>(rows: impl IntoIterator<Item = R>) -> String
where
    R: IntoIterator<Item = V>,
    V: AsRef<str>,
{
    let mut out = String::new();
    for (ix, row) in rows.into_iter().enumerate() {
        if ix > 0 {
            out.push('\n');
        }
        for (column, value) in row.into_iter().enumerate() {
            if column > 0 {
                out.push('\t');
            }
            let value = value.as_ref();
            if value.contains(['\t', '\n', '\r', '"']) {
                out.push('"');
                out.push_str(&value.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(value);
            }
        }
    }
    out
}

/**
 * Clipboard text as rows of cells. Empty text is one empty cell; a quote
 * that never closes is plain text (a pasted `5" pipe` isn't a quoted value).
 */
pub(super) fn parse_block(text: &str) -> Vec<Vec<String>> {
    if text.is_empty() {
        return vec![vec![String::new()]];
    }
    parse(text, true)
        .or_else(|| parse(text, false))
        .unwrap_or_default()
}

/// Reads `text`; `None` if a quoted value is left open.
fn parse(text: &str, allow_quoting: bool) -> Option<Vec<Vec<String>>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let mut fresh = true;
    // Set after a tab or a quoted empty value too, which leave no characters.
    let mut dirty = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if allow_quoting && fresh => {
                quoted = true;
                fresh = false;
                dirty = true;
            }
            _ if quoted => cell.push(ch),
            '\t' => {
                row.push(std::mem::take(&mut cell));
                fresh = true;
                dirty = true;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
                fresh = true;
                dirty = false;
            }
            _ => {
                cell.push(ch);
                fresh = false;
                dirty = true;
            }
        }
    }
    if quoted {
        return None;
    }
    if dirty {
        row.push(cell);
        rows.push(row);
    }
    Some(rows)
}

/**
 * Where a pasted block writes, clipped to the table. A single value fills
 * the whole range; any other block starts at its top left.
 */
pub(super) fn paste_rect(
    range: Rect,
    block_rows: usize,
    block_columns: usize,
    rows: usize,
    columns: usize,
) -> Option<Rect> {
    if block_rows == 0 || block_columns == 0 || rows == 0 || columns == 0 {
        return None;
    }
    let (height, width) = if block_rows == 1 && block_columns == 1 {
        (range.bottom - range.top + 1, range.right - range.left + 1)
    } else {
        (block_rows, block_columns)
    };
    if range.top >= rows || range.left >= columns {
        return None;
    }
    Some(Rect {
        top: range.top,
        bottom: (range.top + height - 1).min(rows - 1),
        left: range.left,
        right: (range.left + width - 1).min(columns - 1),
    })
}

/**
 * The horizontal scroll offset (zero or negative) that shows a column.
 * `frozen` is the width pinned at the left, which the column must clear.
 */
pub(super) fn reveal_column(
    current: Pixels,
    viewport: Pixels,
    frozen: Pixels,
    left: Pixels,
    width: Pixels,
) -> Pixels {
    let shown_from = -current + frozen;
    let shown_to = -current + viewport;
    let wanted = if left < shown_from || width > shown_to - shown_from {
        -(left - frozen)
    } else if left + width > shown_to {
        -(left + width - viewport)
    } else {
        current
    };
    wanted.min(Pixels::ZERO)
}

#[cfg(test)]
mod tests {
    use gpui::px;

    use super::*;

    fn rect(top: usize, bottom: usize, left: usize, right: usize) -> Rect {
        Rect {
            top,
            bottom,
            left,
            right,
        }
    }

    #[test]
    fn corners_in_any_order_span_the_same_rectangle() {
        let expected = rect(1, 4, 2, 5);
        assert_eq!(Rect::spanning((1, 2), (4, 5)), expected);
        assert_eq!(Rect::spanning((4, 5), (1, 2)), expected);
        assert_eq!(Rect::spanning((4, 2), (1, 5)), expected);
        assert!(expected.contains(4, 2) && expected.contains(1, 5));
        assert!(!expected.contains(0, 2) && !expected.contains(2, 6));
        assert!(Rect::spanning((3, 3), (3, 3)).is_cell());
    }

    #[test]
    fn fill_down_copies_the_top_row() {
        let cells = fill_sources(rect(2, 4, 1, 2), Fill::Down);
        assert_eq!(
            cells,
            vec![(3, 1, 2, 1), (4, 1, 2, 1), (3, 2, 2, 2), (4, 2, 2, 2)]
        );
    }

    #[test]
    fn fill_right_copies_the_left_column() {
        let cells = fill_sources(rect(0, 1, 1, 3), Fill::Right);
        assert_eq!(
            cells,
            vec![(0, 2, 0, 1), (0, 3, 0, 1), (1, 2, 1, 1), (1, 3, 1, 1)]
        );
    }

    #[test]
    fn a_single_row_copies_from_the_row_above() {
        assert_eq!(
            fill_sources(rect(3, 3, 0, 1), Fill::Down),
            vec![(3, 0, 2, 0), (3, 1, 2, 1)]
        );
        assert_eq!(
            fill_sources(rect(2, 3, 4, 4), Fill::Right),
            vec![(2, 4, 2, 3), (3, 4, 3, 3)],
            "a one-column range copies from the column to its left"
        );
    }

    #[test]
    fn nothing_to_copy_at_the_table_edge() {
        assert!(fill_sources(rect(0, 0, 0, 3), Fill::Down).is_empty());
        assert!(fill_sources(rect(0, 3, 0, 0), Fill::Right).is_empty());
    }

    fn grid(row: usize, column: usize) -> SharedString {
        format!("{row}{column}").into()
    }

    #[test]
    fn text_has_tabs_and_newlines() {
        assert_eq!(to_text(rect(1, 2, 0, 1), grid), "10\t11\n20\t21");
        assert_eq!(to_text(rect(1, 1, 1, 1), grid), "11");
    }

    #[test]
    fn tricky_values_are_quoted_and_read_back() {
        let values = ["plain", "a\tb", "line\nbreak", "say \"hi\"", "", "x"];
        let text = to_text(rect(0, 1, 0, 2), |row, column| {
            values[row * 3 + column].to_string().into()
        });
        assert!(text.contains("\"say \"\"hi\"\"\""));
        let block = parse_block(&text);
        assert_eq!(
            block,
            vec![
                vec!["plain", "a\tb", "line\nbreak"],
                vec!["say \"hi\"", "", "x"]
            ]
        );
    }

    #[test]
    fn parses_spreadsheet_text() {
        assert_eq!(
            parse_block("a\tb\nc\td"),
            vec![vec!["a", "b"], vec!["c", "d"]]
        );
        assert_eq!(
            parse_block("a\tb\r\nc\td\r\n"),
            vec![vec!["a", "b"], vec!["c", "d"]]
        );
        assert_eq!(parse_block("only"), vec![vec!["only"]]);
        assert_eq!(
            parse_block(""),
            vec![vec![""]],
            "empty text is one empty cell"
        );
        assert_eq!(
            parse_block("a\t"),
            vec![vec!["a", ""]],
            "a trailing tab is an empty cell"
        );
        assert_eq!(
            parse_block("\"\""),
            vec![vec![""]],
            "a quoted empty value is a cell"
        );
        assert_eq!(parse_block("a\n\nb"), vec![vec!["a"], vec![""], vec!["b"]]);
    }

    #[test]
    fn an_unclosed_quote_is_plain_text() {
        assert_eq!(
            parse_block("\"5 inch\tb\nc"),
            vec![vec!["\"5 inch", "b"], vec!["c"]]
        );
    }

    #[test]
    fn a_pasted_block_is_clipped_to_the_table() {
        let start = rect(3, 3, 1, 1);
        assert_eq!(paste_rect(start, 2, 2, 10, 5), Some(rect(3, 4, 1, 2)));
        assert_eq!(paste_rect(start, 5, 9, 5, 3), Some(rect(3, 4, 1, 2)));
        assert_eq!(
            paste_rect(start, 2, 2, 3, 5),
            None,
            "starts below the last row"
        );
        assert_eq!(paste_rect(start, 0, 2, 10, 5), None);
        assert_eq!(paste_rect(start, 1, 1, 0, 5), None);
    }

    #[test]
    fn one_value_fills_the_selected_range() {
        assert_eq!(
            paste_rect(rect(1, 3, 0, 1), 1, 1, 10, 5),
            Some(rect(1, 3, 0, 1))
        );
        assert_eq!(
            paste_rect(rect(1, 3, 0, 1), 1, 2, 10, 5),
            Some(rect(1, 1, 0, 1)),
            "a bigger block is placed at the top left, not stretched"
        );
    }

    #[test]
    fn scrolling_reveals_a_column() {
        let (view, frozen) = (px(300.), px(100.));
        assert_eq!(
            reveal_column(px(0.), view, frozen, px(150.), px(80.)),
            px(0.)
        );
        assert_eq!(
            reveal_column(px(0.), view, frozen, px(400.), px(100.)),
            px(-200.)
        );
        assert_eq!(
            reveal_column(px(-250.), view, frozen, px(200.), px(80.)),
            px(-100.)
        );
        assert_eq!(
            reveal_column(px(0.), view, frozen, px(400.), px(500.)),
            px(-300.)
        );
        assert_eq!(
            reveal_column(px(-50.), view, px(0.), px(0.), px(40.)),
            px(0.)
        );
    }
}
