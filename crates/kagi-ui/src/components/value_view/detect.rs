//! What kind of value a cell holds, from its text. No GPUI.

use super::{bytes::parse_hex, json};

/**
 * The text of a cell that is SQL `NULL`. Cells are plain text, so NULL needs
 * a value no real text has: NUL never occurs in database text. Tables and
 * the value viewer show it as a muted `NULL`, and it is not the empty string.
 */
pub const NULL_CELL: &str = "\u{0}";

/**
 * The text of a cell in a row not saved yet that takes its column's
 * default: tables show it as a muted `DEFAULT`, it opens empty in an
 * editor and copies as the empty string. Like [`NULL_CELL`], a control
 * character no database text has.
 */
pub const DEFAULT_CELL: &str = "\u{1}";

/// How the value viewer shows a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// SQL `NULL`.
    Null,
    /// A JSON object or array.
    Json,
    /// A number.
    Number,
    /// `true` or `false`.
    Boolean,
    /// Binary data written as a hex literal.
    Bytes,
    /// Anything else.
    Text,
}

impl ValueKind {
    /// The name shown in the viewer's header.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Null => "NULL",
            Self::Json => "JSON",
            Self::Number => "Number",
            Self::Boolean => "Boolean",
            Self::Bytes => "Bytes",
            Self::Text => "Text",
        }
    }
}

/// Guesses the kind of `text`.
#[must_use]
pub fn detect(text: &str) -> ValueKind {
    if text == NULL_CELL {
        return ValueKind::Null;
    }
    // `0x1f` is as likely a hex number as bytes: only long ones are bytes.
    if parse_hex(text).is_some_and(|bytes| text.starts_with("\\x") || bytes.len() >= 8) {
        return ValueKind::Bytes;
    }
    let trimmed = text.trim();
    if trimmed.starts_with(['{', '[']) && json::pretty(trimmed).is_some() {
        return ValueKind::Json;
    }
    if trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("false") {
        return ValueKind::Boolean;
    }
    if is_number(trimmed) {
        return ValueKind::Number;
    }
    ValueKind::Text
}

/// Whether `text` is a plain decimal number (no `inf`, `NaN` or hex).
fn is_number(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'))
        && text.bytes().any(|b| b.is_ascii_digit())
        && text.parse::<f64>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_told_apart() {
        assert_eq!(detect(NULL_CELL), ValueKind::Null);
        assert_eq!(detect(""), ValueKind::Text, "empty is not NULL");
        assert_eq!(detect("\\xdeadbeef"), ValueKind::Bytes);
        assert_eq!(detect("0x0102030405060708"), ValueKind::Bytes);
        assert_eq!(detect(r#" {"a": [1, 2]} "#), ValueKind::Json);
        assert_eq!(detect("[1,2"), ValueKind::Text, "broken JSON is text");
        assert_eq!(detect("TRUE"), ValueKind::Boolean);
        assert_eq!(detect("-12.5e3"), ValueKind::Number);
        assert_eq!(detect("hello"), ValueKind::Text);
    }

    #[test]
    fn number_like_words_are_not_numbers() {
        for text in [
            "inf", "NaN", "infinity", "e", "-", "+", ".", "1,234", "0x10", "1_000",
        ] {
            assert_eq!(detect(text), ValueKind::Text, "{text:?}");
        }
        assert_eq!(detect("007"), ValueKind::Number);
    }

    #[test]
    fn labels_are_distinct() {
        let kinds = [
            ValueKind::Null,
            ValueKind::Json,
            ValueKind::Number,
            ValueKind::Boolean,
            ValueKind::Bytes,
            ValueKind::Text,
        ];
        let labels: std::collections::HashSet<_> = kinds.iter().map(|k| k.label()).collect();
        assert_eq!(labels.len(), kinds.len());
    }
}
