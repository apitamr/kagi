//! Tests on DuckDB files in a temporary folder: no server needed.

use kagi_core::{
    BrowseRequest, ColumnValue, CompareOp, ConnectionId, Direction, EditTarget, Filter,
    RoutineKind, TableKind, TlsOptions, Value,
};

use super::*;

fn open(dir: &tempfile::TempDir, setup: &str) -> DuckdbSession {
    let path = dir.path().join("shop.duckdb");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(setup).unwrap();
    drop(conn);
    DuckdbSession::open(&path, "shop.duckdb").unwrap()
}

fn run(session: &mut DuckdbSession, sql: &str) -> ResultSet {
    session
        .execute(&QueryRequest {
            text: sql.into(),
            row_limit: Some(1000),
        })
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

fn profile(host: &str) -> ConnectionProfile {
    ConnectionProfile {
        group: None,
        id: ConnectionId("duck".into()),
        name: "duck".into(),
        engine: Engine::Duckdb,
        host: host.into(),
        port: None,
        database: None,
        username: None,
        password: None,
        color: None,
        srv: false,
        ssh: None,
        tls: TlsOptions::default(),
        safe_mode: kagi_core::SafeMode::Off,
        commit: kagi_core::CommitMode::Auto,
        via: None,
        database_type: None,
        object_store: None,
        mqtt: None,
        nats: None,
        kafka: None,
    }
}

#[test]
fn a_missing_file_is_never_created() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("typo.duckdb");
    let Err(Error::Connection(message)) =
        DuckdbDriver.connect(&profile(&missing.to_string_lossy()), None)
    else {
        panic!("a missing file fails to open");
    };
    assert!(message.contains("does not exist"), "{message}");
    assert!(!missing.exists());

    let not_duck = dir.path().join("notes.txt");
    std::fs::write(&not_duck, "hello").unwrap();
    assert!(matches!(
        DuckdbDriver.connect(&profile(&not_duck.to_string_lossy()), None),
        Err(Error::Connection(_))
    ));
}

#[test]
fn catalog_lists_tables_views_keys_macros_and_sequences() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(
        &dir,
        "CREATE TABLE users (id INTEGER PRIMARY KEY, name VARCHAR NOT NULL, note VARCHAR);
         CREATE TABLE orders (id BIGINT PRIMARY KEY, user_id INTEGER REFERENCES users (id), total DECIMAL(8,2));
         CREATE INDEX by_user ON orders (user_id);
         CREATE VIEW big AS SELECT * FROM orders WHERE total > 100;
         CREATE MACRO twice(n) AS n * 2;
         CREATE SEQUENCE serial;
         CREATE SCHEMA staging; CREATE TABLE staging.raw (line VARCHAR);",
    );
    let catalog = db.catalog().unwrap();
    let levenshtein = catalog.functions.iter().find(|f| f.name == "levenshtein");
    assert!(
        levenshtein.is_some_and(|f| f.args.starts_with('(') && f.args.len() > 2),
        "DuckDB's own functions with their parameters: {levenshtein:?}"
    );
    let names: Vec<_> = catalog
        .namespaces
        .iter()
        .map(|ns| ns.name.as_str())
        .collect();
    assert_eq!(names, ["main", "staging"]);
    let main = &catalog.namespaces[0];
    let tables: Vec<_> = main
        .tables
        .iter()
        .map(|t| (t.name.as_str(), t.kind))
        .collect();
    assert_eq!(
        tables,
        [
            ("big", TableKind::View),
            ("orders", TableKind::Table),
            ("users", TableKind::Table)
        ]
    );
    let users = catalog.table("main", "users").unwrap();
    assert!(users.columns[0].primary_key && users.columns[0].data_type == "INTEGER");
    assert!(!users.columns[1].nullable && users.columns[2].nullable);
    assert_eq!(main.routines[0].name, "twice");
    assert_eq!(main.routines[0].kind, RoutineKind::Function);
    assert_eq!(main.routines[0].arguments, "n");
    assert_eq!(main.sequences, ["serial"]);

    let orders = db.structure(None, "orders").unwrap();
    assert!(orders.indexes[0].primary && orders.indexes[0].columns == ["id"]);
    assert!(
        orders
            .indexes
            .iter()
            .any(|i| i.name == "by_user" && i.columns == ["user_id"])
    );
    let key = &orders.foreign_keys[0];
    assert_eq!(
        (key.columns.clone(), key.ref_table.as_str()),
        (vec!["user_id".to_owned()], "users")
    );
    assert_eq!(key.ref_columns, ["id"]);
    let keys = db.foreign_keys("main").unwrap().unwrap_or_default();
    assert!(
        keys.iter().any(|k| k.table == "orders" && &k.key == key),
        "{keys:?}"
    );

    let macro_sql = db
        .definition(&DbObject::Routine {
            namespace: "main".into(),
            routine: main.routines[0].clone(),
        })
        .unwrap();
    assert!(
        macro_sql.starts_with("CREATE MACRO \"main\".\"twice\"(n) AS"),
        "{macro_sql}"
    );
    let sequence = db
        .definition(&DbObject::Sequence {
            namespace: "main".into(),
            name: "serial".into(),
        })
        .unwrap();
    assert!(
        sequence.to_uppercase().contains("CREATE SEQUENCE"),
        "{sequence}"
    );
}

#[test]
fn a_view_s_definition_saves_back_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = open(
        &dir,
        "CREATE TABLE t (a INTEGER); INSERT INTO t VALUES (1); CREATE VIEW v AS SELECT a FROM t;",
    );
    let view = DbObject::View {
        namespace: "main".into(),
        name: "v".into(),
    };
    let sql = session.definition(&view).unwrap();
    assert!(sql.to_uppercase().starts_with("CREATE VIEW"), "{sql}");
    let edited = sql.replace("a FROM", "a + 1 AS a FROM");
    let plan = kagi_core::replace_plan(kagi_core::Dialect::Duckdb, &view, &edited)
        .unwrap()
        .plan;
    session.alter(&plan).unwrap();
    let rows = run(&mut session, "SELECT a FROM v").rows;
    assert_eq!(rows[0][0], Value::Int(2));
}

#[test]
fn values_of_every_common_type() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(&dir, "CREATE TABLE t (x INTEGER)");
    let row = run(
        &mut db,
        "SELECT 42::INTEGER, 170141183460469231731687303715884105727::HUGEINT, 12.50::DECIMAL(8,2), \
         1.5::DOUBLE, TIMESTAMP '2026-10-07 09:05:03.12', DATE '2026-10-07', TIME '09:05:03', \
         INTERVAL 3 DAY, '\\x00\\xFF'::BLOB, 'Zürich 🐕', [1, 2], {'a': 1}, true, NULL::INTEGER",
    )
    .rows
    .remove(0);
    assert_eq!(row[0], Value::Int(42));
    assert_eq!(
        row[1],
        Value::Text("170141183460469231731687303715884105727".into())
    );
    assert_eq!(row[2], Value::Text("12.50".into()));
    assert_eq!(row[3], Value::Float(1.5));
    assert_eq!(row[4], Value::Text("2026-10-07 09:05:03.12".into()));
    assert_eq!(row[5], Value::Text("2026-10-07".into()));
    assert_eq!(row[6], Value::Text("09:05:03".into()));
    assert_eq!(row[7], Value::Text("3 days".into()));
    assert_eq!(row[8], Value::Bytes(vec![0, 255]));
    assert_eq!(row[9], Value::Text("Zürich 🐕".into()));
    assert_eq!(row[10], Value::Text("[1, 2]".into()));
    assert_eq!(row[11], Value::Text("{'a': 1}".into()));
    assert_eq!(row[12], Value::Bool(true));
    assert_eq!(row[13], Value::Null);
}

#[test]
fn limits_changes_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(&dir, "CREATE TABLE n (v INTEGER)");
    let written = run(&mut db, "INSERT INTO n SELECT * FROM range(5)");
    assert_eq!(written.rows_affected, Some(5));
    assert_eq!(written.columns.len(), 0);
    let cut = db
        .execute(&QueryRequest {
            text: "SELECT v FROM n ORDER BY v".into(),
            row_limit: Some(2),
        })
        .unwrap();
    assert_eq!((cut.rows.len(), cut.truncated), (2, true));
    let returned = run(&mut db, "DELETE FROM n WHERE v = 0 RETURNING v");
    assert_eq!(returned.rows, [[Value::Int(0)]], "RETURNING shows its rows");
    let Err(Error::Query(message)) = db.execute(&QueryRequest {
        text: "SELECT nope FROM n".into(),
        row_limit: None,
    }) else {
        panic!("an unknown column is DuckDB's error");
    };
    assert!(message.contains("nope"), "{message}");
    assert!(db.server_version().is_some_and(|v| v.starts_with('v')));
}

#[test]
fn browse_pages_sorts_and_filters_with_typed_comparisons() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(
        &dir,
        "CREATE TABLE t (id INTEGER PRIMARY KEY, name VARCHAR, amount DECIMAL(8,2), seen DATE);
         INSERT INTO t SELECT i, 'Row ' || i, i * 1.5, DATE '2026-01-01' + i::INTEGER FROM range(1, 26) r(i);
         INSERT INTO t VALUES (26, NULL, NULL, NULL);",
    );
    let catalog = db.catalog().unwrap();
    let mut request = BrowseRequest {
        namespace: Some("main".into()),
        table: catalog.table("main", "t").unwrap().clone(),
        sort: Vec::new(),
        filters: Vec::new(),
        offset: 20,
        limit: 10,
    };
    let ids =
        |result: &ResultSet| -> Vec<Value> { result.rows.iter().map(|r| r[0].clone()).collect() };
    let page = db.browse(&request).unwrap();
    assert_eq!(ids(&page), (21..=26).map(Value::Int).collect::<Vec<_>>());
    assert_eq!(db.count(&request).unwrap(), 26);

    request.offset = 0;
    request.sort = vec![("amount".into(), Direction::Descending)];
    request.filters = vec![vec![
        ("amount".into(), Filter::Compare(CompareOp::Lt, "6".into())),
        (
            "seen".into(),
            Filter::Compare(CompareOp::Ge, "2026-01-02".into()),
        ),
    ]];
    assert_eq!(
        ids(&db.browse(&request).unwrap()),
        [3, 2, 1].map(Value::Int)
    );
    request.sort.clear();
    request.filters = vec![vec![("name".into(), Filter::Contains("row 1".into()))]];
    assert_eq!(db.count(&request).unwrap(), 11, "ILIKE ignores case");
    request.filters = vec![vec![("name".into(), Filter::IsNull)]];
    assert_eq!(ids(&db.browse(&request).unwrap()), [Value::Int(26)]);
}

#[test]
fn apply_casts_text_to_each_type_and_is_all_or_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(
        &dir,
        "CREATE TABLE t (id INTEGER PRIMARY KEY, amount DECIMAL(8,2), seen DATE, data BLOB);
         INSERT INTO t VALUES (1, 1.00, NULL, NULL), (2, 2.00, NULL, NULL);",
    );
    let catalog = db.catalog().unwrap();
    let table = catalog.table("main", "t").unwrap();
    let loaded = run(&mut db, "SELECT * FROM t ORDER BY id");
    let target = EditTarget::for_result(Some("main"), table, &loaded).unwrap();
    let cv = |column: &str, value: Option<&str>| ColumnValue {
        column: column.into(),
        data_type: table
            .columns
            .iter()
            .find(|c| c.name == column)
            .map_or_default(|c| c.data_type.clone()),
        value: value.map(str::to_owned),
        binary: column == "data",
    };
    let written = db
        .apply(
            &target,
            &[
                RowChange::Delete {
                    key: vec![cv("id", Some("2"))],
                },
                RowChange::Update {
                    key: vec![cv("id", Some("1"))],
                    set: vec![
                        cv("amount", Some("19.95")),
                        cv("seen", Some("2026-10-07")),
                        cv("data", Some("text as bytes")),
                    ],
                },
                RowChange::Insert {
                    values: vec![cv("id", Some("3"))],
                },
            ],
        )
        .unwrap();
    assert_eq!(written, 3);
    let rows = run(&mut db, "SELECT id, amount, seen, data FROM t ORDER BY id").rows;
    assert_eq!(
        rows[0],
        [
            Value::Int(1),
            Value::Text("19.95".into()),
            Value::Text("2026-10-07".into()),
            Value::Bytes(b"text as bytes".to_vec())
        ]
    );
    assert_eq!(rows.len(), 2);

    let failed = db.apply(
        &target,
        &[
            RowChange::Update {
                key: vec![cv("id", Some("1"))],
                set: vec![cv("amount", Some("0"))],
            },
            RowChange::Delete {
                key: vec![cv("id", Some("42"))],
            },
        ],
    );
    assert!(matches!(failed, Err(Error::Query(_))));
    let amount = run(&mut db, "SELECT amount FROM t WHERE id = 1").rows;
    assert_eq!(amount, [[Value::Text("19.95".into())]], "rolled back");
}

#[test]
fn edits_join_an_open_transaction_and_a_failure_rolls_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(
        &dir,
        "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER);
         INSERT INTO t VALUES (1, 1), (2, 2);",
    );
    let catalog = db.catalog().unwrap();
    let table = catalog.table("main", "t").unwrap();
    let loaded = run(&mut db, "SELECT * FROM t ORDER BY id");
    let target = EditTarget::for_result(Some("main"), table, &loaded).unwrap();
    let cv = |column: &str, value: &str| ColumnValue {
        column: column.into(),
        data_type: "INTEGER".into(),
        value: Some(value.into()),
        binary: false,
    };
    let set = |id: &str, n: &str| RowChange::Update {
        key: vec![cv("id", id)],
        set: vec![cv("n", n)],
    };
    run(&mut db, "BEGIN TRANSACTION");
    assert_eq!(
        db.apply_in_transaction(&target, &[set("1", "10")]).unwrap(),
        1
    );
    let Err(Error::Query(message)) = db.apply_in_transaction(&target, &[set("42", "0")]) else {
        panic!("a missing row fails");
    };
    assert!(message.contains("rolled back"), "{message}");
    let rows = run(&mut db, "SELECT n FROM t ORDER BY id").rows;
    assert_eq!(rows, [[Value::Int(1)], [Value::Int(2)]], "all of it undone");
}

#[test]
fn a_running_query_is_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir, "CREATE TABLE t (x INTEGER)");
    let canceller = db.canceller();
    let session = std::sync::Arc::new(std::sync::Mutex::new(db));
    let running = {
        let session = session.clone();
        std::thread::spawn(move || {
            session.lock().unwrap().execute(&QueryRequest {
                text: "SELECT count(*) FROM range(100000000000) a".into(),
                row_limit: None,
            })
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    canceller.cancel().unwrap();
    let result = running.join().unwrap();
    assert!(matches!(result, Err(Error::Query(_))), "{result:?}");
}

#[test]
fn explain_reads_the_query_plan() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = open(
        &dir,
        "CREATE TABLE u (id INTEGER PRIMARY KEY, city TEXT);
         CREATE TABLE o (id INTEGER PRIMARY KEY, u INTEGER);
         INSERT INTO u SELECT range, 'c' || (range % 10) FROM range(100);
         INSERT INTO o SELECT range, range % 100 FROM range(500);",
    );
    let sql = kagi_core::explain_sql(
        kagi_core::Dialect::Duckdb,
        "SELECT u.city, count(*) FROM u JOIN o ON o.u = u.id GROUP BY u.city;",
    )
    .unwrap();
    let plan = kagi_core::read_plan(kagi_core::Dialect::Duckdb, &run(&mut session, &sql)).unwrap();
    let mut labels = Vec::new();
    let mut steps: Vec<&kagi_core::PlanStep> = plan.iter().collect();
    while let Some(step) = steps.pop() {
        labels.push(step.label.clone());
        steps.extend(&step.children);
    }
    assert!(labels.iter().any(|l| l == "Hash join"), "{labels:?}");
    assert!(
        labels.iter().any(|l| l == "Seq scan on shop.main.o"),
        "{labels:?}"
    );
}

#[test]
fn alter_changes_the_structure_all_or_nothing() {
    use kagi_core::{AlterTarget, NewColumn, StructureChange, alter_statements};
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(
        &dir,
        "CREATE TABLE t (id INTEGER PRIMARY KEY, name VARCHAR, score DOUBLE);
         INSERT INTO t VALUES (1, 'a', 1.5);",
    );
    let columns = db.structure(Some("main"), "t").unwrap().columns;
    let target = AlterTarget {
        namespace: Some("main"),
        table: "t",
        columns: &columns,
    };
    let plan =
        |changes: &[StructureChange]| alter_statements(Dialect::Duckdb, &target, changes).unwrap();
    let changes = [
        StructureChange::AddColumn(NewColumn {
            name: "age".into(),
            data_type: "INTEGER".into(),
            nullable: true,
            default: Some("0".into()),
        }),
        StructureChange::RenameColumn {
            from: "score".into(),
            to: "points".into(),
        },
        StructureChange::SetType {
            column: "points".into(),
            data_type: "VARCHAR".into(),
        },
        StructureChange::SetNullable {
            column: "name".into(),
            nullable: false,
        },
        StructureChange::SetDefault {
            column: "name".into(),
            default: Some("'x'".into()),
        },
        StructureChange::AddIndex {
            name: "t_name".into(),
            columns: vec!["name".into()],
            unique: false,
        },
    ];
    db.alter(&plan(&changes)).unwrap();
    let structure = db.structure(Some("main"), "t").unwrap();
    let names: Vec<(&str, &str, bool)> = structure
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.data_type.as_str(), c.nullable))
        .collect();
    assert_eq!(
        names,
        [
            ("id", "INTEGER", false),
            ("name", "VARCHAR", false),
            ("points", "VARCHAR", true),
            ("age", "INTEGER", true)
        ]
    );
    assert_eq!(
        run(&mut db, "SELECT age, points FROM t").rows[0],
        [Value::Int(0), Value::Text("1.5".into())]
    );

    let failing = plan(&[
        StructureChange::DropIndex("t_name".into()),
        StructureChange::DropColumn("nope".into()),
    ]);
    assert!(matches!(db.alter(&failing), Err(Error::Query(_))));
    let structure = db.structure(Some("main"), "t").unwrap();
    assert!(
        structure.indexes.iter().any(|i| i.name == "t_name"),
        "rolled back"
    );
}

#[test]
fn a_table_without_a_key_gets_one() {
    use kagi_core::{AlterTarget, StructureChange, alter_statements};
    let dir = tempfile::tempdir().unwrap();
    let mut db = open(
        &dir,
        "CREATE TABLE t (code VARCHAR NOT NULL, name VARCHAR);
         INSERT INTO t VALUES ('a', 'x');",
    );
    let columns = db.structure(Some("main"), "t").unwrap().columns;
    let target = AlterTarget {
        namespace: Some("main"),
        table: "t",
        columns: &columns,
    };
    let add = [StructureChange::AddPrimaryKey(vec!["code".into()])];
    db.alter(&alter_statements(Dialect::Duckdb, &target, &add).unwrap())
        .unwrap();
    let structure = db.structure(Some("main"), "t").unwrap();
    let keyed: Vec<&str> = structure
        .columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(keyed, ["code"]);
}
