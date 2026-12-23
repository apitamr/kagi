use super::*;
use crate::{Column, ColumnDef, Namespace};

fn column(name: &str, primary_key: bool) -> ColumnDef {
    ColumnDef {
        name: name.into(),
        data_type: "TEXT".into(),
        nullable: !primary_key,
        primary_key,
    }
}

fn table(name: &str, kind: TableKind, columns: Vec<ColumnDef>) -> TableDef {
    TableDef {
        name: name.into(),
        kind,
        columns,
        publish: None,
        caution: None,
    }
}

/// `public.users` (id, name, city), `public.orders` (no key), the view `public.paris`, and `audit.users`.
fn catalog() -> Catalog {
    let users = || {
        table(
            "users",
            TableKind::Table,
            vec![
                column("id", true),
                column("name", false),
                column("city", false),
            ],
        )
    };
    Catalog {
        namespaces: vec![
            Namespace {
                name: "public".into(),
                tables: vec![
                    users(),
                    table("orders", TableKind::Table, vec![column("total", false)]),
                    table("paris", TableKind::View, vec![column("id", false)]),
                ],
                ..Namespace::default()
            },
            Namespace {
                name: "audit".into(),
                tables: vec![users()],
                ..Namespace::default()
            },
        ],
        ..Catalog::default()
    }
}

fn result(columns: &[&str]) -> ResultSet {
    ResultSet {
        columns: columns
            .iter()
            .map(|name| Column {
                name: (*name).into(),
                data_type: None,
            })
            .collect(),
        ..ResultSet::default()
    }
}

fn source(sql: &str) -> Option<(Option<String>, String)> {
    query_source(sql).map(|s| (s.namespace.map(|n| n.text), s.table.text))
}

#[test]
fn a_plain_select_of_one_table_names_it() {
    let users = Some((None, "users".to_owned()));
    for sql in [
        "SELECT * FROM users",
        "select id, name from users where city = 'Paris' order by name limit 10;",
        "SELECT u.id, u.name FROM users u WHERE u.id IN (SELECT 1)",
        "SELECT u.* FROM users AS u",
        "SELECT TOP 5 * FROM users",
        "SELECT TOP (5) id FROM users",
        "SELECT id FROM users -- a comment\n WHERE id > :min FOR UPDATE",
        "SELECT \"id\", `name`, [city] FROM users",
        "  SELECT * FROM users OFFSET 5 FETCH FIRST 5 ROWS ONLY  ",
    ] {
        assert_eq!(source(sql), users, "{sql}");
    }
    assert_eq!(
        source("SELECT * FROM audit.users"),
        Some((Some("audit".into()), "users".into()))
    );
    assert_eq!(
        source("SELECT public.users.id FROM public.users"),
        Some((Some("public".into()), "users".into()))
    );
}

#[test]
fn any_other_shape_is_refused() {
    for sql in [
        "SELECT * FROM users JOIN orders ON true",
        "SELECT * FROM users u LEFT JOIN orders o ON o.id = u.id",
        "SELECT * FROM users, orders",
        "SELECT DISTINCT city FROM users",
        "SELECT city, count(*) FROM users GROUP BY city",
        "SELECT name AS who FROM users",
        "SELECT upper(name) FROM users",
        "SELECT id + 1 FROM users",
        "SELECT o.id FROM users u",
        "SELECT * FROM users UNION SELECT * FROM users",
        "WITH x AS (SELECT 1) SELECT * FROM users",
        "SELECT * FROM (SELECT * FROM users) t",
        "SELECT 1",
        "UPDATE users SET name = 'x'",
        "SELECT * FROM users; SELECT * FROM orders",
        "SELECT * FROM \"users",
        r#"{"find": "users"}"#,
        "",
    ] {
        assert_eq!(source(sql), None, "{sql}");
    }
}

#[test]
fn the_rows_are_editable_when_they_carry_the_key() {
    let catalog = catalog();
    let target = editable_target(
        &catalog,
        "SELECT name, id FROM public.users",
        &result(&["name", "id"]),
    )
    .expect("editable");
    assert_eq!(target.namespace.as_deref(), Some("public"));
    let names: Vec<&str> = target.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["name", "id"], "in the result's order");
    assert_eq!(target.key_columns().collect::<Vec<_>>(), [1]);

    assert!(
        editable_target(
            &catalog,
            "SELECT name FROM public.users",
            &result(&["name"])
        )
        .is_err()
    );
    assert!(editable_target(&catalog, "SELECT * FROM paris", &result(&["id"])).is_err());
    assert!(editable_target(&catalog, "SELECT * FROM orders", &result(&["total"])).is_err());
    assert_eq!(
        editable_target(&catalog, "SELECT * FROM users", &result(&["id"])),
        Err("The table is in more than one schema: name its schema to edit its rows")
    );
    assert!(
        editable_target(
            &catalog,
            "SELECT ID, Name FROM Public.Users",
            &result(&["ID", "Name"])
        )
        .is_ok()
    );
    assert!(editable_target(&catalog, "SELECT * FROM public.\"Users\"", &result(&["id"])).is_err());
}

#[test]
fn a_column_shown_twice_stays_read_only() {
    let catalog = catalog();
    assert!(
        editable_target(
            &catalog,
            "SELECT *, name FROM public.users",
            &result(&["id", "name", "city", "name"])
        )
        .is_err()
    );
}
