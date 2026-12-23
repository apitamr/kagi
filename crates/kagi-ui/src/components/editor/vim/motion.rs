//! Where Vim motions land. All functions take and return byte offsets.

use crate::components::editor::{
    buffer::Buffer,
    text::{CharClass, class, closing, opening},
};

use super::parse::Find;

fn class_at(b: &Buffer, offset: usize, big: bool) -> CharClass {
    b.char_at(offset)
        .map_or(CharClass::Newline, |c| class(c, big))
}

fn is_empty_line_at(b: &Buffer, offset: usize) -> bool {
    b.char_at(offset) == Some('\n') && (offset == 0 || b.char_before(offset) == Some('\n'))
}

/// `w`: start of the next word; an empty line counts as a word.
pub fn word_start(b: &Buffer, from: usize, big: bool) -> usize {
    let len = b.len();
    let mut pos = from;
    let start = class_at(b, pos, big);
    if matches!(start, CharClass::Word | CharClass::Punct) {
        while pos < len && class_at(b, pos, big) == start {
            pos = b.next_char(pos);
        }
    }
    while pos < len {
        match class_at(b, pos, big) {
            CharClass::Blank => pos = b.next_char(pos),
            CharClass::Newline => {
                pos = b.next_char(pos);
                if is_empty_line_at(b, pos) {
                    return pos;
                }
            }
            _ => break,
        }
    }
    pos
}

/// `e`: end of this or the next word.
pub fn word_end(b: &Buffer, from: usize, big: bool) -> usize {
    let len = b.len();
    let mut pos = b.next_char(from);
    while pos < len && matches!(class_at(b, pos, big), CharClass::Blank | CharClass::Newline) {
        pos = b.next_char(pos);
    }
    if pos >= len {
        return b.prev_char(len).max(from);
    }
    let cls = class_at(b, pos, big);
    loop {
        let next = b.next_char(pos);
        if next >= len || class_at(b, next, big) != cls {
            return pos;
        }
        pos = next;
    }
}

/// `b`: start of this or the previous word; stops at empty lines.
pub fn word_back(b: &Buffer, from: usize, big: bool) -> usize {
    let mut pos = from;
    loop {
        if pos == 0 {
            return 0;
        }
        pos = b.prev_char(pos);
        match class_at(b, pos, big) {
            CharClass::Blank => {}
            CharClass::Newline => {
                if is_empty_line_at(b, pos) && pos != from {
                    return pos;
                }
            }
            cls => {
                while pos > 0 && class_at(b, b.prev_char(pos), big) == cls {
                    pos = b.prev_char(pos);
                }
                return pos;
            }
        }
    }
}

/// `ge`: end of the previous word.
pub fn word_end_back(b: &Buffer, from: usize, big: bool) -> usize {
    let mut pos = from;
    let cls = class_at(b, pos, big);
    if matches!(cls, CharClass::Word | CharClass::Punct) {
        while pos > 0 && class_at(b, pos, big) == cls {
            pos = b.prev_char(pos);
        }
    }
    while pos > 0 {
        match class_at(b, pos, big) {
            CharClass::Blank => pos = b.prev_char(pos),
            CharClass::Newline => {
                if is_empty_line_at(b, pos) && pos != from {
                    return pos;
                }
                pos = b.prev_char(pos);
            }
            _ => return pos,
        }
    }
    pos
}

/**
 * `f`/`t`/`F`/`T`, `count` times, within the line. A repeated `t`
 * (`;`) skips the char right next to the cursor so it doesn't get stuck.
 */
pub fn find(b: &Buffer, from: usize, find: Find, count: usize, repeat: bool) -> Option<usize> {
    let row = b.row(from);
    let (start, end) = (b.line_start(row), b.line_end(row));
    let mut pos = from;
    for i in 0..count {
        if find.forward {
            let mut search_from = b.next_char(pos);
            if repeat && find.till && i == 0 && b.char_at(search_from) == Some(find.ch) {
                search_from = b.next_char(search_from);
            }
            let ix = b.slice(search_from.min(end)..end).find(find.ch)?;
            pos = search_from + ix;
        } else {
            let mut search_to = pos;
            if repeat && find.till && i == 0 && b.char_before(pos) == Some(find.ch) {
                search_to = b.prev_char(pos);
            }
            let ix = b.slice(start..search_to).rfind(find.ch)?;
            pos = start + ix;
        }
    }
    Some(if find.till {
        if find.forward {
            b.prev_char(pos)
        } else {
            b.next_char(pos)
        }
    } else {
        pos
    })
}

/// `%`: the bracket matching the first one at or after the cursor on its line.
pub fn match_pair(b: &Buffer, from: usize) -> Option<usize> {
    let row = b.row(from);
    let end = b.line_end(row);
    let (at, c) = b
        .slice(from..end)
        .char_indices()
        .find(|&(_, c)| "()[]{}".contains(c))?;
    let at = from + at;
    if let Some(close) = closing(c) {
        find_close(b, b.next_char(at), c, close)
    } else {
        find_open(b, at, opening(c)?, c)
    }
}

/// The `close` matching an `open` before `from` (nesting counted).
pub fn find_close(b: &Buffer, from: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    for (ix, c) in b.slice(from..b.len()).char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            if depth == 0 {
                return Some(from + ix);
            }
            depth -= 1;
        }
    }
    None
}

/// The unmatched `open` before `to`.
pub fn find_open(b: &Buffer, to: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    for (ix, c) in b.slice(0..to).char_indices().rev() {
        if c == close {
            depth += 1;
        } else if c == open {
            if depth == 0 {
                return Some(ix);
            }
            depth -= 1;
        }
    }
    None
}

/// `}`: the next blank line after a non-blank one, or the end.
pub fn paragraph_forward(b: &Buffer, from: usize, count: usize) -> usize {
    let mut row = b.row(from);
    let last = b.last_row();
    for _ in 0..count {
        while row < last && b.line(row).trim().is_empty() {
            row += 1;
        }
        while row < last && !b.line(row).trim().is_empty() {
            row += 1;
        }
        if row == last && !b.line(row).trim().is_empty() {
            return b.line_end(row);
        }
    }
    b.line_start(row)
}

/// `{`: the previous blank line before a non-blank one, or the start.
pub fn paragraph_back(b: &Buffer, from: usize, count: usize) -> usize {
    let mut row = b.row(from);
    for _ in 0..count {
        while row > 0 && b.line(row).trim().is_empty() {
            row -= 1;
        }
        while row > 0 && !b.line(row).trim().is_empty() {
            row -= 1;
        }
    }
    b.line_start(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_motions() {
        let b = Buffer::new("foo.bar  baz\n\nqux");
        assert_eq!(word_start(&b, 0, false), 3);
        assert_eq!(word_start(&b, 0, true), 9);
        assert_eq!(word_start(&b, 9, false), 13, "empty line is a word");
        assert_eq!(word_end(&b, 0, false), 2);
        assert_eq!(word_end(&b, 2, false), 3);
        assert_eq!(word_back(&b, 9, false), 4);
        assert_eq!(word_back(&b, 14, false), 13);
        assert_eq!(word_end_back(&b, 9, false), 6);
    }

    #[test]
    fn finds_in_line() {
        let b = Buffer::new("a,b,c\nx,");
        let f = |ch, forward, till| Find { ch, forward, till };
        assert_eq!(find(&b, 0, f(',', true, false), 2, false), Some(3));
        assert_eq!(find(&b, 0, f(',', true, true), 1, false), Some(0));
        assert_eq!(find(&b, 0, f(',', true, true), 1, true), Some(2));
        assert_eq!(find(&b, 0, f(',', true, true), 2, false), Some(2));
        assert_eq!(find(&b, 4, f(',', false, false), 1, false), Some(3));
        assert_eq!(find(&b, 0, f('x', true, false), 1, false), None);
    }

    #[test]
    fn matches_brackets() {
        let b = Buffer::new("f(a[1], (b))");
        assert_eq!(match_pair(&b, 0), Some(11));
        assert_eq!(match_pair(&b, 11), Some(1));
        assert_eq!(match_pair(&b, 3), Some(5));
    }
}
