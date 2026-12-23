/*!
 * `/` and `?` search, `n`/`N`, `*`/`#` and `:s` patterns.
 *
 * Patterns follow Vim's "magic" syntax, translated to Rust regex: `.`,
 * `*`, `[]`, `^` and `$` are special; `\(\)`, `\|`, `\+`, `\?`, `\=` and
 * `\{n,m}` are the escaped specials; `\<`/`\>` are word boundaries. `\v`
 * switches to "very magic" (plain regex syntax). `\c`/`\C` force case
 * (in)sensitivity; otherwise smartcase: no capitals, no case.
 */

use std::ops::Range;

use regex::{Regex, RegexBuilder};

/**
 * Chars that are special only when escaped in magic mode (and only
 * unescaped in very magic mode).
 */
const MAGIC_ESCAPED: &str = "()|+?{}";

pub fn compile(pattern: &str) -> Option<Regex> {
    let mut ignore_case = !pattern.chars().any(char::is_uppercase);
    let mut very_magic = false;
    // Inside `\{n,m}`, whose closing brace isn't escaped.
    let mut in_count = false;
    let mut source = String::with_capacity(pattern.len() + 8);
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('<' | '>') => source.push_str(r"\b"),
                Some('c') => ignore_case = true,
                Some('C') => ignore_case = false,
                Some('v') => very_magic = true,
                Some('m') => very_magic = false,
                Some('=') if !very_magic => source.push('?'),
                Some(other) if MAGIC_ESCAPED.contains(other) => {
                    if very_magic {
                        source.push('\\');
                        source.push(other);
                    } else {
                        in_count |= other == '{';
                        source.push(other);
                    }
                }
                Some(other) => {
                    source.push('\\');
                    source.push(other);
                }
                None => source.push_str(r"\\"),
            }
        } else if very_magic && (c == '<' || c == '>') {
            source.push_str(r"\b");
        } else if in_count && c == '}' {
            in_count = false;
            source.push(c);
        } else if !very_magic && MAGIC_ESCAPED.contains(c) {
            source.push('\\');
            source.push(c);
        } else {
            source.push(c);
        }
    }
    RegexBuilder::new(&source)
        .case_insensitive(ignore_case)
        .multi_line(true)
        .build()
        .ok()
}

/**
 * The next match strictly after (or before) `from`, wrapping around the
 * text. Returns the match and whether it wrapped.
 */
pub fn find(text: &str, regex: &Regex, from: usize, forward: bool) -> Option<(Range<usize>, bool)> {
    if forward {
        let start = text[from..]
            .chars()
            .next()
            .map_or(text.len(), |c| from + c.len_utf8());
        if let Some(m) = regex.find_at(text, start.min(text.len())) {
            return Some((m.range(), false));
        }
        regex.find(text).map(|m| (m.range(), true))
    } else {
        let before = regex
            .find_iter(text)
            .take_while(|m| m.start() < from)
            .last();
        if let Some(m) = before {
            return Some((m.range(), false));
        }
        regex.find_iter(text).last().map(|m| (m.range(), true))
    }
}

/// Matches overlapping `range`, for highlighting.
pub fn matches_in(text: &str, regex: &Regex, range: Range<usize>) -> Vec<Range<usize>> {
    // Start a little before the range so a match straddling it is found.
    let mut start = range.start.saturating_sub(256);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    regex
        .find_iter(&text[start..range.end.min(text.len())])
        .map(|m| start + m.start()..start + m.end())
        .filter(|m| m.end > range.start && !m.is_empty())
        .collect()
}

/// Converts a Vim replacement (`&`, `\1`, `\n`) to regex syntax.
pub fn replacement(vim: &str) -> String {
    let mut out = String::with_capacity(vim.len());
    let mut chars = vim.chars();
    while let Some(c) = chars.next() {
        match c {
            '&' => out.push_str("${0}"),
            '$' => out.push_str("$$"),
            '\\' => match chars.next() {
                Some(d @ '0'..='9') => {
                    out.push_str("${");
                    out.push(d);
                    out.push('}');
                }
                Some('n' | 'r') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            },
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smartcase_and_word_bounds() {
        let re = compile(r"\<foo\>").unwrap();
        assert!(re.is_match("a FOO b"));
        assert!(!re.is_match("foobar"));
        assert!(!compile("Foo").unwrap().is_match("foo"));
        assert!(compile(r"Foo\c").unwrap().is_match("foo"));
    }

    #[test]
    fn finds_and_wraps() {
        let re = compile("x").unwrap();
        let text = "x.x.x";
        assert_eq!(find(text, &re, 0, true), Some((2..3, false)));
        assert_eq!(find(text, &re, 4, true), Some((0..1, true)));
        assert_eq!(find(text, &re, 2, false), Some((0..1, false)));
        assert_eq!(find(text, &re, 0, false), Some((4..5, true)));
    }

    #[test]
    fn magic_syntax() {
        assert!(compile(r"a\(b\|c\)").unwrap().is_match("ac"));
        assert!(
            compile("f(x)").unwrap().is_match("f(x)"),
            "bare parens are literal"
        );
        assert!(compile(r"\vf(x|y)").unwrap().is_match("fy"));
        assert!(compile(r"ab\+c").unwrap().is_match("abbc"));
        assert!(compile(r"a\{2}").unwrap().is_match("aa"));
        assert!(!compile(r"a\{2}").unwrap().is_match("a{2}"));
    }

    #[test]
    fn replacements() {
        let re = compile(r"\(\w\+\)@\(\w\+\)").unwrap();
        assert_eq!(
            re.replace("a@b", replacement(r"\2 at \1 (&)")),
            "b at a (a@b)"
        );
    }
}
