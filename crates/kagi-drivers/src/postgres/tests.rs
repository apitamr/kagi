//! Integration tests against a real server (`KAGI_TEST_POSTGRES`).

use kagi_core::{
    ConnectionId, ForeignKeyDef, RoutineKind, TableKind, TlsMode, TlsOptions, Value,
    quote_identifier,
};
use postgres::config::Host;

use super::*;

fn profile() -> ConnectionProfile {
    profile_from("KAGI_TEST_POSTGRES")
}

pub(super) fn profile_from(var: &str) -> ConnectionProfile {
    let spec = std::env::var(var).unwrap_or_else(|_| panic!("set {var} to run these tests"));
    let config: Config = spec
        .parse()
        .unwrap_or_else(|_| panic!("{var} is a libpq connection string"));
    // `host=/tmp` runs every test over the socket in that folder.
    let host = match config.get_hosts().first() {
        Some(Host::Tcp(host)) => host.clone(),
        #[cfg(unix)]
        Some(Host::Unix(folder)) => folder.to_string_lossy().into_owned(),
        _ => "localhost".into(),
    };
    ConnectionProfile {
        group: None,
        id: ConnectionId("pg".into()),
        name: "test".into(),
        engine: Engine::Postgres,
        host,
        port: config.get_ports().first().copied(),
        database: config.get_dbname().map(str::to_owned),
        username: config.get_user().map(str::to_owned),
        password: None,
        color: None,
        srv: false,
        ssh: None,
        tls: kagi_core::TlsOptions::default(),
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

pub(super) fn run(session: &mut dyn Session, sql: &str) -> ResultSet {
    session
        .execute(&QueryRequest {
            text: sql.into(),
            row_limit: Some(1000),
        })
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

pub(super) struct Scratch {
    session: Box<dyn Session>,
    schema: &'static str,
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
            text: format!("DROP SCHEMA IF EXISTS {} CASCADE", self.schema),
            row_limit: None,
        });
    }
}

fn session_with_schema(schema: &'static str) -> Scratch {
    scratch(&profile(), schema)
}

pub(super) fn scratch(profile: &ConnectionProfile, schema: &'static str) -> Scratch {
    let mut session = PostgresDriver.connect(profile, None).expect("connects");
    run(
        &mut *session,
        &format!("DROP SCHEMA IF EXISTS {schema} CASCADE"),
    );
    run(&mut *session, &format!("CREATE SCHEMA {schema}"));
    Scratch { session, schema }
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn views_and_functions_save_back_in_place() {
    let mut session = session_with_schema("kagi_replace");
    run(&mut *session, "CREATE VIEW kagi_replace.v AS SELECT 1 AS a");
    run(
        &mut *session,
        "CREATE MATERIALIZED VIEW kagi_replace.m AS SELECT 1 AS a",
    );
    run(
        &mut *session,
        "CREATE FUNCTION kagi_replace.f() RETURNS int LANGUAGE sql AS $$ SELECT 1 $$",
    );
    for (object, from, to, check) in [
        (
            DbObject::View {
                namespace: "kagi_replace".into(),
                name: "v".into(),
            },
            "1 AS a",
            "2 AS a",
            "SELECT a FROM kagi_replace.v",
        ),
        (
            DbObject::View {
                namespace: "kagi_replace".into(),
                name: "m".into(),
            },
            "1 AS a",
            "2 AS a",
            "SELECT a FROM kagi_replace.m",
        ),
        (
            DbObject::Routine {
                namespace: "kagi_replace".into(),
                routine: kagi_core::Routine {
                    name: "f".into(),
                    kind: RoutineKind::Function,
                    arguments: String::new(),
                },
            },
            "SELECT 1",
            "SELECT 2",
            "SELECT kagi_replace.f() AS a",
        ),
    ] {
        let sql = session.definition(&object).unwrap();
        let edited = sql.replacen(from, to, 1);
        assert_ne!(sql, edited, "{sql}");
        let plan = kagi_core::replace_plan(kagi_core::Dialect::Postgres, &object, &edited)
            .unwrap()
            .plan;
        session
            .alter(&plan)
            .unwrap_or_else(|e| panic!("{edited}: {e}"));
        assert_eq!(
            run(&mut *session, check).rows[0][0],
            Value::Int(2),
            "{object:?}"
        );
    }
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn a_session_ended_by_the_server_reports_it_lost() {
    let mut doomed = PostgresDriver.connect(&profile(), None).expect("connects");
    let pid = match run(&mut *doomed, "SELECT pg_backend_pid()")
        .rows
        .first()
        .and_then(|r| r.first())
    {
        Some(Value::Int(pid)) => *pid,
        other => panic!("a pid, got {other:?}"),
    };
    let mut other = PostgresDriver.connect(&profile(), None).expect("connects");
    run(&mut *other, &format!("SELECT pg_terminate_backend({pid})"));
    let after = doomed.execute(&QueryRequest {
        text: "SELECT 1".into(),
        row_limit: None,
    });
    assert!(matches!(after, Err(Error::Lost(_))), "{after:?}");
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn read_only_refuses_writes_until_turned_off() {
    let mut session = session_with_schema("kagi_read_only");
    run(&mut *session, "CREATE TABLE kagi_read_only.t (id int)");
    session.set_read_only(true).unwrap();
    let insert = QueryRequest {
        text: "INSERT INTO kagi_read_only.t VALUES (1)".into(),
        row_limit: None,
    };
    assert!(session.execute(&insert).is_err(), "the server refuses it");
    session.set_read_only(false).unwrap();
    assert!(session.execute(&insert).is_ok());
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn a_socket_connects_by_its_folder_or_its_file() {
    let folder = profile();
    let file = folder
        .socket()
        .expect("KAGI_TEST_POSTGRES names a socket folder (host=/tmp)")
        .file();
    let by_file = ConnectionProfile {
        host: file,
        port: None,
        ..folder.clone()
    };
    for profile in [folder, by_file] {
        let mut session = PostgresDriver.connect(&profile, None).unwrap();
        assert_eq!(run(&mut *session, "SELECT 1").rows.len(), 1);
    }
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn catalog_lists_schemas_tables_views_and_keys() {
    let mut session = session_with_schema("kagi_catalog");
    run(
        &mut *session,
        "CREATE TABLE kagi_catalog.users (id bigint PRIMARY KEY, name text NOT NULL, score numeric(6,2))",
    );
    run(
        &mut *session,
        "CREATE VIEW kagi_catalog.names AS SELECT name FROM kagi_catalog.users",
    );
    run(
        &mut *session,
        "CREATE TABLE kagi_catalog.events (at date NOT NULL) PARTITION BY RANGE (at)",
    );
    run(
        &mut *session,
        "CREATE TABLE kagi_catalog.events_2026 PARTITION OF kagi_catalog.events \
         FOR VALUES FROM ('2026-01-01') TO ('2027-01-01')",
    );

    let catalog = session.catalog().unwrap();
    assert!(catalog.namespaces.iter().any(|ns| ns.name == "public"));
    assert!(!catalog.namespaces.iter().any(|ns| ns.name == "pg_catalog"));
    let function = |name: &str| catalog.functions.iter().find(|f| f.name == name);
    assert!(
        function("pg_sleep").is_some_and(|f| f.args.contains("double precision")),
        "the server's own functions, with their arguments"
    );
    assert!(
        function("int4in").is_none(),
        "a type's input, not for queries"
    );
    assert!(function("int4pl").is_none(), "an operator's implementation");
    let users = catalog.table("kagi_catalog", "users").unwrap();
    let columns: Vec<_> = users
        .columns
        .iter()
        .map(|c| {
            (
                c.name.as_str(),
                c.data_type.as_str(),
                c.nullable,
                c.primary_key,
            )
        })
        .collect();
    assert_eq!(
        columns,
        [
            ("id", "bigint", false, true),
            ("name", "text", false, false),
            ("score", "numeric(6,2)", true, false),
        ]
    );
    assert_eq!(
        catalog.table("kagi_catalog", "names").unwrap().kind,
        TableKind::View
    );
    assert!(catalog.table("kagi_catalog", "events").is_some());
    assert!(
        catalog.table("kagi_catalog", "events_2026").is_none(),
        "partitions are shown through their parent"
    );
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn values_of_every_common_type() {
    let mut session = session_with_schema("kagi_values");
    run(
        &mut *session,
        "CREATE TYPE kagi_values.mood AS ENUM ('happy', 'sad')",
    );
    let result = run(
        &mut *session,
        "SELECT true, 42::int2, 7::int8, 1.5::float8, 12345678901234567890.0123::numeric, \
                'hé'::text, 'x'::varchar(3), '\\x00ff'::bytea, \
                '00010203-0405-0607-0809-0a0b0c0d0e0f'::uuid, '{\"a\": 1}'::jsonb, \
                '2026-10-04 12:30:00'::timestamp, '2026-10-04'::date, \
                ARRAY[1, NULL, 3], 'happy'::kagi_values.mood, NULL::text, '1 day'::interval",
    );
    let row = &result.rows[0];
    let expected = [
        Value::Bool(true),
        Value::Int(42),
        Value::Int(7),
        Value::Float(1.5),
        Value::Text("12345678901234567890.0123".into()),
        Value::Text("hé".into()),
        Value::Text("x".into()),
        Value::Bytes(vec![0, 255]),
        Value::Text("00010203-0405-0607-0809-0a0b0c0d0e0f".into()),
        Value::Text("{\"a\": 1}".into()),
        Value::Text("2026-10-04 12:30:00".into()),
        Value::Text("2026-10-04".into()),
        Value::Text("{1,NULL,3}".into()),
        Value::Text("happy".into()),
        Value::Null,
    ];
    assert_eq!(&row[..expected.len()], expected);
    assert!(matches!(row[15], Value::Bytes(_)));
    assert_eq!(result.columns[1].data_type.as_deref(), Some("int2"));
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn limits_writes_and_errors() {
    let mut session = session_with_schema("kagi_rows");
    let created = run(
        &mut *session,
        "CREATE TABLE kagi_rows.t AS SELECT generate_series(1, 5) AS n",
    );
    assert_eq!(created.rows_affected, Some(5));

    let limited = session
        .execute(&QueryRequest {
            text: "SELECT n FROM kagi_rows.t ORDER BY n".into(),
            row_limit: Some(3),
        })
        .unwrap();
    assert_eq!(limited.rows.len(), 3);
    assert!(limited.truncated);

    let updated = run(
        &mut *session,
        "UPDATE kagi_rows.t SET n = n + 1 WHERE n > 3",
    );
    assert_eq!(updated.rows_affected, Some(2));

    let bad = session.execute(&QueryRequest {
        text: "SELECT nope FROM kagi_rows.t".into(),
        row_limit: None,
    });
    let Err(Error::Query(message)) = bad else {
        panic!("expected a query error, got {bad:?}");
    };
    assert!(message.contains("nope"), "{message}");
    assert_eq!(
        session
            .execute(&QueryRequest {
                text: "SELECT 1; SELECT 2".into(),
                row_limit: None,
            })
            .unwrap_err(),
        Error::Query("Run one statement at a time".into())
    );
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn connection_errors_name_the_place_and_the_reason() {
    let mut wrong = profile();
    wrong.database = Some("kagi_no_such_database".into());
    let Err(Error::Connection(message)) = PostgresDriver.connect(&wrong, None) else {
        panic!("connecting to a missing database must fail");
    };
    assert!(message.contains("kagi_no_such_database"), "{message}");

    let mut closed = profile();
    closed.port = Some(1);
    assert!(matches!(
        PostgresDriver.connect(&closed, None),
        Err(Error::Connection(_))
    ));
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn the_server_stops_at_the_limit_and_unwrappable_queries_still_run() {
    let mut session = session_with_schema("kagi_limit");
    /*
     * With the limit pushed to the server this returns at once. The series is in the
     * select list, which yields rows one at a time; in FROM, PostgreSQL would build
     * the whole set first.
     */
    let started = std::time::Instant::now();
    let huge = session
        .execute(&QueryRequest {
            text: "SELECT generate_series(1, 50000000) AS n".into(),
            row_limit: Some(1000),
        })
        .unwrap();
    assert_eq!(huge.rows.len(), 1000);
    assert!(huge.truncated);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );

    // A data-modifying WITH cannot sit in a subquery: it runs as written.
    run(&mut *session, "CREATE TABLE kagi_limit.t (n int)");
    let inserted = run(
        &mut *session,
        "WITH ins AS (INSERT INTO kagi_limit.t VALUES (1), (2) RETURNING n) SELECT n FROM ins",
    );
    assert_eq!(inserted.rows.len(), 2);
    assert_eq!(
        run(&mut *session, "SELECT count(*) FROM kagi_limit.t").rows[0][0],
        Value::Int(2)
    );

    assert_ne!(
        run(&mut *session, "EXPLAIN SELECT 1").rows,
        Vec::<Vec<Value>>::new()
    );

    let special = run(
        &mut *session,
        "SELECT 'infinity'::timestamp, '-infinity'::date, 1.1::real, 'Infinity'::float8",
    );
    assert_eq!(
        special.rows[0],
        [
            Value::Text("infinity".into()),
            Value::Text("-infinity".into()),
            Value::Float(1.1),
            Value::Float(f64::INFINITY),
        ]
    );
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn apply_casts_text_to_each_type_and_is_all_or_nothing() {
    let mut session = session_with_schema("kagi_apply");
    run(
        &mut *session,
        "CREATE TABLE kagi_apply.t (id int PRIMARY KEY, amount numeric(8,2), seen date, tags text[], ok boolean)",
    );
    run(
        &mut *session,
        "INSERT INTO kagi_apply.t VALUES (1, 1.00, NULL, '{}', false), (2, 2.00, NULL, '{}', false)",
    );
    let catalog = session.catalog().unwrap();
    let table = catalog.table("kagi_apply", "t").unwrap();
    let loaded = run(&mut *session, "SELECT * FROM kagi_apply.t ORDER BY id");
    let target = kagi_core::EditTarget::for_result(Some("kagi_apply"), table, &loaded).unwrap();
    let cv = |column: &str, value: Option<&str>| {
        let data_type = table
            .columns
            .iter()
            .find(|c| c.name == column)
            .unwrap()
            .data_type
            .clone();
        kagi_core::ColumnValue {
            column: column.into(),
            data_type,
            value: value.map(str::to_owned),
            binary: false,
        }
    };

    let written = session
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
                        cv("seen", Some("2026-10-04")),
                        cv("tags", Some("{a,b}")),
                        cv("ok", Some("true")),
                    ],
                },
                RowChange::Insert {
                    values: vec![cv("id", Some("3"))],
                },
            ],
        )
        .unwrap();
    assert_eq!(written, 3);
    let rows = run(
        &mut *session,
        "SELECT id, amount, seen, tags, ok FROM kagi_apply.t ORDER BY id",
    )
    .rows;
    assert_eq!(
        rows[0],
        [
            Value::Int(1),
            Value::Text("19.95".into()),
            Value::Text("2026-10-04".into()),
            Value::Text("{a,b}".into()),
            Value::Bool(true),
        ]
    );
    assert_eq!(rows.len(), 2);

    let failed = session.apply(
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
    let amount = &run(
        &mut *session,
        "SELECT amount FROM kagi_apply.t WHERE id = 1",
    )
    .rows[0][0];
    assert_eq!(amount, &Value::Text("19.95".into()));
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn edits_join_an_open_transaction_and_undo_only_themselves() {
    let mut session = session_with_schema("kagi_joined");
    run(
        &mut *session,
        "CREATE TABLE kagi_joined.t (id int PRIMARY KEY, n int)",
    );
    run(
        &mut *session,
        "INSERT INTO kagi_joined.t VALUES (1, 1), (2, 2)",
    );
    let catalog = session.catalog().unwrap();
    let table = catalog.table("kagi_joined", "t").unwrap();
    let loaded = run(&mut *session, "SELECT * FROM kagi_joined.t ORDER BY id");
    let target = kagi_core::EditTarget::for_result(Some("kagi_joined"), table, &loaded).unwrap();
    let cv = |column: &str, value: &str| kagi_core::ColumnValue {
        column: column.into(),
        data_type: "integer".into(),
        value: Some(value.into()),
        binary: false,
    };
    let set = |id: &str, n: &str| RowChange::Update {
        key: vec![cv("id", id)],
        set: vec![cv("n", n)],
    };
    run(&mut *session, "BEGIN");
    run(&mut *session, "DELETE FROM kagi_joined.t WHERE id = 2");
    assert_eq!(
        session
            .apply_in_transaction(&target, &[set("1", "10")])
            .unwrap(),
        1
    );
    assert!(
        session
            .apply_in_transaction(&target, &[set("1", "0"), set("42", "0")])
            .is_err()
    );
    assert!(
        session
            .apply_in_transaction(&target, &[set("1", "not a number")])
            .is_err()
    );
    let rows = run(&mut *session, "SELECT id, n FROM kagi_joined.t").rows;
    assert_eq!(rows, [[Value::Int(1), Value::Int(10)]], "still usable");
    run(&mut *session, "ROLLBACK");
    let rows = run(&mut *session, "SELECT n FROM kagi_joined.t ORDER BY id").rows;
    assert_eq!(
        rows,
        [[Value::Int(1)], [Value::Int(2)]],
        "nothing committed"
    );
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn browse_pages_sorts_and_filters_with_typed_comparisons() {
    use kagi_core::{BrowseRequest, CompareOp, Direction, Filter};
    let mut session = session_with_schema("kagi_browse");
    run(
        &mut *session,
        "CREATE TABLE kagi_browse.t (id int PRIMARY KEY, name text, amount numeric(8,2), seen date)",
    );
    run(
        &mut *session,
        "INSERT INTO kagi_browse.t SELECT g, 'Row ' || g, g * 1.5, DATE '2026-01-01' + g FROM generate_series(1, 25) g",
    );
    run(
        &mut *session,
        "INSERT INTO kagi_browse.t VALUES (26, NULL, NULL, NULL)",
    );
    let catalog = session.catalog().unwrap();
    let mut request = BrowseRequest {
        namespace: Some("kagi_browse".into()),
        table: catalog.table("kagi_browse", "t").unwrap().clone(),
        sort: Vec::new(),
        filters: Vec::new(),
        offset: 20,
        limit: 10,
    };
    let ids =
        |result: &ResultSet| -> Vec<Value> { result.rows.iter().map(|r| r[0].clone()).collect() };

    let page = session.browse(&request).unwrap();
    assert_eq!(ids(&page), (21..=26).map(Value::Int).collect::<Vec<_>>());
    assert!(!page.truncated);
    assert_eq!(session.count(&request).unwrap(), 26);

    request.offset = 0;
    request.sort = vec![("amount".into(), Direction::Descending)];
    request.filters = vec![vec![
        ("amount".into(), Filter::Compare(CompareOp::Lt, "6".into())),
        (
            "seen".into(),
            Filter::Compare(CompareOp::Ge, "2026-01-02".into()),
        ),
    ]];
    let page = session.browse(&request).unwrap();
    assert_eq!(
        ids(&page),
        [3, 2, 1].map(Value::Int),
        "typed numeric and date comparisons"
    );

    request.sort.clear();
    request.filters = vec![vec![("name".into(), Filter::Contains("row 1".into()))]];
    let page = session.browse(&request).unwrap();
    assert!(page.truncated, "row 1 and 10..19 are more than a page");
    assert_eq!(session.count(&request).unwrap(), 11, "ILIKE ignores case");

    request.filters = vec![vec![("name".into(), Filter::IsNull)]];
    assert_eq!(ids(&session.browse(&request).unwrap()), [Value::Int(26)]);

    request.filters = vec![vec![(
        "amount".into(),
        Filter::Compare(CompareOp::Eq, "lots".into()),
    )]];
    let Err(Error::Query(message)) = session.browse(&request) else {
        panic!("a value of the wrong type is the server's error");
    };
    assert!(message.contains("numeric"), "{message}");
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn bytea_holding_text_saves_as_the_same_bytes() {
    use kagi_core::Changeset;
    let mut session = session_with_schema("kagi_bytea");
    run(
        &mut *session,
        "CREATE TABLE kagi_bytea.f (id int PRIMARY KEY, path bytea)",
    );
    run(
        &mut *session,
        r"INSERT INTO kagi_bytea.f VALUES (1, convert_to('C:\old', 'UTF8'))",
    );
    let catalog = session.catalog().unwrap();
    let table = catalog.table("kagi_bytea", "f").unwrap();
    let loaded = run(&mut *session, "SELECT * FROM kagi_bytea.f");
    assert_eq!(loaded.rows[0][1].cell_text().as_deref(), Some(r"C:\old"));
    let target = kagi_core::EditTarget::for_result(Some("kagi_bytea"), table, &loaded).unwrap();

    let mut changes = Changeset::new(1);
    changes
        .set_cell(0, 1, Some(r"C:\new\x41".into()), loaded.rows[0].get(1))
        .unwrap();
    let statements = changes.changes(&target, &loaded).unwrap();
    session.apply(&target, &statements).unwrap();

    let stored = run(
        &mut *session,
        "SELECT convert_from(path, 'UTF8') FROM kagi_bytea.f",
    );
    assert_eq!(
        stored.rows[0][0],
        Value::Text(r"C:\new\x41".into()),
        "byte for byte: no escape processing"
    );
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn a_running_statement_can_be_cancelled() {
    let mut session = PostgresDriver.connect(&profile(), None).unwrap();
    let canceller = session.canceller();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        canceller.cancel().unwrap();
    });
    let sleep = QueryRequest {
        text: "SELECT pg_sleep(10)".into(),
        row_limit: None,
    };
    let Err(Error::Query(message)) = session.execute(&sleep) else {
        panic!("a cancelled statement fails");
    };
    assert!(message.contains("cancel"), "{message}");
    stopper.join().unwrap();
    run(&mut *session, "SELECT 1");
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn structure_lists_defaults_indexes_and_foreign_keys() {
    let mut session = session_with_schema("kagi_structure");
    for sql in [
        "CREATE TABLE kagi_structure.teams (org int, code text, PRIMARY KEY (org, code))",
        "CREATE TABLE kagi_structure.users (
             id serial PRIMARY KEY,
             email text NOT NULL UNIQUE,
             created timestamptz DEFAULT now(),
             org int, team text,
             CONSTRAINT users_team_fk FOREIGN KEY (org, team)
                 REFERENCES kagi_structure.teams (org, code) ON DELETE CASCADE
         )",
        "CREATE INDEX users_lower_email ON kagi_structure.users (lower(email))",
    ] {
        run(&mut *session, sql);
    }
    let structure = session.structure(Some("kagi_structure"), "users").unwrap();

    let id = &structure.columns[0];
    assert!(id.primary_key);
    assert_eq!(id.data_type, "integer");
    assert!(
        id.default
            .as_deref()
            .is_some_and(|d| d.starts_with("nextval("))
    );
    assert_eq!(structure.columns[2].default.as_deref(), Some("now()"));
    assert!(!structure.columns[1].nullable);

    let indexes: Vec<(&str, Vec<&str>, bool, bool)> = structure
        .indexes
        .iter()
        .map(|i| {
            let columns = i.columns.iter().map(String::as_str).collect();
            (i.name.as_str(), columns, i.unique, i.primary)
        })
        .collect();
    assert_eq!(
        indexes,
        [
            ("users_pkey", vec!["id"], true, true),
            ("users_email_key", vec!["email"], true, false),
            ("users_lower_email", vec!["lower(email)"], false, false),
        ]
    );

    assert_eq!(
        structure.foreign_keys,
        [ForeignKeyDef {
            name: Some("users_team_fk".into()),
            columns: vec!["org".into(), "team".into()],
            ref_namespace: None,
            ref_table: "teams".into(),
            ref_columns: vec!["org".into(), "code".into()],
            on_update: "NO ACTION".into(),
            on_delete: "CASCADE".into(),
        }]
    );

    let keys = session.foreign_keys("kagi_structure").unwrap();
    assert_eq!(
        keys,
        Some(vec![kagi_core::SchemaKey {
            namespace: "kagi_structure".into(),
            table: "users".into(),
            key: structure.foreign_keys[0].clone(),
        }])
    );
}

fn encrypted(session: &mut dyn Session) -> bool {
    let result = run(
        session,
        "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
    );
    matches!(
        result.rows.first().and_then(|row| row.first()),
        Some(Value::Bool(true))
    )
}

#[test]
#[ignore = "needs a PostgreSQL server with TLS: KAGI_TEST_POSTGRES_TLS and KAGI_TEST_POSTGRES_CA"]
fn tls_modes_encrypt_and_check_the_certificate() {
    /*
     * A server whose certificate names `localhost` only, signed by the CA
     * in KAGI_TEST_POSTGRES_CA.
     */
    let spec = std::env::var("KAGI_TEST_POSTGRES_TLS").expect("KAGI_TEST_POSTGRES_TLS");
    let ca = std::env::var("KAGI_TEST_POSTGRES_CA").expect("KAGI_TEST_POSTGRES_CA");
    let config: Config = spec.parse().expect("a libpq connection string");
    let base = ConnectionProfile {
        host: "localhost".into(),
        port: config.get_ports().first().copied(),
        username: config.get_user().map(str::to_owned),
        database: config.get_dbname().map(str::to_owned),
        ..profile()
    };
    let with = |mode: TlsMode, ca: Option<&str>, host: &str| ConnectionProfile {
        host: host.into(),
        tls: TlsOptions {
            mode,
            ca_file: ca.map(str::to_owned),
            ..TlsOptions::default()
        },
        ..base.clone()
    };
    let connect = |profile: ConnectionProfile| PostgresDriver.connect(&profile, None);

    let mut plain = connect(with(TlsMode::Disable, None, "localhost")).unwrap();
    assert!(!encrypted(&mut *plain), "disable never encrypts");
    let mut required = connect(with(TlsMode::Require, None, "localhost")).unwrap();
    assert!(encrypted(&mut *required), "require encrypts, unchecked");

    let mut verified = connect(with(TlsMode::VerifyFull, Some(&ca), "localhost")).unwrap();
    assert!(encrypted(&mut *verified));
    let Some(Error::Connection(untrusted)) =
        connect(with(TlsMode::VerifyFull, None, "localhost")).err()
    else {
        panic!("an unknown authority is refused");
    };
    assert!(
        untrusted.len() > "localhost:1/postgres: error performing TLS handshake".len(),
        "the TLS library's reason is given: {untrusted}"
    );
    let wrong_name = connect(with(TlsMode::VerifyFull, Some(&ca), "127.0.0.1")).err();
    assert!(
        wrong_name.is_some(),
        "a certificate for another name is refused"
    );
    assert!(
        connect(with(TlsMode::VerifyCa, Some(&ca), "127.0.0.1")).is_ok(),
        "verify-ca checks the authority, not the name"
    );

    let port = base.port.unwrap_or(5432);
    let via = ConnectionProfile {
        via: Some(std::net::SocketAddr::from(([127, 0, 0, 1], port))),
        port: Some(1),
        ..with(TlsMode::VerifyFull, Some(&ca), "localhost")
    };
    let mut tunneled = connect(via).unwrap();
    assert!(
        encrypted(&mut *tunneled),
        "verified against localhost, dialled at 127.0.0.1"
    );
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn catalog_lists_routines_sequences_roles_and_databases() {
    let mut session = session_with_schema("kagi_objects");
    run(
        &mut *session,
        "CREATE FUNCTION kagi_objects.add(a integer, b integer) RETURNS integer \
         LANGUAGE sql AS 'SELECT a + b'",
    );
    run(
        &mut *session,
        "CREATE FUNCTION kagi_objects.add(a text) RETURNS text LANGUAGE sql AS 'SELECT a'",
    );
    run(
        &mut *session,
        "CREATE PROCEDURE kagi_objects.tidy() LANGUAGE sql AS 'SELECT 1'",
    );
    run(&mut *session, "CREATE SEQUENCE kagi_objects.ticket START 7");
    run(
        &mut *session,
        "CREATE EXTENSION IF NOT EXISTS pgcrypto SCHEMA kagi_objects",
    );

    let catalog = session.catalog().unwrap();
    let ns = catalog
        .namespaces
        .iter()
        .find(|ns| ns.name == "kagi_objects")
        .unwrap();
    assert!(
        ns.routines.iter().any(|r| r.name == "digest"),
        "pgcrypto's functions are listed"
    );
    let routines: Vec<_> = ns
        .routines
        .iter()
        .filter(|r| ["add", "tidy"].contains(&r.name.as_str()))
        .map(|r| (r.name.as_str(), r.kind, r.arguments.as_str()))
        .collect();
    assert_eq!(
        routines,
        [
            ("add", RoutineKind::Function, "a integer, b integer"),
            ("add", RoutineKind::Function, "a text"),
            ("tidy", RoutineKind::Procedure, ""),
        ]
    );
    assert_eq!(ns.sequences, ["ticket"]);
    assert!(!catalog.roles.is_empty(), "at least the connected role");
    assert!(catalog.roles.iter().all(|r| !r.name.starts_with("pg_")));

    let databases = session.session.databases().unwrap().unwrap();
    let current = profile().database.unwrap_or_else(|| "postgres".into());
    assert_eq!(databases.current, current);
    assert!(databases.names.contains(&current), "{databases:?}");
    assert!(!databases.names.iter().any(|db| db.starts_with("template")));

    let definition =
        |session: &mut Scratch, object: DbObject| session.session.definition(&object).unwrap();
    let overload = ns
        .routines
        .iter()
        .find(|r| r.name == "add" && r.arguments == "a text")
        .expect("the text overload")
        .clone();
    assert!(
        session
            .session
            .server_version()
            .is_some_and(|v| !v.is_empty()),
        "the server says its version"
    );
    let sql = definition(
        &mut session,
        DbObject::Routine {
            namespace: "kagi_objects".into(),
            routine: overload,
        },
    );
    assert!(sql.contains("FUNCTION kagi_objects.add(a text)"), "{sql}");
    let sql = definition(
        &mut session,
        DbObject::Sequence {
            namespace: "kagi_objects".into(),
            name: "ticket".into(),
        },
    );
    assert!(sql.starts_with("-- Last value: not used yet"), "{sql}");
    assert!(sql.contains("START WITH 7"), "{sql}");
    let role = catalog.roles[0].name.clone();
    let sql = definition(&mut session, DbObject::Role(role.clone()));
    assert!(
        sql.starts_with(&format!("CREATE ROLE {}", quote_identifier(&role))),
        "{sql}"
    );

    let gone = session.session.definition(&DbObject::Sequence {
        namespace: "kagi_objects".into(),
        name: "nope".into(),
    });
    assert!(matches!(gone, Err(Error::Query(_))));
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn explain_reads_the_query_plan() {
    let mut session = session_with_schema("kagi_explain");
    run(
        &mut *session,
        "CREATE TABLE kagi_explain.users (id bigint PRIMARY KEY, city text)",
    );
    let sql = kagi_core::explain_sql(
        kagi_core::Dialect::Postgres,
        "SELECT * FROM kagi_explain.users WHERE id = 1",
    )
    .unwrap();
    let plan =
        kagi_core::read_plan(kagi_core::Dialect::Postgres, &run(&mut *session, &sql)).unwrap();
    assert_eq!(plan[0].label, "Index Scan on users using users_pkey");
    assert!(plan[0].cost.is_some_and(|cost| cost > 0.0));
    assert_eq!(plan[0].rows, Some(1));
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn alter_changes_the_structure_all_or_nothing() {
    use kagi_core::{AlterTarget, NewColumn, StructureChange, alter_statements};
    let mut db = session_with_schema("kagi_alter");
    for sql in [
        "CREATE TABLE kagi_alter.teams (id int PRIMARY KEY)",
        "CREATE TABLE kagi_alter.users (id int PRIMARY KEY, name varchar(20) DEFAULT 'x', team_id int)",
        "INSERT INTO kagi_alter.users VALUES (1, 'ana', NULL)",
    ] {
        run(&mut *db, sql);
    }
    let columns = db.structure(Some("kagi_alter"), "users").unwrap().columns;
    let target = AlterTarget {
        namespace: Some("kagi_alter"),
        table: "users",
        columns: &columns,
    };
    let plan = |changes: &[StructureChange]| {
        alter_statements(Dialect::Postgres, &target, changes).unwrap()
    };
    let changes = [
        StructureChange::AddColumn(NewColumn {
            name: "age".into(),
            data_type: "int".into(),
            nullable: false,
            default: Some("0".into()),
        }),
        StructureChange::SetType {
            column: "name".into(),
            data_type: "text".into(),
        },
        StructureChange::SetNullable {
            column: "name".into(),
            nullable: false,
        },
        StructureChange::SetDefault {
            column: "name".into(),
            default: None,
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
    ];
    db.alter(&plan(&changes)).unwrap();
    let structure = db.structure(Some("kagi_alter"), "users").unwrap();
    let name = &structure.columns[1];
    assert_eq!(
        (
            name.data_type.as_str(),
            name.nullable,
            name.default.as_deref()
        ),
        ("text", false, None)
    );
    assert_eq!(structure.columns[3].name, "age");
    assert_eq!(
        structure.foreign_keys[0].name.as_deref(),
        Some("users_team")
    );

    let failing = plan(&[
        StructureChange::DropForeignKey("users_team".into()),
        StructureChange::DropColumn("nope".into()),
    ]);
    assert!(matches!(db.alter(&failing), Err(Error::Query(_))));
    let structure = db.structure(Some("kagi_alter"), "users").unwrap();
    assert_eq!(structure.foreign_keys.len(), 1, "rolled back");
    run(&mut *db, "SELECT 1");
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn a_primary_key_is_changed_by_its_constraints_name() {
    use kagi_core::{AlterTarget, StructureDraft, alter_statements};
    let mut db = session_with_schema("kagi_keys");
    run(
        &mut *db,
        "CREATE TABLE kagi_keys.items (id int PRIMARY KEY, code text NOT NULL, note text)",
    );
    let read = db.structure(Some("kagi_keys"), "items").unwrap();
    let mut draft = StructureDraft::new(&read);
    draft.set_primary_key("code, id").unwrap();
    let target = AlterTarget {
        namespace: Some("kagi_keys"),
        table: "items",
        columns: &read.columns,
    };
    let plan = alter_statements(Dialect::Postgres, &target, &draft.changes()).unwrap();
    db.alter(&plan).unwrap();
    let structure = db.structure(Some("kagi_keys"), "items").unwrap();
    let key = structure.indexes.iter().find(|i| i.primary).unwrap();
    assert_eq!(key.columns, ["code", "id"]);

    let mut draft = StructureDraft::new(&structure);
    draft.set_primary_key("").unwrap();
    db.alter(&alter_statements(Dialect::Postgres, &target, &draft.changes()).unwrap())
        .unwrap();
    let keyless = db.structure(Some("kagi_keys"), "items").unwrap();
    assert!(keyless.indexes.iter().all(|i| !i.primary));
    let mut draft = StructureDraft::new(&keyless);
    draft.set_primary_key("note").unwrap();
    db.alter(&alter_statements(Dialect::Postgres, &target, &draft.changes()).unwrap())
        .unwrap();
    let structure = db.structure(Some("kagi_keys"), "items").unwrap();
    assert!(structure.columns[2].primary_key, "and NOT NULL made by it");
    assert!(!structure.columns[2].nullable);
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn activity_lists_sessions_and_kill_ends_one() {
    let mut watcher = PostgresDriver.connect(&profile(), None).expect("connects");
    let mut other = PostgresDriver.connect(&profile(), None).expect("connects");
    let pid = match run(&mut *other, "SELECT pg_backend_pid()").rows[0][0] {
        Value::Int(pid) => pid.to_string(),
        ref other => panic!("a pid, got {other:?}"),
    };
    let list = watcher.activity().unwrap().expect("a server lists them");
    assert!(list.iter().any(|a| a.own), "this one is marked");
    assert!(list.iter().any(|a| a.id == pid && !a.own), "{list:?}");
    watcher.kill(&pid, kagi_core::Kill::Session).unwrap();
    let after = other.execute(&QueryRequest {
        text: "SELECT 1".into(),
        row_limit: None,
    });
    assert!(matches!(after, Err(Error::Lost(_))), "{after:?}");
    assert!(
        watcher.kill("999999", kagi_core::Kill::Query).is_err(),
        "a gone pid says so"
    );
}

#[test]
#[ignore = "needs a PostgreSQL server: see the module docs"]
fn roles_are_created_granted_revoked_and_dropped() {
    use kagi_core::{Grant, GrantTarget, NewRole, create_role, drop_role, grant_role};
    let mut session = session_with_schema("kagi_roles");
    run(&mut *session, "CREATE TABLE kagi_roles.t (a int)");
    run(&mut *session, "DROP ROLE IF EXISTS kagi_reader");
    let role = NewRole {
        name: "kagi_reader".into(),
        password: "pw".into(),
        can_login: true,
    };
    let dialect = kagi_core::Dialect::Postgres;
    run(&mut *session, &create_role(dialect, &role).unwrap().run);
    let stored = run(
        &mut *session,
        "SELECT rolpassword LIKE 'SCRAM-SHA-256$%' FROM pg_authid WHERE rolname = 'kagi_reader'",
    );
    assert_eq!(
        stored.rows[0][0],
        Value::Bool(true),
        "a SCRAM verifier, sent as one"
    );
    let select = Grant::Privileges {
        privileges: vec!["SELECT".into()],
        on: GrantTarget::Table {
            namespace: "kagi_roles".into(),
            name: "t".into(),
        },
    };
    let can = |session: &mut Scratch| {
        run(
            &mut **session,
            "SELECT has_table_privilege('kagi_reader', 'kagi_roles.t', 'SELECT')",
        )
        .rows[0][0]
            .clone()
    };
    run(
        &mut *session,
        &grant_role(
            dialect,
            "kagi_reader",
            &select,
            kagi_core::GrantAction::Grant,
        )
        .unwrap()
        .run,
    );
    assert_eq!(can(&mut session), Value::Bool(true));
    run(
        &mut *session,
        &grant_role(
            dialect,
            "kagi_reader",
            &select,
            kagi_core::GrantAction::Revoke,
        )
        .unwrap()
        .run,
    );
    assert_eq!(can(&mut session), Value::Bool(false));
    run(&mut *session, &drop_role(dialect, "kagi_reader").run);
    let left = run(
        &mut *session,
        "SELECT count(*) FROM pg_roles WHERE rolname = 'kagi_reader'",
    );
    assert_eq!(left.rows[0][0], Value::Int(0));
}

#[test]
#[ignore = "needs a PostgreSQL server and its client tools (pg_dump, pg_restore)"]
fn a_database_is_dumped_and_restored_with_the_engine_s_tools() {
    let base = profile();
    let mut admin = PostgresDriver.connect(&base, None).unwrap();
    for name in ["kagi_dump_from", "kagi_dump_into"] {
        run(&mut *admin, &format!("DROP DATABASE IF EXISTS {name}"));
        run(&mut *admin, &format!("CREATE DATABASE {name}"));
    }
    let on = |database: &str| ConnectionProfile {
        database: Some(database.into()),
        ..base.clone()
    };
    let mut from = PostgresDriver.connect(&on("kagi_dump_from"), None).unwrap();
    run(
        &mut *from,
        "CREATE TABLE pets (id int PRIMARY KEY, name text NOT NULL)",
    );
    run(
        &mut *from,
        "INSERT INTO pets VALUES (1, 'Corgi'), (2, 'Akita')",
    );
    drop(from);

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("shop.dump");
    let mut said = Vec::new();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    crate::run_tool(
        &on("kagi_dump_from"),
        None,
        kagi_core::DumpJob::Dump,
        &file,
        &mut |line| said.push(line),
        &cancel,
    )
    .unwrap();
    assert!(said.iter().any(|line| line.contains("pets")), "{said:?}");
    crate::run_tool(
        &on("kagi_dump_into"),
        None,
        kagi_core::DumpJob::Restore,
        &file,
        &mut |_| {},
        &cancel,
    )
    .unwrap();
    let mut into = PostgresDriver.connect(&on("kagi_dump_into"), None).unwrap();
    let pets = run(&mut *into, "SELECT name FROM pets ORDER BY id");
    assert_eq!(
        pets.rows,
        [[Value::Text("Corgi".into())], [Value::Text("Akita".into())]]
    );
    drop(into);
    for name in ["kagi_dump_from", "kagi_dump_into"] {
        run(&mut *admin, &format!("DROP DATABASE {name}"));
    }
}
