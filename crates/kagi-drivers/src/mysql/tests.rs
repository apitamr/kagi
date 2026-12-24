/*!
 * Integration tests; ignored unless `KAGI_TEST_MYSQL` or `KAGI_TEST_MARIADB`
 * names a server. Each test runs on every server named.
 */

use kagi_core::{
    BrowseRequest, ColumnValue, CompareOp, ConnectionId, Dialect, Direction, EditTarget, Filter,
    ForeignKeyDef, RoutineKind, TableKind, UrlDraft, Value,
};

use super::*;

fn servers() -> Vec<(ConnectionProfile, Option<String>)> {
    let found: Vec<_> = ["KAGI_TEST_MYSQL", "KAGI_TEST_MARIADB"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .map(|url| profile_from(&url))
        .collect();
    assert!(
        !found.is_empty(),
        "set KAGI_TEST_MYSQL or KAGI_TEST_MARIADB to run these tests"
    );
    found
}

pub(super) fn profile_from(url: &str) -> (ConnectionProfile, Option<String>) {
    let url = UrlDraft::parse(url).expect("a mysql:// or mariadb:// URL");
    let mut draft = url.draft;
    draft.database = String::new();
    let profile = draft
        .build(ConnectionId("test".into()))
        .expect("a complete URL");
    (profile, url.password)
}

pub(super) fn run(session: &mut dyn Session, sql: &str) -> ResultSet {
    session
        .execute(&QueryRequest {
            text: sql.into(),
            row_limit: Some(1000),
        })
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

/// A session on a fresh database, dropped again when the test ends.
pub(super) struct Scratch {
    session: Box<dyn Session>,
    database: &'static str,
    engine: Engine,
}

impl std::ops::Deref for Scratch {
    type Target = dyn Session;

    fn deref(&self) -> &Self::Target {
        &*self.session
    }
}

impl std::ops::DerefMut for Scratch {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.session
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = self.session.execute(&QueryRequest {
            text: format!("DROP DATABASE IF EXISTS {}", self.database),
            row_limit: None,
        });
    }
}

fn scratches(name: &'static str) -> Vec<Scratch> {
    servers()
        .into_iter()
        .map(|(profile, password)| scratch(&profile, password.as_deref(), name))
        .collect()
}

pub(super) fn scratch(
    profile: &ConnectionProfile,
    password: Option<&str>,
    name: &'static str,
) -> Scratch {
    let driver = MysqlDriver(profile.engine);
    let mut setup = driver.connect(profile, password).unwrap();
    run(&mut *setup, &format!("DROP DATABASE IF EXISTS {name}"));
    run(&mut *setup, &format!("CREATE DATABASE {name}"));
    let on_it = ConnectionProfile {
        database: Some(name.into()),
        ..profile.clone()
    };
    Scratch {
        session: driver.connect(&on_it, password).unwrap(),
        database: name,
        engine: profile.engine,
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn views_and_procedures_save_back_in_place() {
    for mut db in scratches("kagi_replace") {
        run(&mut *db, "CREATE VIEW v AS SELECT 1 AS a");
        run(&mut *db, "CREATE PROCEDURE p() BEGIN SELECT 1 AS a; END");
        for (object, check) in [
            (
                DbObject::View {
                    namespace: "kagi_replace".into(),
                    name: "v".into(),
                },
                "SELECT a FROM v",
            ),
            (
                DbObject::Routine {
                    namespace: "kagi_replace".into(),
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
            let plan = kagi_core::replace_plan(kagi_core::Dialect::Mysql, &object, &edited)
                .unwrap()
                .plan;
            db.alter(&plan).unwrap_or_else(|e| panic!("{edited}: {e}"));
            assert_eq!(run(&mut *db, check).rows[0][0], Value::Int(2), "{object:?}");
        }
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn a_session_ended_by_the_server_reports_it_lost() {
    for (profile, password) in servers() {
        let driver = MysqlDriver(profile.engine);
        let mut doomed = driver.connect(&profile, password.as_deref()).unwrap();
        let id = run(&mut *doomed, "SELECT CONNECTION_ID()").rows[0][0].clone();
        let mut other = driver.connect(&profile, password.as_deref()).unwrap();
        run(
            &mut *other,
            &format!("KILL {}", id.export_text().unwrap_or_default()),
        );
        let after = doomed.execute(&QueryRequest {
            text: "SELECT 1".into(),
            row_limit: None,
        });
        assert!(matches!(after, Err(Error::Lost(_))), "{after:?}");
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn a_socket_in_the_url_connects_through_it() {
    // A URL with `?socket=` runs this (and every test) over that socket.
    for (profile, password) in servers() {
        assert!(
            profile.socket().is_some(),
            "the URL names a socket (?socket=/tmp/mysql.sock)"
        );
        let mut session = MysqlDriver(profile.engine)
            .connect(&profile, password.as_deref())
            .unwrap();
        // A socket's client is `localhost`, never an address.
        let reply = run(&mut *session, "SELECT USER()");
        assert!(
            format!("{:?}", reply.rows).contains("@localhost"),
            "{:?}",
            reply.rows
        );
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn read_only_refuses_writes_until_turned_off() {
    for mut db in scratches("kagi_read_only") {
        run(&mut *db, "CREATE TABLE t (id INT PRIMARY KEY)");
        db.set_read_only(true).unwrap();
        let insert = QueryRequest {
            text: "INSERT INTO t VALUES (1)".into(),
            row_limit: None,
        };
        assert!(db.execute(&insert).is_err(), "the server refuses it");
        db.set_read_only(false).unwrap();
        assert!(db.execute(&insert).is_ok());
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn catalog_lists_the_database_tables_views_routines_and_keys() {
    for mut db in scratches("kagi_catalog") {
        run(
            &mut *db,
            "CREATE TABLE users (id INT PRIMARY KEY AUTO_INCREMENT, `odd name` VARCHAR(40) NULL)",
        );
        run(
            &mut *db,
            "CREATE TABLE orders (id BIGINT PRIMARY KEY, user_id INT NOT NULL, \
             CONSTRAINT orders_user FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE, \
             INDEX by_user (user_id))",
        );
        run(
            &mut *db,
            "CREATE VIEW big_orders AS SELECT * FROM orders WHERE id > 100",
        );
        run(
            &mut *db,
            "CREATE PROCEDURE touch(IN who INT) BEGIN SELECT who; END",
        );
        run(
            &mut *db,
            "CREATE FUNCTION twice(n INT) RETURNS INT DETERMINISTIC RETURN n * 2",
        );

        let catalog = db.catalog().unwrap();
        let sleep = catalog.functions.iter().find(|f| f.name == "sleep");
        assert!(
            sleep.is_some_and(|f| matches!(f.args.as_str(), "(duration)" | "(\u{2026})")),
            "{:?}: the help tables' functions: {sleep:?}",
            db.engine
        );
        assert_eq!(
            catalog.namespaces.len(),
            1,
            "{:?}: only its database",
            db.engine
        );
        let ns = &catalog.namespaces[0];
        assert_eq!(ns.name, "kagi_catalog");
        let names: Vec<_> = ns
            .tables
            .iter()
            .map(|t| (t.name.as_str(), t.kind))
            .collect();
        assert_eq!(
            names,
            [
                ("big_orders", TableKind::View),
                ("orders", TableKind::Table),
                ("users", TableKind::Table)
            ]
        );
        let users = catalog.table("kagi_catalog", "users").unwrap();
        assert_eq!(users.columns[0].name, "id");
        assert!(users.columns[0].primary_key && !users.columns[0].nullable);
        assert_eq!(users.columns[1].name, "odd name");
        assert!(users.columns[1].data_type.starts_with("varchar(40)"));
        // MariaDB writes display widths (`int(11)`); MySQL doesn't.
        let routines: Vec<_> = ns
            .routines
            .iter()
            .map(|r| (r.name.as_str(), r.kind, r.arguments.replace("(11)", "")))
            .collect();
        assert_eq!(
            routines,
            [
                ("touch", RoutineKind::Procedure, "IN who int".to_owned()),
                ("twice", RoutineKind::Function, "n int".to_owned())
            ],
            "{:?}",
            db.engine
        );

        let structure = db.structure(None, "orders").unwrap();
        let indexes: Vec<_> = structure
            .indexes
            .iter()
            .map(|i| (i.name.as_str(), i.primary, i.columns.clone()))
            .collect();
        assert_eq!(indexes[0], ("PRIMARY", true, vec!["id".to_owned()]));
        assert!(indexes.iter().any(|(name, ..)| *name == "by_user"));
        let key = &structure.foreign_keys[0];
        assert_eq!(key.name.as_deref(), Some("orders_user"));
        assert_eq!(
            (key.ref_table.as_str(), key.ref_namespace.as_deref()),
            ("users", None)
        );
        assert_eq!(key.on_delete, "CASCADE");
        let keys = db.foreign_keys("kagi_catalog").unwrap().unwrap_or_default();
        assert!(
            keys.iter().any(|k| k.table == "orders" && &k.key == key),
            "{keys:?}"
        );
        let users = db.structure(Some("kagi_catalog"), "users").unwrap();
        assert_eq!(users.columns[0].default.as_deref(), Some("auto_increment"));

        let procedure = db
            .definition(&DbObject::Routine {
                namespace: "kagi_catalog".into(),
                routine: ns.routines[0].clone(),
            })
            .unwrap();
        assert!(procedure.contains("PROCEDURE `touch`"), "{procedure}");
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn values_of_every_common_type() {
    for mut db in scratches("kagi_values") {
        run(
            &mut *db,
            "CREATE TABLE t (i INT, u BIGINT UNSIGNED, d DECIMAL(30,2), f DOUBLE, \
             dt DATETIME(3), day DATE, tm TIME, b BLOB, txt TEXT, j JSON, bit1 BIT(1), y YEAR)",
        );
        run(
            &mut *db,
            "INSERT INTO t VALUES (-7, 18446744073709551615, 12345678901234567890.25, 1.5, \
             '2026-10-07 09:05:03.120', '2026-10-07', '-26:03:04', X'00FF', 'Zürich 🐕', \
             '{\"a\": 1}', b'1', 2026)",
        );
        let queried = run(&mut *db, "SELECT * FROM t").rows.remove(0);
        let table = db
            .catalog()
            .unwrap()
            .table("kagi_values", "t")
            .unwrap()
            .clone();
        let browsed = db
            .browse(&BrowseRequest {
                namespace: Some("kagi_values".into()),
                table,
                sort: Vec::new(),
                filters: Vec::new(),
                offset: 0,
                limit: 10,
            })
            .unwrap()
            .rows
            .remove(0);
        for row in [&queried, &browsed] {
            assert_eq!(row[0], Value::Int(-7));
            assert_eq!(row[1], Value::Text("18446744073709551615".into()));
            assert_eq!(row[2], Value::Text("12345678901234567890.25".into()));
            assert_eq!(row[3], Value::Float(1.5));
            assert_eq!(row[4], Value::Text("2026-10-07 09:05:03.120".into()));
            assert_eq!(row[5], Value::Text("2026-10-07".into()));
            assert_eq!(row[6], Value::Text("-26:03:04".into()));
            assert_eq!(row[7], Value::Bytes(vec![0, 255]));
            assert_eq!(row[8], Value::Text("Zürich 🐕".into()));
            assert!(matches!(&row[9], Value::Text(json) if json.contains("\"a\"")));
            assert_eq!(row[10], Value::Int(1));
            assert_eq!(row[11], Value::Int(2026), "{:?}", db.engine);
        }
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn limits_writes_and_errors() {
    for mut db in scratches("kagi_limits") {
        run(&mut *db, "CREATE TABLE n (v INT)");
        let written = run(&mut *db, "INSERT INTO n VALUES (1), (2), (3)");
        assert_eq!(written.rows_affected, Some(3));
        let cut = db
            .execute(&QueryRequest {
                text: "SELECT v FROM n ORDER BY v".into(),
                row_limit: Some(2),
            })
            .unwrap();
        assert_eq!(cut.rows.len(), 2);
        assert!(cut.truncated);
        // Duplicate column names can't be wrapped in a LIMIT; it still runs.
        let dupes = db
            .execute(&QueryRequest {
                text: "SELECT v, v FROM n".into(),
                row_limit: Some(2),
            })
            .unwrap();
        assert!(dupes.truncated && dupes.rows.len() == 2);
        let shown = run(&mut *db, "SHOW TABLES");
        assert_eq!(shown.rows, [[Value::Text("n".into())]]);
        let Err(Error::Query(message)) = db.execute(&QueryRequest {
            text: "SELECT nope FROM n".into(),
            row_limit: None,
        }) else {
            panic!("an unknown column is the server's error");
        };
        assert!(message.contains("nope"), "{message}");
        assert!(db.server_version().is_some_and(|v| !v.is_empty()));
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn apply_converts_text_to_each_type_and_is_all_or_nothing() {
    for mut db in scratches("kagi_apply") {
        run(
            &mut *db,
            "CREATE TABLE t (id INT PRIMARY KEY, amount DECIMAL(8,2), seen DATE, note TEXT)",
        );
        run(
            &mut *db,
            "INSERT INTO t VALUES (1, 1.00, NULL, 'a'), (2, 2.00, NULL, 'b')",
        );
        let catalog = db.catalog().unwrap();
        let table = catalog.table("kagi_apply", "t").unwrap();
        let loaded = run(&mut *db, "SELECT * FROM t ORDER BY id");
        let target = EditTarget::for_result(Some("kagi_apply"), table, &loaded).unwrap();
        let cv = |column: &str, value: Option<&str>| ColumnValue {
            column: column.into(),
            data_type: String::new(),
            value: value.map(str::to_owned),
            binary: false,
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
                            // Unchanged: still counts as the row it found.
                            cv("note", Some("a")),
                        ],
                    },
                    RowChange::Insert {
                        values: vec![cv("id", Some("3"))],
                    },
                ],
            )
            .unwrap();
        assert_eq!(written, 3, "{:?}", db.engine);
        let rows = run(&mut *db, "SELECT id, amount, seen FROM t ORDER BY id").rows;
        assert_eq!(
            rows,
            [
                vec![
                    Value::Int(1),
                    Value::Text("19.95".into()),
                    Value::Text("2026-10-07".into())
                ],
                vec![Value::Int(3), Value::Null, Value::Null],
            ]
        );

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
        let amount = run(&mut *db, "SELECT amount FROM t WHERE id = 1").rows;
        assert_eq!(amount, [[Value::Text("19.95".into())]]);
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn edits_join_an_open_transaction_and_undo_only_themselves() {
    for mut db in scratches("kagi_joined") {
        run(&mut *db, "CREATE TABLE t (id INT PRIMARY KEY, n INT)");
        run(&mut *db, "INSERT INTO t VALUES (1, 1), (2, 2)");
        let catalog = db.catalog().unwrap();
        let table = catalog.table("kagi_joined", "t").unwrap();
        let loaded = run(&mut *db, "SELECT * FROM t ORDER BY id");
        let target = EditTarget::for_result(Some("kagi_joined"), table, &loaded).unwrap();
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
        run(&mut *db, "DELETE FROM t WHERE id = 2");
        assert_eq!(
            db.apply_in_transaction(&target, &[set("1", "10")]).unwrap(),
            1
        );
        assert!(
            db.apply_in_transaction(&target, &[set("1", "0"), set("42", "0")])
                .is_err()
        );
        let rows = run(&mut *db, "SELECT id, n FROM t").rows;
        assert_eq!(rows, [[Value::Int(1), Value::Int(10)]], "{:?}", db.engine);
        run(&mut *db, "ROLLBACK");
        let rows = run(&mut *db, "SELECT n FROM t ORDER BY id").rows;
        assert_eq!(
            rows,
            [[Value::Int(1)], [Value::Int(2)]],
            "nothing committed"
        );
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn browse_pages_sorts_and_filters() {
    for mut db in scratches("kagi_browse") {
        run(
            &mut *db,
            "CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(20), amount DECIMAL(8,2), seen DATE)",
        );
        let values: Vec<String> = (1..=25)
            .map(|n| {
                format!("({n}, 'Row {n}', {n} * 1.5, DATE_ADD('2026-01-01', INTERVAL {n} DAY))")
            })
            .collect();
        run(
            &mut *db,
            &format!("INSERT INTO t VALUES {}", values.join(", ")),
        );
        run(&mut *db, "INSERT INTO t VALUES (26, NULL, NULL, NULL)");
        let catalog = db.catalog().unwrap();
        let mut request = BrowseRequest {
            namespace: Some("kagi_browse".into()),
            table: catalog.table("kagi_browse", "t").unwrap().clone(),
            sort: Vec::new(),
            filters: Vec::new(),
            offset: 20,
            limit: 10,
        };
        let ids = |result: &ResultSet| -> Vec<Value> {
            result.rows.iter().map(|r| r[0].clone()).collect()
        };
        let page = db.browse(&request).unwrap();
        assert_eq!(ids(&page), (21..=26).map(Value::Int).collect::<Vec<_>>());
        assert!(!page.truncated);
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
        assert_eq!(db.count(&request).unwrap(), 11, "LIKE ignores case");
        request.filters = vec![vec![("name".into(), Filter::Contains("100%".into()))]];
        assert_eq!(db.count(&request).unwrap(), 0, "% is literal");
        request.filters = vec![
            vec![("name".into(), Filter::IsNull)],
            vec![("id".into(), Filter::Compare(CompareOp::Eq, "1".into()))],
        ];
        assert_eq!(
            ids(&db.browse(&request).unwrap()),
            [Value::Int(1), Value::Int(26)]
        );
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn a_running_query_is_cancelled() {
    for db in scratches("kagi_cancel") {
        let canceller = db.session.canceller();
        let session = std::sync::Arc::new(std::sync::Mutex::new(db));
        let running = {
            let session = session.clone();
            std::thread::spawn(move || {
                let mut db = session.lock().unwrap();
                db.execute(&QueryRequest {
                    text: "SELECT SLEEP(20)".into(),
                    row_limit: None,
                })
            })
        };
        std::thread::sleep(Duration::from_millis(500));
        canceller.cancel().unwrap();
        let started = std::time::Instant::now();
        let result = running.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(5), "stopped early");
        // SLEEP returns 1 when interrupted rather than failing.
        assert!(
            matches!(&result, Err(Error::Query(_)))
                || matches!(&result, Ok(set) if set.rows == [[Value::Int(1)]]),
            "{result:?}"
        );
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn a_wrong_password_names_the_place() {
    for (profile, _) in servers() {
        let Err(Error::Connection(message)) =
            MysqlDriver(profile.engine).connect(&profile, Some("not the password"))
        else {
            panic!("a wrong password fails to connect");
        };
        assert!(message.contains(&profile.host), "{message}");
        assert!(message.contains("denied"), "{message}");
        assert!(!message.contains("not the password"));
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn tls_modes_encrypt_or_say_why_not() {
    for (profile, password) in servers() {
        let cipher = |mode: TlsMode| {
            let profile = ConnectionProfile {
                tls: TlsOptions {
                    mode,
                    ..TlsOptions::default()
                },
                ..profile.clone()
            };
            MysqlDriver(profile.engine)
                .connect(&profile, password.as_deref())
                .map(|mut session| {
                    let status = run(&mut *session, "SHOW SESSION STATUS LIKE 'Ssl_cipher'");
                    status.rows[0][1]
                        .cell_text()
                        .unwrap_or_default()
                        .into_owned()
                })
        };
        assert_eq!(
            cipher(TlsMode::Disable).unwrap(),
            "",
            "{:?}",
            profile.engine
        );
        if profile.socket().is_some() {
            // A socket stays on this machine: TLS is never used, whatever the mode.
            assert_eq!(cipher(TlsMode::Require).unwrap(), "");
            continue;
        }
        let preferred = cipher(TlsMode::Prefer).expect("prefer always connects");
        match cipher(TlsMode::Require) {
            Ok(required) => assert!(!required.is_empty() && !preferred.is_empty()),
            Err(Error::Connection(message)) => {
                assert!(preferred.is_empty(), "no TLS, so prefer fell back");
                assert!(
                    message.contains("TLS") || message.contains("SSL"),
                    "{message}"
                );
            }
            Err(other) => panic!("{other}"),
        }
    }
}

/**
 * `KAGI_TEST_MYSQL_CERTS` names a folder holding the server's `ca.pem`,
 * `client-cert.pem` and `client-key.pem`.
 */
#[test]
#[ignore = "needs a MySQL server and its certificates: see the module docs"]
fn a_client_certificate_logs_in_where_x509_is_required() {
    let Ok(dir) = std::env::var("KAGI_TEST_MYSQL_CERTS") else {
        panic!("set KAGI_TEST_MYSQL_CERTS to the folder of the server's certificates");
    };
    let (root, password) = servers()
        .into_iter()
        .find(|(profile, _)| profile.engine == Engine::Mysql)
        .expect("KAGI_TEST_MYSQL");
    let mut admin = MysqlDriver(Engine::Mysql)
        .connect(&root, password.as_deref())
        .unwrap();
    run(&mut *admin, "DROP USER IF EXISTS 'kagi_x509'@'%'");
    run(
        &mut *admin,
        "CREATE USER 'kagi_x509'@'%' IDENTIFIED BY 'pw' REQUIRE X509",
    );
    let file = |name: &str| Some(format!("{dir}/{name}"));
    let user = ConnectionProfile {
        username: Some("kagi_x509".into()),
        tls: TlsOptions {
            mode: TlsMode::VerifyCa,
            ca_file: file("ca.pem"),
            client_cert: file("client-cert.pem"),
            client_key: file("client-key.pem"),
        },
        ..root.clone()
    };
    let mut session = MysqlDriver(Engine::Mysql)
        .connect(&user, Some("pw"))
        .expect("the certificate logs in");
    let cipher = run(&mut *session, "SHOW SESSION STATUS LIKE 'Ssl_cipher'");
    assert!(!cipher.rows[0][1].cell_text().unwrap_or_default().is_empty());

    let without = ConnectionProfile {
        tls: TlsOptions {
            client_cert: None,
            client_key: None,
            ..user.tls.clone()
        },
        ..user.clone()
    };
    assert!(
        matches!(
            MysqlDriver(Engine::Mysql).connect(&without, Some("pw")),
            Err(Error::Connection(_))
        ),
        "X509 is required"
    );
    run(&mut *admin, "DROP USER 'kagi_x509'@'%'");
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn explain_reads_the_query_plan() {
    for mut db in scratches("kagi_explain") {
        run(
            &mut *db,
            "CREATE TABLE users (id INT PRIMARY KEY, city VARCHAR(10), KEY users_city (city))",
        );
        run(
            &mut *db,
            "INSERT INTO users VALUES (1, 'a'), (2, 'b'), (3, 'a')",
        );
        let sql = kagi_core::explain_sql(
            kagi_core::Dialect::Mysql,
            "SELECT * FROM users WHERE city = 'a'",
        )
        .unwrap();
        let plan = kagi_core::read_plan(kagi_core::Dialect::Mysql, &run(&mut *db, &sql)).unwrap();
        assert_eq!(plan[0].label, "Query block #1", "{:?}", db.engine);
        let table = &plan[0].children[0];
        assert_eq!(table.label, "Lookup on users", "{:?}", db.engine);
        assert!(
            table
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("key: users_city")),
            "{:?}: {:?}",
            db.engine,
            table.detail
        );
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn alter_restates_columns_and_keeps_their_defaults() {
    use kagi_core::{AlterTarget, StructureChange, alter_statements};
    for mut db in scratches("kagi_alter") {
        run(&mut *db, "CREATE TABLE teams (id int PRIMARY KEY)");
        run(
            &mut *db,
            "CREATE TABLE users (id int PRIMARY KEY, name varchar(20) DEFAULT 'x', team_id int, \
             code varchar(9) DEFAULT '007', twice int GENERATED ALWAYS AS (id * 2) VIRTUAL)",
        );
        let columns = db.structure(Some("kagi_alter"), "users").unwrap().columns;
        let target = AlterTarget {
            namespace: Some("kagi_alter"),
            table: "users",
            columns: &columns,
        };
        let changes = [
            StructureChange::SetType {
                column: "name".into(),
                data_type: "varchar(80)".into(),
            },
            StructureChange::SetNullable {
                column: "name".into(),
                nullable: false,
            },
            StructureChange::RenameColumn {
                from: "name".into(),
                to: "full_name".into(),
            },
            StructureChange::AddForeignKey(ForeignKeyDef {
                name: Some("users_team".into()),
                columns: vec!["team_id".into()],
                ref_namespace: None,
                ref_table: "teams".into(),
                ref_columns: vec!["id".into()],
                on_update: String::new(),
                on_delete: "CASCADE".into(),
            }),
            StructureChange::SetNullable {
                column: "code".into(),
                nullable: false,
            },
            StructureChange::SetNullable {
                column: "twice".into(),
                nullable: true,
            },
            StructureChange::AddIndex {
                name: "users_full_name".into(),
                columns: vec!["full_name".into()],
                unique: true,
            },
        ];
        let plan = alter_statements(Dialect::Mysql, &target, &changes).unwrap();
        db.alter(&plan)
            .unwrap_or_else(|e| panic!("{:?}: {e}", db.engine));
        let structure = db.structure(Some("kagi_alter"), "users").unwrap();
        let name = &structure.columns[1];
        assert_eq!(name.name, "full_name");
        assert!(name.data_type.contains("varchar(80)"), "{}", name.data_type);
        assert!(!name.nullable);
        assert!(
            name.default.as_deref().is_some_and(|d| d.contains('x')),
            "{:?}: the default stays",
            name.default
        );
        assert_eq!(
            structure.foreign_keys[0].name.as_deref(),
            Some("users_team")
        );
        assert!(
            structure
                .indexes
                .iter()
                .any(|i| i.name == "users_full_name" && i.unique)
        );
        run(
            &mut *db,
            "INSERT INTO users (id, full_name) VALUES (4, 'a')",
        );
        let row = &run(&mut *db, "SELECT code, twice FROM users").rows[0];
        assert_eq!(
            row[0],
            Value::Text("007".into()),
            "{:?}: a text default stays text",
            db.engine
        );
        assert_eq!(
            row[1].export_text().as_deref(),
            Some("8"),
            "still generated"
        );
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn activity_lists_connections_and_kill_ends_one() {
    for (profile, password) in servers() {
        let driver = MysqlDriver(profile.engine);
        let mut watcher = driver.connect(&profile, password.as_deref()).unwrap();
        let mut other = driver.connect(&profile, password.as_deref()).unwrap();
        let id = run(&mut *other, "SELECT CONNECTION_ID()").rows[0][0]
            .export_text()
            .unwrap_or_default()
            .into_owned();
        let list = watcher.activity().unwrap().expect("a server lists them");
        assert!(list.iter().any(|a| a.own));
        assert!(list.iter().any(|a| a.id == id && !a.own), "{list:?}");
        watcher.kill(&id, kagi_core::Kill::Session).unwrap();
        let after = other.execute(&QueryRequest {
            text: "SELECT 1".into(),
            row_limit: None,
        });
        assert!(matches!(after, Err(Error::Lost(_))), "{after:?}");
        assert!(
            watcher
                .kill("1; DROP TABLE x", kagi_core::Kill::Session)
                .is_err()
        );
    }
}

#[test]
#[ignore = "needs a MySQL or MariaDB server: see the module docs"]
fn users_are_created_granted_revoked_and_dropped() {
    use kagi_core::{Grant, GrantTarget, NewRole, create_role, drop_role, grant_role};
    for mut db in scratches("kagi_users") {
        run(&mut *db, "CREATE TABLE t (a INT)");
        run(&mut *db, "DROP USER IF EXISTS 'kagi_reader'@'%'");
        let dialect = kagi_core::Dialect::Mysql;
        let user = NewRole {
            name: "kagi_reader".into(),
            password: "pw".into(),
            can_login: true,
        };
        run(&mut *db, &create_role(dialect, &user).unwrap().run);
        let select = Grant::Privileges {
            privileges: vec!["SELECT".into()],
            on: GrantTarget::Table {
                namespace: "kagi_users".into(),
                name: "t".into(),
            },
        };
        run(
            &mut *db,
            &grant_role(
                dialect,
                "kagi_reader",
                &select,
                kagi_core::GrantAction::Grant,
            )
            .unwrap()
            .run,
        );
        let grants = run(&mut *db, "SHOW GRANTS FOR 'kagi_reader'@'%'");
        assert!(
            format!("{:?}", grants.rows).contains("SELECT ON `kagi_users`.`t`"),
            "{grants:?}"
        );
        run(
            &mut *db,
            &grant_role(
                dialect,
                "kagi_reader",
                &select,
                kagi_core::GrantAction::Revoke,
            )
            .unwrap()
            .run,
        );
        let grants = run(&mut *db, "SHOW GRANTS FOR 'kagi_reader'@'%'");
        assert!(!format!("{:?}", grants.rows).contains("SELECT ON `kagi_users`.`t`"));
        run(&mut *db, &drop_role(dialect, "kagi_reader").run);
    }
}

#[test]
#[ignore = "needs a MySQL server and its client tools (mysqldump, mysql)"]
fn a_database_is_dumped_and_restored_with_the_engine_s_tools() {
    // MySQL's own tools against MySQL: MariaDB's differ in their switches.
    let Some((base, password)) = servers()
        .into_iter()
        .find(|(profile, _)| profile.engine == Engine::Mysql)
    else {
        return;
    };
    dump_round_trip(
        &base,
        password.as_deref(),
        "kagi_dump_from",
        "kagi_dump_into",
    );
}

pub(super) fn dump_round_trip(
    base: &ConnectionProfile,
    password: Option<&str>,
    from: &str,
    into: &str,
) {
    let mut admin = MysqlDriver(Engine::Mysql).connect(base, password).unwrap();
    for name in [from, into] {
        run(&mut *admin, &format!("DROP DATABASE IF EXISTS {name}"));
        run(&mut *admin, &format!("CREATE DATABASE {name}"));
    }
    run(
        &mut *admin,
        &format!("CREATE TABLE {from}.pets (id int PRIMARY KEY, name varchar(20) NOT NULL)"),
    );
    run(
        &mut *admin,
        &format!("INSERT INTO {from}.pets VALUES (1, 'Corgi'), (2, 'Akita')"),
    );
    let on = |database: &str| ConnectionProfile {
        database: Some(database.into()),
        ..base.clone()
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("shop.sql");
    let cancel = std::sync::atomic::AtomicBool::new(false);
    for (database, job) in [
        (from, kagi_core::DumpJob::Dump),
        (into, kagi_core::DumpJob::Restore),
    ] {
        crate::run_tool(&on(database), password, job, &file, &mut |_| {}, &cancel).unwrap();
    }
    let pets = run(
        &mut *admin,
        &format!("SELECT name FROM {into}.pets ORDER BY id"),
    );
    assert_eq!(
        pets.rows,
        [[Value::Text("Corgi".into())], [Value::Text("Akita".into())]]
    );
    for name in [from, into] {
        run(&mut *admin, &format!("DROP DATABASE {name}"));
    }
}
