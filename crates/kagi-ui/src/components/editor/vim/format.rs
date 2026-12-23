//! `=` (re-indent) and `gq`/`gw` (rewrap at the text width).

use std::ops::RangeInclusive;

use crate::components::editor::{
    buffer::display_width,
    doc::Doc,
    text::{closing, opening},
};

/**
 * Brackets on a line, outside strings and comments: how many closers it
 * starts with, and the net count of the rest (openers minus closers).
 */
fn brackets(line: &str, comment: Option<&str>) -> (usize, isize) {
    let text = line.trim_start();
    let leading = text
        .chars()
        .take_while(|&c| opening(c).is_some() && c != '>')
        .count();
    let mut net = 0isize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (ix, c) in text.char_indices().skip(leading) {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        if comment.is_some_and(|token| text[ix..].starts_with(token)) {
            break;
        }
        match c {
            '"' | '\'' | '`' => quote = Some(c),
            c if closing(c).is_some() && c != '<' => net += 1,
            c if opening(c).is_some() && c != '>' => net -= 1,
            _ => {}
        }
    }
    (leading, net)
}

/**
 * Re-indents `rows` from bracket depth: a line after an unclosed opener
 * goes one level deeper, a line starting with closers one level out.
 * For languages whose blocks follow `:` (Python, YAML), only lines after
 * a `:` are changed. Blank lines lose their whitespace.
 */
pub(crate) fn reindent(doc: &mut Doc, rows: RangeInclusive<usize>) {
    let tab = doc.tab_size;
    let unit = doc.indent_unit();
    let comment = doc.language().line_comment();
    let colon = doc.language().colon_indents();
    let level_of = |doc: &Doc, row: usize| display_width(doc.buffer.indent(row), tab) / tab;

    let above = (0..*rows.start())
        .rev()
        .find(|&row| !doc.buffer.line(row).trim().is_empty());
    let (mut level, mut carry, mut prev_colon) = match above {
        Some(row) => {
            let (_, net) = brackets(doc.buffer.line(row), comment);
            let ends_colon = doc.buffer.line(row).trim_end().ends_with(':');
            (level_of(doc, row), net.clamp(-1, 1), ends_colon)
        }
        None => (0, 0, false),
    };
    doc.begin();
    for row in rows {
        let line = doc.buffer.line(row);
        let start = doc.buffer.line_start(row);
        if line.trim().is_empty() {
            let end = doc.buffer.line_end(row);
            doc.edit(start..end, "");
            continue;
        }
        let (leading, net) = brackets(line, comment);
        let ends_colon = line.trim_end().ends_with(':');
        let wanted = if colon {
            if prev_colon { Some(level + 1) } else { None }
        } else {
            Some(
                (level.cast_signed() + carry - leading.cast_signed())
                    .max(0)
                    .cast_unsigned(),
            )
        };
        let this_level = wanted.unwrap_or_else(|| level_of(doc, row));
        if wanted.is_some() {
            let indent_len = doc.buffer.indent(row).len();
            doc.edit(start..start + indent_len, &unit.repeat(this_level));
        }
        level = this_level;
        carry = net.clamp(-1, 1);
        prev_colon = ends_colon;
    }
    doc.end();
}

/**
 * A line's prefix kept on every rewrapped line: indentation plus a
 * comment token and its space.
 */
fn prefix(line: &str, comment: Option<&str>) -> String {
    let body = line.trim_start();
    let indent = &line[..line.len() - body.len()];
    if let Some(token) = comment
        && body.starts_with(token)
    {
        let after = &body[token.len()..];
        let space = &after[..after.len() - after.trim_start().len()];
        return format!("{indent}{token}{space}");
    }
    indent.to_owned()
}

/**
 * Rewraps each paragraph of `rows` (runs of non-blank lines sharing a
 * prefix) so lines fit `doc.text_width`. Returns the last row of the
 * result.
 */
pub(super) fn rewrap(doc: &mut Doc, rows: RangeInclusive<usize>) -> usize {
    let comment = doc.language().line_comment();
    let width = doc.text_width.max(10);
    let tab = doc.tab_size;
    let mut paragraphs: Vec<(usize, usize, String)> = Vec::new();
    for row in rows.clone() {
        let line = doc.buffer.line(row);
        if line.trim().is_empty() {
            continue;
        }
        let pre = prefix(line, comment);
        match paragraphs.last_mut() {
            Some((_, last, p)) if *last + 1 == row && *p == pre => *last = row,
            _ => paragraphs.push((row, row, pre)),
        }
    }
    let mut delta = 0isize;
    doc.begin();
    for (first, last, pre) in paragraphs {
        let (first, last) = (
            first.saturating_add_signed(delta),
            last.saturating_add_signed(delta),
        );
        let words: Vec<String> = (first..=last)
            .flat_map(|row| {
                let line = doc.buffer.line(row);
                line[pre.len().min(line.len())..]
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect();
        let pre_width = display_width(&pre, tab);
        let mut lines: Vec<String> = Vec::new();
        let mut current = String::new();
        let mut current_width = pre_width;
        for word in words {
            let w = word.chars().count();
            if !current.is_empty() && current_width + 1 + w > width {
                lines.push(format!("{pre}{current}"));
                current.clear();
                current_width = pre_width;
            }
            if !current.is_empty() {
                current.push(' ');
                current_width += 1;
            }
            current.push_str(&word);
            current_width += w;
        }
        lines.push(format!("{pre}{current}").trim_end().to_owned());
        let range = doc.buffer.line_start(first)..doc.buffer.line_end(last);
        delta += lines.len().cast_signed() - (last - first + 1).cast_signed();
        doc.edit(range, &lines.join("\n"));
    }
    doc.end();
    rows.end().saturating_add_signed(delta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::editor::language::Language;

    fn doc(text: &str, language: Language) -> Doc {
        Doc::new(text, language)
    }

    #[test]
    fn reindents_from_brackets() {
        let mut d = doc("fn a() {\nx();\nif y {\nz();\n}\n}", Language::Rust);
        reindent(&mut d, 0..=5);
        assert_eq!(
            d.text(),
            "fn a() {\n    x();\n    if y {\n        z();\n    }\n}"
        );
    }

    #[test]
    fn brackets_in_strings_and_comments_are_ignored() {
        let mut d = doc("a(\"(\") // {\nb", Language::Rust);
        reindent(&mut d, 0..=1);
        assert_eq!(d.text(), "a(\"(\") // {\nb");
    }

    #[test]
    fn rewraps_comments_and_paragraphs() {
        let mut d = doc("// one two three four five\n\nsix seven", Language::Rust);
        d.text_width = 14;
        let last = rewrap(&mut d, 0..=2);
        assert_eq!(d.text(), "// one two\n// three four\n// five\n\nsix seven");
        assert_eq!(last, 4);
        let mut d = doc("a\nb\nc", Language::PlainText);
        rewrap(&mut d, 0..=2);
        assert_eq!(d.text(), "a b c");
    }
}
