use super::*;
use crate::{ColumnDef, Namespace, TableDef, TableKind};

fn table(name: &str, columns: &[&str]) -> TableDef {
    TableDef {
        name: name.into(),
        kind: TableKind::Table,
        columns: columns
            .iter()
            .map(|c| ColumnDef {
                name: (*c).into(),
                data_type: "int".into(),
                nullable: true,
                primary_key: false,
            })
            .collect(),
        publish: None,
        caution: None,
    }
}

fn shop() -> Catalog {
    Catalog {
        namespaces: vec![Namespace {
            name: "shop".into(),
            tables: vec![
                table("orders", &["id", "user_id", "total"]),
                table("users", &["id", "name"]),
            ],
            ..Namespace::default()
        }],
        ..Catalog::default()
    }
}

fn check(dialect: Dialect, sql: &str) -> Vec<(Severity, &str, String)> {
    check_sql(dialect, sql, &shop())
        .into_iter()
        .map(|f| (f.severity, &sql[f.range], f.message))
        .collect()
}

#[test]
fn a_missing_semicolon_is_an_error_at_the_next_statement() {
    let sql = "SELECT * from orders\nSELECT SLEEP(10)";
    let found = check(Dialect::Mysql, sql);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, Severity::Error);
    assert_eq!(found[0].1, "SELECT");
    assert_eq!(found[0].2, "Expected end of statement, found SELECT");
}

#[test]
fn syntax_errors_point_at_the_word() {
    let found = check(Dialect::Mysql, "SELECT id, FROM orders");
    assert_eq!(found[0].1, "FROM");
    let found = check(Dialect::Sqlite, "SELECT (1");
    assert_eq!(found[0].1, "1", "the end, when it ran out");
    let found = check(Dialect::Mysql, "SELECT 'abc FROM orders");
    assert!(found[0].2.starts_with("Unterminated string"), "{found:?}");
}

#[test]
fn valid_sql_has_nothing() {
    for (dialect, sql) in [
        (
            Dialect::Mysql,
            "SELECT o.id, u.name FROM orders o JOIN users u ON u.id = o.user_id WHERE o.total > :min",
        ),
        (
            Dialect::Postgres,
            "SELECT id FROM shop.orders WHERE user_id = $1 ORDER BY id",
        ),
        (Dialect::Sqlite, "UPDATE users SET name = 'x' WHERE id = 1"),
        (Dialect::Duckdb, "WITH c AS (SELECT 1 AS a) SELECT a FROM c"),
        (
            Dialect::Mysql,
            "SELECT total AS sum FROM orders ORDER BY sum",
        ),
        (Dialect::Sqlite, "SELECT rowid, * FROM orders"),
        (
            Dialect::Postgres,
            "SELECT count(*) FROM (SELECT id FROM orders) AS o",
        ),
        (Dialect::Mysql, "-- only a comment"),
    ] {
        assert_eq!(check(dialect, sql), [], "{sql}");
    }
}

#[test]
fn what_the_parser_can_t_read_alike_is_left_alone() {
    for sql in [
        "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1 $$ LANGUAGE sql",
        "PRAGMA table_info(orders)",
        "SHOW TABLES",
        "ALTER TABLE orders CHANGE total amount",
        "SUMMARIZE orders",
    ] {
        assert_eq!(check(Dialect::Postgres, sql), [], "{sql}");
    }
}

#[test]
fn a_misspelled_first_word_says_what_was_meant() {
    let found = check(Dialect::Mysql, "SELEC * FROM orders");
    assert_eq!(
        found,
        [(
            Severity::Error,
            "SELEC",
            "Unknown statement \u{201c}SELEC\u{201d}: SELECT?".to_owned()
        )]
    );
    assert_eq!(
        check(Dialect::Mysql, "UDPATE orders SET total = 1")[0].1,
        "UDPATE"
    );
    assert_eq!(check(Dialect::Mysql, "SHOW TABLES"), [], "a real command");
}

#[test]
fn unknown_tables_and_columns_are_warnings() {
    let found = check(Dialect::Mysql, "SELECT id FROM order_lines");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, Severity::Warning);
    assert_eq!(found[0].1, "order_lines");
    let found = check(
        Dialect::Mysql,
        "SELECT o.id, nope, u.missing FROM orders o JOIN users u ON u.id = o.user_id",
    );
    let names: Vec<_> = found.iter().map(|f| f.1).collect();
    assert_eq!(names, ["nope", "missing"], "{found:?}");
    assert!(found[0].2.contains("orders, users"), "{}", found[0].2);
    assert_eq!(
        found[1].2,
        "No column \u{201c}missing\u{201d} in users (as last read)"
    );
}

#[test]
fn names_match_ignoring_case_and_by_namespace() {
    assert_eq!(check(Dialect::Postgres, "SELECT ID FROM Shop.Orders"), []);
    let found = check(Dialect::Postgres, "SELECT id FROM other.orders");
    assert_eq!(found[0].1, "other.orders");
}

#[test]
fn an_empty_schema_checks_no_names() {
    let found = check_sql(Dialect::Mysql, "SELECT x FROM nowhere", &Catalog::default());
    assert_eq!(found, []);
}

#[test]
fn mysql_double_quotes_are_text() {
    assert_eq!(
        check(Dialect::Mysql, r#"SELECT id FROM orders WHERE total = "x""#),
        []
    );
}

#[test]
fn offsets_count_characters_and_lines() {
    let text = "é\nab";
    assert_eq!(offset(text, 1, 2), Some(2));
    assert_eq!(offset(text, 2, 2), Some(4));
    assert!(one_edit_apart("selct", "select"));
    assert!(one_edit_apart("slect", "select"));
    assert!(one_edit_apart("seelct", "select"));
    assert!(!one_edit_apart("select", "select"));
    assert!(!one_edit_apart("sel", "select"));
}
