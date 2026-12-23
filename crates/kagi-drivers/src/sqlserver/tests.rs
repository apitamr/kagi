//! Integration tests against a real server; ignored unless `KAGI_TEST_SQLSERVER` names one.

use kagi_core::{
    BrowseRequest, Catalog, ColumnValue, CompareOp, ConnectionId, Direction, Filter, RoutineKind,
    TableKind, UrlDraft, explain_sql, read_plan,
};

use super::*;

fn profile(database: Option<&str>) -> (ConnectionProfile, Option<String>) {
    let url = std::env::var("KAGI_TEST_SQLSERVER")
        .expect("set KAGI_TEST_SQLSERVER to run the SQL Server integration tests");
    let url = UrlDraft::parse(&url).expect("a sqlserver:// URL");
    let mut draft = url.draft;
    draft.database = database.unwrap_or_default().to_owned();
    let profile = draft
        .build(ConnectionId("ss".into()))
        .expect("a complete URL");
    (profile, url.password)
}

#[test]
fn an_ipv6_host_is_dialled_and_named_in_one_pair_of_brackets() {
    let draft = kagi_core::ProfileDraft {
        host: "[::1]".into(),
        port: "1433".into(),
        username: "sa".into(),
        ..kagi_core::ProfileDraft::new(kagi_core::Engine::Sqlserver)
    };
    let profile = draft.build(ConnectionId("ss".into())).unwrap();
    let dial = Dial::new(&profile, None);
    assert_eq!(dial.address, "[::1]:1433");
    assert_eq!(dial.place, "[::1]:1433");
}

fn connect(database: Option<&str>) -> Box<dyn Session> {
    let (profile, password) = profile(database);
    SqlserverDriver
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
        let mut admin = connect(None);
        drop_database(&mut *admin, name);
        run(&mut *admin, &format!("CREATE DATABASE {name}"));
        Self {
            session: connect(Some(name)),
            name,
        }
    }
}

fn drop_database(session: &mut dyn Session, name: &str) {
    let _ = session.execute(&QueryRequest {
        text: format!(
            "IF DB_ID('{name}') IS NOT NULL BEGIN \
             ALTER DATABASE {name} SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE {name}; END"
        ),
        row_limit: None,
    });
}

impl Drop for Scratch {
    fn drop(&mut self) {
        drop_database(&mut *connect(None), self.name);
    }
}

fn seed(session: &mut dyn Session) {
    for sql in [
        "CREATE SCHEMA sales",
        "CREATE TABLE sales.customers (id int IDENTITY PRIMARY KEY, name nvarchar(50) NOT NULL, \
         city nvarchar(40) NULL, score decimal(10, 2) NOT NULL DEFAULT ((0)), \
         photo varbinary(max) NULL)",
        "CREATE INDEX by_city ON sales.customers (city, name)",
        "CREATE TABLE sales.orders (id int PRIMARY KEY, customer int NOT NULL \
         CONSTRAINT orders_customer FOREIGN KEY REFERENCES sales.customers (id) ON DELETE CASCADE)",
        "INSERT INTO sales.customers (name, city, score) VALUES \
         (N'Ana', N'Lima', 10.5), (N'Bo', NULL, 7), (N'Çy', N'Oslo', 12.25), (N'Di', N'lima', 3)",
        "CREATE VIEW sales.limeños AS SELECT * FROM sales.customers WHERE city = N'Lima'",
        "CREATE PROCEDURE sales.archive @before date AS SELECT @before",
        "CREATE FUNCTION sales.twice (@n int) RETURNS int AS BEGIN RETURN @n * 2 END",
        "CREATE SEQUENCE sales.tickets AS bigint START WITH 100 INCREMENT BY 5",
    ] {
        run(session, sql);
    }
}

fn request(catalog: &Catalog) -> BrowseRequest {
    BrowseRequest {
        namespace: Some("sales".into()),
        table: catalog.table("sales", "customers").unwrap().clone(),
        sort: Vec::new(),
        filters: Vec::new(),
        offset: 0,
        limit: 100,
    }
}

#[test]
#[ignore = "needs a SQL Server: see the module docs"]
fn catalog_structure_browse_and_count() {
    let mut db = Scratch::new("kagi_ss_catalog");
    seed(&mut *db.session);
    let catalog = db.session.catalog().unwrap();
    let sales = catalog
        .namespaces
        .iter()
        .find(|ns| ns.name == "sales")
        .unwrap();
    let customers = sales.tables.iter().find(|t| t.name == "customers").unwrap();
    let column = |name: &str| customers.columns.iter().find(|c| c.name == name).unwrap();
    assert!(column("id").primary_key);
    assert_eq!(column("name").data_type, "nvarchar(50)");
    assert_eq!(column("score").data_type, "decimal(10,2)");
    assert_eq!(column("photo").data_type, "varbinary(max)");
    assert!(column("city").nullable && !column("name").nullable);
    let view = sales.tables.iter().find(|t| t.name == "limeños").unwrap();
    assert_eq!(view.kind, TableKind::View);
    let kinds: Vec<_> = sales
        .routines
        .iter()
        .map(|r| (r.name.as_str(), r.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("archive", RoutineKind::Procedure),
            ("twice", RoutineKind::Function)
        ]
    );
    assert_eq!(sales.sequences, ["tickets"]);
    assert!(catalog.namespaces.iter().any(|ns| ns.name == "dbo"));

    let structure = db.session.structure(Some("sales"), "customers").unwrap();
    let score = structure
        .columns
        .iter()
        .find(|c| c.name == "score")
        .unwrap();
    assert_eq!(score.default.as_deref(), Some("0"));
    let city_index = structure
        .indexes
        .iter()
        .find(|i| i.name == "by_city")
        .unwrap();
    assert_eq!(city_index.columns, ["city", "name"]);
    assert!(structure.indexes.iter().any(|i| i.primary));
    let orders = db.session.structure(Some("sales"), "orders").unwrap();
    let key = &orders.foreign_keys[0];
    assert_eq!(
        (
            key.name.as_deref(),
            key.ref_table.as_str(),
            key.on_delete.as_str()
        ),
        (Some("orders_customer"), "customers", "CASCADE")
    );
    let keys = db
        .session
        .foreign_keys("sales")
        .unwrap()
        .unwrap_or_default();
    assert!(
        keys.iter().any(|k| k.table == "orders" && &k.key == key),
        "{keys:?}"
    );

    let mut browse = request(&catalog);
    browse.sort = vec![("id".into(), Direction::Descending)];
    browse.limit = 2;
    let page = db.session.browse(&browse).unwrap();
    assert_eq!(
        page.rows.len(),
        3,
        "one more than the page, to tell there are more"
    );
    assert_eq!(page.rows[0][1], Value::Text("Di".into()));
    browse.offset = 2;
    assert_eq!(
        db.session.browse(&browse).unwrap().rows[0][1],
        Value::Text("Bo".into())
    );

    let mut filtered = request(&catalog);
    filtered.filters = vec![vec![("city".into(), Filter::Contains("LIM".into()))]];
    assert_eq!(
        db.session.count(&filtered).unwrap(),
        2,
        "case as the collation has it"
    );
    filtered.filters = vec![vec![(
        "score".into(),
        Filter::Compare(CompareOp::Ge, "10".into()),
    )]];
    assert_eq!(db.session.count(&filtered).unwrap(), 2);
}

#[test]
#[ignore = "needs a SQL Server: see the module docs"]
fn databases_and_definitions() {
    let mut db = Scratch::new("kagi_ss_definitions");
    seed(&mut *db.session);
    let catalog = db.session.catalog().unwrap();
    let sales = catalog
        .namespaces
        .iter()
        .find(|ns| ns.name == "sales")
        .unwrap();
    let databases = db.session.databases().unwrap().unwrap();
    assert_eq!(databases.current, db.name);
    assert!(databases.names.iter().any(|name| name == "master"));

    let routine = sales.routines[1].clone();
    let definition = db
        .session
        .definition(&DbObject::Routine {
            namespace: "sales".into(),
            routine,
        })
        .unwrap();
    assert!(definition.contains("RETURN @n * 2"), "{definition}");
    let sequence = db
        .session
        .definition(&DbObject::Sequence {
            namespace: "sales".into(),
            name: "tickets".into(),
        })
        .unwrap();
    assert!(
        sequence.contains("START WITH 100") && sequence.contains("INCREMENT BY 5"),
        "{sequence}"
    );
}

#[test]
#[ignore = "needs a SQL Server: see the module docs"]
fn values_of_every_common_type() {
    let mut session = connect(None);
    let row = &run(
        &mut *session,
        "SELECT CAST(7 AS tinyint), CAST(-9007199254740993 AS bigint), CAST(1.5 AS float), \
         CAST(1.25 AS decimal(10, 2)), CAST(1 AS bit), N'añb', NULL, CAST('2026-10-09' AS date), \
         CAST('2026-10-09 12:00:00.123' AS datetime2(3)), CAST('12:30:00' AS time(0)), \
         CAST('2026-10-09 12:00:00 +07:00' AS datetimeoffset(0)), \
         CAST('6F9619FF-8B86-D011-B42D-00C04FC964FF' AS uniqueidentifier), CAST(0x00FF AS varbinary(2)), \
         CAST(12.3456 AS money)",
    )
    .rows[0];
    assert_eq!(row[0], Value::Int(7));
    assert_eq!(row[1], Value::Int(-9_007_199_254_740_993));
    assert_eq!(row[2], Value::Float(1.5));
    assert_eq!(row[3], Value::Text("1.25".into()));
    assert_eq!(row[4], Value::Bool(true));
    assert_eq!(row[5], Value::Text("añb".into()));
    assert_eq!(row[6], Value::Null);
    assert_eq!(row[7], Value::Text("2026-10-09".into()));
    assert_eq!(row[8], Value::Text("2026-10-09 12:00:00.123".into()));
    assert_eq!(row[9], Value::Text("12:30:00".into()));
    assert_eq!(row[10], Value::Text("2026-10-09 12:00:00 +07:00".into()));
    assert_eq!(
        row[11],
        Value::Text("6F9619FF-8B86-D011-B42D-00C04FC964FF".into())
    );
    assert_eq!(row[12], Value::Bytes(vec![0, 255]));
    assert_eq!(row[13], Value::Float(12.3456), "money comes as a double");
}

#[test]
#[ignore = "needs a SQL Server: see the module docs"]
fn edits_are_all_or_nothing_and_limits_hold() {
    let mut db = Scratch::new("kagi_ss_edits");
    seed(&mut *db.session);
    let catalog = db.session.catalog().unwrap();
    let target = EditTarget {
        namespace: Some("sales".into()),
        table: "customers".into(),
        columns: catalog.table("sales", "customers").unwrap().columns.clone(),
    };
    let value = |column: &str, data_type: &str, value: Option<&str>| ColumnValue {
        column: column.into(),
        data_type: data_type.into(),
        value: value.map(str::to_owned),
        binary: false,
    };
    let id = |n: &str| vec![value("id", "int", Some(n))];
    let changes = [
        RowChange::Update {
            key: id("1"),
            set: vec![
                value("score", "decimal(10,2)", Some("99.5")),
                value("city", "nvarchar(40)", None),
            ],
        },
        RowChange::Insert {
            values: vec![
                value("name", "nvarchar(50)", Some("Ed")),
                value("score", "decimal(10,2)", Some("1")),
            ],
        },
        RowChange::Delete { key: id("2") },
    ];
    assert_eq!(db.session.apply(&target, &changes).unwrap(), 3);
    let ana = run(
        &mut *db.session,
        "SELECT score, city FROM sales.customers WHERE id = 1",
    );
    assert_eq!(ana.rows[0], [Value::Text("99.50".into()), Value::Null]);

    let stale = [
        RowChange::Update {
            key: id("3"),
            set: vec![value("name", "nvarchar(50)", Some("Zed"))],
        },
        RowChange::Delete { key: id("2") },
    ];
    assert!(db.session.apply(&target, &stale).is_err());
    let cy = run(
        &mut *db.session,
        "SELECT name FROM sales.customers WHERE id = 3",
    );
    assert_eq!(cy.rows[0][0], Value::Text("Çy".into()), "rolled back");

    let cut = db
        .session
        .execute(&QueryRequest {
            text: "SELECT TOP 50 object_id FROM sys.all_objects".into(),
            row_limit: Some(10),
        })
        .unwrap();
    assert_eq!((cut.rows.len(), cut.truncated), (10, true));
    let updated = run(
        &mut *db.session,
        "UPDATE sales.customers SET score = score + 1",
    );
    assert_eq!(updated.rows_affected, Some(4), "Ana, Çy, Di and Ed");
    let Err(Error::Query(message)) = db.session.execute(&QueryRequest {
        text: "SELECT * FROM sales.nope".into(),
        row_limit: None,
    }) else {
        panic!("a missing table is the server's refusal");
    };
    assert!(message.contains("nope"), "{message}");
}

#[test]
#[ignore = "needs a SQL Server: see the module docs"]
fn edits_join_an_open_transaction_and_undo_only_themselves() {
    let mut db = Scratch::new("kagi_ss_joined");
    run(
        &mut *db.session,
        "CREATE TABLE t (id int PRIMARY KEY, n int)",
    );
    run(&mut *db.session, "INSERT INTO t VALUES (1, 1), (2, 2)");
    let catalog = db.session.catalog().unwrap();
    let target = EditTarget {
        namespace: Some("dbo".into()),
        table: "t".into(),
        columns: catalog.table("dbo", "t").unwrap().columns.clone(),
    };
    let cv = |column: &str, value: &str| ColumnValue {
        column: column.into(),
        data_type: "int".into(),
        value: Some(value.into()),
        binary: false,
    };
    let set = |id: &str, n: &str| RowChange::Update {
        key: vec![cv("id", id)],
        set: vec![cv("n", n)],
    };
    run(&mut *db.session, "BEGIN TRANSACTION");
    run(&mut *db.session, "DELETE FROM t WHERE id = 2");
    assert_eq!(
        db.session
            .apply_in_transaction(&target, &[set("1", "10")])
            .unwrap(),
        1
    );
    assert!(
        db.session
            .apply_in_transaction(&target, &[set("1", "0"), set("42", "0")])
            .is_err()
    );
    let rows = run(&mut *db.session, "SELECT id, n FROM t").rows;
    assert_eq!(rows, [[Value::Int(1), Value::Int(10)]], "still open");
    run(&mut *db.session, "ROLLBACK");
    let rows = run(&mut *db.session, "SELECT n FROM t ORDER BY id").rows;
    assert_eq!(
        rows,
        [[Value::Int(1)], [Value::Int(2)]],
        "nothing committed"
    );

    // XACT_ABORT rolls the whole transaction back on an error: it says so.
    run(&mut *db.session, "SET XACT_ABORT ON");
    run(&mut *db.session, "BEGIN TRANSACTION");
    let Err(Error::Query(message)) = db
        .session
        .apply_in_transaction(&target, &[set("1", "not a number")])
    else {
        panic!("a value SQL Server refuses fails");
    };
    assert!(message.contains("rolled the whole"), "{message}");
    assert_eq!(db.session.in_transaction(), Some(false));
}

#[test]
#[ignore = "needs a SQL Server: see the module docs"]
fn a_running_statement_is_stopped_and_listed() {
    let mut session = connect(None);
    let mut watcher = connect(None);
    let list = watcher.activity().unwrap().unwrap();
    assert!(list.iter().any(|a| a.own));
    assert!(
        list.iter().filter(|a| !a.own).count() >= 1,
        "the other session is listed"
    );

    let canceller = session.canceller();
    let stop = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(800));
        canceller.cancel().unwrap();
    });
    let started = std::time::Instant::now();
    let waited = session.execute(&QueryRequest {
        text: "WAITFOR DELAY '00:00:30'".into(),
        row_limit: None,
    });
    stop.join().unwrap();
    assert!(waited.is_err(), "stopped, not finished");
    assert!(started.elapsed() < Duration::from_secs(20));
    let after = session.execute(&QueryRequest {
        text: "SELECT 1".into(),
        row_limit: None,
    });
    assert!(matches!(after, Err(Error::Lost(_))), "{after:?}");
}

#[test]
#[ignore = "needs a SQL Server: see the module docs"]
fn explain_plans_without_running_and_turns_the_setting_off() {
    let mut db = Scratch::new("kagi_ss_explain");
    seed(&mut *db.session);
    let session = &mut *db.session;
    let explain = |session: &mut dyn Session, statement: &str| {
        let text = explain_sql(Dialect::Sqlserver, statement).unwrap();
        session
            .execute(&QueryRequest {
                text,
                row_limit: Some(10_000),
            })
            .and_then(|answer| read_plan(Dialect::Sqlserver, &answer))
    };
    let plan = explain(
        session,
        "SELECT c.name, o.id FROM sales.customers c JOIN sales.orders o ON o.customer = c.id \
         WHERE c.city = N'Lima'",
    )
    .unwrap();
    let labels = format!("{plan:#?}");
    assert!(labels.contains("on customers c"), "{labels}");
    assert!(plan[0].cost.is_some() && plan[0].rows.is_some(), "{labels}");

    let plan = explain(session, "DELETE FROM sales.customers").unwrap();
    assert!(format!("{plan:#?}").contains("Delete"), "{plan:#?}");
    let count = run(session, "SELECT count(*) FROM sales.customers");
    assert_eq!(count.rows[0][0], Value::Int(4));

    assert!(explain(session, "SELECT * FROM no_such_table").is_err());
    let after = run(session, "SELECT name FROM sales.customers WHERE id = 1");
    assert_eq!(after.rows, [vec![Value::Text("Ana".into())]]);
}

#[test]
#[ignore = "needs a SQL Server: see the module docs"]
fn a_wrong_password_says_so_when_connecting() {
    let (profile, _) = profile(None);
    let Err(Error::Connection(message)) = SqlserverDriver.connect(&profile, Some("wrong")) else {
        panic!("a wrong password fails the connect");
    };
    assert!(
        message.contains("Login failed") && !message.contains("wrong"),
        "{message}"
    );
}
