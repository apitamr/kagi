//! Query parameters: `:name` (and `$1`) found outside quotes and comments, replaced by SQL literals.

use std::{collections::HashMap, hash::BuildHasher};

use crate::Dialect;
use crate::sql::sql_scan::skip;

/// The parameters in `statements`, as written (`:city`, `$1`), each once, in first-seen order.
#[must_use]
pub fn find_params(dialect: Dialect, statements: &[String]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for statement in statements {
        for (_, name) in params(dialect, statement) {
            if !found.iter().any(|known| known == name) {
                found.push(name.to_owned());
            }
        }
    }
    found
}

/// `sql` with each parameter replaced by its value as a literal; one without a value stays.
#[must_use]
pub fn bind_params<S: BuildHasher>(
    dialect: Dialect,
    sql: &str,
    values: &HashMap<String, String, S>,
) -> String {
    let mut bound = String::with_capacity(sql.len());
    let mut copied = 0;
    for (at, name) in params(dialect, sql) {
        let Some(value) = values.get(name) else {
            continue;
        };
        bound.push_str(&sql[copied..at]);
        bound.push_str(&literal(dialect, value));
        copied = at + name.len();
    }
    bound.push_str(&sql[copied..]);
    bound
}

/**
 * A value as typed, as an SQL literal: a number, `NULL`, `true` or `false` as it is; anything
 * else quoted as text (`007` too). Text typed in single quotes is that text, quoted again.
 */
#[must_use]
pub fn literal(dialect: Dialect, value: &str) -> String {
    let trimmed = value.trim();
    let word = ["null", "true", "false"]
        .iter()
        .any(|word| trimmed.eq_ignore_ascii_case(word));
    if word || is_number(trimmed) {
        return trimmed.to_owned();
    }
    let text = match trimmed
        .strip_prefix('\'')
        .and_then(|inner| inner.strip_suffix('\''))
    {
        Some(inner) => inner.replace("''", "'"),
        None => value.to_owned(),
    };
    dialect.string_literal(&text)
}

/// Whether `text` is written as a number, with no leading zero before other digits.
pub(crate) fn is_number(text: &str) -> bool {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let leading_zero =
        digits.starts_with('0') && digits[1..].starts_with(|c: char| c.is_ascii_digit());
    digits.starts_with(|c: char| c.is_ascii_digit())
        && !leading_zero
        && text.parse::<f64>().is_ok_and(f64::is_finite)
}

/// Each parameter in `sql`: where it starts, and its text.
pub(crate) fn params(dialect: Dialect, sql: &str) -> Vec<(usize, &str)> {
    let dollars = matches!(dialect, Dialect::Postgres | Dialect::Duckdb);
    let mut found = Vec::new();
    let mut at = 0;
    while at < sql.len() {
        let rest = &sql[at..];
        let name_len = if rest.starts_with("::") {
            // A cast (`x::int`): both colons are passed over.
            at += 2;
            continue;
        } else if let Some(name) = rest.strip_prefix(':') {
            /*
             * Not after a name, a number, `]` or `)`: `a[1:n]` is a slice,
             * `x:=` an assignment.
             */
            let joined = sql[..at].chars().next_back().is_some_and(|c| {
                c.is_alphanumeric() || matches!(c, '_' | ':' | ']' | ')' | '"' | '`')
            });
            word_len(name, |c| c.is_alphabetic() || c == '_')
                .filter(|_| !joined)
                .map(|len| len + 1)
        } else if let Some(number) = rest.strip_prefix('$').filter(|_| dollars) {
            // `x$1` is one name: PostgreSQL's may hold a `$`.
            let in_name = sql[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            digits_len(number).filter(|_| !in_name).map(|len| len + 1)
        } else {
            None
        };
        match name_len {
            Some(len) => {
                found.push((at, &sql[at..at + len]));
                at += len;
            }
            None => at = skip(sql, at),
        }
    }
    found
}

/// How many digits `text` starts with, when they end there (`$1`, not `$1abc`).
fn digits_len(text: &str) -> Option<usize> {
    let len = text.bytes().take_while(u8::is_ascii_digit).count();
    let ends = !text[len..].starts_with(|c: char| c.is_alphanumeric() || c == '_');
    (len > 0 && ends).then_some(len)
}

fn word_len(text: &str, first: impl Fn(char) -> bool) -> Option<usize> {
    let mut chars = text.char_indices();
    let (_, c) = chars.next()?;
    if !first(c) {
        return None;
    }
    let end = chars
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
        .map_or(text.len(), |(ix, _)| ix);
    Some(end)
}

#[cfg(test)]
mod tests;
