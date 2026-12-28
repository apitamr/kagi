/*!
 * SQL autocomplete from the schema: what to offer at the cursor.
 *
 * The analysis is lexical, not a parse, so it works on half-typed statements. Where a table goes only
 * tables are offered; elsewhere the columns in scope come first, then functions, tables and keywords.
 */

mod derived;
mod elastic;
mod join;
mod json;
mod lines;
mod mongo;
mod offer;
mod vocab;

use std::collections::HashSet;

use derived::{Derived, Origin};
pub use elastic::complete_elastic;
pub use join::{JoinGraph, SchemaKey};
pub(crate) use lines::line_commands;
pub use lines::{LineGrammar, complete_line};
pub use mongo::complete_mongo;

use crate::{Catalog, Dialect, TableDef, TableKind, quote_identifier};

/// What a completion stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    /// A SQL keyword.
    Keyword,
    /// A schema or attached database.
    Namespace,
    /// A table.
    Table,
    /// A view.
    View,
    /// A column.
    Column,
    /// A function.
    Function,
    /// A whole join along a foreign key: the table, its alias and `ON`.
    Join,
}

/// What a query tab's text is written in, as its completions read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryGrammar {
    /// SQL in its dialect (both engines' words where `None`).
    Sql(Option<Dialect>),
    /// MongoDB's commands as JSON objects.
    MongoCommands,
    /// Elasticsearch's requests: a method and path, then a JSON body.
    ElasticRequests,
    /// Commands a line each (Redis, the brokers).
    Lines(LineGrammar),
}

impl crate::Engine {
    /// What this engine's query tab is written in.
    #[must_use]
    pub fn query_grammar(self) -> QueryGrammar {
        match self {
            Self::Mongo => QueryGrammar::MongoCommands,
            Self::Elastic => QueryGrammar::ElasticRequests,
            Self::Redis => QueryGrammar::Lines(LineGrammar::Redis),
            Self::Kafka => QueryGrammar::Lines(LineGrammar::Kafka),
            Self::Rabbitmq => QueryGrammar::Lines(LineGrammar::Rabbitmq),
            Self::Mqtt => QueryGrammar::Lines(LineGrammar::Mqtt),
            Self::Nats => QueryGrammar::Lines(LineGrammar::Nats),
            Self::Sqlite
            | Self::Turso
            | Self::Postgres
            | Self::Mysql
            | Self::Mariadb
            | Self::Duckdb
            | Self::Clickhouse
            | Self::Trino
            | Self::Sqlserver
            | Self::S3 => QueryGrammar::Sql(Dialect::of(self)),
        }
    }
}

/// Completions at byte `cursor` of a query tab's `text` written in `grammar`.
#[must_use]
pub fn complete(
    catalog: &Catalog,
    joins: &JoinGraph,
    grammar: QueryGrammar,
    text: &str,
    cursor: usize,
) -> Completions {
    let cursor = text.floor_char_boundary(cursor.min(text.len()));
    let before = &text[..cursor];
    match grammar {
        // A command is the whole text: JSON has no statements to split.
        QueryGrammar::MongoCommands => complete_mongo(catalog, before),
        QueryGrammar::ElasticRequests => complete_elastic(catalog, before),
        QueryGrammar::Lines(lines) => complete_line(catalog, lines, before),
        QueryGrammar::Sql(dialect) => {
            let range = statement_around(text, cursor);
            let items = match (text.get(range.start..cursor), text.get(range)) {
                (Some(before), Some(statement)) => {
                    complete_with_joins(catalog, joins, dialect, before, statement)
                }
                _ => Vec::new(),
            };
            Completions { items, from: None }
        }
    }
}

/// What a completer offers at the cursor, and where the text it replaces starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Completions {
    /// What is offered.
    pub items: Vec<Completion>,
    /// Where the text an accepted item replaces starts, in bytes; `None`: the word at the cursor, as the editor finds it.
    pub from: Option<usize>,
}

impl Completions {
    /// `items` replacing `typing`, the text that ends `before`.
    pub(crate) fn replacing(items: Vec<Completion>, before: &str, typing: &str) -> Self {
        Self {
            items,
            from: Some(before.len().saturating_sub(typing.len())),
        }
    }
}

/// One thing the editor can offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    /// Shown in the menu.
    pub label: String,
    /// Shown dimmed after the label: a column's table and type.
    pub detail: Option<String>,
    /// What it is.
    pub kind: CompletionKind,
    /// Inserted instead of the label, when it differs (quoted names).
    pub insert_text: Option<String>,
}

const TABLE_INTRODUCERS: &[&str] = &["FROM", "JOIN", "UPDATE", "INTO"];

/// The tables a statement reads, each with its alias.
type Scope = Vec<(TableDef, Option<String>)>;

#[cfg(test)]
fn complete_sql(
    catalog: &Catalog,
    dialect: Option<Dialect>,
    before: &str,
    statement: &str,
) -> Vec<Completion> {
    complete_with_joins(catalog, &JoinGraph::default(), dialect, before, statement)
}

/**
 * Completions for `before`, the statement up to the cursor; tables named after it in `statement` count
 * too (`SELECT | FROM users`). `None` for `dialect` offers every engine's words.
 */
#[must_use]
pub fn complete_with_joins(
    catalog: &Catalog,
    joins: &JoinGraph,
    dialect: Option<Dialect>,
    before: &str,
    statement: &str,
) -> Vec<Completion> {
    let mut offer = offers(catalog, joins, dialect, before, statement);
    // Names that need quotes get the dialect's (MySQL's backticks).
    if let Some(dialect) = dialect {
        for completion in &mut offer {
            let named = !matches!(
                completion.kind,
                CompletionKind::Keyword | CompletionKind::Function
            );
            if named && completion.insert_text.is_some() {
                completion.insert_text = Some(dialect.quote(&completion.label));
            }
        }
    }
    offer
}

/// What [`complete`] offers, names quoted the standard way.
fn offers(
    catalog: &Catalog,
    joins: &JoinGraph,
    dialect: Option<Dialect>,
    before: &str,
    statement: &str,
) -> Vec<Completion> {
    let typed_start = word_start(before);
    let ahead = &before[..typed_start];
    let derived = derived::tables(catalog, dialect, statement);
    let mut scope = referenced_tables(catalog, &derived, statement);
    for made in derived.iter().filter(|d| d.origin == Origin::Subquery) {
        scope.push((made.table.clone(), None));
    }

    if let Some(qualifier) = ahead.strip_suffix('.').map(last_name) {
        return qualified(catalog, &scope, &qualifier);
    }

    let mut offer: Vec<Completion> = Vec::new();
    let tables_only = wants_table(ahead);
    if takes_on(&words(ahead)) {
        let named_before = referenced_tables(catalog, &derived, ahead);
        offer.extend(join::joins(catalog, joins, dialect, &named_before, &scope));
    }
    if !tables_only {
        for (table, _) in &scope {
            for column in &table.columns {
                if !offer.iter().any(|c| c.label == column.name) {
                    offer.push(column_completion(table, column));
                }
            }
        }
        offer.extend(vocab::functions(dialect).map(|function| {
            Completion {
                label: function.name.to_owned(),
                detail: (!function.args.is_empty()).then(|| function.args.to_owned()),
                kind: CompletionKind::Function,
                insert_text: function
                    .args
                    .starts_with('(')
                    .then(|| format!("{}(", function.name)),
            }
        }));
        // The server's own list fills in what Kagi's doesn't know.
        let known: HashSet<String> = vocab::functions(dialect)
            .map(|f| f.name.to_ascii_lowercase())
            .collect();
        offer.extend(
            catalog
                .functions
                .iter()
                .filter(|f| !known.contains(&f.name.to_ascii_lowercase()))
                .map(|function| Completion {
                    label: function.name.clone(),
                    detail: Some(function.args.clone()),
                    kind: CompletionKind::Function,
                    insert_text: Some(format!("{}(", function.name)),
                }),
        );
    }
    for made in derived.iter().filter(|d| d.origin == Origin::Cte) {
        offer.push(Completion {
            detail: Some("with".into()),
            ..table_completion(&made.table, None)
        });
    }
    let nested = catalog.namespaces.len() > 1;
    for namespace in &catalog.namespaces {
        for table in &namespace.tables {
            offer.push(table_completion(
                table,
                nested.then_some(namespace.name.as_str()),
            ));
        }
    }
    if nested {
        offer.extend(catalog.namespaces.iter().map(|ns| Completion {
            label: ns.name.clone(),
            detail: None,
            kind: CompletionKind::Namespace,
            insert_text: needs_quotes(&ns.name).then(|| quote_identifier(&ns.name)),
        }));
    }
    if !tables_only {
        offer.extend(vocab::keywords(dialect).map(|keyword| Completion {
            label: keyword.to_owned(),
            detail: None,
            kind: CompletionKind::Keyword,
            insert_text: None,
        }));
    }
    offer
}

/// Whether `text` has the word `JOIN` in it (any case, not inside a longer name such as `joined_at`).
#[must_use]
pub fn mentions_join(text: &str) -> bool {
    let bytes = text.as_bytes();
    let part_of_name = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    bytes.windows(4).enumerate().any(|(at, word)| {
        word.eq_ignore_ascii_case(b"join")
            && !at
                .checked_sub(1)
                .and_then(|i| bytes.get(i))
                .is_some_and(|&b| part_of_name(b))
            && !bytes.get(at + 4).is_some_and(|&b| part_of_name(b))
    })
}

/// Whether `words` end with a `JOIN` that takes `ON`: not a `CROSS` or `NATURAL` one.
fn takes_on(words: &[String]) -> bool {
    let mut back = words.iter().rev();
    back.next().is_some_and(|w| w.eq_ignore_ascii_case("JOIN"))
        && !back
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case("CROSS") || w.eq_ignore_ascii_case("NATURAL"))
}

/// Right after `FROM`, `JOIN`, `UPDATE`, `INTO` or `TABLE`, or after a comma in a `FROM`.
fn wants_table(ahead: &str) -> bool {
    let words = words(ahead);
    let Some(last) = words.last() else {
        return false;
    };
    let introduces = |word: &str| {
        ["FROM", "JOIN", "UPDATE", "INTO", "TABLE"]
            .iter()
            .any(|k| word.eq_ignore_ascii_case(k))
    };
    if introduces(last) {
        return true;
    }
    if last != "," {
        return false;
    }
    // The clause the comma is in: the last clause keyword before it.
    words
        .iter()
        .rev()
        .find(|w| {
            [
                "SELECT",
                "FROM",
                "WHERE",
                "ON",
                "GROUP",
                "ORDER",
                "SET",
                "VALUES",
                "HAVING",
                "BY",
                "RETURNING",
            ]
            .iter()
            .any(|k| w.eq_ignore_ascii_case(k))
        })
        .is_some_and(|w| w.eq_ignore_ascii_case("FROM"))
}

/// After `qualifier.`: a table's or alias's columns, or a namespace's tables.
fn qualified(catalog: &Catalog, scope: &Scope, qualifier: &str) -> Vec<Completion> {
    let in_scope = scope
        .iter()
        .find(|(_, alias)| {
            alias
                .as_deref()
                .is_some_and(|alias| alias.eq_ignore_ascii_case(qualifier))
        })
        .or_else(|| {
            scope
                .iter()
                .find(|(table, _)| table.name.eq_ignore_ascii_case(qualifier))
        })
        .map(|(table, _)| table);
    let table = in_scope.or_else(|| {
        catalog
            .namespaces
            .iter()
            .flat_map(|ns| &ns.tables)
            .find(|table| table.name.eq_ignore_ascii_case(qualifier))
    });
    if let Some(table) = table {
        return table
            .columns
            .iter()
            .map(|column| column_completion(table, column))
            .collect();
    }
    catalog
        .namespaces
        .iter()
        .find(|ns| ns.name.eq_ignore_ascii_case(qualifier))
        .map_or_default(|ns| {
            ns.tables
                .iter()
                .map(|table| table_completion(table, None))
                .collect()
        })
}

/// The tables named after `FROM`/`JOIN`/`UPDATE`/`INTO`, each with its alias: the statement's CTEs (`known`) by name, else the catalog's.
fn referenced_tables(catalog: &Catalog, known: &[Derived], statement: &str) -> Scope {
    let words = words(statement);
    let mut found: Scope = Vec::new();
    for (ix, word) in words.iter().enumerate() {
        if !TABLE_INTRODUCERS
            .iter()
            .any(|k| word.eq_ignore_ascii_case(k))
        {
            continue;
        }
        // `FROM a x, b AS y, c`: a table, an optional alias, then a comma for another.
        let mut at = ix + 1;
        while let Some(name) = words.get(at) {
            let mut next = at + 1;
            if words
                .get(next)
                .is_some_and(|w| w.eq_ignore_ascii_case("AS"))
            {
                next += 1;
            }
            let alias = words
                .get(next)
                .filter(|w| !vocab::is_any_keyword(w) && !matches!(w.as_str(), "(" | ")" | ","))
                .map(|w| unquote(w));
            if alias.is_some() {
                next += 1;
            }
            let cte = known
                .iter()
                .filter(|d| d.origin == Origin::Cte)
                .map(|d| &d.table)
                .find(|t| t.name.eq_ignore_ascii_case(&unquote(name)));
            if let Some(table) = cte.or_else(|| find_table(catalog, name)) {
                // The same table twice with different aliases is a self-join: keep both.
                let seen = found
                    .iter()
                    .any(|(t, a)| t.name == table.name && *a == alias);
                if !seen {
                    found.push((table.clone(), alias));
                }
            }
            if words.get(next).is_some_and(|w| w == ",") {
                at = next + 1;
            } else {
                break;
            }
        }
    }
    found
}

fn find_table<'a>(catalog: &'a Catalog, name: &str) -> Option<&'a TableDef> {
    let (namespace, table) = split_qualified(name);
    catalog
        .namespaces
        .iter()
        .filter(|ns| {
            namespace
                .as_ref()
                .is_none_or(|n| ns.name.eq_ignore_ascii_case(n))
        })
        .flat_map(|ns| &ns.tables)
        .find(|t| t.name.eq_ignore_ascii_case(&table))
}

fn split_qualified(name: &str) -> (Option<String>, String) {
    match name.rsplit_once('.') {
        Some((ns, table)) if !ns.is_empty() => (Some(unquote(ns)), unquote(table)),
        _ => (None, unquote(name)),
    }
}

fn last_name(text: &str) -> String {
    let text = text.trim_end();
    if let Some(inner) = text.strip_suffix('"')
        && let Some(open) = inner.rfind('"')
    {
        return inner[open + 1..].to_owned();
    }
    let start = word_start(text);
    text[start..].to_owned()
}

/// The statement as words: names (dots and quotes kept together) and single punctuation chars.
fn words(statement: &str) -> Vec<String> {
    /*
     * An unclosed quote (a name being typed) must not swallow the rest of
     * the statement: its quote counts as a separator instead.
     */
    let unmatched = (statement.matches('"').count() % 2 == 1)
        .then(|| statement.rfind('"'))
        .flatten();
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for (ix, ch) in statement.char_indices() {
        if ch == '"' && Some(ix) != unmatched {
            quoted = !quoted;
            current.push(ch);
        } else if quoted || is_word_char(ch) || ch == '.' {
            current.push(ch);
        } else {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            if matches!(ch, '(' | ')' | ',') {
                out.push(ch.to_string());
            }
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/**
 * The byte range of the statement around `cursor` in `text`. A statement ends at a `;` or a blank line,
 * as the editor runs them; semicolons inside quotes and blank lines inside brackets don't split.
 */
#[must_use]
pub fn statement_around(text: &str, cursor: usize) -> std::ops::Range<usize> {
    let cursor = cursor.min(text.len());
    let mut start = 0;
    let mut quote: Option<char> = None;
    let mut depth = 0usize;
    let mut seen_text = false;
    for (ix, ch) in text.char_indices() {
        // Where a break at `ix` ends the statement, and the next starts.
        let split = match (quote, ch) {
            (Some(open), _) if ch == open => {
                quote = None;
                None
            }
            (None, '\'' | '"') => {
                quote = Some(ch);
                None
            }
            (None, '(' | '[' | '{') => {
                depth += 1;
                None
            }
            (None, ')' | ']' | '}') => {
                depth = depth.saturating_sub(1);
                None
            }
            (None, ';') => Some(ix + 1),
            (None, '\n') if seen_text && depth == 0 && blank_line_after(text, ix) => Some(ix + 1),
            _ => None,
        };
        if !ch.is_whitespace() && ch != ';' {
            seen_text = true;
        }
        if let Some(next) = split {
            if ix < cursor {
                start = next;
                depth = 0;
                seen_text = false;
            } else {
                return start..ix;
            }
        }
    }
    start..text.len()
}

fn blank_line_after(text: &str, at: usize) -> bool {
    text[at + 1..]
        .chars()
        .find(|c| !matches!(c, ' ' | '\t' | '\r'))
        .is_none_or(|c| c == '\n')
}

fn column_completion(table: &TableDef, column: &crate::ColumnDef) -> Completion {
    let detail = if column.data_type.is_empty() {
        table.name.clone()
    } else {
        format!("{} \u{b7} {}", table.name, column.data_type)
    };
    Completion {
        label: column.name.clone(),
        detail: Some(detail),
        kind: CompletionKind::Column,
        insert_text: needs_quotes(&column.name).then(|| quote_identifier(&column.name)),
    }
}

fn table_completion(table: &TableDef, namespace: Option<&str>) -> Completion {
    Completion {
        label: table.name.clone(),
        detail: namespace.map(str::to_owned),
        kind: match table.kind {
            TableKind::Table | TableKind::Collection => CompletionKind::Table,
            TableKind::View => CompletionKind::View,
        },
        insert_text: needs_quotes(&table.name).then(|| quote_identifier(&table.name)),
    }
}

/// Byte offset where the trailing run of word chars in `text` starts.
fn word_start(text: &str) -> usize {
    text.char_indices()
        .rev()
        .find(|(_, c)| !is_word_char(*c))
        .map_or(0, |(ix, c)| ix + c.len_utf8())
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Anything but a plain lowercase identifier that is not a keyword.
fn needs_quotes(name: &str) -> bool {
    let plain = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    !plain || vocab::is_reserved(name)
}

fn unquote(name: &str) -> String {
    name.strip_prefix('"')
        .and_then(|n| n.strip_suffix('"'))
        .map_or_else(|| name.to_owned(), |n| n.replace("\"\"", "\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColumnDef, Namespace};

    fn table(name: &str, columns: &[&str]) -> TableDef {
        TableDef {
            name: name.into(),
            kind: TableKind::Table,
            columns: columns
                .iter()
                .map(|c| ColumnDef {
                    name: (*c).into(),
                    data_type: "TEXT".into(),
                    nullable: true,
                    primary_key: false,
                })
                .collect(),
            publish: None,
            caution: None,
        }
    }

    fn catalog() -> Catalog {
        Catalog {
            namespaces: vec![Namespace {
                name: "main".into(),
                tables: vec![
                    table("users", &["id", "name", "Email"]),
                    table("orders", &["id", "user_id", "total"]),
                ],
                ..Namespace::default()
            }],
            ..Catalog::default()
        }
    }

    fn labels(completions: &[Completion]) -> Vec<&str> {
        completions.iter().map(|c| c.label.as_str()).collect()
    }

    fn at(before: &str, statement: &str) -> Vec<Completion> {
        complete_sql(&catalog(), Some(Dialect::Postgres), before, statement)
    }

    #[test]
    fn join_is_mentioned_only_as_a_word() {
        assert!(mentions_join("select * from a join b"));
        assert!(mentions_join("SELECT * FROM a\nLEFT JOIN"));
        assert!(mentions_join("join"));
        assert!(!mentions_join("SELECT joined_at, rejoin, join2 FROM a"));
        assert!(!mentions_join(""));
        assert!(!mentions_join("jöin"));
    }

    #[test]
    fn the_server_s_functions_fill_in_kagi_s_list() {
        let mut catalog = catalog();
        catalog.functions = vec![
            crate::BuiltinFunction {
                name: "sleep".into(),
                args: "(duration)".into(),
            },
            crate::BuiltinFunction {
                name: "NOW".into(),
                args: "([fsp])".into(),
            },
        ];
        let offered = complete_sql(&catalog, Some(Dialect::Mysql), "SELECT sl", "SELECT sl");
        let sleep = offered
            .iter()
            .find(|c| c.label == "sleep")
            .expect("offered");
        assert_eq!(sleep.kind, CompletionKind::Function);
        assert_eq!(sleep.detail.as_deref(), Some("(duration)"));
        assert_eq!(sleep.insert_text.as_deref(), Some("sleep("));
        let nows = offered
            .iter()
            .filter(|c| c.label.eq_ignore_ascii_case("now"))
            .count();
        assert_eq!(nows, 1, "Kagi's own `now` with its hint, not twice");
    }

    #[test]
    fn after_a_table_name_and_dot_offers_its_columns() {
        assert_eq!(
            labels(&at("SELECT users.", "SELECT users. FROM users")),
            ["id", "name", "Email"]
        );
        assert_eq!(
            labels(&at("SELECT users.na", "SELECT users.na")),
            ["id", "name", "Email"]
        );
    }

    #[test]
    fn aliases_resolve_with_and_without_as() {
        let statement = "SELECT u., o. FROM users u JOIN orders AS o ON o.user_id = u.id";
        assert_eq!(labels(&at("SELECT u.", statement)), ["id", "name", "Email"]);
        assert_eq!(
            labels(&at("SELECT u., o.", statement)),
            ["id", "user_id", "total"]
        );
    }

    #[test]
    fn unknown_qualifiers_offer_nothing() {
        assert_eq!(at("SELECT nope.", "SELECT nope."), []);
    }

    #[test]
    fn unqualified_offers_referenced_columns_then_functions_tables_and_keywords() {
        let offer = at("SELECT ", "SELECT  FROM orders");
        let labels = labels(&offer);
        assert_eq!(&labels[..4], ["id", "user_id", "total", "count"]);
        let users = labels.iter().position(|l| *l == "users").unwrap();
        let select = labels.iter().position(|l| *l == "SELECT").unwrap();
        assert!(
            labels.iter().position(|l| *l == "now").unwrap() < users,
            "functions, then tables"
        );
        assert!(users < select, "tables, then keywords");
        assert_eq!(offer[0].detail.as_deref(), Some("orders \u{b7} TEXT"));
        assert_eq!(offer[0].kind, CompletionKind::Column);
        assert_eq!(offer[3].kind, CompletionKind::Function);
        assert_eq!(offer[3].insert_text.as_deref(), Some("count("));
        assert_eq!(offer[users].kind, CompletionKind::Table);
    }

    #[test]
    fn where_a_table_goes_only_tables_are_offered() {
        for before in [
            "SELECT * FROM ",
            "SELECT * FROM users u JOIN ",
            "SELECT * FROM users, ",
            "INSERT INTO ",
        ] {
            let offer = at(before, before);
            assert!(
                offer.iter().all(|c| matches!(
                    c.kind,
                    CompletionKind::Table | CompletionKind::View | CompletionKind::Namespace
                )),
                "{before}: {:?}",
                labels(&offer)
            );
            assert!(labels(&offer).contains(&"orders"));
        }
        let offer = at("SELECT a, ", "SELECT a,  FROM users");
        assert!(
            labels(&offer).contains(&"name"),
            "a comma in the select list is no FROM"
        );
    }

    #[test]
    fn each_engine_offers_its_own_functions_and_keywords() {
        let pg = labels(&at("SELECT ", "SELECT "))
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let sqlite = labels(&complete_sql(
            &catalog(),
            Some(Dialect::Sqlite),
            "SELECT ",
            "SELECT ",
        ))
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        for own in ["ILIKE", "string_agg", "date_trunc"] {
            assert!(
                pg.iter().any(|l| l == own) && !sqlite.iter().any(|l| l == own),
                "{own}"
            );
        }
        for own in ["PRAGMA", "group_concat", "strftime"] {
            assert!(
                sqlite.iter().any(|l| l == own) && !pg.iter().any(|l| l == own),
                "{own}"
            );
        }
        let both = labels(&complete_sql(&catalog(), None, "SELECT ", "SELECT "))
            .iter()
            .filter(|l| **l == "format")
            .count();
        assert_eq!(both, 1, "a function both have is offered once");
    }

    #[test]
    fn ctes_are_tables_with_the_columns_they_select() {
        let statement = "WITH big AS (SELECT o.id, total AS amount, count(*) FROM orders o), \
                         named(a, b) AS (SELECT 1, 2) SELECT big. FROM big JOIN named n ON 1";
        let before = &statement[..statement.find("big. ").unwrap() + 4];
        assert_eq!(labels(&at(before, statement)), ["id", "amount", "count"]);
        let amount = at(before, statement)
            .into_iter()
            .find(|c| c.label == "amount")
            .unwrap();
        assert_eq!(
            amount.detail.as_deref(),
            Some("big \u{b7} TEXT"),
            "typed by its source"
        );
        assert_eq!(
            labels(&at(
                "WITH big AS (SELECT o.id, total AS amount, count(*) FROM orders o), named(a, b) AS (SELECT 1, 2) SELECT n.",
                statement
            )),
            ["a", "b"]
        );

        let from = "WITH big AS (SELECT * FROM users) SELECT * FROM ";
        let offer = at(from, from);
        assert_eq!(offer[0].label, "big", "the CTE first");
        assert_eq!(offer[0].detail.as_deref(), Some("with"));
        let star = "WITH big AS (SELECT * FROM users) SELECT  FROM big";
        assert_eq!(
            &labels(&at("WITH big AS (SELECT * FROM users) SELECT ", star))[..3],
            ["id", "name", "Email"]
        );
    }

    #[test]
    fn subqueries_in_from_are_known_by_their_alias() {
        let statement = "SELECT s. FROM (SELECT u.name, sum(o.total) AS spent FROM users u JOIN orders o ON o.user_id = u.id GROUP BY u.name) AS s";
        assert_eq!(labels(&at("SELECT s.", statement)), ["name", "spent"]);
        let unqualified = at("SELECT ", "SELECT  FROM (SELECT 1 AS one) x");
        assert_eq!(unqualified[0].label, "one");
        let inner = "SELECT * FROM (SELECT na FROM users) x";
        assert!(
            labels(&at("SELECT * FROM (SELECT na", inner)).contains(&"name"),
            "inside, the inner tables"
        );
    }

    #[test]
    fn columns_shared_by_several_tables_are_offered_once() {
        let offer = at("SELECT ", "SELECT  FROM users JOIN orders ON 1");
        assert_eq!(labels(&offer).iter().filter(|l| **l == "id").count(), 1);
    }

    #[test]
    fn names_that_need_quotes_insert_quoted() {
        let offer = at("SELECT users.", "SELECT users.");
        let email = offer.iter().find(|c| c.label == "Email").unwrap();
        assert_eq!(email.insert_text.as_deref(), Some("\"Email\""));
        let name = offer.iter().find(|c| c.label == "name").unwrap();
        assert_eq!(name.insert_text, None);
    }

    #[test]
    fn quoted_and_qualified_table_names_resolve() {
        let statement = "SELECT x. FROM \"main\".\"users\" x";
        assert_eq!(labels(&at("SELECT x.", statement)), ["id", "name", "Email"]);
        assert_eq!(
            labels(&at("SELECT \"users\".", "SELECT \"users\".")),
            ["id", "name", "Email"]
        );
    }

    #[test]
    fn several_namespaces_offer_namespaces_and_their_tables() {
        let mut catalog = catalog();
        catalog.namespaces.push(Namespace {
            name: "aux".into(),
            tables: vec![table("logs", &["at"])],
            ..Namespace::default()
        });
        let offer = complete_sql(&catalog, None, "SELECT * FROM aux.", "SELECT * FROM aux.");
        assert_eq!(labels(&offer), ["logs"]);
        let offer = complete_sql(&catalog, None, "SELECT ", "SELECT ");
        assert!(
            offer
                .iter()
                .any(|c| c.label == "aux" && c.kind == CompletionKind::Namespace)
        );
        let logs = offer.iter().find(|c| c.label == "logs").unwrap();
        assert_eq!(logs.detail.as_deref(), Some("aux"));
    }

    #[test]
    fn self_joins_keep_both_aliases() {
        let statement = "SELECT b. FROM users a JOIN users b ON a.id = b.id";
        assert_eq!(labels(&at("SELECT b.", statement)), ["id", "name", "Email"]);
        assert_eq!(labels(&at("SELECT a.", statement)), ["id", "name", "Email"]);
    }

    #[test]
    fn comma_joins_count_every_table() {
        let statement = "SELECT o. FROM users u, orders o, users";
        assert_eq!(
            labels(&at("SELECT o.", statement)),
            ["id", "user_id", "total"]
        );
        let unqualified = at("SELECT ", "SELECT  FROM users u, orders o");
        assert!(labels(&unqualified).contains(&"total"));
    }

    #[test]
    fn an_unclosed_quote_does_not_hide_the_tables() {
        let offer = at("SELECT \"Ema", "SELECT \"Ema FROM users");
        assert_eq!(offer[0].label, "id");
        assert!(labels(&offer).contains(&"Email"));
    }

    #[test]
    fn statement_around_splits_on_semicolons_outside_quotes() {
        let text = "SELECT 1; SELECT ';' FROM t ; SELECT \"a;b\" ";
        assert_eq!(&text[statement_around(text, 3)], "SELECT 1");
        assert_eq!(&text[statement_around(text, 14)], " SELECT ';' FROM t ");
        assert_eq!(
            &text[statement_around(text, text.len())],
            " SELECT \"a;b\" "
        );
        assert_eq!(statement_around("", 0), 0..0);
        let text = "SELECT a FROM t\n\nSELECT b FROM u";
        assert_eq!(&text[statement_around(text, 3)], "SELECT a FROM t");
        assert_eq!(
            text[statement_around(text, text.len())].trim(),
            "SELECT b FROM u"
        );
        let nested = "WITH x AS (\n\n SELECT 1)\nSELECT * FROM x";
        assert_eq!(&nested[statement_around(nested, nested.len())], nested);
        assert_eq!(statement_around("abc", 99), 0..3);
    }

    #[test]
    fn empty_and_unicode_input_do_not_panic() {
        assert!(labels(&at("", "")).contains(&"SELECT"));
        assert_ne!(at("WITH (", "WITH ("), []);
        assert_ne!(
            at("SELECT * FROM (SELECT (((", "SELECT * FROM (SELECT ((("),
            []
        );
        assert_ne!(at("WITH é AS (SELECT é", "WITH é AS (SELECT é"), []);
        assert!(labels(&at("SELECT é", "SELECT é")).contains(&"users"));
        assert_eq!(at("SELECT \u{1f600}.", "SELECT \u{1f600}."), []);
    }
}
