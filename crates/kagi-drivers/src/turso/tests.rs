//! Integration tests against a real libSQL server; ignored unless `KAGI_TEST_TURSO` names one.

use kagi_core::{
    BrowseRequest, ColumnValue, ConnectionId, Direction, EditTarget, Filter, QueryRequest,
    TableKind, UrlDraft,
};

use super::*;

fn connect() -> Box<dyn Session> {
    let url = std::env::var("KAGI_TEST_TURSO")
        .expect("set KAGI_TEST_TURSO to run the Turso integration tests");
    let url = UrlDraft::parse(&url).expect("a libsql:// URL");
    let profile = url
        .draft
        .build(ConnectionId("turso".into()))
        .expect("a complete URL");
    TursoDriver
        .connect(&profile, url.password.as_deref())
        .unwrap()
}

fn query(sql: &str) -> QueryRequest {
    QueryRequest {
        text: sql.into(),
        row_limit: Some(1000),
    }
}

fn run(session: &mut dyn Session, sql: &str) -> ResultSet {
    session
        .execute(&query(sql))
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

struct Scratch {
    session: Box<dyn Session>,
    prefix: &'static str,
    users: String,
}

impl Scratch {
    fn new(prefix: &'static str) -> Self {
        let mut db = Self {
            session: connect(),
            prefix,
            users: format!("{prefix}_users"),
        };
        db.drop_tables();
        let session = &mut *db.session;
        run(
            session,
            &format!(
                "CREATE TABLE {prefix}_users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, \
                 city TEXT DEFAULT 'Lima', photo BLOB)"
            ),
        );
        run(
            session,
            &format!(
                "INSERT INTO {prefix}_users VALUES (1, 'Ana', 'Lima', x'00ff'), \
                 (2, 'Bo', NULL, NULL), (3, 'Cy', 'Oslo', NULL), (4, 'D\u{ed}', 'lima', NULL)"
            ),
        );
        run(
            session,
            &format!("CREATE VIEW {prefix}_people AS SELECT id, name FROM {prefix}_users"),
        );
        db
    }

    fn drop_tables(&mut self) {
        for sql in [
            format!("DROP VIEW IF EXISTS {}_people", self.prefix),
            format!("DROP TABLE IF EXISTS {}_users", self.prefix),
        ] {
            let _ = self.session.execute(&query(&sql));
        }
    }

    fn target(&mut self) -> EditTarget {
        let catalog = self.session.catalog().unwrap();
        let table = catalog.table("main", &self.users).unwrap().clone();
        let result = run(
            &mut *self.session,
            &format!("SELECT * FROM {} ORDER BY id", self.users),
        );
        EditTarget::for_result(Some("main"), &table, &result).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.drop_tables();
    }
}

fn value(column: &str, text: Option<&str>) -> ColumnValue {
    ColumnValue {
        column: column.into(),
        data_type: String::new(),
        value: text.map(str::to_owned),
        binary: false,
    }
}

#[test]
#[ignore = "needs a libSQL server: see the module docs"]
fn catalog_structure_and_types() {
    let mut db = Scratch::new("kagi_turso_catalog");
    let catalog = db.session.catalog().unwrap();
    let users = catalog.table("main", &db.users).unwrap();
    assert_eq!(users.kind, TableKind::Table);
    let names: Vec<&str> = users.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "name", "city", "photo"]);
    assert!(users.columns[0].primary_key);
    assert!(!users.columns[0].nullable, "the rowid is never NULL");
    let view = catalog.table("main", "kagi_turso_catalog_people").unwrap();
    assert_eq!(view.kind, TableKind::View);
    assert_eq!(view.columns.len(), 2);
    assert!(
        catalog.functions.iter().any(|f| f.name == "abs"),
        "{:?}",
        catalog.functions.len()
    );

    let structure = db.session.structure(Some("main"), &db.users).unwrap();
    assert_eq!(structure.columns[2].default.as_deref(), Some("'Lima'"));
    assert!(structure.indexes[0].primary);
    assert!(db.session.foreign_keys("main").unwrap().is_some());

    let definition = db
        .session
        .definition(&DbObject::View {
            namespace: "main".into(),
            name: "kagi_turso_catalog_people".into(),
        })
        .unwrap();
    assert!(definition.starts_with("CREATE VIEW"), "{definition}");

    let rows = run(
        &mut *db.session,
        &format!(
            "SELECT id, name, photo, 1.5 AS f FROM {} WHERE id = 1",
            db.users
        ),
    );
    assert_eq!(rows.columns[0].data_type.as_deref(), Some("INTEGER"));
    assert_eq!(
        rows.rows,
        [vec![
            Value::Int(1),
            Value::Text("Ana".into()),
            Value::Bytes(vec![0, 255]),
            Value::Float(1.5)
        ]]
    );
    assert!(db.session.server_version().unwrap().starts_with("libSQL"));
}

#[test]
#[ignore = "needs a libSQL server: see the module docs"]
fn browse_count_and_the_row_limit() {
    let mut db = Scratch::new("kagi_turso_browse");
    let catalog = db.session.catalog().unwrap();
    let request = BrowseRequest {
        namespace: Some("main".into()),
        table: catalog.table("main", &db.users).unwrap().clone(),
        sort: vec![("name".into(), Direction::Descending)],
        filters: vec![vec![("city".into(), Filter::Contains("ima".into()))]],
        offset: 0,
        limit: 1,
    };
    let page = db.session.browse(&request).unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0][1], Value::Text("D\u{ed}".into()));
    assert_eq!(db.session.count(&request).unwrap(), 2);

    let limited = db
        .session
        .execute(&QueryRequest {
            text: format!("SELECT * FROM {}", db.users),
            row_limit: Some(2),
        })
        .unwrap();
    assert_eq!(limited.rows.len(), 2);
    assert!(limited.truncated);

    let wrote = run(
        &mut *db.session,
        &format!("UPDATE {} SET city = 'Quito' WHERE id > 2", db.users),
    );
    assert_eq!(wrote.rows_affected, Some(2));
    let error = db.session.execute(&query("SELEC 1")).unwrap_err();
    assert!(error.to_string().contains("SELEC"), "{error}");
}

#[test]
#[ignore = "needs a libSQL server: see the module docs"]
fn saves_are_whole_and_keep_bytes() {
    let mut db = Scratch::new("kagi_turso_apply");
    let target = db.target();
    let written = db
        .session
        .apply(
            &target,
            &[
                RowChange::Update {
                    key: vec![value("id", Some("1"))],
                    set: vec![value("name", Some("Ana Mar\u{ed}a"))],
                },
                RowChange::Insert {
                    values: vec![
                        value("id", Some("5")),
                        value("name", Some("Eve")),
                        ColumnValue {
                            binary: true,
                            ..value("photo", Some("hi"))
                        },
                    ],
                },
                RowChange::Delete {
                    key: vec![value("id", Some("2"))],
                },
            ],
        )
        .unwrap();
    assert_eq!(written, 3);
    let rows = run(
        &mut *db.session,
        &format!(
            "SELECT name, photo FROM {} WHERE id IN (1, 5) ORDER BY id",
            db.users
        ),
    );
    assert_eq!(rows.rows[0][0], Value::Text("Ana Mar\u{ed}a".into()));
    assert_eq!(rows.rows[1][1], Value::Bytes(b"hi".to_vec()));

    let failed = db.session.apply(
        &target,
        &[
            RowChange::Update {
                key: vec![value("id", Some("3"))],
                set: vec![value("name", Some("gone"))],
            },
            RowChange::Delete {
                key: vec![value("id", Some("42"))],
            },
        ],
    );
    assert!(matches!(failed, Err(Error::Query(_))), "{failed:?}");
    let name = run(
        &mut *db.session,
        &format!("SELECT name FROM {} WHERE id = 3", db.users),
    );
    assert_eq!(name.rows[0][0], Value::Text("Cy".into()));
    assert_eq!(db.session.in_transaction(), Some(false));
}

#[test]
#[ignore = "needs a libSQL server: see the module docs"]
fn a_transaction_outlives_a_pause_and_saves_inside_it() {
    let mut db = Scratch::new("kagi_turso_tx");
    let target = db.target();
    run(&mut *db.session, "BEGIN");
    assert_eq!(db.session.in_transaction(), Some(true));
    // Longer than the server keeps an idle stream.
    std::thread::sleep(std::time::Duration::from_secs(12));
    let written = db
        .session
        .apply_in_transaction(
            &target,
            &[RowChange::Update {
                key: vec![value("id", Some("1"))],
                set: vec![value("name", Some("held"))],
            }],
        )
        .unwrap();
    assert_eq!(written, 1);
    assert_eq!(db.session.in_transaction(), Some(true));
    run(&mut *db.session, "ROLLBACK");
    assert_eq!(db.session.in_transaction(), Some(false));
    let name = run(
        &mut *db.session,
        &format!("SELECT name FROM {} WHERE id = 1", db.users),
    );
    assert_eq!(name.rows[0][0], Value::Text("Ana".into()));
}

#[test]
#[ignore = "needs a libSQL server: see the module docs"]
fn a_wrong_address_fails_to_connect() {
    let url = UrlDraft::parse("libsql://127.0.0.1:9?tls=0").unwrap();
    let profile = url.draft.build(ConnectionId("nowhere".into())).unwrap();
    let error = TursoDriver.connect(&profile, None).err().unwrap();
    assert!(matches!(error, Error::Connection(_)), "{error:?}");
}

#[test]
#[ignore = "needs a libSQL server: see the module docs"]
fn stop_gives_up_on_a_slow_query_and_the_next_one_runs() {
    let mut session = connect();
    let stop = session.canceller();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        stop.cancel().unwrap();
    });
    let started = std::time::Instant::now();
    let slow = session.execute(&query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 30000000) \
         SELECT count(*) FROM n",
    ));
    stopper.join().unwrap();
    assert!(matches!(slow, Err(Error::Cancelled)), "{slow:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(run(&mut *session, "SELECT 1").rows, [vec![Value::Int(1)]]);
}

#[test]
#[ignore = "needs a libSQL server: see the module docs"]
fn stop_inside_a_transaction_rolls_it_back_and_says_it_is_closed() {
    let mut db = Scratch::new("kagi_turso_stop_tx");
    run(&mut *db.session, "BEGIN");
    run(
        &mut *db.session,
        &format!("UPDATE {} SET name = 'undone' WHERE id = 1", db.users),
    );
    let stop = db.session.canceller();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        stop.cancel().unwrap();
    });
    let slow = db.session.execute(&query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 30000000) \
         SELECT count(*) FROM n",
    ));
    stopper.join().unwrap();
    assert!(matches!(slow, Err(Error::Cancelled)), "{slow:?}");
    assert_eq!(db.session.in_transaction(), Some(false));
    let name = run(
        &mut *db.session,
        &format!("SELECT name FROM {} WHERE id = 1", db.users),
    );
    assert_eq!(name.rows[0][0], Value::Text("Ana".into()));
}

#[test]
#[ignore = "needs a libSQL server: see the module docs"]
fn vectors_read_as_floats_and_save_back() {
    let mut session = connect();
    let _ = session.execute(&query("DROP TABLE IF EXISTS kagi_turso_vectors"));
    run(
        &mut *session,
        "CREATE TABLE kagi_turso_vectors (id INTEGER PRIMARY KEY, e F32_BLOB(3), w F64_BLOB(2))",
    );
    run(
        &mut *session,
        "INSERT INTO kagi_turso_vectors VALUES (1, vector32('[1,2.5,-3]'), vector64('[1,2]'))",
    );
    let read = |session: &mut dyn Session| {
        run(session, "SELECT * FROM kagi_turso_vectors").rows[0].clone()
    };
    assert_eq!(
        read(&mut *session),
        [
            Value::Int(1),
            Value::Text("[1,2.5,-3]".into()),
            Value::Text("[1,2]".into())
        ]
    );

    let catalog = session.catalog().unwrap();
    let table = catalog.table("main", "kagi_turso_vectors").unwrap().clone();
    let result = run(&mut *session, "SELECT * FROM kagi_turso_vectors");
    let target = EditTarget::for_result(Some("main"), &table, &result).unwrap();
    let typed = |column: &str, text: &str, data_type: &str| ColumnValue {
        data_type: data_type.into(),
        ..value(column, Some(text))
    };
    session
        .apply(
            &target,
            &[RowChange::Update {
                key: vec![value("id", Some("1"))],
                set: vec![
                    typed("e", "[0.5,7,8]", "F32_BLOB(3)"),
                    typed("w", "[3,4]", "F64_BLOB(2)"),
                ],
            }],
        )
        .unwrap();
    assert_eq!(
        read(&mut *session)[1..],
        [Value::Text("[0.5,7,8]".into()), Value::Text("[3,4]".into())]
    );
    run(&mut *session, "DROP TABLE kagi_turso_vectors");
}

#[test]
fn only_an_unreadable_wrapping_is_tried_again() {
    assert!(unparsed(
        "SQL string could not be parsed: unsupported statement: WITH x AS (SELECT 1) INSERT"
    ));
    assert!(unparsed("near \")\": syntax error"));
    assert!(!unparsed("no such table: nope"));
}

#[test]
#[ignore = "needs a libSQL server: see the module docs"]
fn a_query_that_fails_says_why_and_a_cte_write_still_runs() {
    let mut db = Scratch::new("kagi_turso_wrap");
    let missing = db
        .session
        .execute(&query("SELECT * FROM kagi_turso_wrap_nope"))
        .unwrap_err();
    assert!(missing.to_string().contains("no such table"), "{missing}");
    let wrote = run(
        &mut *db.session,
        &format!(
            "WITH n AS (SELECT 9 AS id) INSERT INTO {} (id, name) SELECT id, 'Nia' FROM n",
            db.users
        ),
    );
    assert_eq!(wrote.rows_affected, Some(1));
}

/// Needs `KAGI_TEST_TURSO_SSH`, `_SSH_KEY` and `_BEHIND` (see the module docs).
#[cfg(unix)]
#[test]
#[ignore = "needs an SSH server before a libSQL server: set KAGI_TEST_TURSO_SSH, KAGI_TEST_TURSO_SSH_KEY and KAGI_TEST_TURSO_BEHIND"]
fn runs_through_an_ssh_tunnel() {
    use std::os::unix::fs::PermissionsExt as _;

    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let server = var("KAGI_TEST_TURSO_SSH");
    let (user, address) = server.split_once('@').expect("user@host:port");
    let (host, port) = address.rsplit_once(':').expect("host:port");
    let behind = UrlDraft::parse(&var("KAGI_TEST_TURSO_BEHIND")).expect("a libsql:// URL");
    let mut profile = behind
        .draft
        .build(ConnectionId("tunnel".into()))
        .expect("a complete URL");
    profile.ssh = Some(kagi_core::SshTunnel {
        host: host.into(),
        port: Some(port.parse().expect("a port")),
        user: Some(user.into()),
        key_file: Some(var("KAGI_TEST_TURSO_SSH_KEY")),
        jump: None,
    });
    // The system's ssh, kept off the user's config and known hosts.
    let dir = tempfile::tempdir().unwrap();
    let ssh = dir.path().join("ssh");
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &ssh,
        format!(
            "#!/bin/sh\nexec ssh -F /dev/null -o UserKnownHostsFile='{}' -o LogLevel=ERROR \"$@\"\n",
            known.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut session = crate::connect_with(
        &ssh.to_string_lossy(),
        &profile,
        behind.password.as_deref(),
        None,
        || {},
    )
    .unwrap();
    assert_eq!(
        run(&mut *session, "SELECT 40 + 2").rows,
        [vec![Value::Int(42)]]
    );
    assert!(session.catalog().is_ok());
}

#[test]
#[ignore = "needs a libSQL server: see the module docs"]
fn a_dump_restores_its_tables_rows_and_indexes() {
    use std::sync::atomic::AtomicBool;

    let url = UrlDraft::parse(&std::env::var("KAGI_TEST_TURSO").expect("KAGI_TEST_TURSO"))
        .expect("a libsql:// URL");
    let profile = url.draft.build(ConnectionId("turso".into())).unwrap();
    let mut db = Scratch::new("kagi_turso_dump");
    run(
        &mut *db.session,
        &format!("CREATE INDEX kagi_turso_dump_city ON {} (city)", db.users),
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("dump.sql");
    let never = AtomicBool::new(false);
    let mut heard = Vec::new();
    crate::run_tool(
        &profile,
        url.password.as_deref(),
        kagi_core::DumpJob::Dump,
        &file,
        &mut |line| heard.push(line),
        &never,
    )
    .unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("X'00ff'"), "bytes stay bytes");
    assert!(heard.contains(&db.users), "{heard:?}");

    db.drop_tables();
    run(
        &mut *db.session,
        "DROP INDEX IF EXISTS kagi_turso_dump_city",
    );
    // Only this test's objects, so the restore doesn't trip on others'.
    let own: String = text
        .split("\n\n")
        .filter(|statement| statement.contains("kagi_turso_dump") || statement.starts_with("--"))
        .collect::<Vec<_>>()
        .join("\n\n");
    std::fs::write(&file, own).unwrap();
    crate::run_tool(
        &profile,
        url.password.as_deref(),
        kagi_core::DumpJob::Restore,
        &file,
        &mut |_| {},
        &never,
    )
    .unwrap();
    let rows = run(
        &mut *db.session,
        &format!("SELECT id, photo FROM {} ORDER BY id", db.users),
    );
    assert_eq!(rows.rows.len(), 4);
    assert_eq!(rows.rows[0][1], Value::Bytes(vec![0, 255]));
    let index = run(
        &mut *db.session,
        "SELECT count(*) FROM sqlite_schema WHERE name = 'kagi_turso_dump_city'",
    );
    assert_eq!(index.rows[0][0], Value::Int(1));
    assert_eq!(
        run(
            &mut *db.session,
            "SELECT count(*) FROM kagi_turso_dump_people"
        )
        .rows[0][0],
        Value::Int(4)
    );
}
