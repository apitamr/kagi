/*!
 * Which table a query's rows are, when they can be edited: one plain `SELECT` of one table's own columns.
 * There is no parser here: a few tokens are read, and any shape not recognized is refused.
 */

use crate::sql::sql_scan;
use crate::{Catalog, EditTarget, ResultSet, TableDef, TableKind};

/**
 * The target `result`'s edits go to, when `sql` reads one table of `catalog` plainly and the result carries its primary key.
 *
 * # Errors
 * Why the rows stay read only, worded for the user.
 */
pub fn editable_target(
    catalog: &Catalog,
    sql: &str,
    result: &ResultSet,
) -> Result<EditTarget, &'static str> {
    let source =
        query_source(sql).ok_or("Only a SELECT of one table's own columns can be edited")?;
    let (namespace, table) = resolve(catalog, &source)?;
    EditTarget::for_columns(Some(namespace), table, result)
        .ok_or("The rows can be edited when they include the table's primary key")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Name {
    text: String,
    quoted: bool,
}

impl Name {
    fn matches(&self, actual: &str) -> bool {
        if self.quoted {
            self.text == actual
        } else {
            self.text.eq_ignore_ascii_case(actual)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Source {
    namespace: Option<Name>,
    table: Name,
}

/// Refused when the name is in two schemas: which one the database took isn't known, and guessing could save into the other.
fn resolve<'a>(
    catalog: &'a Catalog,
    source: &Source,
) -> Result<(&'a str, &'a TableDef), &'static str> {
    let mut found = catalog
        .namespaces
        .iter()
        .filter(|ns| {
            source
                .namespace
                .as_ref()
                .is_none_or(|n| n.matches(&ns.name))
        })
        .flat_map(|ns| {
            ns.tables
                .iter()
                .filter(|t| t.kind == TableKind::Table && source.table.matches(&t.name))
                .map(move |t| (ns.name.as_str(), t))
        });
    let first = found
        .next()
        .ok_or("Only a table's rows can be edited, not a view's")?;
    match found.next() {
        None => Ok(first),
        Some(_) => Err("The table is in more than one schema: name its schema to edit its rows"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Quoted(String),
    Value,
    Punct(char),
}

impl Token {
    fn is_keyword(&self, keyword: &str) -> bool {
        matches!(self, Token::Word(word) if word.eq_ignore_ascii_case(keyword))
    }

    fn name(&self) -> Option<Name> {
        match self {
            Token::Word(text) if !is_reserved(text) => Some(Name {
                text: text.clone(),
                quoted: false,
            }),
            Token::Quoted(text) => Some(Name {
                text: text.clone(),
                quoted: true,
            }),
            _ => None,
        }
    }
}

/// Words that end a name's place: a table can't be called these unquoted.
const RESERVED: [&str; 24] = [
    "select",
    "from",
    "where",
    "order",
    "group",
    "having",
    "limit",
    "offset",
    "fetch",
    "for",
    "join",
    "inner",
    "left",
    "right",
    "full",
    "cross",
    "natural",
    "union",
    "intersect",
    "except",
    "window",
    "into",
    "on",
    "using",
];

fn is_reserved(word: &str) -> bool {
    RESERVED.iter().any(|r| r.eq_ignore_ascii_case(word))
}

/// `None` past one statement or at an unclosed quote.
fn tokens(sql: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let mut at = 0;
    let mut ended = false;
    while let Some(c) = sql[at..].chars().next() {
        let rest = &sql[at..];
        let (token, next) = if c.is_whitespace() || rest.starts_with("--") || rest.starts_with("/*")
        {
            (None, sql_scan::skip(sql, at))
        } else if c == ';' {
            ended = true;
            (None, at + 1)
        } else if c == '"' || c == '`' {
            let next = sql_scan::skip(sql, at);
            let closed = next > at + 1 && sql[..next].ends_with(c);
            (
                Some(Token::Quoted(
                    sql.get(at + 1..next - 1).filter(|_| closed)?.to_owned(),
                )),
                next,
            )
        } else if c == '[' {
            let close = rest.find(']')?;
            (
                Some(Token::Quoted(rest[1..close].to_owned())),
                at + close + 1,
            )
        } else if c == '\'' || c == '$' {
            // A string, a dollar quote or a `$1` parameter: a value.
            (Some(Token::Value), sql_scan::skip(sql, at))
        } else if c.is_alphanumeric() || c == '_' {
            let len = rest
                .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
                .unwrap_or(rest.len());
            let word = &rest[..len];
            let token = if word.starts_with(|ch: char| ch.is_ascii_digit()) {
                Token::Value
            } else {
                Token::Word(word.to_owned())
            };
            (Some(token), at + len)
        } else {
            (Some(Token::Punct(c)), at + c.len_utf8())
        };
        if let Some(token) = token {
            if ended {
                return None;
            }
            out.push(token);
        }
        at = next;
    }
    Some(out)
}

fn query_source(sql: &str) -> Option<Source> {
    let tokens = tokens(sql)?;
    let (first, mut rest) = tokens.split_first()?;
    if !first.is_keyword("select") {
        return None;
    }
    // SQL Server's TOP n (or TOP (n)) only limits the rows.
    if rest.first().is_some_and(|t| t.is_keyword("top")) {
        rest = match rest.get(1)? {
            Token::Value => &rest[2..],
            Token::Punct('(') if rest.get(3) == Some(&Token::Punct(')')) => &rest[4..],
            _ => return None,
        };
    }
    let from = rest.iter().position(|t| t.is_keyword("from"))?;
    let columns = &rest[..from];
    rest = &rest[from + 1..];

    let (namespace, table, used) = match rest {
        [schema, Token::Punct('.'), table, ..] => (Some(schema.name()?), table.name()?, 3),
        [table, ..] => (None, table.name()?, 1),
        [] => return None,
    };
    rest = &rest[used..];
    if rest.first().is_some_and(|t| t.is_keyword("as")) {
        rest = &rest[1..];
    }
    let alias = match rest.first().and_then(Token::name) {
        Some(alias) => {
            rest = &rest[1..];
            Some(alias)
        }
        None => None,
    };
    if !plain_columns(columns, &table, alias.as_ref()) || !plain_tail(rest) {
        return None;
    }
    Some(Source { namespace, table })
}

fn plain_columns(columns: &[Token], table: &Name, alias: Option<&Name>) -> bool {
    if columns.is_empty() || columns.first().is_some_and(|t| t.is_keyword("distinct")) {
        return false;
    }
    // The qualifier must be the table's (or its alias): no other table here.
    let ours = |qualifier: &Token| {
        qualifier.name().is_some_and(|q| match alias {
            Some(alias) => alias.text.eq_ignore_ascii_case(&q.text),
            None => table.text.eq_ignore_ascii_case(&q.text),
        })
    };
    columns
        .split(|t| *t == Token::Punct(','))
        .all(|item| match item {
            [Token::Punct('*')] => true,
            [column] => column.name().is_some(),
            [qualifier, Token::Punct('.'), Token::Punct('*')] => ours(qualifier),
            [qualifier, Token::Punct('.'), column] => ours(qualifier) && column.name().is_some(),
            [_, Token::Punct('.'), qualifier, Token::Punct('.'), column] => {
                ours(qualifier) && column.name().is_some()
            }
            _ => false,
        })
}

/// Refuses a join, grouping or set operation outside brackets (a subquery in `WHERE` is fine).
fn plain_tail(tail: &[Token]) -> bool {
    const REFUSED: [&str; 13] = [
        "join",
        "inner",
        "left",
        "right",
        "full",
        "cross",
        "natural",
        "group",
        "having",
        "union",
        "intersect",
        "except",
        "window",
    ];
    match tail.first() {
        None => return true,
        Some(first)
            if !["where", "order", "limit", "offset", "fetch", "for"]
                .iter()
                .any(|k| first.is_keyword(k)) =>
        {
            return false;
        }
        Some(_) => {}
    }
    let mut depth = 0usize;
    for token in tail {
        match token {
            Token::Punct('(') => depth += 1,
            Token::Punct(')') => depth = depth.saturating_sub(1),
            token if depth == 0 && REFUSED.iter().any(|k| token.is_keyword(k)) => return false,
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests;
