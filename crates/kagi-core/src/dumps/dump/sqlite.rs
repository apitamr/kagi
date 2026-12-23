/*!
 * A dump of SQLite's SQL Kagi writes through a session, for a libSQL
 * server (Turso): its tables, then each table's rows as `INSERT`s, then
 * its indexes, views and triggers.
 *
 * A virtual table's rows go in through it, so the tables it keeps for
 * itself are left out.
 */

use std::fmt::Write as _;

use crate::{Dialect, Value};

/**
 * The schema's objects in the order they were made: type, name and
 * statement, SQLite's own left out.
 */
pub const SCHEMA_SQL: &str = "SELECT type, name, sql FROM sqlite_schema \
     WHERE sql IS NOT NULL AND substr(name, 1, 7) <> 'sqlite_' ORDER BY rowid";

/// How many rows one `INSERT` holds.
pub const PAGE_ROWS: usize = 500;

/// What goes into the dump, from [`SCHEMA_SQL`]'s rows.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Schema {
    /// Each table to make and fill: its name and statement.
    pub tables: Vec<(String, String)>,
    /// What comes after the rows: indexes, views and triggers.
    pub after: Vec<String>,
}

impl Schema {
    /// [`SCHEMA_SQL`]'s rows sorted into tables and what follows them.
    #[must_use]
    pub fn from_rows(rows: &[Vec<Value>]) -> Self {
        let text = |row: &[Value], ix: usize| match row.get(ix) {
            Some(Value::Text(text)) => text.clone(),
            _ => String::new(),
        };
        let objects: Vec<(String, String, String)> = rows
            .iter()
            .map(|row| (text(row, 0), text(row, 1), text(row, 2)))
            .collect();
        // A virtual table's own tables are named after it (`notes_fts_data`).
        let virtual_tables: Vec<String> = objects
            .iter()
            .filter(|(_, _, sql)| starts_with_words(sql, &["CREATE", "VIRTUAL", "TABLE"]))
            .map(|(_, name, _)| format!("{name}_"))
            .collect();
        let shadow = |name: &str| virtual_tables.iter().any(|v| name.starts_with(v.as_str()));
        let mut schema = Self::default();
        for (kind, name, sql) in objects {
            let statement = format!("{};", sql.trim_end().trim_end_matches(';'));
            match kind.as_str() {
                "table" if shadow(&name) => {}
                "table" => schema.tables.push((name, statement)),
                _ => schema.after.push(statement),
            }
        }
        schema
    }
}

/// The query for the columns table `name`'s rows are read and written by (not its generated ones).
#[must_use]
pub fn columns_sql(name: &str) -> String {
    format!(
        "SELECT name FROM pragma_table_xinfo({}) WHERE hidden = 0 ORDER BY cid",
        Dialect::Sqlite.string_literal(name)
    )
}

/// The query for page `offset` of table `name`'s `columns`; pages agree only in one transaction.
#[must_use]
pub fn page_sql(name: &str, columns: &[String], offset: usize) -> String {
    let columns: Vec<String> = columns.iter().map(|c| Dialect::Sqlite.quote(c)).collect();
    format!(
        "SELECT {} FROM {} LIMIT {PAGE_ROWS} OFFSET {offset}",
        columns.join(", "),
        Dialect::Sqlite.quote(name)
    )
}

/// One `INSERT` of `rows` into table `name`'s `columns`; `None` for no rows.
#[must_use]
pub fn insert_sql(name: &str, columns: &[String], rows: &[Vec<Value>]) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    let names: Vec<String> = columns.iter().map(|c| Dialect::Sqlite.quote(c)).collect();
    let values: Vec<String> = rows
        .iter()
        .map(|row| {
            let cells: Vec<String> = row.iter().map(literal).collect();
            format!("({})", cells.join(", "))
        })
        .collect();
    Some(format!(
        "INSERT INTO {} ({}) VALUES\n{};",
        Dialect::Sqlite.quote(name),
        names.join(", "),
        values.join(",\n")
    ))
}

fn literal(value: &Value) -> String {
    match value {
        Value::Null => "NULL".to_owned(),
        Value::Int(int) => int.to_string(),
        Value::Bool(flag) => i32::from(*flag).to_string(),
        Value::Float(float) if float.is_nan() => "NULL".to_owned(),
        // SQLite's own spelling of an infinity.
        Value::Float(float) if float.is_infinite() => {
            if *float > 0.0 { "9e999" } else { "-9e999" }.to_owned()
        }
        Value::Float(float) => format!("{float:?}"),
        Value::Bytes(bytes) => {
            let mut hex = String::with_capacity(bytes.len() * 2 + 3);
            hex.push_str("X'");
            for byte in bytes {
                let _ = write!(hex, "{byte:02x}");
            }
            hex.push('\'');
            hex
        }
        Value::Text(text) => Dialect::Sqlite.string_literal(text),
    }
}

fn starts_with_words(sql: &str, words: &[&str]) -> bool {
    let mut found = sql.split_whitespace();
    words
        .iter()
        .all(|word| found.next().is_some_and(|w| w.eq_ignore_ascii_case(word)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, name: &str, sql: &str) -> Vec<Value> {
        vec![
            Value::Text(kind.into()),
            Value::Text(name.into()),
            Value::Text(sql.into()),
        ]
    }

    #[test]
    fn tables_come_first_and_a_virtual_table_s_own_are_left_out() {
        let schema = Schema::from_rows(&[
            row(
                "table",
                "notes",
                "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT)",
            ),
            row(
                "index",
                "notes_body",
                "CREATE INDEX notes_body ON notes (body)",
            ),
            row(
                "table",
                "notes_fts",
                "CREATE VIRTUAL TABLE notes_fts USING fts5(body)",
            ),
            row(
                "table",
                "notes_fts_data",
                "CREATE TABLE 'notes_fts_data'(id INTEGER PRIMARY KEY, block BLOB)",
            ),
            row(
                "view",
                "short",
                "CREATE VIEW short AS SELECT id FROM notes;",
            ),
        ]);
        let names: Vec<&str> = schema
            .tables
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(names, ["notes", "notes_fts"]);
        assert_eq!(
            schema.after,
            [
                "CREATE INDEX notes_body ON notes (body);",
                "CREATE VIEW short AS SELECT id FROM notes;"
            ]
        );
    }

    #[test]
    fn rows_keep_their_types_as_literals() {
        let columns = vec!["id".to_owned(), "say \"hi\"".to_owned()];
        assert_eq!(
            page_sql("my table", &columns, 500),
            "SELECT \"id\", \"say \"\"hi\"\"\" FROM \"my table\" LIMIT 500 OFFSET 500"
        );
        let insert = insert_sql(
            "t",
            &columns,
            &[
                vec![Value::Int(1), Value::Text("it's".into())],
                vec![Value::Float(1.5), Value::Bytes(vec![0, 255])],
                vec![Value::Float(f64::INFINITY), Value::Null],
            ],
        )
        .unwrap();
        assert_eq!(
            insert,
            "INSERT INTO \"t\" (\"id\", \"say \"\"hi\"\"\") VALUES\n\
             (1, 'it''s'),\n(1.5, X'00ff'),\n(9e999, NULL);"
        );
        assert_eq!(insert_sql("t", &columns, &[]), None);
        assert!(columns_sql("o'k").contains("pragma_table_xinfo('o''k')"));
    }
}
