//! Against a Trino server: see the module docs.

use kagi_core::{
    Browse, CompareOp, ConnectionId, ConnectionProfile, Direction, Driver, Error, Filter,
    QueryRequest, Session, UrlDraft, Value, explain_sql, read_plan,
};

use super::TrinoDriver;

fn profile() -> (ConnectionProfile, Option<String>) {
    let url = std::env::var("KAGI_TEST_TRINO").expect("KAGI_TEST_TRINO names the server");
    let draft = UrlDraft::parse(&url).expect("a trino:// URL");
    let profile = draft
        .draft
        .build(ConnectionId("trino".into()))
        .expect("a complete URL");
    (profile, draft.password)
}

fn session() -> Box<dyn Session> {
    let (profile, password) = profile();
    TrinoDriver.connect(&profile, password.as_deref()).unwrap()
}

fn query(text: &str, row_limit: Option<usize>) -> QueryRequest {
    QueryRequest {
        text: text.into(),
        row_limit,
    }
}

#[test]
#[ignore = "needs a Trino server: see the module docs"]
fn catalog_browse_and_count() {
    let mut session = session();
    let catalog = session.catalog().unwrap();
    let shop = catalog
        .namespaces
        .iter()
        .find(|ns| ns.name == "shop")
        .expect("the seeded schema");
    let customers = catalog.table("shop", "customers").unwrap().clone();
    assert!(shop.tables.len() >= 4);
    assert_eq!(customers.columns[0].name, "id");
    assert!(customers.columns.iter().all(|c| !c.primary_key), "no keys");
    assert!(!catalog.functions.is_empty(), "the server's functions");
    let databases = session.databases().unwrap().unwrap();
    assert_eq!(databases.current, "memory");
    assert!(databases.names.iter().any(|name| name == "tpch"));

    let browse = Browse {
        sort: vec![("id".into(), Direction::Descending)],
        filters: vec![vec![(
            "id".into(),
            Filter::Compare(CompareOp::Ge, "2".into()),
        )]],
        ..Browse::default()
    };
    let request = browse.request(Some("shop"), &customers, 2);
    let page = session.browse(&request).unwrap();
    assert_eq!(
        page.rows.len(),
        3,
        "one past the page, to tell there's more"
    );
    assert_eq!(page.rows[0][0], Value::Int(5));
    assert_eq!(session.count(&request).unwrap(), 4);
    let found = Browse {
        filters: vec![vec![("name".into(), Filter::Contains("LESTARI".into()))]],
        ..Browse::default()
    };
    let page = session
        .browse(&found.request(Some("shop"), &customers, 10))
        .unwrap();
    assert_eq!(page.rows.len(), 1, "matched ignoring case");
    let mut request = Browse::default().request(Some("shop"), &customers, 2);
    request.offset = 4;
    assert_eq!(
        session.browse(&request).unwrap().rows.len(),
        1,
        "the last page"
    );

    let structure = session.structure(Some("shop"), "products").unwrap();
    assert_eq!(structure.columns[2].data_type, "decimal(10,2)");
}

#[test]
#[ignore = "needs a Trino server: see the module docs"]
fn values_limits_inserts_and_errors() {
    let mut session = session();
    let kinds = session
        .execute(&query("SELECT * FROM shop.kinds", None))
        .unwrap();
    let row = &kinds.rows[0];
    assert_eq!(row[0], Value::Bool(true));
    assert_eq!(row[2], Value::Int(9_007_199_254_740_993));
    assert_eq!(row[5], Value::Text("12345678901234567890.12".into()));
    assert_eq!(row[7], Value::Bytes(vec![0, 255]));
    assert_eq!(row[10], Value::Text("[1,2]".into()));
    assert_eq!(row[15], Value::Null);

    let cut = session
        .execute(&query("SELECT * FROM tpch.tiny.orders", Some(10)))
        .unwrap();
    assert_eq!(cut.rows.len(), 10);
    assert!(cut.truncated);

    session.execute(&query("USE memory.shop", None)).unwrap();
    let products = session
        .execute(&query("SELECT count(*) FROM products", None))
        .unwrap();
    assert_eq!(products.rows[0][0], Value::Int(3));

    let error = session
        .execute(&query("SELECT nope FROM customers", None))
        .unwrap_err();
    assert!(
        matches!(&error, Error::Query(message) if message.contains("nope")),
        "{error:?}"
    );
}

#[test]
#[ignore = "needs a Trino server: see the module docs"]
fn rows_are_inserted_in_one_statement() {
    let mut session = session();
    let name = format!("kagi_insert_{}", std::process::id());
    session
        .execute(&query(
            &format!("CREATE TABLE shop.{name} (id bigint, note varchar, at date)"),
            None,
        ))
        .unwrap();
    let catalog = session.catalog().unwrap();
    let table = catalog.table("shop", &name).unwrap().clone();
    let target = kagi_core::EditTarget {
        namespace: Some("shop".into()),
        table: name.clone(),
        columns: table.columns.clone(),
    };
    let row = |id: &str, note: Option<&str>| kagi_core::RowChange::Insert {
        values: vec![
            value(&table, "id", Some(id)),
            value(&table, "note", note),
            value(&table, "at", Some("2026-11-03")),
        ],
    };
    let written = session
        .apply(&target, &[row("1", Some("it's")), row("2", None)])
        .unwrap();
    assert_eq!(written, 2);
    let back = session
        .execute(&query(
            &format!("SELECT note FROM shop.{name} ORDER BY id"),
            None,
        ))
        .unwrap();
    assert_eq!(
        back.rows,
        [vec![Value::Text("it's".into())], vec![Value::Null]]
    );
    session
        .execute(&query(&format!("DROP TABLE shop.{name}"), None))
        .unwrap();
}

fn value(table: &kagi_core::TableDef, column: &str, text: Option<&str>) -> kagi_core::ColumnValue {
    let def = table.columns.iter().find(|c| c.name == column).unwrap();
    kagi_core::ColumnValue {
        column: column.into(),
        data_type: def.data_type.clone(),
        value: text.map(str::to_owned),
        binary: false,
    }
}

#[test]
#[ignore = "needs a Trino server: see the module docs"]
fn explain_reads_the_plan_tree() {
    let mut session = session();
    let statement = explain_sql(
        kagi_core::Dialect::Trino,
        "SELECT city, count(*) FROM shop.customers GROUP BY city",
    )
    .unwrap();
    let result = session.execute(&query(&statement, None)).unwrap();
    let plan = read_plan(kagi_core::Dialect::Trino, &result).unwrap();
    assert_eq!(plan[0].label, "Output");
    assert_ne!(plan[0].children, []);
}

#[test]
#[ignore = "needs a Trino server: see the module docs"]
fn a_views_definition_and_the_queries_running() {
    let mut session = session();
    let view = format!("kagi_view_{}", std::process::id());
    session
        .execute(&query(
            &format!("CREATE VIEW shop.{view} AS SELECT name FROM shop.customers"),
            None,
        ))
        .unwrap();
    let sql = session
        .definition(&kagi_core::DbObject::View {
            namespace: "shop".into(),
            name: view.clone(),
        })
        .unwrap();
    assert!(sql.starts_with("CREATE VIEW"), "{sql}");
    assert!(sql.contains("customers"), "{sql}");
    session
        .execute(&query(&format!("DROP VIEW shop.{view}"), None))
        .unwrap();

    let (other, _) = profile();
    let mut other = TrinoDriver.connect(&other, None).unwrap();
    let long = std::thread::spawn(move || {
        other.execute(&query(
            // Long, but streamed: little memory, so a small server copes.
            "SELECT count(*) FROM tpch.sf1000.lineitem",
            None,
        ))
    });
    let mut found = None;
    for _ in 0..50 {
        let activity = session.activity().unwrap().unwrap();
        assert!(activity.iter().any(|a| a.own), "this listing is its own");
        found = activity
            .into_iter()
            .find(|a| !a.own && a.query.contains("sf1000"));
        if found.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let found = found.expect("the long query is listed");
    assert!(
        session.kill(&found.id, kagi_core::Kill::Session).is_err(),
        "no sessions to close"
    );
    session.kill(&found.id, kagi_core::Kill::Query).unwrap();
    let ended = long.join().unwrap();
    assert!(ended.is_err(), "stopped: {ended:?}");
}
