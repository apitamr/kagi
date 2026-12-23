/*!
 * Integration tests of what differs on Vitess (PlanetScale's); ignored
 * unless `KAGI_TEST_VITESS` names a server (see the module docs).
 */

use kagi_core::{ConnectionId, DumpJob, UrlDraft, Value};

use super::*;

/**
 * Held by each test: Vitess makes a keyspace for a database created, and
 * while it does, its other sessions fail to connect ("no healthy tablet").
 */
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn profile() -> (ConnectionProfile, Option<String>) {
    let url = std::env::var("KAGI_TEST_VITESS").expect("set KAGI_TEST_VITESS to run these tests");
    let url = UrlDraft::parse(&url).expect("a mysql:// URL");
    let mut draft = url.draft;
    draft.database = String::new();
    let profile = draft
        .build(ConnectionId("vt".into()))
        .expect("a complete URL");
    (profile, url.password)
}

fn run(session: &mut dyn Session, sql: &str) {
    session
        .execute(&QueryRequest {
            text: sql.into(),
            row_limit: None,
        })
        .unwrap_or_else(|error| panic!("{sql}: {error}"));
}

#[test]
#[ignore = "needs a Vitess server: see the module docs"]
fn the_catalog_lists_vitess_s_databases_by_their_names() {
    let _turn = turn();
    let (base, password) = profile();
    let mut db = MysqlDriver(Engine::Mysql)
        .connect(&base, password.as_deref())
        .expect("connects");
    assert_eq!(db.database_type(), Some(kagi_core::VITESS));
    assert_eq!(
        db.activity().unwrap(),
        None,
        "its process list isn't the clients'"
    );
    run(&mut *db, "DROP DATABASE IF EXISTS kagi_vt_catalog");
    run(&mut *db, "CREATE DATABASE kagi_vt_catalog");
    run(
        &mut *db,
        "CREATE TABLE kagi_vt_catalog.users (id INT PRIMARY KEY, name VARCHAR(20))",
    );
    let catalog = db.catalog().unwrap();
    let names: Vec<&str> = catalog.namespaces.iter().map(|n| n.name.as_str()).collect();
    assert!(names.contains(&"kagi_vt_catalog"), "{names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("vt_") || *n == "_vt"),
        "{names:?}"
    );
    let users = catalog.table("kagi_vt_catalog", "users").expect("listed");
    assert!(users.columns[0].primary_key);

    let on = ConnectionProfile {
        database: Some("kagi_vt_catalog".into()),
        ..base.clone()
    };
    let mut one = MysqlDriver(Engine::Mysql)
        .connect(&on, password.as_deref())
        .expect("connects");
    let catalog = one.catalog().unwrap();
    assert!(catalog.table("kagi_vt_catalog", "users").is_some());
    run(&mut *db, "DROP DATABASE kagi_vt_catalog");
}

#[test]
#[ignore = "needs a Vitess server: see the module docs"]
fn read_only_mode_refuses_writes_on_vitess() {
    let _turn = turn();
    let (base, password) = profile();
    let mut db = MysqlDriver(Engine::Mysql)
        .connect(&base, password.as_deref())
        .expect("connects");
    run(&mut *db, "DROP DATABASE IF EXISTS kagi_vt_read_only");
    run(&mut *db, "CREATE DATABASE kagi_vt_read_only");
    run(
        &mut *db,
        "CREATE TABLE kagi_vt_read_only.t (id INT PRIMARY KEY)",
    );
    db.set_read_only(true).unwrap();
    let write = db.execute(&QueryRequest {
        text: "INSERT INTO kagi_vt_read_only.t VALUES (1)".into(),
        row_limit: None,
    });
    assert!(write.is_err(), "the server refuses it");
    run(&mut *db, "SELECT * FROM kagi_vt_read_only.t");
    db.set_read_only(false).unwrap();
    run(&mut *db, "INSERT INTO kagi_vt_read_only.t VALUES (2)");
    run(&mut *db, "DROP DATABASE kagi_vt_read_only");
}

#[test]
#[ignore = "needs a Vitess server that refuses KILL (vttestserver does)"]
fn stop_says_vitess_refuses_kill() {
    let _turn = turn();
    let (base, password) = profile();
    let db = MysqlDriver(Engine::Mysql)
        .connect(&base, password.as_deref())
        .expect("connects");
    let Err(Error::Connection(message)) = db.canceller().cancel() else {
        panic!("vttestserver refuses KILL");
    };
    assert!(message.contains("doesn't allow KILL"), "{message}");
}

#[test]
#[ignore = "needs a Vitess server and mysqldump: see the module docs"]
fn a_vitess_database_is_dumped_with_mysqldump() {
    let _turn = turn();
    let (base, password) = profile();
    let mut db = MysqlDriver(Engine::Mysql)
        .connect(&base, password.as_deref())
        .expect("connects");
    run(&mut *db, "DROP DATABASE IF EXISTS kagi_vt_dump");
    run(&mut *db, "CREATE DATABASE kagi_vt_dump");
    run(
        &mut *db,
        "CREATE TABLE kagi_vt_dump.pets (id INT PRIMARY KEY, name VARCHAR(20))",
    );
    run(
        &mut *db,
        "INSERT INTO kagi_vt_dump.pets VALUES (1, 'Corgi')",
    );
    // As the app passes it on: the type the session found.
    let vitess = ConnectionProfile {
        database_type: db.database_type().map(str::to_owned),
        ..base.clone()
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pets.sql");
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let dump = |profile: &ConnectionProfile| {
        crate::run_tool(
            profile,
            password.as_deref(),
            DumpJob::Dump,
            &file,
            &mut |_| {},
            &cancel,
        )
    };
    assert!(
        matches!(dump(&vitess), Err(Error::Query(m)) if m.contains("one Vitess database")),
        "not the whole server"
    );
    dump(&ConnectionProfile {
        database: Some("kagi_vt_dump".into()),
        ..vitess
    })
    .unwrap();
    let written = std::fs::read_to_string(&file).unwrap();
    assert!(written.contains("CREATE TABLE `pets`"), "{written}");
    assert!(written.contains("'Corgi'"));
    run(&mut *db, "DROP DATABASE kagi_vt_dump");
}

#[test]
#[ignore = "needs a Vitess server: see the module docs"]
fn read_only_mode_leaves_an_open_transaction_open_on_vitess() {
    let _turn = turn();
    let (base, password) = profile();
    let mut db = MysqlDriver(Engine::Mysql)
        .connect(&base, password.as_deref())
        .expect("connects");
    run(&mut *db, "DROP DATABASE IF EXISTS kagi_vt_open");
    run(&mut *db, "CREATE DATABASE kagi_vt_open");
    run(&mut *db, "CREATE TABLE kagi_vt_open.t (id INT PRIMARY KEY)");
    run(&mut *db, "BEGIN");
    run(&mut *db, "INSERT INTO kagi_vt_open.t VALUES (1)");
    db.set_read_only(true).unwrap();
    run(&mut *db, "SELECT * FROM kagi_vt_open.t");
    run(&mut *db, "ROLLBACK");
    db.set_read_only(false).unwrap();
    let left = db
        .execute(&QueryRequest {
            text: "SELECT count(*) FROM kagi_vt_open.t".into(),
            row_limit: None,
        })
        .unwrap();
    assert_eq!(
        left.rows,
        [[Value::Int(0)]],
        "the insert was rolled back, not committed"
    );
    run(&mut *db, "DROP DATABASE kagi_vt_open");
}
