/*!
 * JSON for the value viewer: pretty-printing and a per-line tokenizer.
 * No GPUI.
 */

use std::ops::Range;

/// Containers nested deeper than this are not JSON to the viewer.
const MAX_DEPTH: usize = 128;

/**
 * Re-indents `text` (two spaces), keeping key order and writing strings
 * and numbers exactly as given. `None` if it is not valid JSON, or holds
 * no object or array. `{}` and `[]` stay on one line.
 */
#[must_use]
pub fn pretty(text: &str) -> Option<String> {
    let mut parser = Parser {
        bytes: text.as_bytes(),
        text,
        at: 0,
        out: String::with_capacity(text.len() + text.len() / 4),
    };
    parser.skip_space();
    if !matches!(parser.peek()?, b'{' | b'[') {
        return None;
    }
    parser.value(0)?;
    parser.skip_space();
    (parser.at == parser.bytes.len()).then_some(parser.out)
}

struct Parser<'a> {
    bytes: &'a [u8],
    text: &'a str,
    at: usize,
    out: String,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn indent(&mut self, depth: usize) {
        self.out.push('\n');
        for _ in 0..depth {
            self.out.push_str("  ");
        }
    }

    fn value(&mut self, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip_space();
        match self.peek()? {
            b'{' => self.container(depth, b'{', b'}'),
            b'[' => self.container(depth, b'[', b']'),
            b'"' => self.string(),
            b't' => self.literal("true"),
            b'f' => self.literal("false"),
            b'n' => self.literal("null"),
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }

    fn container(&mut self, depth: usize, open: u8, close: u8) -> Option<()> {
        self.at += 1;
        self.out.push(open as char);
        self.skip_space();
        if self.peek()? == close {
            self.at += 1;
            self.out.push(close as char);
            return Some(());
        }
        loop {
            self.indent(depth + 1);
            self.skip_space();
            if open == b'{' {
                if self.peek()? != b'"' {
                    return None;
                }
                self.string()?;
                self.skip_space();
                if self.peek()? != b':' {
                    return None;
                }
                self.at += 1;
                self.out.push_str(": ");
            }
            self.value(depth + 1)?;
            self.skip_space();
            match self.peek()? {
                b',' => {
                    self.at += 1;
                    self.out.push(',');
                }
                c if c == close => {
                    self.at += 1;
                    self.indent(depth);
                    self.out.push(close as char);
                    return Some(());
                }
                _ => return None,
            }
        }
    }

    fn string(&mut self) -> Option<()> {
        let start = self.at;
        self.at += 1;
        loop {
            match self.peek()? {
                b'"' => {
                    self.at += 1;
                    break;
                }
                b'\\' => {
                    self.at += 1;
                    match self.peek()? {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => self.at += 1,
                        b'u' => {
                            let digits = self.bytes.get(self.at + 1..self.at + 5)?;
                            if !digits.iter().all(u8::is_ascii_hexdigit) {
                                return None;
                            }
                            self.at += 5;
                        }
                        _ => return None,
                    }
                }
                0..=0x1f => return None,
                _ => self.at += 1,
            }
        }
        self.out.push_str(self.text.get(start..self.at)?);
        Some(())
    }

    fn literal(&mut self, word: &str) -> Option<()> {
        if self.bytes.get(self.at..self.at + word.len())? != word.as_bytes() {
            return None;
        }
        self.at += word.len();
        self.out.push_str(word);
        Some(())
    }

    fn number(&mut self) -> Option<()> {
        let start = self.at;
        if self.peek()? == b'-' {
            self.at += 1;
        }
        match self.peek()? {
            b'0' => self.at += 1,
            b'1'..=b'9' => self.digits(),
            _ => return None,
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if !self.peek()?.is_ascii_digit() {
                return None;
            }
            self.digits();
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if !self.peek()?.is_ascii_digit() {
                return None;
            }
            self.digits();
        }
        self.out.push_str(self.text.get(start..self.at)?);
        Some(())
    }

    fn digits(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
    }
}

/// What a stretch of a JSON line is, for coloring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    /// An object key.
    Key,
    /// A string value.
    String,
    /// A number.
    Number,
    /// `true`, `false` or `null`.
    Literal,
    /// Braces, brackets, commas and colons.
    Punctuation,
    /// Spaces.
    Space,
}

/**
 * Cuts one line of pretty-printed JSON into tokens covering all of it.
 * Strings never span lines in JSON, so a line needs no context.
 */
#[must_use]
pub fn tokens(line: &str) -> Vec<(Range<usize>, Token)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let token = match bytes[at] {
            b' ' | b'\t' => {
                while matches!(bytes.get(at), Some(b' ' | b'\t')) {
                    at += 1;
                }
                Token::Space
            }
            b'"' => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at = (at + 1).min(bytes.len());
                let rest = line.get(at..).unwrap_or("").trim_start();
                if rest.starts_with(':') {
                    Token::Key
                } else {
                    Token::String
                }
            }
            b'{' | b'}' | b'[' | b']' | b',' | b':' => {
                at += 1;
                Token::Punctuation
            }
            _ => {
                while at < bytes.len()
                    && !matches!(bytes[at], b' ' | b'\t' | b',' | b'}' | b']' | b':')
                {
                    at += 1;
                }
                let word = &line[start..at];
                if matches!(word, "true" | "false" | "null") {
                    Token::Literal
                } else {
                    Token::Number
                }
            }
        };
        // Cut on a character boundary (a stray multi-byte character).
        while !line.is_char_boundary(at) {
            at += 1;
        }
        out.push((start..at, token));
    }
    out
}

/**
 * For each of `lines` (JSON as [`pretty`] writes it), the line that
 * closes the object or array it opens, `None` for a line opening none.
 * [`pretty`] puts an opening `{` or `[` at a line's end and its closing
 * one at the start of a line of its own, so the lines pair up by depth.
 */
#[must_use]
pub fn blocks<S: AsRef<str>>(lines: &[S]) -> Vec<Option<usize>> {
    let mut closes = vec![None; lines.len()];
    let mut open: Vec<usize> = Vec::new();
    for (ix, line) in lines.iter().enumerate() {
        let line = line.as_ref();
        if matches!(line.trim_start().as_bytes().first(), Some(b'}' | b']'))
            && let Some(opener) = open.pop()
        {
            closes[opener] = Some(ix);
        }
        if matches!(line.trim_end().as_bytes().last(), Some(b'{' | b'[')) {
            open.push(ix);
        }
    }
    closes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_and_arrays_are_indented() {
        let text = r#"{"a":1,"b":[true,null,"x"],"c":{"d":{}}, "e":[]}"#;
        assert_eq!(
            pretty(text).as_deref(),
            Some(
                "{\n  \"a\": 1,\n  \"b\": [\n    true,\n    null,\n    \"x\"\n  ],\n  \"c\": {\n    \"d\": {}\n  },\n  \"e\": []\n}"
            )
        );
    }

    #[test]
    fn strings_and_numbers_are_kept_as_written() {
        let text = r#"[ "tab\there \u00e9 \"q\"", -0.50e+3, 1E5, 0 ]"#;
        let out = pretty(text).expect("valid");
        assert!(out.contains(r#""tab\there \u00e9 \"q\"""#));
        assert!(out.contains("-0.50e+3") && out.contains("1E5"));
    }

    #[test]
    fn invalid_or_not_a_container_is_none() {
        for text in [
            "",
            "1",
            "\"s\"",
            "true",
            "{",
            "[1,]",
            "{\"a\" 1}",
            "{a:1}",
            "[01]",
            "[1.]",
            "[1e]",
            "[\"\\x\"]",
            "[\"\\u12\"]",
            "[\"tab\there\"]",
            "{\"a\":1} extra",
            "[nul]",
            "[tru]",
            "{\"a\":1,}",
        ] {
            assert_eq!(pretty(text), None, "{text:?}");
        }
    }

    #[test]
    fn surrounding_space_is_fine() {
        assert!(pretty("  \n[1]\n ").is_some());
    }

    #[test]
    fn very_deep_nesting_is_refused_not_overflowed() {
        let deep = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
        assert_eq!(pretty(&deep), None);
        let ok = format!("{}{}", "[".repeat(100), "]".repeat(100));
        assert!(pretty(&ok).is_some());
    }

    #[test]
    fn unicode_text_survives() {
        let out = pretty(r#"{"naïve":"日本語"}"#).expect("valid");
        assert!(out.contains("naïve") && out.contains("日本語"));
    }

    #[test]
    fn a_line_is_cut_into_tokens_covering_all_of_it() {
        let line = r#"  "name": "Ada", "#;
        let parts = tokens(line);
        let kinds: Vec<Token> = parts.iter().map(|(_, k)| *k).collect();
        assert_eq!(
            kinds,
            [
                Token::Space,
                Token::Key,
                Token::Punctuation,
                Token::Space,
                Token::String,
                Token::Punctuation,
                Token::Space,
            ]
        );
        let joined: String = parts.iter().map(|(r, _)| &line[r.clone()]).collect();
        assert_eq!(joined, line);
    }

    #[test]
    fn numbers_and_literals_are_told_apart() {
        let kinds = |line: &str| -> Vec<Token> {
            tokens(line)
                .into_iter()
                .map(|(_, k)| k)
                .filter(|k| *k != Token::Space)
                .collect()
        };
        assert_eq!(kinds("12.5,"), [Token::Number, Token::Punctuation]);
        assert_eq!(kinds("null"), [Token::Literal]);
        assert_eq!(kinds("false,"), [Token::Literal, Token::Punctuation]);
    }

    #[test]
    fn odd_lines_do_not_panic() {
        for line in ["", "\"unterminated", "\"esc\\", "é", "\"é\":", "  ", "\\"] {
            let parts = tokens(line);
            let covered: usize = parts.iter().map(|(r, _)| r.len()).sum();
            assert_eq!(covered, line.len(), "{line:?}");
        }
    }

    #[test]
    fn blocks_pair_each_opening_line_with_its_closing_one() {
        let text = pretty(r#"{"a":{"b":[1,2]},"c":[],"d":{}}"#).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let closes = blocks(&lines);
        assert_eq!(closes[0], Some(lines.len() - 1), "the document");
        let a = lines.iter().position(|l| l.contains("\"a\"")).unwrap();
        let a_end = closes[a].unwrap();
        assert_eq!(lines[a_end].trim(), "},");
        let b = lines.iter().position(|l| l.contains("\"b\"")).unwrap();
        assert_eq!(lines[closes[b].unwrap()].trim(), "]");
        let empty = lines.iter().position(|l| l.contains("\"c\"")).unwrap();
        assert_eq!(closes[empty], None, "`[]` on one line opens nothing");
        assert!(blocks::<&str>(&[]).is_empty());
    }
}
