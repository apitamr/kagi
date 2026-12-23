//! Text objects (`iw`, `a(`, `i"`, `ip`, `if`, ...): the range they cover.

use std::{ops::Range, sync::OnceLock};

use regex::Regex;

use super::{
    motion::{find_close, find_open},
    parse::{Object, ObjectKind},
};
use crate::components::editor::{
    buffer::Buffer,
    doc::Doc,
    text::{CharClass, class, closing, trim_block},
};

/// A text object's range, and whether it covers whole lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectRange {
    pub range: Range<usize>,
    pub linewise: bool,
}

pub fn select(doc: &mut Doc, at: usize, object: Object, count: usize) -> Option<ObjectRange> {
    let around = object.around;
    let charwise = |range| ObjectRange {
        range,
        linewise: false,
    };
    match object.kind {
        ObjectKind::Word { big } => Some(charwise(word(&doc.buffer, at, big, around, count))),
        ObjectKind::Paragraph => Some(ObjectRange {
            range: paragraph(&doc.buffer, at, around, count),
            linewise: true,
        }),
        ObjectKind::Pair(open) => pair(&doc.buffer, at, open, around, count).map(charwise),
        ObjectKind::Quote(quote) => self::quote(&doc.buffer, at, quote, around).map(charwise),
        ObjectKind::Tag => {
            let (outer, inner) = tag_pair(&doc.buffer, at, count)?;
            Some(charwise(if around {
                outer
            } else {
                trim_block(doc.buffer.text(), inner)
            }))
        }
        ObjectKind::Node(kind) => {
            let text = doc.buffer.text();
            let (outer, inner) = doc.syntax.enclosing(text, at..at, kind)?;
            let range = if around { outer } else { inner };
            // A body that spans whole lines acts linewise, like `ip`.
            let linewise = !around
                && range.start == doc.buffer.line_start(doc.buffer.row(range.start))
                && range.end > range.start
                && doc.buffer.char_before(range.end) == Some('\n');
            Some(ObjectRange { range, linewise })
        }
    }
}

fn class_at(b: &Buffer, offset: usize, big: bool) -> CharClass {
    b.char_at(offset)
        .map_or(CharClass::Newline, |c| class(c, big))
}

/// `iw`/`aw`: `aw` adds the blanks after the word, or those before when none follow.
fn word(b: &Buffer, at: usize, big: bool, around: bool, count: usize) -> Range<usize> {
    let row = b.row(at);
    let (line_start, line_end) = (b.line_start(row), b.line_end(row));
    let is_blank = |pos: usize| class_at(b, pos, big) == CharClass::Blank;
    let run_end = |from: usize| {
        let cls = class_at(b, from, big);
        let mut pos = from;
        while pos < line_end && class_at(b, pos, big) == cls {
            pos = b.next_char(pos);
        }
        pos
    };
    let mut start = at;
    let cls = class_at(b, at, big);
    while start > line_start && class_at(b, b.prev_char(start), big) == cls {
        start = b.prev_char(start);
    }
    let mut end = at;
    if !around {
        for _ in 0..count {
            if end < line_end {
                end = run_end(end);
            }
        }
        return start..end;
    }
    let on_blank = is_blank(at);
    let mut trailing = true;
    for _ in 0..count {
        if end >= line_end {
            break;
        }
        end = run_end(end);
        if on_blank {
            if end < line_end {
                end = run_end(end);
            }
        } else if end < line_end && is_blank(end) {
            end = run_end(end);
        } else {
            trailing = false;
        }
    }
    if !trailing {
        while start > line_start && is_blank(b.prev_char(start)) {
            start = b.prev_char(start);
        }
    }
    start..end
}

/// `ip`/`ap`: `ap` adds the blank lines after the block.
fn paragraph(b: &Buffer, at: usize, around: bool, count: usize) -> Range<usize> {
    let blank = |row: usize| b.line(row).trim().is_empty();
    let row = b.row(at);
    let kind = blank(row);
    let mut first = row;
    while first > 0 && blank(first - 1) == kind {
        first -= 1;
    }
    let mut last = row;
    for i in 0..count {
        if i > 0 {
            if last == b.last_row() {
                break;
            }
            last += 1;
        }
        let kind = blank(last);
        while last < b.last_row() && blank(last + 1) == kind {
            last += 1;
        }
        if around && !kind && last < b.last_row() {
            last += 1;
            while last < b.last_row() && blank(last + 1) {
                last += 1;
            }
        }
    }
    b.line_start(first)..b.next_line_start(last)
}

/// `i(`/`a(`: when the cursor isn't inside a pair, the next pair on the line.
fn pair(b: &Buffer, at: usize, open: char, around: bool, count: usize) -> Option<Range<usize>> {
    let close = closing(open)?;
    let mut start = if b.char_at(at) == Some(open) {
        Some(at)
    } else {
        find_open(b, at, open, close)
    };
    for _ in 1..count {
        start = find_open(b, start?, open, close);
    }
    let start = start.or_else(|| {
        let row = b.row(at);
        Some(at + b.slice(at..b.line_end(row)).find(open)?)
    })?;
    let end = find_close(b, start + open.len_utf8(), open, close)?;
    Some(if around {
        start..end + close.len_utf8()
    } else {
        trim_block(b.text(), start + open.len_utf8()..end)
    })
}

/**
 * The `count`th innermost tag pair around `at`: (whole element, the raw
 * text between its tags). Self-closing tags and unmatched ones are skipped.
 */
pub fn tag_pair(b: &Buffer, at: usize, count: usize) -> Option<(Range<usize>, Range<usize>)> {
    static TAG: OnceLock<Regex> = OnceLock::new();
    let tag = TAG.get_or_init(|| {
        Regex::new(r#"<(/?)([A-Za-z][\w:.-]*)(?:[^<>"']|"[^"]*"|'[^']*')*?(/?)>"#)
            .expect("tag pattern compiles")
    });
    let mut open: Vec<(String, Range<usize>)> = Vec::new();
    let mut pairs: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    for caps in tag.captures_iter(b.text()) {
        let range = caps.get(0)?.range();
        let name = caps[2].to_owned();
        if !caps[3].is_empty() {
            continue;
        }
        if caps[1].is_empty() {
            open.push((name, range));
        } else if let Some(ix) = open.iter().rposition(|(n, _)| *n == name) {
            let (_, start) = open.remove(ix);
            open.truncate(ix);
            pairs.push((start, range));
        }
    }
    let mut around: Vec<_> = pairs
        .into_iter()
        .filter(|(start, end)| start.start <= at && at < end.end)
        .collect();
    around.sort_by_key(|(start, end)| end.end - start.start);
    let (start, end) = around.into_iter().nth(count.max(1) - 1)?;
    Some((start.start..end.end, start.end..end.start))
}

/// `i"`/`a"`: `a"` adds the blanks after the string, or before when none follow.
fn quote(b: &Buffer, at: usize, quote: char, around: bool) -> Option<Range<usize>> {
    let row = b.row(at);
    let (line_start, line_end) = (b.line_start(row), b.line_end(row));
    let line = b.slice(line_start..line_end);
    let mut quotes = Vec::new();
    let mut escaped = false;
    for (ix, c) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            quotes.push(line_start + ix);
        }
    }
    let (pairs, _) = quotes.as_chunks::<2>();
    let &[open, close] = pairs
        .iter()
        .find(|[open, close]| *open <= at && at <= *close)
        .or_else(|| pairs.iter().find(|[open, _]| *open > at))?;
    if !around {
        return Some(open + 1..close);
    }
    let mut start = open;
    let mut end = close + 1;
    let blank = |c: Option<char>| c.is_some_and(|c| c == ' ' || c == '\t');
    if blank(b.char_at(end)) {
        while end < line_end && blank(b.char_at(end)) {
            end += 1;
        }
    } else {
        while start > line_start && blank(b.char_before(start)) {
            start -= 1;
        }
    }
    Some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::editor::language::Language;

    fn pick(text: &str, at: usize, kind: ObjectKind, around: bool) -> String {
        let mut doc = Doc::new(text, Language::PlainText);
        let range = select(&mut doc, at, Object { kind, around }, 1).unwrap();
        text[range.range].to_string()
    }

    #[test]
    fn words() {
        let w = ObjectKind::Word { big: false };
        assert_eq!(pick("foo bar baz", 5, w, false), "bar");
        assert_eq!(pick("foo bar baz", 5, w, true), "bar ");
        assert_eq!(pick("foo bar", 5, w, true), " bar");
        assert_eq!(pick("a.b", 1, w, false), ".");
    }

    #[test]
    fn pairs_and_quotes() {
        let p = ObjectKind::Pair('(');
        assert_eq!(pick("f(a, (b))", 3, p, false), "a, (b)");
        assert_eq!(pick("f(a, (b))", 6, p, true), "(b)");
        assert_eq!(
            pick("x f(a)", 0, p, false),
            "a",
            "seeks forward on the line"
        );
        let q = ObjectKind::Quote('"');
        assert_eq!(pick(r#"say "hi \"x\"" now"#, 6, q, false), r#"hi \"x\""#);
        assert_eq!(pick(r#"say "hi" now"#, 6, q, true), "\"hi\" ");
        assert_eq!(pick(r#"a "b""#, 0, q, false), "b");
    }

    #[test]
    fn tags() {
        let text = "<div><p class=\"a>b\">hi <br/>there</p></div>";
        assert_eq!(pick(text, 25, ObjectKind::Tag, false), "hi <br/>there");
        assert_eq!(
            pick(text, 25, ObjectKind::Tag, true),
            "<p class=\"a>b\">hi <br/>there</p>"
        );
        let mut doc = Doc::new(text, Language::PlainText);
        let outer = select(
            &mut doc,
            25,
            Object {
                kind: ObjectKind::Tag,
                around: true,
            },
            2,
        )
        .unwrap();
        assert_eq!(&text[outer.range], text);
    }

    #[test]
    fn paragraphs() {
        let text = "a\nb\n\nc\n";
        assert_eq!(pick(text, 0, ObjectKind::Paragraph, false), "a\nb\n");
        assert_eq!(pick(text, 0, ObjectKind::Paragraph, true), "a\nb\n\n");
    }
}
