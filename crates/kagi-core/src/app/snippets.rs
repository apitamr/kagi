/*!
 * SQL snippets the query editor expands from a trigger; the user's own come before the built-in ones.
 * In a body, `$0` is where the cursor goes and `\$` a dollar sign.
 */

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::app::toml_file;
use crate::{Dialect, Result};

/// A snippet: what expands it, what it's called, and what it inserts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlSnippet {
    /// The word that expands it with Tab (`sel`).
    pub trigger: String,
    /// What it's called in lists ("Select rows").
    pub label: String,
    /// What it inserts; `$0` is where the cursor goes.
    pub body: String,
}

impl SqlSnippet {
    fn new(trigger: &str, label: &str, body: &str) -> Self {
        Self {
            trigger: trigger.to_owned(),
            label: label.to_owned(),
            body: body.to_owned(),
        }
    }

    /// Whether `trigger` expands it, whatever its case.
    #[must_use]
    pub fn takes(&self, trigger: &str) -> bool {
        self.trigger.eq_ignore_ascii_case(trigger)
    }

    /// A body from SQL as typed: trimmed, common indentation off, its own `$` kept as dollar signs, but `$0`.
    #[must_use]
    pub fn body_from(sql: &str) -> String {
        let sql = sql.trim();
        let mut lines = sql.lines();
        let first = lines.next().unwrap_or_default();
        let rest: Vec<&str> = lines.collect();
        let indent = rest
            .iter()
            .filter(|line| !line.trim().is_empty())
            .map(|line| line.len() - line.trim_start().len())
            .min()
            .unwrap_or(0);
        let body = std::iter::once(first)
            .chain(
                rest.iter()
                    .map(|line| line.get(indent..).unwrap_or_else(|| line.trim_start())),
            )
            .collect::<Vec<_>>()
            .join("\n");
        body.replace('$', "\\$").replace("\\$0", "$0")
    }

    /// The body as the user edits it; [`Self::from_form`] reads it back.
    #[must_use]
    pub fn editable_body(&self) -> String {
        self.body.replace("\\$", "$")
    }

    /**
     * A snippet from a form's `trigger`, `label` (empty: the trigger) and `sql`.
     *
     * # Errors
     * Why it won't do: a trigger that isn't one word, or no SQL.
     */
    pub fn from_form(trigger: &str, label: &str, sql: &str) -> Result<Self, String> {
        let trigger = trigger.trim();
        if !valid_trigger(trigger) {
            return Err("A trigger is one word of letters, digits and _, typed then Tab.".into());
        }
        let body = Self::body_from(sql);
        if body.is_empty() {
            return Err("Type the snippet's SQL.".into());
        }
        let label = label.trim();
        Ok(Self::new(
            trigger,
            if label.is_empty() { trigger } else { label },
            &body,
        ))
    }

    /// The body as a completion inserts it: no cursor mark, `\$` a dollar sign.
    #[must_use]
    pub fn plain_body(&self) -> String {
        self.body.replace("$0", "").replace("\\$", "$")
    }
}

/// The built-in snippets of `dialect`.
#[must_use]
pub fn builtin(dialect: Dialect) -> Vec<SqlSnippet> {
    let mut snippets = vec![
        match dialect {
            Dialect::Sqlserver => {
                SqlSnippet::new("sel", "Select rows", "SELECT TOP 100 *\nFROM $0;")
            }
            _ => SqlSnippet::new("sel", "Select rows", "SELECT *\nFROM $0\nLIMIT 100;"),
        },
        SqlSnippet::new("cnt", "Count rows", "SELECT count(*)\nFROM $0;"),
        SqlSnippet::new(
            "grp",
            "Count by a column",
            "SELECT $0, count(*)\nFROM \nGROUP BY 1\nORDER BY 2 DESC;",
        ),
        SqlSnippet::new(
            "join",
            "Join two tables",
            "SELECT *\nFROM $0 a\nJOIN  b ON b. = a.;",
        ),
        SqlSnippet::new(
            "cte",
            "Common table expression",
            "WITH $0 AS (\n  SELECT \n)\nSELECT *\nFROM ;",
        ),
        SqlSnippet::new(
            "win",
            "Number rows in groups",
            "SELECT *,\n  row_number() OVER (PARTITION BY $0 ORDER BY ) AS n\nFROM ;",
        ),
        SqlSnippet::new("ins", "Insert a row", "INSERT INTO $0 ()\nVALUES ();"),
        SqlSnippet::new("upd", "Update rows", "UPDATE $0\nSET \nWHERE ;"),
        SqlSnippet::new("del", "Delete rows", "DELETE FROM $0\nWHERE ;"),
        SqlSnippet::new("ix", "Create an index", "CREATE INDEX $0 ON  ();"),
        SqlSnippet::new("ct", "Create a table", create_table(dialect)),
    ];
    if let Some(upsert) = upsert(dialect) {
        snippets.push(SqlSnippet::new("ups", "Insert or update", upsert));
    }
    if let Some(explain) = explain(dialect) {
        snippets.push(SqlSnippet::new("exp", "Explain a query", explain));
    }
    snippets
}

fn create_table(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => {
            "CREATE TABLE $0 (\n  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,\n  \
             created_at timestamptz NOT NULL DEFAULT now()\n);"
        }
        Dialect::Mysql => {
            "CREATE TABLE $0 (\n  id BIGINT AUTO_INCREMENT PRIMARY KEY,\n  \
             created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP\n);"
        }
        Dialect::Sqlite => {
            "CREATE TABLE $0 (\n  id INTEGER PRIMARY KEY,\n  \
             created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP\n);"
        }
        Dialect::Duckdb => {
            "CREATE TABLE $0 (\n  id BIGINT PRIMARY KEY,\n  \
             created_at TIMESTAMP NOT NULL DEFAULT current_timestamp\n);"
        }
        Dialect::Sqlserver => {
            "CREATE TABLE $0 (\n  id BIGINT IDENTITY PRIMARY KEY,\n  \
             created_at DATETIME2 NOT NULL DEFAULT SYSUTCDATETIME()\n);"
        }
        Dialect::Clickhouse => {
            "CREATE TABLE $0 (\n  id UInt64,\n  created_at DateTime DEFAULT now()\n)\n\
             ENGINE = MergeTree\nORDER BY id;"
        }
        // No keys or defaults: what a table keeps is up to its connector.
        Dialect::Trino => "CREATE TABLE $0 (\n  id bigint,\n  created_at timestamp(3)\n);",
    }
}

fn upsert(dialect: Dialect) -> Option<&'static str> {
    match dialect {
        Dialect::Postgres | Dialect::Sqlite | Dialect::Duckdb => {
            Some("INSERT INTO $0 ()\nVALUES ()\nON CONFLICT () DO UPDATE SET ;")
        }
        Dialect::Mysql => Some("INSERT INTO $0 ()\nVALUES ()\nON DUPLICATE KEY UPDATE ;"),
        Dialect::Sqlserver => Some(
            "MERGE INTO $0 AS t\nUSING (VALUES ()) AS s ()\nON t. = s.\n\
             WHEN MATCHED THEN UPDATE SET \nWHEN NOT MATCHED THEN INSERT () VALUES ();",
        ),
        Dialect::Clickhouse => None,
        Dialect::Trino => Some(
            "MERGE INTO $0 t\nUSING (VALUES ()) AS s ()\nON t. = s.\n\
             WHEN MATCHED THEN UPDATE SET \nWHEN NOT MATCHED THEN INSERT () VALUES ();",
        ),
    }
}

fn explain(dialect: Dialect) -> Option<&'static str> {
    match dialect {
        Dialect::Postgres
        | Dialect::Mysql
        | Dialect::Duckdb
        | Dialect::Clickhouse
        | Dialect::Trino => Some("EXPLAIN $0"),
        Dialect::Sqlite => Some("EXPLAIN QUERY PLAN $0"),
        // Its plans come through SET SHOWPLAN, a batch of its own.
        Dialect::Sqlserver => None,
    }
}

/// The snippets of `dialect`: the user's `own` first, then the built-in ones whose trigger none takes.
#[must_use]
pub fn snippets_for(dialect: Dialect, own: &[SqlSnippet]) -> Vec<SqlSnippet> {
    let mut all = own.to_vec();
    all.extend(
        builtin(dialect)
            .into_iter()
            .filter(|snippet| !own.iter().any(|mine| mine.takes(&snippet.trigger))),
    );
    all
}

/// Whether `trigger` can expand a snippet: a word of letters, digits and `_`.
#[must_use]
pub fn valid_trigger(trigger: &str) -> bool {
    !trigger.is_empty() && trigger.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// The user's snippets in a TOML file; one that can't be read is an error, so it isn't written over.
pub struct SnippetsFile {
    path: PathBuf,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default, rename = "snippet")]
    snippets: Vec<SqlSnippet>,
}

impl SnippetsFile {
    /// The snippets kept at `path`.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /**
     * The snippets; none when the file doesn't exist yet.
     *
     * # Errors
     * [`crate::Error::Storage`] when it exists but can't be read as snippets.
     */
    pub fn load(&self) -> Result<Vec<SqlSnippet>> {
        let stored: Option<Stored> = toml_file::read(&self.path)?;
        Ok(stored.unwrap_or_default().snippets)
    }

    /**
     * Writes `snippets` in place of what's there, whole or not at all.
     *
     * # Errors
     * [`crate::Error::Storage`] when the file can't be written.
     */
    pub fn save(&self, snippets: &[SqlSnippet]) -> Result<()> {
        let stored = Stored {
            snippets: snippets.to_vec(),
        };
        toml_file::write(&self.path, &stored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trigger_of<'a>(snippets: &'a [SqlSnippet], trigger: &str) -> Option<&'a SqlSnippet> {
        snippets.iter().find(|s| s.trigger == trigger)
    }

    #[test]
    fn each_dialect_has_its_own_spellings() {
        let sqlserver = builtin(Dialect::Sqlserver);
        assert!(
            trigger_of(&sqlserver, "sel")
                .unwrap()
                .body
                .contains("TOP 100")
        );
        assert!(trigger_of(&sqlserver, "exp").is_none(), "no plain EXPLAIN");
        let mysql = builtin(Dialect::Mysql);
        assert!(
            trigger_of(&mysql, "ups")
                .unwrap()
                .body
                .contains("ON DUPLICATE KEY")
        );
        assert!(trigger_of(&builtin(Dialect::Clickhouse), "ups").is_none());
        assert!(
            trigger_of(&builtin(Dialect::Clickhouse), "ct")
                .unwrap()
                .body
                .contains("MergeTree")
        );
        for dialect in [
            Dialect::Sqlite,
            Dialect::Postgres,
            Dialect::Duckdb,
            Dialect::Mysql,
            Dialect::Sqlserver,
            Dialect::Clickhouse,
        ] {
            for snippet in builtin(dialect) {
                assert!(valid_trigger(&snippet.trigger), "{}", snippet.trigger);
                assert_eq!(snippet.body.matches("$0").count(), 1, "{}", snippet.trigger);
            }
        }
    }

    #[test]
    fn the_users_come_first_and_replace_a_builtin_of_their_trigger() {
        let mine = vec![
            SqlSnippet::new("sel", "My select", "SELECT id FROM $0;"),
            SqlSnippet::new(
                "orders",
                "Recent orders",
                "SELECT * FROM orders ORDER BY id DESC$0",
            ),
        ];
        let all = snippets_for(Dialect::Postgres, &mine);
        assert_eq!(all[0].label, "My select");
        assert_eq!(all[1].trigger, "orders");
        assert_eq!(all.iter().filter(|s| s.trigger == "sel").count(), 1);
        assert!(
            trigger_of(&all, "cnt").is_some(),
            "the other built-ins stay"
        );
    }

    #[test]
    fn triggers_are_words_and_bodies_read_plain() {
        assert!(valid_trigger("sel_2"));
        assert!(!valid_trigger(""));
        assert!(!valid_trigger("two words"));
        assert!(!valid_trigger("sel;"));
        let price = SqlSnippet::new("p", "Price", "SELECT \\$5 AS price$0");
        assert_eq!(price.plain_body(), "SELECT $5 AS price");
    }

    #[test]
    fn a_body_from_a_selection_loses_its_indent_and_keeps_its_dollars() {
        let sql = "  SELECT *\n      FROM t\n\n      WHERE id = $1 AND $0\n";
        assert_eq!(
            SqlSnippet::body_from(sql),
            "SELECT *\nFROM t\n\nWHERE id = \\$1 AND $0"
        );
        assert_eq!(SqlSnippet::body_from("  "), "");
        assert_eq!(
            SqlSnippet::body_from("SELECT 1\n\tFROM t"),
            "SELECT 1\nFROM t"
        );
    }

    #[test]
    fn a_trigger_replaces_the_builtin_of_any_case() {
        let mine = vec![SqlSnippet::new("SEL", "Mine", "SELECT 1$0")];
        let all = snippets_for(Dialect::Sqlite, &mine);
        assert_eq!(all.iter().filter(|s| s.takes("sel")).count(), 1);
    }

    #[test]
    fn the_file_keeps_them_and_an_unreadable_one_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let file = SnippetsFile::new(dir.path().join("snippets.toml"));
        assert_eq!(file.load().unwrap(), Vec::new(), "none yet");
        let mine = vec![SqlSnippet::new("me", "Mine", "SELECT 1$0")];
        file.save(&mine).unwrap();
        assert_eq!(file.load().unwrap(), mine);
        std::fs::write(&file.path, "not = [toml").unwrap();
        assert!(file.load().is_err());
    }

    #[test]
    fn a_forms_fields_make_a_snippet_that_edits_back_the_same() {
        let snippet =
            SqlSnippet::from_form(" recent ", "", "SELECT $1, *\n  FROM orders\n  WHERE $0")
                .unwrap();
        assert_eq!(snippet.trigger, "recent");
        assert_eq!(snippet.label, "recent", "the trigger, with no label");
        assert_eq!(snippet.body, "SELECT \\$1, *\nFROM orders\nWHERE $0");
        assert_eq!(
            snippet.editable_body(),
            "SELECT $1, *\nFROM orders\nWHERE $0"
        );
        let again = SqlSnippet::from_form("recent", "Recent", &snippet.editable_body()).unwrap();
        assert_eq!(again.body, snippet.body, "round trip");
        assert_eq!(again.label, "Recent");

        assert!(SqlSnippet::from_form("two words", "", "SELECT 1").is_err());
        assert!(SqlSnippet::from_form("", "", "SELECT 1").is_err());
        assert_eq!(
            SqlSnippet::from_form("x", "", "   ").unwrap_err(),
            "Type the snippet's SQL."
        );
    }
}
