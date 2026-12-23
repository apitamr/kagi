/*!
 * Tables a statement makes for itself: `WITH name AS (SELECT …)` and `FROM (SELECT …) alias`, with
 * the columns their select lists name. Read from text, not a parse: a column is named by its alias, its
 * own name or, unnamed, as the engine names it; anything else is left out.
 */

use super::{Scope, is_word_char, referenced_tables, unquote, vocab};
use crate::{Catalog, ColumnDef, Dialect, TableDef, TableKind};

/// Where a derived table comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A `WITH` query: named, and usable as a table after `FROM`.
    Cte,
    /// A subquery in `FROM`, known by its alias.
    Subquery,
}

/// A table the statement makes.
#[derive(Debug, Clone)]
pub struct Derived {
    /// Its name (a subquery's alias) and columns.
    pub table: TableDef,
    /// Where it comes from.
    pub origin: Origin,
}

/// The CTEs (in order, each seeing those before it) and aliased subqueries of `statement`.
pub fn tables(catalog: &Catalog, dialect: Option<Dialect>, statement: &str) -> Vec<Derived> {
    let mut found = ctes(catalog, dialect, statement);
    for open in opens(statement) {
        let Some((start, end)) = token(statement, open + 1) else {
            continue;
        };
        let first = &statement[start..end];
        if !first.eq_ignore_ascii_case("SELECT") && !first.eq_ignore_ascii_case("WITH") {
            continue;
        }
        let close = closing(statement, open);
        let Some(alias) = alias_after(statement, close + 1) else {
            continue;
        };
        let body = &statement[open + 1..close.min(statement.len())];
        let columns = select_columns(catalog, dialect, &found, body);
        found.push(Derived {
            table: derived_table(alias, columns),
            origin: Origin::Subquery,
        });
    }
    found
}

/// `WITH [RECURSIVE] a [(x, y)] AS [NOT] [MATERIALIZED] (…), b AS (…)` at the statement's start.
fn ctes(catalog: &Catalog, dialect: Option<Dialect>, statement: &str) -> Vec<Derived> {
    let mut found: Vec<Derived> = Vec::new();
    let mut words = Tokens::new(statement, 0);
    if !words.next_is("WITH") {
        return found;
    }
    words.next_is("RECURSIVE");
    while let Some(name) = words.next() {
        let name = unquote(name);
        let mut listed = None;
        let mut next = words.next();
        if next == Some("(") {
            let close = closing(statement, words.at - 1);
            listed = Some(
                split_top(&statement[words.at..close.min(statement.len())])
                    .into_iter()
                    .map(|name| unquote(name.trim()))
                    .filter(|name| !name.is_empty())
                    .collect::<Vec<_>>(),
            );
            words.at = close + 1;
            next = words.next();
        }
        if !next.is_some_and(|w| w.eq_ignore_ascii_case("AS")) {
            break;
        }
        words.next_is("NOT");
        words.next_is("MATERIALIZED");
        if words.next() != Some("(") {
            break;
        }
        let open = words.at - 1;
        let close = closing(statement, open);
        let body = &statement[open + 1..close.min(statement.len())];
        let columns = match listed {
            Some(names) => names.into_iter().map(|name| column(name, "")).collect(),
            None => select_columns(catalog, dialect, &found, body),
        };
        found.push(Derived {
            table: derived_table(name, columns),
            origin: Origin::Cte,
        });
        words.at = close + 1;
        if words.next() != Some(",") {
            break;
        }
    }
    found
}

fn select_columns(
    catalog: &Catalog,
    dialect: Option<Dialect>,
    known: &[Derived],
    body: &str,
) -> Vec<ColumnDef> {
    let Some(select) = keyword_at_top(body, "SELECT") else {
        return Vec::new();
    };
    let list_start = select + "SELECT".len();
    let rest = &body[list_start..];
    let list_end = [
        "FROM", "WHERE", "GROUP", "HAVING", "ORDER", "LIMIT", "UNION", "EXCEPT",
    ]
    .iter()
    .filter_map(|keyword| keyword_at_top(rest, keyword))
    .min()
    .unwrap_or(rest.len());
    let read: Scope = referenced_tables(catalog, known, body);
    let mut columns: Vec<ColumnDef> = Vec::new();
    let mut add = |column: ColumnDef| {
        if !columns.iter().any(|c| c.name == column.name) {
            columns.push(column);
        }
    };
    let mut list = rest[..list_end].trim_start();
    for word in ["DISTINCT", "ALL"] {
        if let Some(after) = strip_word(list, word) {
            list = after;
        }
    }
    for item in split_top(list) {
        match item_name(item.trim(), dialect) {
            Some(Item::Star(qualifier)) => {
                for (table, alias) in &read {
                    let named = qualifier.as_deref().is_none_or(|q| {
                        table.name.eq_ignore_ascii_case(q)
                            || alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(q))
                    });
                    if named {
                        table.columns.iter().cloned().for_each(&mut add);
                    }
                }
            }
            Some(Item::Named { name, source }) => {
                let data_type = source
                    .and_then(|source| {
                        read.iter()
                            .flat_map(|(table, _)| &table.columns)
                            .find(|c| c.name.eq_ignore_ascii_case(&source))
                    })
                    .map_or_default(|c| c.data_type.clone());
                add(column(name, &data_type));
            }
            None => {}
        }
    }
    columns
}

#[derive(Debug, PartialEq, Eq)]
enum Item {
    Star(Option<String>),
    /// A column `name`, read from the column `source` when it is one.
    Named {
        name: String,
        source: Option<String>,
    },
}

fn item_name(item: &str, dialect: Option<Dialect>) -> Option<Item> {
    if item == "*" {
        return Some(Item::Star(None));
    }
    if let Some(qualifier) = item.strip_suffix(".*") {
        return Some(Item::Star(Some(last_segment(qualifier))));
    }
    if is_name_path(item) {
        let name = last_segment(item);
        return Some(Item::Named {
            source: Some(name.clone()),
            name,
        });
    }
    if let Some(alias) = trailing_alias(item) {
        return Some(alias);
    }
    // Unnamed: as the engine names it.
    match dialect {
        Some(Dialect::Postgres) => {
            let function = item.split_once('(')?.0.trim();
            (is_name_path(function) && item.ends_with(')')).then(|| Item::Named {
                name: last_segment(function).to_lowercase(),
                source: None,
            })
        }
        // These name it by its text.
        Some(Dialect::Sqlite | Dialect::Mysql | Dialect::Clickhouse | Dialect::Sqlserver) => {
            Some(Item::Named {
                name: item.to_owned(),
                source: None,
            })
        }
        // DuckDB names it its own way (`count_star()`), Trino by place (`_col0`): no guess.
        Some(Dialect::Duckdb | Dialect::Trino) | None => None,
    }
}

fn trailing_alias(item: &str) -> Option<Item> {
    let (head, last) = split_last_name(item)?;
    let trimmed = head.trim_end();
    if let Some(expr) = strip_word_end(trimmed, "AS") {
        let expr = expr.trim();
        return Some(Item::Named {
            name: last,
            source: is_name_path(expr).then(|| last_segment(expr)),
        });
    }
    let spaced = head.len() != trimmed.len();
    let ends_expression = trimmed
        .chars()
        .last()
        .is_some_and(|c| is_word_char(c) || matches!(c, ')' | '"' | '\''));
    (spaced && ends_expression && !vocab::is_any_keyword(&last)).then(|| Item::Named {
        source: is_name_path(trimmed).then(|| last_segment(trimmed)),
        name: last,
    })
}

fn split_last_name(item: &str) -> Option<(&str, String)> {
    if let Some(inner) = item.strip_suffix('"') {
        let open = inner.rfind('"')?;
        return Some((&item[..open], inner[open + 1..].to_owned()));
    }
    let start = super::word_start(item);
    (start < item.len()).then(|| (&item[..start], item[start..].to_owned()))
}

fn is_name_path(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|part| {
            let part = part.trim();
            (part.len() >= 2 && part.starts_with('"') && part.ends_with('"'))
                || (!part.is_empty()
                    && part.chars().all(is_word_char)
                    && !part.starts_with(|c: char| c.is_ascii_digit())
                    && !vocab::is_any_keyword(part))
        })
}

fn last_segment(path: &str) -> String {
    unquote(path.rsplit('.').next().unwrap_or(path).trim())
}

fn column(name: String, data_type: &str) -> ColumnDef {
    ColumnDef {
        name,
        data_type: data_type.to_owned(),
        nullable: true,
        primary_key: false,
    }
}

fn derived_table(name: String, columns: Vec<ColumnDef>) -> TableDef {
    TableDef {
        name,
        kind: TableKind::View,
        columns,
        publish: None,
        caution: None,
    }
}

fn alias_after(text: &str, from: usize) -> Option<String> {
    let mut words = Tokens::new(text, from);
    let mut word = words.next()?;
    if word.eq_ignore_ascii_case("AS") {
        word = words.next()?;
    }
    let named =
        word.starts_with('"') || (word.chars().all(is_word_char) && !vocab::is_any_keyword(word));
    named.then(|| unquote(word))
}

fn opens(text: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut quote = None;
    for (ix, ch) in text.char_indices() {
        match (quote, ch) {
            (Some(open), _) if ch == open => quote = None,
            (None, '\'' | '"') => quote = Some(ch),
            (None, '(') => found.push(ix),
            _ => {}
        }
    }
    found
}

/// The end of `text` when the `(` at `open` isn't closed yet (being typed).
fn closing(text: &str, open: usize) -> usize {
    let mut depth = 0usize;
    let mut quote = None;
    for (ix, ch) in text.get(open..).unwrap_or_default().char_indices() {
        match (quote, ch) {
            (Some(q), _) if ch == q => quote = None,
            (None, '\'' | '"') => quote = Some(ch),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return open + ix;
                }
            }
            _ => {}
        }
    }
    text.len()
}

fn split_top(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut quote, mut start) = (0usize, None, 0);
    for (ix, ch) in text.char_indices() {
        match (quote, ch) {
            (Some(q), _) if ch == q => quote = None,
            (None, '\'' | '"') => quote = Some(ch),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => {
                parts.push(&text[start..ix]);
                start = ix + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

fn keyword_at_top(text: &str, keyword: &str) -> Option<usize> {
    let mut words = Tokens::new(text, 0);
    let mut depth = 0usize;
    while let Some(word) = words.next() {
        match word {
            "(" => depth += 1,
            ")" => depth = depth.saturating_sub(1),
            _ if depth == 0 && word.eq_ignore_ascii_case(keyword) => {
                return Some(words.at - word.len());
            }
            _ => {}
        }
    }
    None
}

fn strip_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let head = text.get(..word.len())?;
    let rest = &text[word.len()..];
    (head.eq_ignore_ascii_case(word) && !rest.starts_with(is_word_char)).then_some(rest)
}

fn strip_word_end<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let cut = text.len().checked_sub(word.len())?;
    let tail = text.get(cut..)?;
    let head = &text[..cut];
    (tail.eq_ignore_ascii_case(word) && !head.ends_with(is_word_char)).then_some(head)
}

/// The next token from a byte offset: a quoted name or string, a run of word chars, or one other char.
fn token(text: &str, from: usize) -> Option<(usize, usize)> {
    let rest = text.get(from..)?;
    let skipped = rest.len() - rest.trim_start().len();
    let start = from + skipped;
    let mut chars = text[start..].char_indices();
    let (_, first) = chars.next()?;
    let end = match first {
        '"' | '\'' => text[start + 1..]
            .find(first)
            .map_or(text.len(), |ix| start + 1 + ix + 1),
        c if is_word_char(c) => text[start..]
            .find(|c: char| !is_word_char(c))
            .map_or(text.len(), |ix| start + ix),
        c => start + c.len_utf8(),
    };
    Some((start, end))
}

struct Tokens<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str, at: usize) -> Self {
        Self { text, at }
    }

    fn next(&mut self) -> Option<&'a str> {
        let (start, end) = token(self.text, self.at)?;
        self.at = end;
        Some(&self.text[start..end])
    }

    /// Takes the next token if it is `keyword`.
    fn next_is(&mut self, keyword: &str) -> bool {
        let at = self.at;
        if self.next().is_some_and(|w| w.eq_ignore_ascii_case(keyword)) {
            return true;
        }
        self.at = at;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Item {
        Item::Named {
            name: name.into(),
            source: None,
        }
    }

    #[test]
    fn select_items_are_named_like_the_engine_names_them() {
        let pg = Some(Dialect::Postgres);
        assert_eq!(item_name("*", pg), Some(Item::Star(None)));
        assert_eq!(item_name("u.*", pg), Some(Item::Star(Some("u".into()))));
        assert_eq!(
            item_name("u.email", pg),
            Some(Item::Named {
                name: "email".into(),
                source: Some("email".into())
            })
        );
        assert_eq!(item_name("count(*) AS n", pg), Some(named("n")));
        assert_eq!(item_name("count(*) n", pg), Some(named("n")));
        assert_eq!(item_name("a + b \"Sum\"", pg), Some(named("Sum")));
        assert_eq!(item_name("count(*)", pg), Some(named("count")));
        assert_eq!(
            item_name("count(*)", Some(Dialect::Sqlite)),
            Some(named("count(*)"))
        );
        assert_eq!(item_name("a + b", pg), None, "an operand is no alias");
        assert_eq!(item_name("CASE WHEN a THEN 1 END", pg), None);
        assert_eq!(item_name("1", pg), None);
    }

    #[test]
    fn scanning_survives_quotes_unclosed_parentheses_and_unicode() {
        assert_eq!(split_top("a, f(b, c), 'x,y'"), ["a", " f(b, c)", " 'x,y'"]);
        assert_eq!(closing("(a (b) ')' c", 0), 12, "unclosed: the end");
        assert_eq!(keyword_at_top("x (SELECT 1) FROM t", "FROM"), Some(13));
        assert_eq!(keyword_at_top("é FROM", "FROM"), Some(3));
        assert_eq!(token("  \"a b\" c", 0), Some((2, 7)));
        assert_eq!(token("", 0), None);
    }
}
