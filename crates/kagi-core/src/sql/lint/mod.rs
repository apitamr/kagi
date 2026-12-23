/*!
 * The query editor's offline check of SQL as it is typed: syntax errors, and names the loaded
 * schema lacks as warnings. Only statements the parser reads alike across engines are checked
 * for syntax, so an engine's own command is left alone rather than flagged wrongly.
 */

mod names;
#[cfg(test)]
mod tests;

use std::ops::Range;

use sqlparser::{
    ast::Statement,
    dialect::{
        ClickHouseDialect, DuckDbDialect, GenericDialect, MsSqlDialect, MySqlDialect,
        PostgreSqlDialect, SQLiteDialect,
    },
    parser::{Parser, ParserError},
};

use crate::sql::{
    guard::{Word, statements},
    params::params,
};
use crate::{Catalog, Dialect};

/// How serious a [`Finding`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The statement won't run as written.
    Error,
    /// It may not: a name the loaded schema doesn't have.
    Warning,
}

/// A problem in a statement, over a range of its text (in bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Where, in the statement's text.
    pub range: Range<usize>,
    /// How serious.
    pub severity: Severity,
    /// What's wrong, worded for the user.
    pub message: String,
}

/// The first words of the statements checked for syntax.
const CHECKED: &[&str] = &[
    "select", "with", "insert", "update", "delete", "values", "create", "drop",
];

/// What `CREATE` makes, where it is checked.
const CREATED: &[&str] = &["table", "view", "index", "schema", "database"];

const CREATE_MODIFIERS: &[&str] = &["or", "replace", "temporary", "temp", "unique"];

/// The problems in one statement of `dialect`'s SQL: syntax errors, then names `schema` lacks.
#[must_use]
pub fn check_sql(dialect: Dialect, statement: &str, schema: &Catalog) -> Vec<Finding> {
    let found = statements(statement);
    let Some(words) = found.first() else {
        return Vec::new();
    };
    let Some(first) = words.first() else {
        return Vec::new();
    };
    if !checked(words) {
        return misspelled(first).into_iter().collect();
    }
    let masked = masked(dialect, statement);
    match parse(dialect, &masked) {
        Ok(parsed) => names::check(&parsed, schema, dialect, statement),
        /*
         * Read with generic SQL, a Trino statement the parser can't read
         * may still be Trino's own: no error is guessed.
         */
        Err(_) if dialect == Dialect::Trino => Vec::new(),
        Err(error) => vec![syntax(statement, &error)],
    }
}

fn checked(words: &[Word<'_>]) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    if first.is("create") {
        return words
            .iter()
            .skip(1)
            .find(|w| !CREATE_MODIFIERS.iter().any(|m| w.is(m)))
            .is_some_and(|made| CREATED.iter().any(|c| made.is(c)));
    }
    CHECKED.iter().any(|c| first.is(c))
}

fn misspelled(first: &Word<'_>) -> Option<Finding> {
    let typed = first.text.to_ascii_lowercase();
    let meant = CHECKED
        .iter()
        .find(|word| typed.len() >= 4 && one_edit_apart(&typed, word))?;
    Some(Finding {
        range: first.start..first.end,
        severity: Severity::Error,
        message: format!(
            "Unknown statement \u{201c}{}\u{201d}: {}?",
            first.text,
            meant.to_ascii_uppercase()
        ),
    })
}

/// One letter added, dropped, changed, or two neighbours swapped.
fn one_edit_apart(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a == b {
        return false;
    }
    let same_from = |i: usize, j: usize| a.get(i..) == b.get(j..);
    let Some(i) = a.iter().zip(&b).position(|(x, y)| x != y) else {
        // One is the other with a letter more at the end.
        return a.len().abs_diff(b.len()) == 1;
    };
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Equal => {
            same_from(i + 1, i + 1)
                || (a.get(i + 1) == b.get(i) && a.get(i) == b.get(i + 1) && same_from(i + 2, i + 2))
        }
        std::cmp::Ordering::Less => b.len() == a.len() + 1 && same_from(i, i + 1),
        std::cmp::Ordering::Greater => a.len() == b.len() + 1 && same_from(i + 1, i),
    }
}

/// Each parameter written as a number of the same length, which parses wherever a value goes.
fn masked(dialect: Dialect, statement: &str) -> String {
    let mut text = statement.to_owned();
    for (at, name) in params(dialect, statement) {
        let number = format!("{:<width$}", 0, width = name.len());
        text.replace_range(at..at + name.len(), &number);
    }
    text
}

fn parse(dialect: Dialect, sql: &str) -> Result<Vec<Statement>, ParserError> {
    match dialect {
        Dialect::Postgres => Parser::parse_sql(&PostgreSqlDialect {}, sql),
        Dialect::Mysql => Parser::parse_sql(&MySqlDialect {}, sql),
        Dialect::Sqlite => Parser::parse_sql(&SQLiteDialect {}, sql),
        Dialect::Duckdb => Parser::parse_sql(&DuckDbDialect {}, sql),
        Dialect::Sqlserver => Parser::parse_sql(&MsSqlDialect {}, sql),
        Dialect::Clickhouse => Parser::parse_sql(&ClickHouseDialect {}, sql),
        // sqlparser has no Trino of its own: its generic SQL is closest.
        Dialect::Trino => Parser::parse_sql(&GenericDialect {}, sql),
    }
}

/// Over the word the parser names, or the statement's last character when it ran out.
fn syntax(text: &str, error: &ParserError) -> Finding {
    let message = match error {
        ParserError::ParserError(m) | ParserError::TokenizerError(m) => m.as_str(),
        ParserError::RecursionLimitExceeded => "The statement nests too deeply to check",
    };
    let (message, at) = match message.rsplit_once(" at Line: ") {
        Some((message, place)) => (message, place_offset(text, place)),
        None => (message, None),
    };
    let at = at.map(|at| found_at(text, message, at));
    let range = at.map_or_else(
        || {
            let end = text.trim_end().len();
            let start = text[..end].char_indices().last().map_or(0, |(i, _)| i);
            start..end
        },
        |start| start..word_end(text, start),
    );
    Finding {
        range,
        severity: Severity::Error,
        message: worded(message),
    }
}

/// Where the word `message` says was found starts: the parser may place it at the token after.
fn found_at(text: &str, message: &str, at: usize) -> usize {
    let Some(found) = message.rsplit_once("found: ").map(|(_, word)| word.trim()) else {
        return at;
    };
    let starts = |i: usize| {
        text.get(i..i + found.len())
            .is_some_and(|t| t.eq_ignore_ascii_case(found))
    };
    if found.is_empty() || starts(at) {
        return at;
    }
    (0..at.min(text.len()))
        .rev()
        .find(|&i| text.is_char_boundary(i) && starts(i))
        .unwrap_or(at)
}

/// `Expected: end of statement, found: SELECT` as "Expected end of statement, found SELECT".
fn worded(message: &str) -> String {
    let message = message.replace(": ", " ").replace("EOF", "the end");
    let mut chars = message.chars();
    chars
        .next()
        .map_or_default(|first| first.to_uppercase().chain(chars).collect())
}

/// The byte offset of `place`, the parser's `2, Column: 5` (1-based line and character).
fn place_offset(text: &str, place: &str) -> Option<usize> {
    let (line, column) = place.split_once(", Column: ")?;
    let line: usize = line.trim().parse().ok()?;
    let column: usize = column.trim().parse().ok()?;
    offset(text, line, column)
}

/// The byte offset of 1-based `line` and character `column` in `text`.
pub(crate) fn offset(text: &str, line: usize, column: usize) -> Option<usize> {
    let start: usize = text
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let rest = text.get(start..)?;
    let within = rest
        .char_indices()
        .nth(column.checked_sub(1)?)
        .map_or(rest.len(), |(i, _)| i);
    Some(start + within)
}

/// Where the word (or the one sign) at `start` ends.
fn word_end(text: &str, start: usize) -> usize {
    let rest = text.get(start..).unwrap_or_default();
    let word = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let len = if word > 0 {
        word
    } else {
        rest.chars().next().map_or(0, char::len_utf8)
    };
    start + len
}
