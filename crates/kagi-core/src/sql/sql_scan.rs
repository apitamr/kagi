//! Reading SQL text without parsing it: where quotes, comments and dollar quotes start and end.

/// Where the first `wanted` outside quotes and comments is.
pub(crate) fn first_unquoted(text: &str, wanted: char) -> Option<usize> {
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        if c == wanted {
            return Some(at);
        }
        at = skip(text, at);
    }
    None
}

/**
 * `sql` with each `?` outside quotes and comments replaced by the next of `literals`; one past the last stays.
 * Quotes are read as SQL's, doubled to escape: a backslash before one isn't.
 */
#[must_use]
pub fn fill_placeholders(sql: &str, literals: &[String]) -> String {
    let mut filled = String::with_capacity(sql.len());
    let mut literals = literals.iter();
    let mut at = 0;
    while at < sql.len() {
        let next = skip(sql, at);
        let piece = &sql[at..next];
        let literal = if piece == "?" { literals.next() } else { None };
        filled.push_str(literal.map_or(piece, String::as_str));
        at = next;
    }
    filled
}

/// Whether `text` is nothing but blanks, comments and semicolons.
pub(crate) fn is_blank(text: &str) -> bool {
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let next = skip(text, at);
        let comment = text[at..].starts_with("--") || text[at..].starts_with("/*");
        if !(c.is_whitespace() || c == ';' || comment) {
            return false;
        }
        at = next;
    }
    true
}

/// Where what starts at `at` ends: a quoted string, a comment, a dollar quote, or one character.
pub(crate) fn skip(text: &str, at: usize) -> usize {
    let rest = &text[at..];
    let end_of = |close: &str, from: usize| {
        rest[from..]
            .find(close)
            .map_or(text.len(), |found| at + from + found + close.len())
    };
    if rest.starts_with("--") {
        return rest.find('\n').map_or(text.len(), |found| at + found + 1);
    }
    if rest.starts_with("/*") {
        return end_of("*/", 2);
    }
    let Some(first) = rest.chars().next() else {
        return text.len();
    };
    match first {
        // A doubled quote inside is two strings back to back: same result.
        '\'' | '"' | '`' => end_of(&rest[..1], 1),
        '$' => match dollar_tag(rest) {
            Some(tag) => end_of(tag, tag.len()),
            None => at + 1,
        },
        c => at + c.len_utf8(),
    }
}

fn dollar_tag(text: &str) -> Option<&str> {
    let close = text[1..].find('$')? + 1;
    let tag = &text[1..close];
    let valid = tag
        .chars()
        .next()
        .is_none_or(|c| c.is_alphabetic() || c == '_')
        && tag.chars().all(|c| c.is_alphanumeric() || c == '_');
    valid.then(|| &text[..=close])
}

#[cfg(test)]
mod tests {
    use super::fill_placeholders;

    #[test]
    fn placeholders_are_filled_in_order_outside_quotes_and_comments() {
        let literals = ["'a?b'".to_owned(), "NULL".to_owned()];
        assert_eq!(
            fill_placeholders(
                "SELECT '?', `c?` FROM t /* ? */ WHERE a = ? -- ?\n AND b <=> ? AND c = ?",
                &literals
            ),
            "SELECT '?', `c?` FROM t /* ? */ WHERE a = 'a?b' -- ?\n AND b <=> NULL AND c = ?"
        );
        assert_eq!(fill_placeholders("SELECT 1", &[]), "SELECT 1");
        assert_eq!(fill_placeholders("", &literals), "");
        assert_eq!(
            fill_placeholders("SELECT ? AS 名前", &["'東京'".to_owned()]),
            "SELECT '東京' AS 名前"
        );
    }
}
