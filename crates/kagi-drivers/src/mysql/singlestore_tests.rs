//! What differs on `SingleStore`; ignored unless `KAGI_TEST_SINGLESTORE` names a server.

use kagi_core::{
    AlterTarget, ColumnValue, DbObject, NewColumn, Planner, RoutineKind, StructureChange, Value,
    alter_statements,
};

use super::{
    tests::{self, Scratch, dump_round_trip, profile_from, run},
    *,
};

fn profile() -> (ConnectionProfile, Option<String>) {
    let url = std::env::var("KAGI_TEST_SINGLESTORE")
        .expect("set KAGI_TEST_SINGLESTORE to run these tests");
    profile_from(&url)
}

fn scratch(name: &'static str) -> Scratch {
    let (profile, password) = profile();
    tests::scratch(&profile, password.as_deref(), name)
}

#[test]
fn the_version_comment_names_it() {
    let comment =
        "SingleStoreDB source distribution (compatible; MySQL Enterprise & MySQL Commercial)";
    assert_eq!(Server::of("5.7.32", comment), Server::Singlestore);
    assert_eq!(
        Server::of("5.5.58", "MemSQL source distribution"),
        Server::Singlestore
    );
    assert_eq!(
        Server::of("8.0.36", "MySQL Community Server - GPL"),
        Server::Mysql
    );
    assert_eq!(Server::of("11.4.2-MariaDB", ""), Server::Mariadb);
}

#[test]
#[ignore = "needs a SingleStore server: see the module docs"]
fn it_says_what_it_is_and_lists_only_the_user_s_databases() {
    let mut db = scratch("kagi_s2_catalog");
    assert_eq!(db.database_type(), Some(kagi_core::SINGLESTORE));
    run(
        &mut *db,
        "CREATE TABLE t (id INT PRIMARY KEY, a INT, twice AS a * 2 PERSISTED INT)",
    );
    let catalog = db.catalog().unwrap();
    let table = catalog.table("kagi_s2_catalog", "t").unwrap();
    let keys: Vec<_> = table
        .columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(keys, ["id"]);
    let structure = db.structure(Some("kagi_s2_catalog"), "t").unwrap();
    let names: Vec<_> = structure.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "a", "twice"]);

    let (profile, password) = profile();
    let mut server = MysqlDriver(Engine::Mysql)
        .connect(&profile, password.as_deref())
        .unwrap();
    let names: Vec<_> = server
        .catalog()
        .unwrap()
        .namespaces
        .into_iter()
        .map(|n| n.name)
        .collect();
    assert!(names.contains(&"kagi_s2_catalog".to_owned()), "{names:?}");
    assert!(
        !names.iter().any(|n| n == "memsql" || n == "cluster"),
        "{names:?}"
    );
}

#[test]
#[ignore = "needs a SingleStore server: see the module docs"]
fn a_failed_save_in_a_transaction_rolls_the_whole_one_back() {
    let mut db = scratch("kagi_s2_joined");
    run(&mut *db, "CREATE TABLE t (id INT PRIMARY KEY, n INT)");
    run(&mut *db, "INSERT INTO t VALUES (1, 1), (2, 2)");
    let catalog = db.catalog().unwrap();
    let table = catalog.table("kagi_s2_joined", "t").unwrap();
    let loaded = run(&mut *db, "SELECT * FROM t ORDER BY id");
    let target = EditTarget::for_result(Some("kagi_s2_joined"), table, &loaded).unwrap();
    let cv = |column: &str, value: &str| ColumnValue {
        column: column.into(),
        data_type: String::new(),
        value: Some(value.into()),
        binary: false,
    };
    let set = |id: &str, n: &str| RowChange::Update {
        key: vec![cv("id", id)],
        set: vec![cv("n", n)],
    };
    run(&mut *db, "START TRANSACTION");
    assert_eq!(db.in_transaction(), Some(true));
    assert_eq!(
        db.apply_in_transaction(&target, &[set("1", "10")]).unwrap(),
        1
    );
    let failed = db
        .apply_in_transaction(&target, &[set("2", "0"), set("42", "0")])
        .unwrap_err();
    assert!(failed.to_string().contains("rolled back"), "{failed}");
    assert_eq!(db.in_transaction(), Some(false));
    let rows = run(&mut *db, "SELECT n FROM t ORDER BY id").rows;
    assert_eq!(rows, [[Value::Int(1)], [Value::Int(2)]], "nothing kept");
}

#[test]
#[ignore = "needs a SingleStore server: see the module docs"]
fn explain_reads_its_plan() {
    let mut db = scratch("kagi_s2_explain");
    run(
        &mut *db,
        "CREATE TABLE users (id INT PRIMARY KEY, city VARCHAR(10))",
    );
    run(
        &mut *db,
        "INSERT INTO users VALUES (1, 'a'), (2, 'b'), (3, 'a')",
    );
    let sql = kagi_core::explain_sql(Planner::Singlestore, "SELECT * FROM users WHERE city = 'a'")
        .unwrap();
    let plan = kagi_core::read_plan(Planner::Singlestore, &run(&mut *db, &sql)).unwrap();
    let mut labels = Vec::new();
    let mut steps: Vec<_> = plan.iter().collect();
    while let Some(step) = steps.pop() {
        labels.push(step.label.clone());
        steps.extend(&step.children);
    }
    assert!(
        labels
            .iter()
            .any(|l| l.ends_with("on kagi_s2_explain.users")),
        "{labels:?}"
    );
}

#[test]
#[ignore = "needs a SingleStore server: see the module docs"]
fn views_and_procedures_save_back() {
    let mut db = scratch("kagi_s2_replace");
    run(&mut *db, "CREATE VIEW v AS SELECT 1 AS a");
    run(
        &mut *db,
        "CREATE PROCEDURE p() AS BEGIN ECHO SELECT 1 AS a; END",
    );
    for (object, check) in [
        (
            DbObject::View {
                namespace: "kagi_s2_replace".into(),
                name: "v".into(),
            },
            "SELECT a FROM v",
        ),
        (
            DbObject::Routine {
                namespace: "kagi_s2_replace".into(),
                routine: kagi_core::Routine {
                    name: "p".into(),
                    kind: RoutineKind::Procedure,
                    arguments: String::new(),
                },
            },
            "CALL p()",
        ),
    ] {
        let sql = db.definition(&object).unwrap();
        let edited = sql.replacen("1 AS", "2 AS", 1);
        assert_ne!(sql, edited, "{sql}");
        let plan = kagi_core::replace_plan(Planner::Singlestore, &object, &edited)
            .unwrap()
            .plan;
        db.alter(&plan).unwrap_or_else(|e| panic!("{edited}: {e}"));
        assert_eq!(run(&mut *db, check).rows[0][0], Value::Int(2), "{object:?}");
    }
}

#[test]
#[ignore = "needs a SingleStore server: see the module docs"]
fn columns_are_added_renamed_and_dropped() {
    let mut db = scratch("kagi_s2_alter");
    run(
        &mut *db,
        "CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(20))",
    );
    let structure = db.structure(Some("kagi_s2_alter"), "t").unwrap();
    let target = AlterTarget {
        namespace: Some("kagi_s2_alter"),
        table: "t",
        columns: &structure.columns,
    };
    let changes = [
        StructureChange::AddColumn(NewColumn {
            name: "city".into(),
            data_type: "varchar(10)".into(),
            nullable: true,
            default: Some("'x'".into()),
        }),
        StructureChange::RenameColumn {
            from: "name".into(),
            to: "full name".into(),
        },
        StructureChange::SetDefault {
            column: "city".into(),
            default: Some("'y'".into()),
        },
        StructureChange::DropColumn("city".into()),
    ];
    let plan = alter_statements(Planner::Singlestore, &target, &changes).unwrap();
    db.alter(&plan).unwrap();
    let names: Vec<_> = db
        .structure(Some("kagi_s2_alter"), "t")
        .unwrap()
        .columns
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["id", "full name"]);
}

#[test]
#[ignore = "needs a SingleStore server and mysqldump: see the module docs"]
fn a_database_is_dumped_and_restored() {
    let (base, password) = profile();
    let base = ConnectionProfile {
        database_type: Some(kagi_core::SINGLESTORE.into()),
        ..base
    };
    dump_round_trip(
        &base,
        password.as_deref(),
        "kagi_s2_dump_from",
        "kagi_s2_dump_into",
    );
}
