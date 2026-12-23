/*!
 * Whether a statement changes data or the schema, for a connection's safe mode (`SafeMode`).
 * What isn't known to only read counts as a change, so a mode never lets one through by not knowing it.
 */

use crate::Engine;
use crate::sql::{
    guard::{Word, is_word_char, statements},
    sql_scan::skip,
};

/// SQL verbs that only read, or only set up the session.
const SQL_READS: [&str; 15] = [
    "select",
    "show",
    "explain",
    "describe",
    "desc",
    "values",
    "table",
    "set",
    "use",
    "begin",
    "start",
    "commit",
    "rollback",
    "savepoint",
    "release",
];

const MONGO_READS: [&str; 16] = [
    "find",
    "aggregate",
    "count",
    "distinct",
    "listCollections",
    "listIndexes",
    "listDatabases",
    "dbStats",
    "collStats",
    "ping",
    "buildInfo",
    "serverStatus",
    "hello",
    "isMaster",
    "explain",
    "connectionStatus",
];

const REDIS_READS: [&str; 40] = [
    "get",
    "mget",
    "strlen",
    "getrange",
    "exists",
    "type",
    "ttl",
    "pttl",
    "keys",
    "scan",
    "randomkey",
    "dbsize",
    "hget",
    "hmget",
    "hgetall",
    "hkeys",
    "hvals",
    "hlen",
    "hexists",
    "hscan",
    "lrange",
    "llen",
    "lindex",
    "smembers",
    "scard",
    "sismember",
    "sscan",
    "zrange",
    "zrangebyscore",
    "zrevrange",
    "zcard",
    "zscore",
    "zrank",
    "zscan",
    "xrange",
    "xrevrange",
    "xlen",
    "info",
    "ping",
    "select",
];

/// SQLite PRAGMAs that only read, called with an argument (`table_info(t)`).
const READ_PRAGMAS: [&str; 8] = [
    "table_info",
    "table_xinfo",
    "index_list",
    "index_info",
    "index_xinfo",
    "foreign_key_list",
    "integrity_check",
    "quick_check",
];

/// Words of a `SET` that change what the session may write.
const ACCESS_SETTINGS: [&str; 4] = [
    "transaction",
    "characteristics",
    "default_transaction_read_only",
    "transaction_read_only",
];

/// Whether running `text` on `engine` may change the schema even when it gives rows or fails.
#[must_use]
pub fn changes_schema_whatever_it_shows(engine: Engine, text: &str) -> bool {
    engine == Engine::Elastic && crate::sql::elastic::elastic_changes_schema(text)
}

/// A publish or a request (whose service may act on it), or a key-value write.
fn nats_changes(words: &[Vec<u8>]) -> bool {
    let word = |i: usize| {
        words
            .get(i)
            .map(|w| String::from_utf8_lossy(w).to_ascii_uppercase())
    };
    match word(0).as_deref() {
        Some("PUB" | "PUBLISH" | "REQ" | "REQUEST") => true,
        Some("KV") => matches!(
            word(1).as_deref(),
            Some("PUT" | "CREATE" | "DEL" | "DELETE" | "PURGE")
        ),
        _ => false,
    }
}

/// Whether running `text` on `engine` may change data or the schema.
#[must_use]
pub fn changes_data(engine: Engine, text: &str) -> bool {
    match engine {
        Engine::Mongo => mongo_changes(text),
        // Nothing is typed: its objects are only browsed.
        Engine::S3 => false,
        Engine::Redis | Engine::Mqtt => first_words(text)
            .map(|word| String::from_utf8_lossy(&word).into_owned())
            .any(|command| match engine {
                // Only a publish reaches the broker; subscribing reads.
                Engine::Mqtt => command.eq_ignore_ascii_case("PUBLISH"),
                _ => !REDIS_READS.iter().any(|r| r.eq_ignore_ascii_case(&command)),
            }),
        Engine::Nats => {
            crate::sql::command_line::split_lines(text).any(|words| nats_changes(&words))
        }
        // Only producing writes; consuming reads from offsets, moving none.
        Engine::Kafka => first_words(text).any(|word| word.eq_ignore_ascii_case(b"PRODUCE")),
        // A peek takes and puts back, so it reads; a publish or purge writes.
        Engine::Rabbitmq => first_words(text).any(|word| {
            word.eq_ignore_ascii_case(b"PUBLISH") || word.eq_ignore_ascii_case(b"PURGE")
        }),
        // Text that isn't requests doesn't run, so changes nothing.
        Engine::Elastic => crate::elastic_requests(text)
            .is_ok_and(|requests| requests.iter().any(crate::ElasticRequest::changes_data)),
        // Explain's statement is only planned, never run.
        Engine::Sqlserver if crate::showplan_statement(text).is_some() => false,
        Engine::Sqlite
        | Engine::Turso
        | Engine::Postgres
        | Engine::Mysql
        | Engine::Mariadb
        | Engine::Duckdb
        | Engine::Clickhouse
        | Engine::Trino
        | Engine::Sqlserver => statements(text).iter().any(|words| {
            let (Some(first), Some(last)) = (words.first(), words.last()) else {
                return false;
            };
            sql_changes(&text[first.start..last.end], words)
        }),
    }
}

/// Each line's first word as the driver reads it, unquoted; a line it can't split doesn't run.
fn first_words(text: &str) -> impl Iterator<Item = Vec<u8>> + '_ {
    crate::sql::command_line::split_lines(text).filter_map(|words| words.into_iter().next())
}

fn sql_changes(span: &str, words: &[Word<'_>]) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    // EXPLAIN ANALYZE runs what it explains; its options may be in brackets.
    if first.is("explain") {
        return any_word(span, |word, _| word.eq_ignore_ascii_case("analyze"))
            && writes_inside(span);
    }
    // A WITH's queries come first; then its statement's verb.
    let verb = if first.is("with") {
        let verbs = ["select", "insert", "update", "delete", "merge", "values"];
        match words.iter().skip(1).find(|w| verbs.iter().any(|v| w.is(v))) {
            Some(verb) => verb,
            None => return true,
        }
    } else {
        first
    };
    // A PRAGMA that sets something (`= …`, or `name(value)` for one that isn't a lookup) is a change.
    if verb.is("pragma") {
        let name = words.get(1);
        let called = words.iter().any(|w| w.text == "(")
            && !name.is_some_and(|n| READ_PRAGMAS.iter().any(|r| n.is(r)));
        return called || words.iter().any(|w| w.text == "=");
    }
    // A SET that changes what the session may write could undo read-only.
    if verb.is("set")
        && words
            .iter()
            .any(|w| ACCESS_SETTINGS.iter().any(|a| w.is(a)))
    {
        return true;
    }
    // SELECT … INTO makes a table (PostgreSQL) or writes a file (MySQL).
    if verb.is("select") && words.iter().any(|w| w.is("into")) {
        return true;
    }
    !SQL_READS.iter().any(|read| verb.is(read)) || writes_inside(span)
}

/// A write in brackets: a data-modifying `WITH` query, or what an EXPLAIN runs. `FOR UPDATE` only locks.
fn writes_inside(span: &str) -> bool {
    any_word(span, |word, before| {
        let is = |keyword: &str| word.eq_ignore_ascii_case(keyword);
        let locks =
            before.is_some_and(|b| b.eq_ignore_ascii_case("for") || b.eq_ignore_ascii_case("key"));
        is("insert") || is("delete") || is("merge") || (is("update") && !locks)
    })
}

/// Whether any word of `text` (outside quotes and comments, at any depth) `passes`, given it and the word before it.
fn any_word(text: &str, passes: impl Fn(&str, Option<&str>) -> bool) -> bool {
    let mut before = None;
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        if is_word_char(c) {
            let end = text[at..]
                .find(|c: char| !is_word_char(c))
                .map_or(text.len(), |n| at + n);
            let word = &text[at..end];
            if passes(word, before) {
                return true;
            }
            before = Some(word);
            at = end;
        } else {
            at = skip(text, at);
        }
    }
    false
}

fn mongo_changes(text: &str) -> bool {
    match serde_json::from_str(text.trim()) {
        Ok(serde_json::Value::Object(command)) => mongo_command_changes(&command),
        _ => true,
    }
}

fn mongo_command_changes(command: &serde_json::Map<String, serde_json::Value>) -> bool {
    let Some((name, body)) = command.iter().next() else {
        return true;
    };
    match name.as_str() {
        "aggregate" => command.get("pipeline").is_some_and(|pipeline| {
            let text = pipeline.to_string();
            text.contains("\"$out\"") || text.contains("\"$merge\"")
        }),
        // An explain may run what it explains (`executionStats`).
        "explain" => match body {
            serde_json::Value::Object(explained) => mongo_command_changes(explained),
            _ => true,
        },
        name => !MONGO_READS.contains(&name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sql(text: &str) -> bool {
        changes_data(Engine::Postgres, text)
    }

    #[test]
    fn reads_are_no_changes() {
        for text in [
            "SELECT * FROM t",
            "with a as (select 1) select * from a",
            "SHOW tables",
            "EXPLAIN SELECT 1",
            "EXPLAIN ANALYZE SELECT 1",
            "SET search_path = app",
            "BEGIN; SELECT 1; COMMIT",
            "PRAGMA table_info(users)",
            "EXPLAIN DELETE FROM t",
            "SELECT * FROM t FOR UPDATE",
            "SELECT * FROM t FOR NO KEY UPDATE",
            "",
            "-- just a comment",
        ] {
            assert!(!sql(text), "{text}");
        }
    }

    #[test]
    fn writes_and_ddl_are_changes() {
        for text in [
            "INSERT INTO t VALUES (1)",
            "update t set a = 1 where id = 2",
            "DELETE FROM t WHERE id = 1",
            "WITH old AS (SELECT 1) DELETE FROM t",
            "CREATE TABLE x (id int)",
            "DROP TABLE x",
            "ALTER TABLE x ADD COLUMN y int",
            "TRUNCATE x",
            "GRANT SELECT ON x TO bob",
            "SELECT * INTO copy FROM t",
            "EXPLAIN ANALYZE DELETE FROM t",
            "PRAGMA foreign_keys = OFF",
            "SELECT 1; DROP TABLE x",
            "CALL refresh()",
            "WITH d AS (DELETE FROM users RETURNING *) SELECT * FROM d",
            "EXPLAIN (ANALYZE) DELETE FROM users",
            "EXPLAIN (VERBOSE, ANALYZE) UPDATE t SET a = 1",
            "PRAGMA user_version(5)",
            "PRAGMA query_only = OFF",
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
        ] {
            assert!(sql(text), "{text}");
        }
    }

    #[test]
    fn sqlserver_s_explain_only_plans() {
        let sqlserver = |text| changes_data(Engine::Sqlserver, text);
        let explain = crate::explain_sql(crate::Dialect::Sqlserver, "DELETE FROM t").unwrap();
        assert!(!sqlserver(&explain));
        assert!(sqlserver("DELETE FROM t"));
        assert!(sqlserver("SET SHOWPLAN_XML OFF; DELETE FROM t"));
    }

    #[test]
    fn quoted_words_are_not_verbs() {
        assert!(!sql("SELECT 'DROP TABLE x'"));
        assert!(!sql("SELECT \"delete\" FROM t"));
    }

    #[test]
    fn mongo_commands_by_name() {
        let mongo = |text| changes_data(Engine::Mongo, text);
        assert!(!mongo(r#"{"find": "users", "filter": {}}"#));
        assert!(!mongo(
            r#"{"aggregate": "users", "pipeline": [{"$match": {}}]}"#
        ));
        assert!(mongo(
            r#"{"aggregate": "users", "pipeline": [{"$out": "copy"}]}"#
        ));
        assert!(mongo(r#"{"insert": "users", "documents": [{}]}"#));
        assert!(mongo(r#"{"drop": "users"}"#));
        assert!(mongo("not json"), "unknown counts as a change");
        assert!(!mongo(r#"{"explain": {"find": "users"}}"#));
        assert!(mongo(r#"{"explain": {"delete": "users", "deletes": []}}"#));
    }

    #[test]
    fn a_search_clusters_writes_are_told_from_its_searches() {
        let changes = |text| changes_data(Engine::Elastic, text);
        assert!(!changes("GET /a/_search"));
        assert!(!changes("POST /a/_search\n{\"size\": 1}"));
        assert!(changes("PUT /a"));
        assert!(changes("GET /a\n\nDELETE /a/_doc/1"), "any request counts");
        assert!(!changes("not a request"), "it doesn't run");
    }

    #[test]
    fn a_broker_changes_only_by_publishing_however_it_is_quoted() {
        let changes = |text| changes_data(Engine::Mqtt, text);
        assert!(changes("publish a b"));
        assert!(changes(r#""PUBLISH" factory/cmd '{"x":1}'"#), "quoted");
        assert!(changes("'pub''lish' a b"), "quotes joined");
        assert!(changes("# note\nSUBSCRIBE a\nPUBLISH a b"));
        assert!(!changes("SUBSCRIBE a/#\nSERIES a/+ $.t\n# PUBLISH a b"));
        assert!(!changes(r#""PUBLISH a b"#), "a quote left open never runs");
        assert!(changes_data(Engine::Redis, r#""SET" k v"#), "Redis's too");
    }

    #[test]
    fn a_kafka_produce_changes_and_a_consume_reads() {
        let changes = |text| changes_data(Engine::Kafka, text);
        assert!(changes("TOPICS\nproduce orders {}"));
        assert!(!changes("CONSUME orders FROM -10\nGROUPS\nLAG billing"));
    }

    #[test]
    fn a_rabbitmq_publish_or_purge_changes_and_a_peek_reads() {
        let changes = |text| changes_data(Engine::Rabbitmq, text);
        assert!(changes("publish orders order.eu {}"));
        assert!(changes("QUEUES\nPURGE orders.dlq"));
        assert!(!changes("PEEK orders 5\nQUEUES\nBINDINGS"));
        assert!(!changes("# PURGE orders"));
    }

    #[test]
    fn a_nats_server_changes_by_publishing_requests_and_key_writes() {
        let changes = |text| changes_data(Engine::Nats, text);
        assert!(changes("pub a b"));
        assert!(changes("PUBLISH a b"), "the Publish dialog's");
        assert!(changes("REQ svc.time"), "a service may act on a request");
        assert!(changes("KV put config a b"));
        assert!(changes("SUB a\nKV DEL config a"));
        assert!(!changes(
            "SUB a.>\nSTREAMS\nSTREAM ORDERS LAST 5\nKV GET config a"
        ));
        assert!(!changes("KV KEYS config\nKV HISTORY config a\nINFO"));
    }

    #[test]
    fn redis_commands_by_name() {
        let redis = |text| changes_data(Engine::Redis, text);
        assert!(!redis("GET a\nhgetall h\nSCAN 0"));
        assert!(redis("GET a\nSET a 1"));
        assert!(redis("FLUSHALL"));
        assert!(!redis(""));
        assert!(!redis("# a note\n\nGET a"));
    }
}
