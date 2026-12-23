/*!
 * Statements that destroy what they name (`DROP`, `TRUNCATE`, a dropped column, a store's wipe),
 * read by top-level words, so a `DROP` in a trigger's body or a string doesn't count.
 */

use crate::Engine;
use crate::sql::guard::{Word, name_at, statements};

/// What a destructive statement does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DestructionKind {
    /// Drops an object; its kind as written, lowercase (`materialized view`).
    Drop(String),
    /// Empties a table.
    Truncate,
    /// Drops this column of the table.
    DropColumn(String),
    /// Wipes a whole store, which has no name to give.
    Wipe(Wipe),
}

/// What a wipe takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wipe {
    /// The database (MongoDB's `dropDatabase`).
    Database,
    /// Every key of the database (Redis's `FLUSHDB`).
    Keys,
    /// Every key of every database on the server (Redis's `FLUSHALL`).
    Server,
}

/// A statement that destroys what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destruction {
    /// Drop, truncate, or drop a column.
    pub kind: DestructionKind,
    /// The object (or the column's table) as written (`"app"."users"`).
    pub name: String,
}

const OBJECT_WORDS: [&str; 22] = [
    "table",
    "view",
    "materialized",
    "index",
    "schema",
    "database",
    "function",
    "procedure",
    "trigger",
    "sequence",
    "type",
    "domain",
    "user",
    "role",
    "extension",
    "event",
    "temporary",
    "temp",
    "foreign",
    "dictionary",
    "collection",
    "keyspace",
];

const DROP_QUALIFIERS: [&str; 3] = ["if", "exists", "concurrently"];

/// What an `ALTER TABLE … DROP` may drop that holds no values.
const NOT_COLUMNS: [&str; 10] = [
    "default",
    "not",
    "identity",
    "expression",
    "constraint",
    "index",
    "key",
    "primary",
    "foreign",
    "check",
];

/// The destructive statements in `text` run on `engine`, in order.
#[must_use]
pub fn destructive_statements(engine: Engine, text: &str) -> Vec<Destruction> {
    match engine {
        Engine::Mongo => mongo(text).into_iter().collect(),
        Engine::Redis => redis(text),
        Engine::S3 | Engine::Mqtt | Engine::Nats | Engine::Kafka => Vec::new(),
        Engine::Rabbitmq => rabbitmq(text),
        Engine::Elastic => crate::elastic_requests(text)
            .unwrap_or_default()
            .iter()
            .filter_map(crate::ElasticRequest::destruction)
            .collect(),
        Engine::Sqlite
        | Engine::Turso
        | Engine::Postgres
        | Engine::Mysql
        | Engine::Mariadb
        | Engine::Duckdb
        | Engine::Clickhouse
        | Engine::Trino
        | Engine::Sqlserver => sql(text),
    }
}

fn mongo(text: &str) -> Option<Destruction> {
    let serde_json::Value::Object(command) = serde_json::from_str(text.trim()).ok()? else {
        return None;
    };
    let (name, value) = command.iter().next()?;
    let target = || value.as_str().unwrap_or_default().to_owned();
    let (kind, name) = match name.as_str() {
        "drop" => (DestructionKind::Drop("collection".into()), target()),
        "dropIndexes" | "deleteIndexes" => (DestructionKind::Drop("indexes of".into()), target()),
        "dropDatabase" => (DestructionKind::Wipe(Wipe::Database), String::new()),
        _ => return None,
    };
    Some(Destruction { kind, name })
}

fn redis(text: &str) -> Vec<Destruction> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_whitespace().next())
        .filter_map(|command| {
            let wipe = if command.eq_ignore_ascii_case("flushdb") {
                Wipe::Keys
            } else if command.eq_ignore_ascii_case("flushall") {
                Wipe::Server
            } else {
                return None;
            };
            Some(Destruction {
                kind: DestructionKind::Wipe(wipe),
                name: String::new(),
            })
        })
        .collect()
}

/// `PURGE queue` empties the queue, as a `TRUNCATE` empties a table.
fn rabbitmq(text: &str) -> Vec<Destruction> {
    crate::sql::command_line::split_lines(text)
        .filter_map(|words| match words.as_slice() {
            [command, queue, ..] if command.eq_ignore_ascii_case(b"purge") => Some(Destruction {
                kind: DestructionKind::Truncate,
                name: String::from_utf8_lossy(queue).into_owned(),
            }),
            _ => None,
        })
        .collect()
}

fn sql(text: &str) -> Vec<Destruction> {
    // Most statements run are reads: skip reading their words.
    let lower = text.to_ascii_lowercase();
    if !lower.contains("drop") && !lower.contains("truncate") {
        return Vec::new();
    }
    statements(text)
        .into_iter()
        .filter_map(|words| destruction(text, &words))
        .collect()
}

fn destruction(text: &str, words: &[Word<'_>]) -> Option<Destruction> {
    let first = words.first()?;
    if first.is("drop") {
        dropped(text, words)
    } else if first.is("truncate") {
        let last = words
            .iter()
            .skip(1)
            .take_while(|w| w.is("table") || w.is("only"))
            .last()
            .unwrap_or(first);
        Some(Destruction {
            kind: DestructionKind::Truncate,
            name: name_at(text, last.end).to_owned(),
        })
    } else if first.is("alter") && words.get(1).is_some_and(|w| w.is("table")) {
        dropped_column(text, words)
    } else {
        None
    }
}

/// `DROP <kind> [IF EXISTS] <name>`.
fn dropped(text: &str, words: &[Word<'_>]) -> Option<Destruction> {
    let mut kind = Vec::new();
    let mut last = words.first()?;
    for word in words.iter().skip(1) {
        if OBJECT_WORDS.iter().any(|k| word.is(k)) {
            kind.push(word.text.to_ascii_lowercase());
        } else if !DROP_QUALIFIERS.iter().any(|q| word.is(q)) {
            break;
        }
        last = word;
    }
    if kind.is_empty() {
        return None;
    }
    Some(Destruction {
        kind: DestructionKind::Drop(kind.join(" ")),
        name: name_at(text, last.end).to_owned(),
    })
}

/**
 * `ALTER TABLE [IF EXISTS] [ONLY] <table> … DROP [COLUMN] [IF EXISTS]
 * <column>`; dropping a default, constraint or index destroys no values.
 */
fn dropped_column(text: &str, words: &[Word<'_>]) -> Option<Destruction> {
    let before_table = words
        .iter()
        .skip(1)
        .take_while(|w| w.is("table") || w.is("if") || w.is("exists") || w.is("only"))
        .last()?;
    let table = name_at(text, before_table.end);
    let at = words.iter().position(|w| w.is("drop"))?;
    // Read from the text, as a quoted name isn't a word.
    let before = words[at..]
        .iter()
        .take_while(|w| w.is("drop") || w.is("column") || w.is("if") || w.is("exists"))
        .last()?;
    let column = name_at(text, before.end);
    if column.is_empty() || NOT_COLUMNS.iter().any(|k| column.eq_ignore_ascii_case(k)) {
        return None;
    }
    Some(Destruction {
        kind: DestructionKind::DropColumn(column.to_owned()),
        name: table.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(DestructionKind, String)> {
        destructive_statements(Engine::Postgres, text)
            .into_iter()
            .map(|d| (d.kind, d.name))
            .collect()
    }

    fn drop(kind: &str) -> DestructionKind {
        DestructionKind::Drop(kind.into())
    }

    #[test]
    fn drops_name_their_kind_and_object() {
        assert_eq!(found("drop table users"), [(drop("table"), "users".into())]);
        assert_eq!(
            found("DROP TABLE IF EXISTS \"app\".\"users\";"),
            [(drop("table"), "\"app\".\"users\"".into())]
        );
        assert_eq!(
            found("drop materialized view if exists totals"),
            [(drop("materialized view"), "totals".into())]
        );
        assert_eq!(
            found("DROP INDEX CONCURRENTLY idx"),
            [(drop("index"), "idx".into())]
        );
        assert_eq!(
            found("drop database shop"),
            [(drop("database"), "shop".into())]
        );
        assert_eq!(found("drop table a, b"), [(drop("table"), "a".into())]);
    }

    #[test]
    fn truncates_name_their_table() {
        assert_eq!(
            found("truncate logs"),
            [(DestructionKind::Truncate, "logs".into())]
        );
        assert_eq!(
            found("TRUNCATE TABLE ONLY app.logs RESTART IDENTITY"),
            [(DestructionKind::Truncate, "app.logs".into())]
        );
    }

    #[test]
    fn dropping_a_column_names_it_and_its_table() {
        let column = |name: &str| DestructionKind::DropColumn(name.into());
        assert_eq!(
            found("alter table users drop column email"),
            [(column("email"), "users".into())]
        );
        assert_eq!(
            found("ALTER TABLE IF EXISTS ONLY app.users DROP COLUMN IF EXISTS \"e mail\""),
            [(column("\"e mail\""), "app.users".into())]
        );
        assert_eq!(
            found("alter table users drop email"),
            [(column("email"), "users".into())]
        );
    }

    #[test]
    fn what_destroys_no_values_is_left_alone() {
        assert_eq!(
            found("alter table users alter column email drop default"),
            []
        );
        assert_eq!(
            found("alter table users alter column email drop not null"),
            []
        );
        assert_eq!(found("alter table users drop constraint users_pk"), []);
        assert_eq!(found("alter table users drop primary key"), []);
        assert_eq!(found("select 'drop table users'"), []);
        assert_eq!(found("-- drop table users\nselect 1"), []);
        assert_eq!(found("select drop_count from stats"), []);
        assert_eq!(found("drop"), []);
        assert_eq!(found(""), []);
    }

    #[test]
    fn a_drop_in_a_trigger_body_is_not_one() {
        let trigger = "create trigger t after insert on a begin \
                       delete from b; drop table c; end";
        assert_eq!(found(trigger), []);
    }

    #[test]
    fn each_statement_of_a_script_is_read() {
        let script = "select 1; truncate a; update b set x = 1 where id = 2; drop view v";
        assert_eq!(
            found(script),
            [
                (DestructionKind::Truncate, "a".into()),
                (drop("view"), "v".into()),
            ]
        );
    }

    #[test]
    fn a_search_clusters_drops_name_what_goes() {
        let found = destructive_statements(Engine::Elastic, "GET /a\n\nDELETE /logs");
        assert_eq!(
            found,
            [Destruction {
                kind: drop("index"),
                name: "logs".into()
            }]
        );
        assert_eq!(destructive_statements(Engine::Elastic, "nonsense"), []);
    }

    #[test]
    fn mongo_drops_name_what_goes() {
        let found = |text| destructive_statements(Engine::Mongo, text);
        assert_eq!(
            found(r#"{"drop": "users"}"#),
            [Destruction {
                kind: drop("collection"),
                name: "users".into()
            }]
        );
        assert_eq!(
            found(r#"{"dropIndexes": "users", "index": "*"}"#),
            [Destruction {
                kind: drop("indexes of"),
                name: "users".into()
            }]
        );
        assert_eq!(
            found(r#"{"dropDatabase": 1}"#),
            [Destruction {
                kind: DestructionKind::Wipe(Wipe::Database),
                name: String::new()
            }]
        );
        assert_eq!(found(r#"{"find": "users", "drop": "x"}"#), []);
        assert_eq!(found(r#"{"delete": "users", "deletes": []}"#), []);
        assert_eq!(found("not json"), []);
    }

    #[test]
    fn redis_flushes_are_wipes() {
        let found = |text| destructive_statements(Engine::Redis, text);
        let wipe = |wipe| Destruction {
            kind: DestructionKind::Wipe(wipe),
            name: String::new(),
        };
        assert_eq!(found("FLUSHDB"), [wipe(Wipe::Keys)]);
        assert_eq!(
            found("get a\n# flushdb\n  flushall async\n"),
            [wipe(Wipe::Server)]
        );
        assert_eq!(found("del flushdb"), []);
        assert_eq!(destructive_statements(Engine::S3, "flushdb"), []);
    }

    #[test]
    fn a_rabbitmq_purge_empties_its_queue() {
        let found = |text| destructive_statements(Engine::Rabbitmq, text);
        assert_eq!(
            found(
                "QUEUES
purge \"orders dlq\"
# PURGE other"
            ),
            [Destruction {
                kind: DestructionKind::Truncate,
                name: "orders dlq".into(),
            }]
        );
        assert_eq!(
            found(
                "PEEK purge 5
PURGE"
            ),
            []
        );
    }

    #[test]
    fn unicode_names_read_whole() {
        assert_eq!(found("drop table üsers"), [(drop("table"), "üsers".into())]);
    }
}
