/*!
 * Pure string helpers for the text input. All offsets are UTF-8 byte
 * offsets unless the name says `utf16`.
 */

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation as _;

pub fn prev_grapheme(text: &str, offset: usize) -> usize {
    text.grapheme_indices(true)
        .rev()
        .find_map(|(ix, _)| (ix < offset).then_some(ix))
        .unwrap_or(0)
}

pub fn next_grapheme(text: &str, offset: usize) -> usize {
    text.grapheme_indices(true)
        .find_map(|(ix, _)| (ix > offset).then_some(ix))
        .unwrap_or(text.len())
}

fn is_blank(segment: &str) -> bool {
    segment.chars().all(char::is_whitespace)
}

/// Start of the word before `offset`, skipping whitespace.
pub fn prev_word(text: &str, offset: usize) -> usize {
    text[..offset]
        .split_word_bound_indices()
        .rev()
        .find(|(_, segment)| !is_blank(segment))
        .map_or(0, |(ix, _)| ix)
}

/// End of the word after `offset`, skipping whitespace.
pub fn next_word(text: &str, offset: usize) -> usize {
    text[offset..]
        .split_word_bound_indices()
        .find(|(_, segment)| !is_blank(segment))
        .map_or(text.len(), |(ix, segment)| offset + ix + segment.len())
}

/// The word segment containing `offset` (for double-click selection).
pub fn word_range(text: &str, offset: usize) -> Range<usize> {
    text.split_word_bound_indices()
        .map(|(ix, segment)| ix..ix + segment.len())
        .find(|range| range.contains(&offset))
        .or_else(|| {
            text.split_word_bound_indices()
                .next_back()
                .map(|(ix, segment)| ix..ix + segment.len())
        })
        .unwrap_or(0..0)
}

/// Start of the hard line (after the previous `\n`) containing `offset`.
pub fn line_start(text: &str, offset: usize) -> usize {
    text[..offset].rfind('\n').map_or(0, |ix| ix + 1)
}

/// End of the hard line (before the next `\n`) containing `offset`.
pub fn line_end(text: &str, offset: usize) -> usize {
    text[offset..]
        .find('\n')
        .map_or(text.len(), |ix| offset + ix)
}

/**
 * Grapheme start offsets plus the text length: the cursor stops. Masked
 * text shows one mask character per grapheme, so the n-th stop maps to
 * the n-th mask character.
 */
pub fn grapheme_stops(text: &str) -> Vec<usize> {
    text.grapheme_indices(true)
        .map(|(ix, _)| ix)
        .chain([text.len()])
        .collect()
}

pub fn offset_to_utf16(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].encode_utf16().count()
}

pub fn offset_from_utf16(text: &str, offset_utf16: usize) -> usize {
    let mut utf16 = 0;
    for (ix, ch) in text.char_indices() {
        if utf16 >= offset_utf16 {
            return ix;
        }
        utf16 += ch.len_utf16();
    }
    text.len()
}

pub fn range_to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    offset_to_utf16(text, range.start)..offset_to_utf16(text, range.end)
}

pub fn range_from_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    offset_from_utf16(text, range.start)..offset_from_utf16(text, range.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphemes() {
        let s = "ae\u{301}b"; // a, é (e + combining acute), b
        assert_eq!(next_grapheme(s, 1), 4);
        assert_eq!(prev_grapheme(s, 4), 1);
        assert_eq!(next_grapheme(s, s.len()), s.len());
        assert_eq!(prev_grapheme(s, 0), 0);
    }

    #[test]
    fn words() {
        let s = "hello  big world";
        assert_eq!(next_word(s, 0), 5);
        assert_eq!(next_word(s, 5), 10);
        assert_eq!(prev_word(s, s.len()), 11);
        assert_eq!(prev_word(s, 11), 7);
        assert_eq!(word_range(s, 8), 7..10);
    }

    #[test]
    fn lines_and_stops() {
        let s = "ab\ncd\n";
        assert_eq!(line_start(s, 4), 3);
        assert_eq!(line_end(s, 4), 5);
        assert_eq!(line_start(s, 6), 6);
        assert_eq!(line_end(s, 6), 6);
        assert_eq!(grapheme_stops("ae\u{301}"), vec![0, 1, 4]);
        assert_eq!(grapheme_stops(""), vec![0]);
    }

    #[test]
    fn utf16_roundtrip() {
        let s = "a😀b";
        assert_eq!(offset_to_utf16(s, 5), 3);
        assert_eq!(offset_from_utf16(s, 3), 5);
        assert_eq!(range_from_utf16(s, &(1..3)), 1..5);
    }
}
