//! What differs on Apache Doris; ignored unless `KAGI_TEST_DORIS` names a server.

use kagi_core::{
    AlterTarget, ColumnValue, CompareOp, DbObject, Filter, Kill, NewColumn, Planner,
    StructureChange, TableKind, Value, alter_statements, explain_sql, read_plan,
};

use super::{
    tests::{self, Scratch, profile_from, run},
    *,
};

fn profile() -> (ConnectionProfile, Option<String>) {
    let url = std::env::var("KAGI_TEST_DORIS").expect("set KAGI_TEST_DORIS to run these tests");
    profile_from(&url)
}

fn scratch(name: &'static str) -> Scratch {
    let (profile, password) = profile();
    tests::scratch(&profile, password.as_deref(), name)
}

fn tables(db: &mut Scratch) {
    let one = "DISTRIBUTED BY HASH(id) BUCKETS 1 PROPERTIES ('replication_num' = '1')";
    run(
        &mut **db,
        &format!(
            "CREATE TABLE users (id INT NOT NULL, name VARCHAR(50) DEFAULT 'n', \
             amount DECIMAL(10, 2), tags ARRAY<STRING>, doc JSON) UNIQUE KEY(id) {one}"
        ),
    );
    run(
        &mut **db,
        &format!("CREATE TABLE logs (id INT, msg STRING) DUPLICATE KEY(id) {one}"),
    );
    run(
        &mut **db,
        &format!("CREATE TABLE totals (id INT, n BIGINT SUM) AGGREGATE KEY(id) {one}"),
    );
    run(
        &mut **db,
        "INSERT INTO users VALUES (1, 'a', 1.50, ['x'], '{\"k\":1}'), (2, 'b', 4.50, [], '{}')",
    );
}

#[test]
fn the_version_comment_names_it() {
    assert_eq!(
        Server::of("5.7.99", "Doris version doris-3.0.5-rc01-e277cfb83f"),
        Server::Doris
    );
    assert_eq!(
        doris_detail("errCode = 2, detailMessage = \nmismatched input 'TO'"),
        "mismatched input 'TO'"
    );
    assert_eq!(doris_detail("Unknown column 'x'"), "Unknown column 'x'");
}

#[test]
#[ignore = "needs an Apache Doris server: see the module docs"]
fn its_catalog_keys_unique_tables_only_and_leaves_its_own_out() {
    let mut db = scratch("kagi_doris_catalog");
    tables(&mut db);
    run(&mut *db, "CREATE VIEW names AS SELECT name FROM users");
    assert_eq!(db.database_type(), Some(kagi_core::DORIS));
    let (server, password) = profile();
    let catalog = MysqlDriver(Engine::Mysql)
        .connect(&server, password.as_deref())
        .unwrap()
        .catalog()
        .unwrap();
    let names: Vec<&str> = catalog.namespaces.iter().map(|n| n.name.as_str()).collect();
    assert!(names.contains(&"kagi_doris_catalog"), "{names:?}");
    assert!(!names.contains(&"__internal_schema"), "{names:?}");
    let key = |table: &str| -> Vec<String> {
        catalog
            .table("kagi_doris_catalog", table)
            .expect("listed")
            .columns
            .iter()
            .filter(|c| c.primary_key)
            .map(|c| c.name.clone())
            .collect()
    };
    assert_eq!(key("users"), ["id"], "a unique key is its primary key");
    assert!(
        key("logs").is_empty() && key("totals").is_empty(),
        "never updated"
    );
    assert_eq!(
        catalog.table("kagi_doris_catalog", "names").unwrap().kind,
        TableKind::View
    );
    let root = catalog.roles.iter().find(|r| r.name == "root@%").unwrap();
    assert!(root.superuser);
    let structure = db.structure(Some("kagi_doris_catalog"), "users").unwrap();
    assert!(structure.columns[0].primary_key);
    assert_eq!(structure.columns[1].default.as_deref(), Some("'n'"));
}

#[test]
#[ignore = "needs an Apache Doris server: see the module docs"]
fn pages_filter_count_and_cut_with_values_written_in() {
    let mut db = scratch("kagi_doris_browse");
    tables(&mut db);
    let catalog = db.catalog().unwrap();
    let request = BrowseRequest {
        namespace: Some("kagi_doris_browse".into()),
        table: catalog.table("kagi_doris_browse", "users").unwrap().clone(),
        sort: Vec::new(),
        filters: vec![vec![(
            "name".into(),
            Filter::Compare(CompareOp::Eq, "it's \\ b".into()),
        )]],
        offset: 0,
        limit: 10,
    };
    run(
        &mut *db,
        "INSERT INTO users (id, name) VALUES (3, 'it''s \\\\ b')",
    );
    let page = db.browse(&request).unwrap();
    assert_eq!(page.rows.len(), 1, "quotes and backslashes escaped");
    assert_eq!(page.rows[0][0], Value::Int(3));
    assert_eq!(db.count(&request).unwrap(), 1);
    // The row limit is the server's, with no prepare to check it by.
    let cut = db
        .execute(&QueryRequest {
            text: "SELECT * FROM users".into(),
            row_limit: Some(2),
        })
        .unwrap();
    assert_eq!(cut.rows.len(), 2);
    assert!(cut.truncated);
    assert!(
        db.execute(&QueryRequest {
            text: "SELECT 1 UNION SELECT 2".into(),
            row_limit: Some(10),
        })
        .is_ok()
    );
}

#[test]
#[ignore = "needs an Apache Doris server: see the module docs"]
fn a_save_mixes_inserts_with_updates_and_is_all_or_nothing() {
    let mut db = scratch("kagi_doris_apply");
    tables(&mut db);
    let catalog = db.catalog().unwrap();
    let table = catalog.table("kagi_doris_apply", "users").unwrap();
    let loaded = run(&mut *db, "SELECT * FROM users ORDER BY id");
    let target = EditTarget::for_result(Some("kagi_doris_apply"), table, &loaded).unwrap();
    let cv = |column: &str, value: Option<&str>| ColumnValue {
        column: column.into(),
        data_type: table
            .columns
            .iter()
            .find(|c| c.name == column)
            .unwrap()
            .data_type
            .clone(),
        value: value.map(str::to_owned),
        binary: false,
    };
    let written = db
        .apply(
            &target,
            &[
                RowChange::Update {
                    key: vec![cv("id", Some("1"))],
                    set: vec![
                        cv("name", Some("z")),
                        cv("tags", Some("[\"p\", \"q\"]")),
                        cv("doc", Some("{\"b\":2}")),
                    ],
                },
                RowChange::Insert {
                    values: vec![cv("id", Some("3")), cv("name", Some("new"))],
                },
                RowChange::Delete {
                    key: vec![cv("id", Some("2"))],
                },
            ],
        )
        .unwrap();
    assert_eq!(written, 3);
    let rows = run(
        &mut *db,
        "SELECT id, name, tags, doc FROM users ORDER BY id",
    )
    .rows;
    assert_eq!(
        rows,
        [
            vec![
                Value::Int(1),
                Value::Text("z".into()),
                Value::Text("[\"p\", \"q\"]".into()),
                Value::Text("{\"b\":2}".into()),
            ],
            vec![
                Value::Int(3),
                Value::Text("new".into()),
                Value::Null,
                Value::Null
            ],
        ]
    );

    let failed = db.apply(
        &target,
        &[
            RowChange::Update {
                key: vec![cv("id", Some("1"))],
                set: vec![cv("name", Some("lost"))],
            },
            RowChange::Delete {
                key: vec![cv("id", Some("42"))],
            },
        ],
    );
    assert!(matches!(failed, Err(Error::Query(_))), "{failed:?}");
    let name = &run(&mut *db, "SELECT name FROM users WHERE id = 1").rows[0][0];
    assert_eq!(name, &Value::Text("z".into()));

    run(&mut *db, "BEGIN");
    run(&mut *db, "UPDATE users SET name = 'open' WHERE id = 3");
    let failed = db.apply_in_transaction(
        &target,
        &[RowChange::Delete {
            key: vec![cv("id", Some("42"))],
        }],
    );
    assert!(
        matches!(&failed, Err(Error::Query(why)) if why.contains("Apache Doris can't undo only")),
        "{failed:?}"
    );
    assert_eq!(db.in_transaction(), Some(false));
    let name = &run(&mut *db, "SELECT name FROM users WHERE id = 3").rows[0][0];
    assert_eq!(name, &Value::Text("new".into()), "rolled back whole");
}

#[test]
#[ignore = "needs an Apache Doris server: see the module docs"]
fn columns_are_added_renamed_and_dropped() {
    let mut db = scratch("kagi_doris_alter");
    tables(&mut db);
    let columns = db
        .structure(Some("kagi_doris_alter"), "users")
        .unwrap()
        .columns;
    let target = AlterTarget {
        namespace: Some("kagi_doris_alter"),
        table: "users",
        columns: &columns,
    };
    let plan = alter_statements(
        Planner::Doris,
        &target,
        &[
            StructureChange::AddColumn(NewColumn {
                name: "note".into(),
                data_type: "VARCHAR(20)".into(),
                nullable: true,
                default: None,
            }),
            StructureChange::RenameColumn {
                from: "note".into(),
                to: "remark".into(),
            },
            StructureChange::DropColumn("amount".into()),
        ],
    )
    .unwrap();
    db.alter(&plan).unwrap();
    let names: Vec<String> = db
        .structure(Some("kagi_doris_alter"), "users")
        .unwrap()
        .columns
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["id", "name", "tags", "doc", "remark"]);
}

#[test]
#[ignore = "needs an Apache Doris server: see the module docs"]
fn explain_views_users_activity_and_read_only() {
    let mut db = scratch("kagi_doris_more");
    tables(&mut db);
    run(&mut *db, "CREATE VIEW names AS SELECT name FROM users");
    let plan = run(
        &mut *db,
        &explain_sql(
            Planner::Doris,
            "SELECT name, count(*) FROM users WHERE amount > 1 GROUP BY name",
        )
        .unwrap(),
    );
    let steps = read_plan(Planner::Doris, &plan).unwrap();
    assert_eq!(steps[0].label, "PhysicalResultSink");
    assert!(!steps[0].children.is_empty(), "{steps:?}");

    let view = db
        .definition(&DbObject::View {
            namespace: "kagi_doris_more".into(),
            name: "names".into(),
        })
        .unwrap();
    assert!(view.starts_with("CREATE VIEW `names`"), "{view}");
    let root = db.definition(&DbObject::Role("root@%".into())).unwrap();
    assert!(
        root.starts_with("CREATE USER 'root'@'%'") && root.contains("GRANT"),
        "{root}"
    );

    let activity = db.activity().unwrap().expect("listed");
    let own = activity.iter().find(|a| a.own).expect("this one");
    assert_eq!(own.user, "root");
    assert!(db.kill("1; DROP DATABASE x", Kill::Query).is_err());

    // It would take the setting and go on writing, so it isn't sent.
    db.set_read_only(true).unwrap();
    db.set_read_only(false).unwrap();
}

#[test]
#[ignore = "needs an Apache Doris server and mysqldump: see the module docs"]
fn a_database_is_dumped_and_restored() {
    let (base, password) = profile();
    let base = ConnectionProfile {
        database_type: Some(kagi_core::DORIS.into()),
        ..base
    };
    let mut from = scratch("kagi_doris_dump_from");
    tables(&mut from);
    let into = scratch("kagi_doris_dump_into");
    let on = |database: &str| ConnectionProfile {
        database: Some(database.into()),
        ..base.clone()
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("shop.sql");
    let cancel = std::sync::atomic::AtomicBool::new(false);
    for (database, job) in [
        ("kagi_doris_dump_from", kagi_core::DumpJob::Dump),
        ("kagi_doris_dump_into", kagi_core::DumpJob::Restore),
    ] {
        crate::run_tool(
            &on(database),
            password.as_deref(),
            job,
            &file,
            &mut |_| {},
            &cancel,
        )
        .unwrap();
    }
    let mut into = into;
    let names = run(&mut *into, "SELECT name FROM users ORDER BY id");
    assert_eq!(
        names.rows,
        [[Value::Text("a".into())], [Value::Text("b".into())]]
    );
}
