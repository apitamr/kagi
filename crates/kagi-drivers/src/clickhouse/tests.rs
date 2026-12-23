//! Integration tests against a real server; ignored unless `KAGI_TEST_CLICKHOUSE` names one.

use kagi_core::{
    BrowseRequest, Catalog, CompareOp, ConnectionId, Direction, EditTarget, Filter, QueryRequest,
    TableKind, UrlDraft, explain_sql, read_plan,
};

use super::*;

fn profile() -> (ConnectionProfile, Option<String>) {
    let url = std::env::var("KAGI_TEST_CLICKHOUSE")
        .expect("set KAGI_TEST_CLICKHOUSE to run the ClickHouse integration tests");
    let url = UrlDraft::parse(&url).expect("a clickhouse:// URL");
    let profile = url
        .draft
        .build(ConnectionId("ch".into()))
        .expect("a complete URL");
    (profile, url.password)
}

fn connect() -> Box<dyn Session> {
    let (profile, password) = profile();
    ClickhouseDriver
        .connect(&profile, password.as_deref())
        .unwrap()
}

fn run(session: &mut dyn Session, sql: &str) -> ResultSet {
    session
        .execute(&QueryRequest {
            text: sql.into(),
            row_limit: Some(1000),
        })
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

struct Scratch {
    session: Box<dyn Session>,
    name: &'static str,
}

impl Scratch {
    fn new(name: &'static str) -> Self {
        let mut session = connect();
        run(&mut *session, &format!("DROP DATABASE IF EXISTS {name}"));
        run(&mut *session, &format!("CREATE DATABASE {name}"));
        Self { session, name }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = self.session.execute(&QueryRequest {
            text: format!("DROP DATABASE IF EXISTS {}", self.name),
            row_limit: None,
        });
    }
}

fn seed(db: &mut Scratch) {
    let name = db.name;
    run(
        &mut *db.session,
        &format!(
            "CREATE TABLE {name}.users (id UInt64, name String, city Nullable(String), \
             score Decimal(10, 2), INDEX by_city city TYPE bloom_filter GRANULARITY 1) \
             ENGINE = MergeTree ORDER BY (id, name) PRIMARY KEY id"
        ),
    );
    run(
        &mut *db.session,
        &format!(
            "INSERT INTO {name}.users VALUES (1, 'Ana', 'Lima', 10.5), (2, 'Bo', NULL, 7), \
             (3, 'Cy', 'Oslo', 12.25), (4, 'Di', 'lima', 3)"
        ),
    );
    run(
        &mut *db.session,
        &format!("CREATE VIEW {name}.`limeños` AS SELECT * FROM {name}.users"),
    );
}

fn request(catalog: &Catalog, namespace: &str) -> BrowseRequest {
    BrowseRequest {
        namespace: Some(namespace.into()),
        table: catalog.table(namespace, "users").unwrap().clone(),
        sort: Vec::new(),
        filters: Vec::new(),
        offset: 0,
        limit: 100,
    }
}

#[test]
#[ignore = "needs a ClickHouse server: see the module docs"]
fn catalog_structure_browse_and_count() {
    let mut db = Scratch::new("kagi_ch_catalog");
    seed(&mut db);
    let catalog = db.session.catalog().unwrap();
    let ns = catalog
        .namespaces
        .iter()
        .find(|ns| ns.name == db.name)
        .expect("the database is a namespace");
    let users = ns.tables.iter().find(|t| t.name == "users").unwrap();
    assert_eq!(users.kind, TableKind::Table);
    let city = users.columns.iter().find(|c| c.name == "city").unwrap();
    assert_eq!((city.data_type.as_str(), city.nullable), ("String", true));
    assert!(
        users.columns.iter().all(|c| !c.primary_key),
        "no unique key: read-only"
    );
    let view = ns.tables.iter().find(|t| t.name == "limeños").unwrap();
    assert_eq!(view.kind, TableKind::View);

    let structure = db.session.structure(Some(db.name), "users").unwrap();
    let id = &structure.columns[0];
    assert!(id.primary_key);
    let names: Vec<&str> = structure.indexes.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["PRIMARY KEY", "ORDER BY", "by_city (bloom_filter)"]);

    let mut browse = request(&catalog, db.name);
    browse.sort = vec![("id".into(), Direction::Descending)];
    let page = db.session.browse(&browse).unwrap();
    assert_eq!(page.rows[0][0], Value::Int(4));
    let mut filtered = request(&catalog, db.name);
    filtered.filters = vec![vec![("city".into(), Filter::Contains("LIM".into()))]];
    assert_eq!(db.session.count(&filtered).unwrap(), 2);
    filtered.filters = vec![vec![(
        "score".into(),
        Filter::Compare(CompareOp::Ge, "10".into()),
    )]];
    assert_eq!(db.session.count(&filtered).unwrap(), 2);
    let page = db.session.browse(&filtered).unwrap();
    assert_eq!(page.rows.len(), 2);
}

#[test]
#[ignore = "needs a ClickHouse server: see the module docs"]
fn values_of_every_common_type() {
    let mut session = connect();
    let row = &run(
        &mut *session,
        "SELECT toUInt8(7), toInt64(-9007199254740993), toUInt64(18446744073709551615), \
         toFloat64(1.5), toDecimal64(1.25, 2), true, 'text', NULL, toDate('2026-10-09'), \
         toDateTime64('2026-10-09 12:00:00.123', 3), [1, 2], map('a', 1), \
         toUUID('00000000-0000-0000-0000-000000000001')",
    )
    .rows[0];
    assert_eq!(row[0], Value::Int(7));
    assert_eq!(row[1], Value::Int(-9_007_199_254_740_993));
    assert_eq!(row[2], Value::Text("18446744073709551615".into()));
    assert_eq!(row[3], Value::Float(1.5));
    assert_eq!(row[4], Value::Text("1.25".into()));
    assert_eq!(row[5], Value::Bool(true));
    assert_eq!(row[6], Value::Text("text".into()));
    assert_eq!(row[7], Value::Null);
    assert_eq!(row[8], Value::Text("2026-10-09".into()));
    assert_eq!(row[9], Value::Text("2026-10-09 12:00:00.123".into()));
    assert_eq!(row[10], Value::Text("[1,2]".into()));
    assert_eq!(row[11], Value::Text("{\"a\":1}".into()));
    assert_eq!(
        row[12],
        Value::Text("00000000-0000-0000-0000-000000000001".into())
    );
}

#[test]
#[ignore = "needs a ClickHouse server: see the module docs"]
fn limits_inserts_and_errors() {
    let mut db = Scratch::new("kagi_ch_writes");
    seed(&mut db);
    let cut = db
        .session
        .execute(&QueryRequest {
            text: "SELECT number FROM numbers(1000000)".into(),
            row_limit: Some(10),
        })
        .unwrap();
    assert_eq!((cut.rows.len(), cut.truncated), (10, true));

    let target = EditTarget {
        namespace: Some(db.name.into()),
        table: "users".into(),
        columns: Vec::new(),
    };
    let value = |column: &str, value: Option<&str>| ColumnValue {
        column: column.into(),
        data_type: String::new(),
        value: value.map(str::to_owned),
        binary: false,
    };
    let rows = [
        RowChange::Insert {
            values: vec![
                value("id", Some("5")),
                value("name", Some("tab\there\nand a \\ line")),
                value("city", None),
                value("score", Some("1.5")),
            ],
        },
        RowChange::Insert {
            values: vec![
                value("id", Some("6")),
                value("name", Some("Ed")),
                value("city", Some("Rome")),
                value("score", Some("2")),
            ],
        },
    ];
    assert_eq!(db.session.apply(&target, &rows).unwrap(), 2);
    let saved = run(
        &mut *db.session,
        "SELECT name, city FROM kagi_ch_writes.users WHERE id = 5",
    );
    assert_eq!(
        saved.rows[0],
        [Value::Text("tab\there\nand a \\ line".into()), Value::Null]
    );

    let update = RowChange::Update {
        key: vec![value("id", Some("1"))],
        set: vec![value("name", Some("Zed"))],
    };
    assert!(matches!(
        db.session.apply(&target, &[update]),
        Err(Error::Query(_))
    ));

    let refused = db.session.execute(&QueryRequest {
        text: "SELECT * FROM kagi_ch_writes.nope".into(),
        row_limit: None,
    });
    let Err(Error::Query(message)) = refused else {
        panic!("a missing table is the server's refusal");
    };
    assert!(
        message.contains("nope") && !message.contains("version"),
        "{message}"
    );

    db.session.set_read_only(true).unwrap();
    let insert = QueryRequest {
        text: "INSERT INTO kagi_ch_writes.users (id, name, score) VALUES (9, 'x', 1)".into(),
        row_limit: None,
    };
    assert!(
        db.session.execute(&insert).is_err(),
        "read-only refuses writes"
    );
    db.session.set_read_only(false).unwrap();
    assert_eq!(db.session.execute(&insert).unwrap().rows_affected, Some(1));
}

#[test]
#[ignore = "needs a ClickHouse server: see the module docs"]
fn explain_reads_the_query_plan() {
    let mut db = Scratch::new("kagi_ch_explain");
    seed(&mut db);
    let sql = explain_sql(
        Dialect::Clickhouse,
        "SELECT name FROM kagi_ch_explain.users WHERE id = 2",
    )
    .unwrap();
    let plan = read_plan(Dialect::Clickhouse, &run(&mut *db.session, &sql)).unwrap();
    let mut labels = Vec::new();
    let mut steps: Vec<&kagi_core::PlanStep> = plan.iter().collect();
    while let Some(step) = steps.pop() {
        labels.push(step.label.clone());
        steps.extend(&step.children);
    }
    assert!(
        labels.iter().any(|l| l == "ReadFromMergeTree"),
        "{labels:?}"
    );
}

#[test]
#[ignore = "needs a ClickHouse server: see the module docs"]
fn a_running_query_is_stopped_and_listed() {
    let mut session = connect();
    let canceller = session.canceller();
    let stop = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        canceller.cancel().unwrap();
    });
    let started = std::time::Instant::now();
    let long = session.execute(&QueryRequest {
        text: "SELECT sum(number) FROM numbers(100000000000)".into(),
        row_limit: None,
    });
    stop.join().unwrap();
    assert!(long.is_err(), "stopped, not finished");
    assert!(started.elapsed() < Duration::from_secs(20));

    let mut watcher = connect();
    let list = watcher.activity().unwrap().unwrap();
    assert!(
        list.iter()
            .any(|a| a.own && a.query.contains("system.processes"))
    );
}

#[test]
#[ignore = "needs a ClickHouse server: see the module docs"]
fn a_wrong_password_says_so_when_connecting() {
    let (profile, _) = profile();
    let Err(Error::Connection(message)) = ClickhouseDriver.connect(&profile, Some("wrong")) else {
        panic!("a wrong password fails the connect");
    };
    assert!(!message.contains("wrong"), "never the password: {message}");
}
