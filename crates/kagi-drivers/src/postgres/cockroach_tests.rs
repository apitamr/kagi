//! Integration tests of what differs on `CockroachDB` (`KAGI_TEST_COCKROACH`).

use kagi_core::{
    AlterTarget, DbObject, Kill, NewColumn, Planner, StructureChange, Value, alter_statements,
    explain_sql, read_plan,
};

use super::tests::{Scratch, profile_from, run, scratch};
use super::*;

fn profile() -> ConnectionProfile {
    profile_from("KAGI_TEST_COCKROACH")
}

fn session_with_schema(schema: &'static str) -> Scratch {
    scratch(&profile(), schema)
}

#[test]
#[ignore = "needs a CockroachDB server: see the module docs"]
fn the_catalog_leaves_cockroach_s_own_schemas_and_database_out() {
    let mut db = session_with_schema("kagi_crdb_catalog");
    run(
        &mut *db,
        "CREATE TABLE kagi_crdb_catalog.users (id INT PRIMARY KEY, name STRING)",
    );
    run(
        &mut *db,
        "CREATE FUNCTION kagi_crdb_catalog.one() RETURNS INT LANGUAGE SQL AS 'SELECT 1'",
    );
    let catalog = db.catalog().unwrap();
    let names: Vec<&str> = catalog.namespaces.iter().map(|n| n.name.as_str()).collect();
    assert!(names.contains(&"kagi_crdb_catalog"), "{names:?}");
    assert!(!names.contains(&"crdb_internal"), "{names:?}");
    assert!(!names.contains(&"pg_extension"), "{names:?}");
    let users = catalog.table("kagi_crdb_catalog", "users").expect("listed");
    assert!(users.columns[0].primary_key);
    let ns = catalog
        .namespaces
        .iter()
        .find(|n| n.name == "kagi_crdb_catalog")
        .unwrap();
    assert_eq!(ns.routines.len(), 1);

    let databases = db.databases().unwrap().expect("a server lists them");
    assert!(!databases.names.iter().any(|name| name == "system"));
    assert!(databases.names.contains(&databases.current));
}

#[test]
#[ignore = "needs a CockroachDB server: see the module docs"]
fn a_structure_change_failing_midway_changes_nothing() {
    let mut db = session_with_schema("kagi_crdb_alter");
    run(
        &mut *db,
        "CREATE TABLE kagi_crdb_alter.users (id INT PRIMARY KEY, name STRING)",
    );
    let columns = db
        .structure(Some("kagi_crdb_alter"), "users")
        .unwrap()
        .columns;
    let target = AlterTarget {
        namespace: Some("kagi_crdb_alter"),
        table: "users",
        columns: &columns,
    };
    let failing = alter_statements(
        Dialect::Postgres,
        &target,
        &[
            StructureChange::AddColumn(NewColumn {
                name: "age".into(),
                data_type: "INT".into(),
                nullable: true,
                default: None,
            }),
            StructureChange::DropColumn("nope".into()),
        ],
    )
    .unwrap();
    assert!(matches!(db.alter(&failing), Err(Error::Query(_))));
    let after = db.structure(Some("kagi_crdb_alter"), "users").unwrap();
    assert_eq!(after.columns.len(), 2, "age was rolled back");
}

#[test]
#[ignore = "needs a CockroachDB server: see the module docs"]
fn activity_lists_cockroach_s_sessions_and_kill_ends_one() {
    let mut watcher = PostgresDriver.connect(&profile(), None).expect("connects");
    let mut other = PostgresDriver.connect(&profile(), None).expect("connects");
    let id = match &run(&mut *other, "SELECT current_setting('session_id')").rows[0][0] {
        Value::Text(id) => id.clone(),
        other => panic!("a session id, got {other:?}"),
    };
    let list = watcher.activity().unwrap().expect("a server lists them");
    assert_eq!(list.iter().filter(|a| a.own).count(), 1, "{list:?}");
    assert!(list.iter().any(|a| a.id == id && !a.own), "{list:?}");

    watcher.kill(&id, Kill::Query).unwrap();
    watcher.kill(&id, Kill::Session).unwrap();
    let ended = (0..50).any(|_| {
        let gone = other
            .execute(&QueryRequest {
                text: "SELECT 1".into(),
                row_limit: None,
            })
            .is_err();
        if !gone {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        gone
    });
    assert!(ended, "the session was ended");
    assert!(matches!(
        watcher.kill("not hex", Kill::Session),
        Err(Error::Query(_))
    ));
}

#[test]
#[ignore = "needs a CockroachDB server: see the module docs"]
fn explain_reads_cockroach_s_own_plan() {
    let mut db = session_with_schema("kagi_crdb_explain");
    run(
        &mut *db,
        "CREATE TABLE kagi_crdb_explain.users (id INT PRIMARY KEY, city STRING)",
    );
    assert_eq!(db.database_type(), Some("CockroachDB"));
    let planner = db.database_type().and_then(Planner::of_type);
    assert_eq!(planner, Some(Planner::Cockroach));
    let planner = planner.unwrap_or(Planner::Cockroach);
    let sql = explain_sql(
        planner,
        "SELECT * FROM kagi_crdb_explain.users WHERE id = 1",
    )
    .unwrap();
    let plan = read_plan(planner, &run(&mut *db, &sql)).unwrap();
    assert_eq!(plan[0].label, "scan on users@users_pkey", "{plan:?}");
}

const DUMPED: &[&str] = &[
    "CREATE TABLE owners (id INT PRIMARY KEY, name STRING NOT NULL)",
    "CREATE TABLE pets (id INT PRIMARY KEY, owner_id INT REFERENCES owners (id), \
     name STRING, photo BYTES, tags STRING[], born DATE, meta JSONB)",
    "INSERT INTO owners VALUES (1, 'Ayu'), (2, '山田 O''Brien')",
    "INSERT INTO pets VALUES (1, 2, 'Corgi', '\\x00ff'::BYTES, ARRAY['a','b'], '2026-10-23', \
     '{\"k\": [1, 2]}'), (2, 1, NULL, NULL, NULL, NULL, NULL)",
    "INSERT INTO pets SELECT i, 1, 'p' || i::STRING, NULL, NULL, NULL, NULL \
     FROM generate_series(3, 1203) AS i",
    "CREATE SEQUENCE tickets",
    "CREATE TABLE visits (id INT GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
     pet_id INT REFERENCES pets (id), minutes INT, hours DECIMAL AS (minutes / 60) STORED, \
     ticket INT DEFAULT nextval('tickets'))",
    "INSERT INTO visits (pet_id, minutes) VALUES (1, 30), (2, 90), (1, 45)",
    "DELETE FROM visits WHERE minutes = 90",
    "CREATE TYPE mood AS ENUM ('happy', 'sleepy')",
    "CREATE SCHEMA app",
    "CREATE TABLE app.moods (pet_id INT PRIMARY KEY REFERENCES pets (id), feeling mood)",
    "INSERT INTO app.moods VALUES (1, 'sleepy'), (2, 'happy')",
    "CREATE VIEW app.sleepy AS SELECT pet_id FROM app.moods WHERE feeling = 'sleepy'",
    "CREATE FUNCTION app.sleepers() RETURNS INT LANGUAGE SQL AS \
     'SELECT count(*)::INT FROM app.moods WHERE feeling = ''sleepy'''",
    "CREATE PROCEDURE app.wake() LANGUAGE SQL AS \
     'UPDATE app.moods SET feeling = ''happy'' WHERE true'",
    /*
     * Made before the one it is named after, which it calls: a dump in
     * name order would make it too soon.
     */
    "CREATE FUNCTION app.z_double(x INT) RETURNS INT LANGUAGE SQL AS 'SELECT x * 2'",
    "CREATE FUNCTION app.a_total() RETURNS INT LANGUAGE SQL AS 'SELECT app.z_double(app.sleepers())'",
    "CREATE ROLE IF NOT EXISTS kagi_dump_team",
    "CREATE USER IF NOT EXISTS kagi_dump_reader",
    "GRANT kagi_dump_team TO kagi_dump_reader",
    "GRANT USAGE ON SCHEMA app TO kagi_dump_team",
    "GRANT SELECT ON TABLE app.moods TO kagi_dump_team WITH GRANT OPTION",
    "GRANT EXECUTE ON PROCEDURE app.wake() TO kagi_dump_reader",
    "GRANT CONNECT ON DATABASE kagi_crdb_dump_from TO kagi_dump_team",
    "COMMENT ON TABLE pets IS 'every pet'",
    "COMMENT ON COLUMN pets.name IS 'as called'",
];

const COMPARED: &[&str] = &[
    "SELECT id, name FROM owners ORDER BY id",
    "SELECT id, owner_id, name, encode(photo, 'hex'), tags::STRING, born::STRING, \
     meta::STRING FROM pets WHERE id <= 2 ORDER BY id",
    "SELECT count(*) FROM pets",
    "SELECT id, pet_id, minutes, hours::STRING, ticket FROM visits ORDER BY id",
    "SELECT pet_id, feeling::STRING FROM app.moods ORDER BY pet_id",
    "SELECT pet_id FROM app.sleepy",
    "SELECT app.sleepers()",
    "SELECT app.a_total()",
    "SELECT grantee, privilege_type, is_grantable::STRING FROM [SHOW GRANTS ON TABLE app.moods] \
     WHERE grantee LIKE 'kagi_dump%' ORDER BY 1, 2",
    "SELECT grantee, privilege_type FROM [SHOW GRANTS ON PROCEDURE app.wake] \
     WHERE grantee LIKE 'kagi_dump%'",
    "SELECT comment FROM [SHOW TABLES WITH COMMENT] WHERE table_name = 'pets'",
    "SELECT col_description('pets'::REGCLASS, 3)",
];

#[test]
#[ignore = "needs a CockroachDB server: see the module docs"]
fn a_database_is_dumped_and_restored_by_kagi() {
    let base = profile();
    let mut admin = PostgresDriver.connect(&base, None).expect("connects");
    for name in ["kagi_crdb_dump_from", "kagi_crdb_dump_into"] {
        run(
            &mut *admin,
            &format!("DROP DATABASE IF EXISTS {name} CASCADE"),
        );
        run(&mut *admin, &format!("CREATE DATABASE {name}"));
    }
    let on = |database: &str| ConnectionProfile {
        database: Some(database.into()),
        database_type: Some(kagi_core::COCKROACH.into()),
        ..base.clone()
    };
    let mut from = PostgresDriver
        .connect(&on("kagi_crdb_dump_from"), None)
        .expect("connects");
    for sql in DUMPED {
        run(&mut *from, sql);
    }

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("shop.sql");
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut lines = Vec::new();
    for (database, job) in [
        ("kagi_crdb_dump_from", kagi_core::DumpJob::Dump),
        ("kagi_crdb_dump_into", kagi_core::DumpJob::Restore),
    ] {
        crate::run_tool(
            &on(database),
            None,
            job,
            &file,
            &mut |line| lines.push(line),
            &cancel,
        )
        .unwrap_or_else(|error| panic!("{job:?}: {error}"));
    }
    assert!(lines.iter().any(|l| l == "public.pets"), "{lines:?}");

    let mut into = PostgresDriver
        .connect(&on("kagi_crdb_dump_into"), None)
        .expect("connects");
    let rows = |db: &mut dyn Session, sql: &str| run(db, sql).rows;
    for sql in COMPARED {
        assert_eq!(rows(&mut *into, sql), rows(&mut *from, sql), "{sql}");
    }
    let on_database = |db: &str| {
        format!(
            "SELECT privilege_type FROM [SHOW GRANTS ON DATABASE {db}] \
             WHERE grantee = 'kagi_dump_team'"
        )
    };
    assert_eq!(
        rows(&mut *into, &on_database("kagi_crdb_dump_into")),
        [[Value::Text("CONNECT".into())]]
    );
    let wake = DbObject::Routine {
        namespace: "app".into(),
        routine: into
            .catalog()
            .unwrap()
            .namespaces
            .iter()
            .find(|n| n.name == "app")
            .and_then(|n| n.routines.iter().find(|r| r.name == "wake").cloned())
            .expect("restored"),
    };
    assert!(
        into.definition(&wake)
            .unwrap()
            .starts_with("CREATE PROCEDURE")
    );
    run(&mut *into, "CALL app.wake()");
    assert_eq!(rows(&mut *into, "SELECT app.sleepers()"), [[Value::Int(0)]]);
    let next = "INSERT INTO visits (pet_id, minutes) VALUES (2, 60) RETURNING id, ticket";
    assert_eq!(rows(&mut *into, next), rows(&mut *from, next));
    let keys = rows(
        &mut *into,
        "SELECT count(*) FROM [SHOW CONSTRAINTS FROM pets] WHERE constraint_type = 'FOREIGN KEY'",
    );
    assert_eq!(keys, [[Value::Int(1)]], "the foreign key came back");
    for name in ["kagi_crdb_dump_from", "kagi_crdb_dump_into"] {
        run(&mut *admin, &format!("DROP DATABASE {name} CASCADE"));
    }
    run(
        &mut *admin,
        "DROP ROLE IF EXISTS kagi_dump_reader, kagi_dump_team",
    );
}

#[test]
#[ignore = "needs a CockroachDB server: see the module docs"]
fn a_stopped_dump_leaves_the_file_it_would_replace() {
    let cockroach = ConnectionProfile {
        database_type: Some(kagi_core::COCKROACH.into()),
        ..profile()
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("kept.sql");
    std::fs::write(&file, "the last dump").unwrap();
    let stopped = std::sync::atomic::AtomicBool::new(true);
    let outcome = crate::run_tool(
        &cockroach,
        None,
        kagi_core::DumpJob::Dump,
        &file,
        &mut |_| {},
        &stopped,
    );
    assert!(matches!(outcome, Err(Error::Cancelled)), "{outcome:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "the last dump");
}
