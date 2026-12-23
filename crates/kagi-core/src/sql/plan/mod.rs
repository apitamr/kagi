//! Query plans: the `EXPLAIN` each engine answers with a plan, read into one tree of steps.

mod clickhouse;
mod cockroach;
mod cratedb;
mod doris;
mod duckdb;
mod mysql;
mod postgres;
mod singlestore;
mod sqlite;
mod sqlserver;
mod trino;

use crate::sql::sql_scan::{first_unquoted, is_blank};
use crate::{Dialect, Error, Result, ResultSet, Value};

pub use sqlserver::{SHOWPLAN_OFF, SHOWPLAN_ON, showplan_statement};

/// One step of a plan: what the database does there and what it expects that to cost.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanStep {
    /// What the step does: "Seq Scan on users", "Full scan on orders".
    pub label: String,
    /// Its conditions, keys and the like, when it has any.
    pub detail: Option<String>,
    /// The engine's estimated cost, in its own units.
    pub cost: Option<f64>,
    /// The rows it is expected to give.
    pub rows: Option<u64>,
    /// How long it took, in milliseconds (a plan that ran the query).
    pub time: Option<f64>,
    /// The steps that feed it.
    pub children: Vec<PlanStep>,
}

/// The server behind a dialect: the dialect's own, or one speaking it with ways of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Planner {
    /// The dialect's own `EXPLAIN`.
    Dialect(Dialect),
    /// `CockroachDB`'s, over PostgreSQL's protocol.
    Cockroach,
    /// `CrateDB`'s, over PostgreSQL's protocol: no transactions, fewer `ALTER TABLE`s.
    Crate,
    /// `SingleStore`'s, over MySQL's protocol.
    Singlestore,
    /// Apache Doris's, over MySQL's protocol: its own plans and fewer `ALTER TABLE`s.
    Doris,
}

impl Planner {
    /// How a server of database type `name` explains, where that isn't its dialect's way.
    #[must_use]
    pub fn of_type(name: &str) -> Option<Self> {
        match name {
            crate::COCKROACH => Some(Self::Cockroach),
            crate::CRATEDB => Some(Self::Crate),
            crate::SINGLESTORE => Some(Self::Singlestore),
            crate::DORIS => Some(Self::Doris),
            _ => None,
        }
    }

    /// Whether it has transactions: `CrateDB` takes `BEGIN` and does nothing with it.
    #[must_use]
    pub fn has_transactions(self) -> bool {
        self != Self::Crate
    }

    /**
     * Whether manual commit mode can hold changes for Commit: not without transactions, nor on
     * Doris, which keeps statements in one only after `BEGIN`, not MySQL's `START TRANSACTION`.
     */
    #[must_use]
    pub fn takes_manual_commit(self) -> bool {
        self.has_transactions() && self != Self::Doris
    }

    /// Whether a connection on `engine`, of database type `type_name`, can hold changes for Commit.
    #[must_use]
    pub fn manual_commit_on(engine: crate::Engine, type_name: Option<&str>) -> bool {
        engine.has_transactions()
            && type_name
                .and_then(Self::of_type)
                .is_none_or(Self::takes_manual_commit)
    }

    /// The dialect it speaks.
    #[must_use]
    pub const fn dialect(self) -> Dialect {
        match self {
            Self::Dialect(dialect) => dialect,
            Self::Cockroach | Self::Crate => Dialect::Postgres,
            Self::Singlestore | Self::Doris => Dialect::Mysql,
        }
    }
}

impl From<Dialect> for Planner {
    fn from(dialect: Dialect) -> Self {
        Self::Dialect(dialect)
    }
}

/**
 * The statement that asks for `statement`'s plan without running it (SQL Server: a setting too).
 *
 * # Errors
 * [`Error::Query`] for more than one statement: those after the first would run, not be explained.
 */
pub fn explain_sql(planner: impl Into<Planner>, statement: &str) -> Result<String> {
    let statement = one_statement(statement)?;
    let dialect = match planner.into() {
        Planner::Dialect(dialect) => dialect,
        Planner::Cockroach | Planner::Crate => return Ok(format!("EXPLAIN {statement}")),
        Planner::Singlestore => return Ok(format!("EXPLAIN JSON {statement}")),
        Planner::Doris => return Ok(format!("EXPLAIN SHAPE PLAN {statement}")),
    };
    Ok(match dialect {
        Dialect::Postgres | Dialect::Duckdb => format!("EXPLAIN (FORMAT JSON) {statement}"),
        Dialect::Mysql => format!("EXPLAIN FORMAT=JSON {statement}"),
        Dialect::Sqlite => format!("EXPLAIN QUERY PLAN {statement}"),
        Dialect::Clickhouse => {
            format!("EXPLAIN json = 1, description = 1, indexes = 1 {statement}")
        }
        Dialect::Sqlserver => sqlserver::explain(statement),
        Dialect::Trino => format!("EXPLAIN (TYPE LOGICAL, FORMAT JSON) {statement}"),
    })
}

fn one_statement(text: &str) -> Result<&str> {
    let (statement, rest) = match first_unquoted(text, ';') {
        Some(at) => (&text[..at], &text[at + 1..]),
        None => (text, ""),
    };
    if !is_blank(rest) {
        return Err(Error::Query("Explain one statement at a time".into()));
    }
    Ok(statement.trim())
}

/**
 * The plan in `result`, the answer to [`explain_sql`]: its top steps.
 *
 * # Errors
 * [`Error::Query`] when the answer isn't a plan this reads.
 */
pub fn read_plan(planner: impl Into<Planner>, result: &ResultSet) -> Result<Vec<PlanStep>> {
    let dialect = match planner.into() {
        Planner::Dialect(dialect) => dialect,
        Planner::Cockroach => return non_empty(cockroach::read(result)),
        Planner::Crate => return non_empty(cratedb::read(result)),
        Planner::Singlestore => return non_empty(singlestore::read(&json(result)?)),
        Planner::Doris => return non_empty(doris::read(result)),
    };
    let steps = match dialect {
        Dialect::Postgres => postgres::read(&json(result)?),
        Dialect::Duckdb => duckdb::read(&json(result)?),
        Dialect::Mysql => mysql::read(&json(result)?),
        Dialect::Sqlite => sqlite::read(result),
        Dialect::Clickhouse => clickhouse::read(&clickhouse::json(result)?),
        Dialect::Sqlserver => sqlserver::read(result),
        Dialect::Trino => trino::read(&json(result)?),
    };
    non_empty(steps)
}

fn non_empty(steps: Vec<PlanStep>) -> Result<Vec<PlanStep>> {
    if steps.is_empty() {
        return Err(unreadable());
    }
    Ok(steps)
}

fn unreadable() -> Error {
    Error::Query("The database's answer isn't a plan this can show".into())
}

/// The first row whose last text cell (DuckDB puts a label before it) reads as JSON.
fn json(result: &ResultSet) -> Result<serde_json::Value> {
    result
        .rows
        .iter()
        .find_map(|row| {
            let text = row.iter().rev().find_map(|value| match value {
                Value::Text(text) => Some(text.as_str()),
                _ => None,
            })?;
            serde_json::from_str(text).ok()
        })
        .ok_or_else(unreadable)
}

/// A JSON number, or a number written as text (MySQL's costs).
fn number(value: Option<&serde_json::Value>) -> Option<f64> {
    match value? {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .filter(|n: &f64| n.is_finite())
}

/// A JSON count, or one written as text (DuckDB's cardinality).
fn count(value: Option<&serde_json::Value>) -> Option<u64> {
    match value? {
        serde_json::Value::Number(n) => n.as_u64().or_else(|| {
            // An estimate may come as a float.
            n.as_f64()
                .filter(|n| n.is_finite() && *n >= 0.0)
                .map(|n| n.round() as u64)
        }),
        serde_json::Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(items) => items.iter().map(text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_default(|first| first.to_uppercase().chain(chars).collect())
}

fn detail(parts: Vec<String>) -> Option<String> {
    let parts: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join(" \u{b7} "))
}

/// The name before the first `open`, what its matching `close` holds, and what follows it.
fn bracketed(line: &str, open: char, close: char) -> Option<(&str, &str, &str)> {
    let start = line.find(open)?;
    let mut depth = 0usize;
    for (at, c) in line[start..].char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                let end = start + at;
                return Some((
                    line[..start].trim(),
                    &line[start + open.len_utf8()..end],
                    line[end + close.len_utf8()..].trim(),
                ));
            }
        }
    }
    None
}

/// `text` split at each `separator` outside parentheses and brackets, trimmed, empty parts dropped.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    for (at, c) in text.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            c if c == separator && depth == 0 => {
                parts.push(text[start..at].trim());
                start = at + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts.retain(|part| !part.is_empty());
    parts
}

/// Closes a text tree's open steps at `column` or right of it, each into its parent or `top`.
fn close_to(open: &mut Vec<(usize, PlanStep)>, top: &mut Vec<PlanStep>, column: usize) {
    while open.last().is_some_and(|(at, _)| *at >= column) {
        let Some((_, step)) = open.pop() else {
            break;
        };
        match open.last_mut() {
            Some((_, parent)) => parent.children.push(step),
            None => top.push(step),
        }
    }
}

#[cfg(test)]
mod tests;
