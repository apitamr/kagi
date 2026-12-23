//! Pure text helpers shared by editing, Vim motions and text objects.

use std::ops::Range;

/// Vim's character classes for word motions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharClass {
    Blank,
    Newline,
    Word,
    Punct,
}

pub fn class(c: char, big: bool) -> CharClass {
    if c == '\n' {
        CharClass::Newline
    } else if c.is_whitespace() {
        CharClass::Blank
    } else if big || is_word_char(c) {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub fn closing(open: char) -> Option<char> {
    Some(match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '<' => '>',
        _ => return None,
    })
}

pub fn opening(close: char) -> Option<char> {
    Some(match close {
        ')' => '(',
        ']' => '[',
        '}' => '{',
        '>' => '<',
        _ => return None,
    })
}

/**
 * Trims a block's inside to whole lines when its delimiters sit on lines
 * of their own: `{\n    body\n}` gives `    body\n`, like Vim's `i{`.
 */
pub fn trim_block(text: &str, range: Range<usize>) -> Range<usize> {
    let inner = &text[range.clone()];
    let mut start = range.start;
    let mut end = range.end;
    if let Some(newline) = inner.find('\n')
        && inner[..newline].trim().is_empty()
    {
        start += newline + 1;
    }
    if let Some(newline) = text[start.min(end)..end].rfind('\n')
        && text[start + newline + 1..end].trim().is_empty()
    {
        end = start + newline + 1;
    }
    if start > end { range } else { start..end }
}

/// Toggles ASCII-and-Unicode case of every char.
pub fn toggle_case(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            let lower: Vec<char> = c.to_lowercase().collect();
            if lower.len() == 1 && lower[0] == c {
                c.to_uppercase().collect::<Vec<_>>()
            } else {
                lower
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_blocks_on_their_own_lines() {
        let text = "{\n    a\n}";
        assert_eq!(&text[trim_block(text, 1..8)], "    a\n");
        let text = "(a b)";
        assert_eq!(&text[trim_block(text, 1..4)], "a b");
    }

    #[test]
    fn toggles_case() {
        assert_eq!(toggle_case("aB-ç"), "Ab-Ç");
    }
}
