/*!
 * Snippets: a short word that expands to a longer text with the cursor
 * left where `$0` stands. Pure text rules; the editor applies them.
 */

use std::ops::Range;

use gpui::SharedString;

/// A snippet the editor can expand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// The word that expands it when Tab is pressed after it.
    pub trigger: SharedString,
    /// What a menu shows for it.
    pub label: SharedString,
    /**
     * The text. `$0` marks where the cursor goes (the end if absent), a
     * line break keeps the indentation of the line it expands on, and
     * `\$` is a literal dollar sign.
     */
    pub body: SharedString,
}

impl Snippet {
    /// A snippet that expands `trigger` into `body`.
    #[must_use]
    pub fn new(trigger: impl Into<SharedString>, body: impl Into<SharedString>) -> Self {
        let trigger = trigger.into();
        Self {
            label: trigger.clone(),
            trigger,
            body: body.into(),
        }
    }

    /// Sets the text a menu shows.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
}

/// A snippet's text ready to insert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expansion {
    /// The text, with the indentation applied.
    pub text: String,
    /// Where the cursor goes, in bytes from the start of `text`.
    pub cursor: usize,
}

/// Expands `body` for a line indented with `indent`.
#[must_use]
pub fn expand(body: &str, indent: &str) -> Expansion {
    let mut text = String::with_capacity(body.len());
    let mut cursor = None;
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if chars.peek() == Some(&'$') => {
                chars.next();
                text.push('$');
            }
            '$' if chars.peek() == Some(&'0') => {
                chars.next();
                cursor.get_or_insert(text.len());
            }
            '\n' => {
                text.push('\n');
                text.push_str(indent);
            }
            other => text.push(other),
        }
    }
    Expansion {
        cursor: cursor.unwrap_or(text.len()),
        text,
    }
}

/// The word (letters, digits, `_`) that ends at `offset`.
#[must_use]
pub fn word_before(text: &str, offset: usize) -> Range<usize> {
    let offset = offset.min(text.len());
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
        .last()
        .map_or(offset, |(i, _)| i);
    start..offset
}

/// The snippet triggered by `word` (any case).
#[must_use]
pub fn find<'a>(snippets: &'a [Snippet], word: &str) -> Option<&'a Snippet> {
    if word.is_empty() {
        return None;
    }
    snippets
        .iter()
        .find(|s| s.trigger.eq_ignore_ascii_case(word))
}

/// The leading whitespace of the line that contains `offset`.
#[must_use]
pub fn line_indent(text: &str, offset: usize) -> &str {
    let offset = offset.min(text.len());
    let start = text[..offset].rfind('\n').map_or(0, |n| n + 1);
    let rest = &text[start..];
    let end = rest
        .find(|c: char| c != ' ' && c != '\t')
        .unwrap_or(rest.len());
    &rest[..end]
}

#[cfg(test)]
mod tests;
