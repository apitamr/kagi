/*!
 * Finding the statements in SQL text, so "run" can mean the one under the
 * cursor. A statement ends at a `;` or at a blank line, so none needs a
 * `;`; a blank line inside brackets or a `BEGIN`/`CASE` … `END` block
 * doesn't end one. Pure: a small scanner that knows what hides a `;`
 * (strings, quoted names, comments, dollar-quoted bodies), not a parser.
 */

use std::ops::Range;

/**
 * The statements of `text` as byte ranges, in order. Each range is trimmed
 * of surrounding whitespace and comments-only gaps and leaves out the
 * closing `;`. Empty statements (`;;`, blank text) are skipped.
 */
#[must_use]
pub fn statements(text: &str) -> Vec<Range<usize>> {
    Scanner::new(text).collect()
}

/**
 * The statement for the cursor at byte `offset`: the one the cursor is in
 * or right after (including its `;`); on a blank line or comment between
 * statements, the next one; after the last, the last.
 */
#[must_use]
pub fn statement_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let all = Scanner::new(text).collect_with_ends();
    let offset = offset.min(text.len());
    all.iter()
        .find(|(_, end)| offset <= *end)
        .or_else(|| all.last())
        .map(|(range, _)| range.clone())
}

/**
 * Where each statement ends: just past its `;`, or at the blank line that
 * ends it. Cut there, the text falls into pieces of one statement each
 * (with the comments before it).
 */
pub(crate) fn statement_ends(text: &str) -> Vec<usize> {
    Scanner::new(text)
        .collect_with_ends()
        .into_iter()
        .map(|(_, end)| end)
        .collect()
}

struct Scanner<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Scanner<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    fn collect(self) -> Vec<Range<usize>> {
        self.collect_with_ends()
            .into_iter()
            .map(|(r, _)| r)
            .collect()
    }

    /// Statements with the offset just past each one's `;` (or its end).
    fn collect_with_ends(mut self) -> Vec<(Range<usize>, usize)> {
        let mut out = Vec::new();
        while self.at < self.text.len() {
            let start = self.at;
            let (end, next) = self.scan_one();
            if let Some(range) = trim(self.text, start..end) {
                out.push((range, next));
            }
            self.at = next;
        }
        out
    }

    /// Where the statement's text ends and where the next one begins.
    fn scan_one(&self) -> (usize, usize) {
        let bytes = self.text.as_bytes();
        let mut i = self.at;
        /*
         * Brackets and BEGIN/CASE … END blocks open; a blank line inside
         * one belongs to the statement.
         */
        let mut depth = 0usize;
        let mut seen_text = false;
        while i < bytes.len() {
            if !bytes[i].is_ascii_whitespace() {
                seen_text = true;
            }
            match bytes[i] {
                b';' => return (i, i + 1),
                b'\n' if seen_text && depth == 0 && blank_line_after(bytes, i) => return (i, i),
                b'(' | b'[' | b'{' => {
                    depth += 1;
                    i += 1;
                }
                b')' | b']' | b'}' => {
                    depth = depth.saturating_sub(1);
                    i += 1;
                }
                b if b.is_ascii_alphabetic() && (i == 0 || !is_word(bytes[i - 1])) => {
                    let end = bytes[i..]
                        .iter()
                        .position(|b| !is_word(*b))
                        .map_or(bytes.len(), |n| i + n);
                    let word = &bytes[i..end];
                    if word.eq_ignore_ascii_case(b"BEGIN") || word.eq_ignore_ascii_case(b"CASE") {
                        depth += 1;
                    } else if word.eq_ignore_ascii_case(b"END") {
                        depth = depth.saturating_sub(1);
                    }
                    i = end;
                }
                b'\'' => i = skip_quoted(bytes, i, b'\'', true),
                b'"' => i = skip_quoted(bytes, i, b'"', false),
                b'`' => i = skip_quoted(bytes, i, b'`', false),
                b'-' if bytes.get(i + 1) == Some(&b'-') => i = skip_line(bytes, i),
                b'#' => i = skip_line(bytes, i),
                b'/' if bytes.get(i + 1) == Some(&b'*') => i = skip_block_comment(bytes, i),
                b'$' => i = skip_dollar(self.text, i),
                _ => i += 1,
            }
        }
        (bytes.len(), bytes.len())
    }
}

fn blank_line_after(bytes: &[u8], at: usize) -> bool {
    bytes[at + 1..]
        .iter()
        .find(|b| !matches!(b, b' ' | b'\t' | b'\r'))
        .is_none_or(|b| *b == b'\n')
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// A doubled quote is an escaped one; with `backslash`, `\x` also escapes.
fn skip_quoted(bytes: &[u8], at: usize, quote: u8, backslash: bool) -> usize {
    let mut i = at + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if backslash => i += 2,
            b if b == quote => {
                if bytes.get(i + 1) == Some(&quote) {
                    i += 2;
                } else {
                    return i + 1;
                }
            }
            _ => i += 1,
        }
    }
    bytes.len()
}

fn skip_line(bytes: &[u8], at: usize) -> usize {
    bytes[at..]
        .iter()
        .position(|b| *b == b'\n')
        .map_or(bytes.len(), |n| at + n + 1)
}

fn skip_block_comment(bytes: &[u8], at: usize) -> usize {
    // Block comments nest in PostgreSQL.
    let (mut i, mut depth) = (at, 0usize);
    while i + 1 < bytes.len() {
        match (bytes[i], bytes[i + 1]) {
            (b'/', b'*') => {
                depth += 1;
                i += 2;
            }
            (b'*', b'/') => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return i;
                }
            }
            _ => i += 1,
        }
    }
    bytes.len()
}

/// A lone `$` (a placeholder like `$1`) is one character.
fn skip_dollar(text: &str, at: usize) -> usize {
    let rest = &text[at + 1..];
    let tag_len = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let closes_tag = rest[tag_len..].starts_with('$');
    let starts_digit = rest.chars().next().is_some_and(|c| c.is_ascii_digit());
    if !closes_tag || starts_digit {
        return at + 1;
    }
    let delimiter = &text[at..at + tag_len + 2];
    let body = at + tag_len + 2;
    text[body..]
        .find(delimiter)
        .map_or(text.len(), |n| body + n + delimiter.len())
}

fn trim(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let (mut start, mut end) = (range.start, range.end);
    loop {
        while start < end && bytes[start].is_ascii_whitespace() {
            start += 1;
        }
        if start + 1 < end && bytes[start] == b'-' && bytes[start + 1] == b'-' {
            start = skip_line(bytes, start).min(end);
        } else if start + 1 < end && bytes[start] == b'/' && bytes[start + 1] == b'*' {
            start = skip_block_comment(bytes, start).min(end);
        } else {
            break;
        }
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    (start < end).then_some(start..end)
}

#[cfg(test)]
mod tests;
