use std::path::Path;

use super::*;
use crate::{ConnectionId, SafeMode, TlsOptions};

fn profile(engine: Engine) -> ConnectionProfile {
    ConnectionProfile {
        id: ConnectionId("x".into()),
        name: "Shop prod".into(),
        engine,
        host: "db.internal".into(),
        port: None,
        database: Some("shop".into()),
        username: Some("app".into()),
        password: None,
        color: None,
        safe_mode: SafeMode::Off,
        commit: crate::CommitMode::Auto,
        group: None,
        srv: false,
        ssh: None,
        tls: TlsOptions::default(),
        via: None,
        database_type: None,
        object_store: None,
        mqtt: None,
        nats: None,
        kafka: None,
    }
}

type Program = (
    &'static str,
    Vec<String>,
    Vec<(String, String)>,
    Option<String>,
);

fn program(run: ToolRun) -> Program {
    match run {
        ToolRun::Program {
            program,
            args,
            env,
            stdin,
            config: _,
        } => (program, args, env, stdin),
        ToolRun::Statements(statements) => panic!("statements: {statements:?}"),
        ToolRun::Written { schema_sql } => panic!("written from {schema_sql}"),
        ToolRun::Replay => panic!("replayed"),
    }
}

#[test]
fn postgres_dumps_with_pg_dump_and_keeps_the_password_off_the_command_line() {
    let file = Path::new("/tmp/shop.dump");
    let (name, args, env, _) = program(
        tool_run(
            &profile(Engine::Postgres),
            Some("s3cret"),
            DumpJob::Dump,
            file,
            None,
            RestoreFormat::Custom,
        )
        .unwrap(),
    );
    assert_eq!(name, "pg_dump");
    assert!(
        args.windows(2).any(|w| w == ["--host", "db.internal"]),
        "{args:?}"
    );
    assert!(args.windows(2).any(|w| w == ["--port", "5432"]));
    assert!(args.contains(&"--format=custom".to_owned()));
    assert!(args.windows(2).any(|w| w == ["--dbname", "shop"]));
    assert!(
        !args.iter().any(|a| a.contains("s3cret")),
        "never on the command line"
    );
    assert!(env.contains(&("PGPASSWORD".into(), "s3cret".into())));
    assert!(env.contains(&("PGSSLMODE".into(), "prefer".into())));

    let via = "127.0.0.1:40123".parse().ok();
    let (name, args, _, _) = program(
        tool_run(
            &profile(Engine::Postgres),
            None,
            DumpJob::Restore,
            file,
            via,
            RestoreFormat::PlainSql,
        )
        .unwrap(),
    );
    assert_eq!(name, "psql");
    assert!(
        args.contains(&"host='db.internal' hostaddr=127.0.0.1 port=40123 dbname='shop'".to_owned()),
        "{args:?}"
    );
    let (name, args, _, _) = program(
        tool_run(
            &profile(Engine::Postgres),
            None,
            DumpJob::Restore,
            file,
            None,
            RestoreFormat::Custom,
        )
        .unwrap(),
    );
    assert_eq!(name, "pg_restore");
    assert_eq!(args.last().map(String::as_str), Some("/tmp/shop.dump"));
}

#[test]
fn mysql_dumps_with_mysqldump_and_restores_through_stdin() {
    let file = Path::new("/tmp/shop.sql");
    let mut mysql = profile(Engine::Mysql);
    mysql.tls.mode = TlsMode::VerifyFull;
    let (name, args, env, stdin) = program(
        tool_run(
            &mysql,
            Some("pw"),
            DumpJob::Dump,
            file,
            None,
            RestoreFormat::Custom,
        )
        .unwrap(),
    );
    assert_eq!((name, stdin), ("mysqldump", None));
    assert!(args.contains(&"--ssl-mode=VERIFY_IDENTITY".to_owned()));
    assert_eq!(args.last().map(String::as_str), Some("shop"));
    assert_eq!(env, [("MYSQL_PWD".to_owned(), "pw".to_owned())]);

    let mut maria = profile(Engine::Mariadb);
    maria.tls.mode = TlsMode::Require;
    let (name, args, _, stdin) = program(
        tool_run(
            &maria,
            None,
            DumpJob::Restore,
            file,
            None,
            RestoreFormat::Custom,
        )
        .unwrap(),
    );
    assert_eq!((name, stdin.as_deref()), ("mysql", Some("/tmp/shop.sql")));
    assert!(
        args.contains(&"--ssl".to_owned()) && !args.iter().any(|a| a.starts_with("--ssl-mode"))
    );
    maria.database = None;
    let (_, args, _, _) = program(
        tool_run(
            &maria,
            None,
            DumpJob::Dump,
            file,
            None,
            RestoreFormat::Custom,
        )
        .unwrap(),
    );
    assert!(args.contains(&"--all-databases".to_owned()));
}

#[test]
fn files_dump_through_their_own_statements() {
    let mut sqlite = profile(Engine::Sqlite);
    sqlite.host = "/data/shop.db".into();
    assert_eq!(
        tool_run(
            &sqlite,
            None,
            DumpJob::Dump,
            Path::new("/tmp/it's.db"),
            None,
            RestoreFormat::Custom
        ),
        Ok(ToolRun::Statements(vec![
            "VACUUM INTO '/tmp/it''s.db'".into()
        ]))
    );
    assert!(
        tool_run(
            &sqlite,
            None,
            DumpJob::Restore,
            Path::new("/tmp/a.db"),
            None,
            RestoreFormat::Custom
        )
        .is_err()
    );
    let duckdb = profile(Engine::Duckdb);
    assert_eq!(
        tool_run(
            &duckdb,
            None,
            DumpJob::Restore,
            Path::new("/tmp/out"),
            None,
            RestoreFormat::Custom
        ),
        Ok(ToolRun::Statements(vec![
            "IMPORT DATABASE '/tmp/out'".into()
        ]))
    );
    assert!(
        tool_run(
            &profile(Engine::Redis),
            None,
            DumpJob::Dump,
            Path::new("/x"),
            None,
            RestoreFormat::Custom
        )
        .is_err()
    );
}

#[test]
fn a_dump_is_named_after_its_database_and_day() {
    assert_eq!(
        dump_file_name(&profile(Engine::Postgres), "2026-10-10"),
        "shop-2026-10-10.dump"
    );
    let mut server = profile(Engine::Mysql);
    server.database = None;
    assert_eq!(
        dump_file_name(&server, "2026-10-10"),
        "Shop_prod-2026-10-10.sql"
    );
}

#[test]
fn a_mysql_restore_needs_its_database_and_a_tunnel_skips_the_host_check() {
    let mut server = profile(Engine::Mysql);
    server.database = None;
    assert!(
        tool_run(
            &server,
            None,
            DumpJob::Restore,
            Path::new("/x.sql"),
            None,
            RestoreFormat::Custom
        )
        .is_err()
    );
    let mut mysql = profile(Engine::Mysql);
    mysql.tls.mode = TlsMode::VerifyFull;
    let via = "127.0.0.1:40123".parse().ok();
    let (_, args, _, _) = program(
        tool_run(
            &mysql,
            None,
            DumpJob::Dump,
            Path::new("/x.sql"),
            via,
            RestoreFormat::Custom,
        )
        .unwrap(),
    );
    assert!(
        args.contains(&"--ssl-mode=VERIFY_CA".to_owned()),
        "{args:?}"
    );
}

#[test]
fn cratedb_offers_no_dump_or_restore() {
    let crate_db = ConnectionProfile {
        database_type: Some(crate::CRATEDB.into()),
        ..profile(Engine::Postgres)
    };
    assert!(offers(&profile(Engine::Postgres), DumpJob::Dump));
    assert!(!offers(&crate_db, DumpJob::Dump));
    assert!(!offers(&crate_db, DumpJob::Restore));
}

#[test]
fn cockroachdb_is_dumped_and_restored_by_kagi() {
    let cockroach = ConnectionProfile {
        database_type: Some(crate::COCKROACH.into()),
        ..profile(Engine::Postgres)
    };
    let run = |job, format| {
        tool_run(
            &cockroach,
            None,
            job,
            Path::new("/tmp/shop.sql"),
            None,
            format,
        )
        .unwrap()
    };
    assert_eq!(
        run(DumpJob::Dump, RestoreFormat::Custom),
        ToolRun::Written {
            schema_sql: "SHOW CREATE ALL TABLES"
        }
    );
    assert_eq!(
        run(DumpJob::Restore, RestoreFormat::PlainSql),
        ToolRun::Replay,
        "through Kagi's session: no psql needed"
    );
    assert_eq!(
        dump_file_name(&cockroach, "2026-10-23"),
        "shop-2026-10-23.sql"
    );
}

#[test]
fn a_written_dump_puts_the_rows_between_the_tables_and_their_keys() {
    use crate::{ColumnDef, TableDef, TableKind, Value, written};
    let (before, after) = written::split_schema(
        vec![
            "CREATE SEQUENCE public.a_id_seq MINVALUE 1 START 1;".into(),
            "CREATE SEQUENCE public.a_id_seq_2 START 1;".into(),
            "CREATE TABLE public.a (id INT8 PRIMARY KEY)".into(),
            "ALTER TABLE public.b ADD CONSTRAINT b_a FOREIGN KEY (a) REFERENCES public.a(id);"
                .into(),
            "-- Validate foreign key constraints.".into(),
            "ALTER TABLE public.b VALIDATE CONSTRAINT b_a;".into(),
            "CREATE VIEW public.v AS SELECT 1".into(),
        ],
        &["public.a_id_seq".to_owned()],
    );
    assert_eq!(
        before,
        [
            "CREATE SEQUENCE public.a_id_seq_2 START 1;",
            "CREATE TABLE public.a (id INT8 PRIMARY KEY);",
            "CREATE VIEW public.v AS SELECT 1;"
        ],
        "an identity column's own sequence is left to it"
    );
    assert_eq!(
        after,
        [
            "ALTER TABLE public.b ADD CONSTRAINT b_a FOREIGN KEY (a) REFERENCES public.a(id);",
            "-- Validate foreign key constraints.",
            "ALTER TABLE public.b VALIDATE CONSTRAINT b_a;",
        ]
    );

    let column = |name: &str, primary_key| ColumnDef {
        name: name.into(),
        data_type: "text".into(),
        nullable: true,
        primary_key,
    };
    let table = TableDef {
        name: "pets".into(),
        kind: TableKind::Table,
        columns: vec![column("id", true), column("name", false)],
        publish: None,
        caution: None,
    };
    let page = written::page_sql(
        crate::Dialect::Postgres,
        Some("public"),
        &table,
        "17.5",
        500,
    )
    .unwrap();
    assert_eq!(
        page,
        "SELECT \"id\"::TEXT, \"name\"::TEXT FROM \"public\".\"pets\" AS OF SYSTEM TIME '17.5' ORDER BY \"id\" \
         LIMIT 500 OFFSET 500"
    );
    let rows = vec![
        vec![Value::Text("1".into()), Value::Text("O'Malley".into())],
        vec![Value::Text("2".into()), Value::Null],
    ];
    assert_eq!(
        written::insert_sql(crate::Dialect::Postgres, Some("public"), &table, &rows).unwrap(),
        "INSERT INTO \"public\".\"pets\" (\"id\", \"name\") VALUES\n('1', 'O''Malley'),\n('2', NULL);"
    );
    assert_eq!(
        written::insert_sql(crate::Dialect::Postgres, None, &table, &[]),
        None
    );
}

#[test]
fn vitess_dumps_without_the_gtids_it_refuses_to_flush() {
    let dump = |database_type: Option<&str>, database: Option<&str>| {
        tool_run(
            &ConnectionProfile {
                database_type: database_type.map(str::to_owned),
                database: database.map(str::to_owned),
                ..profile(Engine::Mysql)
            },
            None,
            DumpJob::Dump,
            Path::new("/tmp/shop.sql"),
            None,
            RestoreFormat::Custom,
        )
    };
    let flags = |database_type| {
        let (_, args, _, _) = program(dump(database_type, Some("shop")).unwrap());
        args.contains(&"--set-gtid-purged=OFF".to_owned())
    };
    assert!(flags(Some(crate::VITESS)));
    assert!(!flags(None), "MySQL's own reads them");
    assert!(
        matches!(dump(Some(crate::VITESS), None), Err(Error::Query(m)) if m.contains("one Vitess")),
        "not the whole server, its own `_vt` with it"
    );
    let snapshot = |database_type| {
        let (_, args, _, _) = program(dump(database_type, Some("shop")).unwrap());
        args.contains(&"--single-transaction".to_owned())
    };
    assert!(snapshot(None));
    assert!(
        !snapshot(Some(crate::SINGLESTORE)),
        "SingleStore has no consistent snapshot"
    );

    let (_, args, _, _) = program(dump(Some(crate::DORIS), Some("shop")).unwrap());
    for flag in [
        "--skip-triggers",
        "--set-gtid-purged=OFF",
        "--no-tablespaces",
    ] {
        assert!(args.contains(&flag.to_owned()), "{flag}: {args:?}");
    }
    for flag in ["--single-transaction", "--routines", "--triggers"] {
        assert!(!args.contains(&flag.to_owned()), "{flag}: {args:?}");
    }
    assert!(matches!(
        dump(Some(crate::DORIS), None),
        Err(Error::Query(m)) if m.contains("one Apache Doris database")
    ));
}

#[test]
fn a_written_dump_leaves_computed_columns_and_opens_identity_ones() {
    use crate::{ColumnDef, Dialect, TableDef, TableKind, Value, written};
    let text = |s: &str| Value::Text(s.into());
    let generated = written::Generated::from_rows(&[
        vec![text("id"), text("NEVER"), text("ALWAYS")],
        vec![text("total"), text("ALWAYS"), Value::Null],
        vec![text("n"), text("NEVER"), text("BY DEFAULT")],
    ]);
    assert_eq!(generated.computed, ["total"]);
    assert_eq!(
        generated.identity,
        [("id".to_owned(), true), ("n".to_owned(), false)]
    );
    let column = |name: &str| ColumnDef {
        name: name.into(),
        data_type: "int".into(),
        nullable: true,
        primary_key: name == "id",
    };
    let table = TableDef {
        name: "t".into(),
        kind: TableKind::Table,
        columns: vec![column("id"), column("total"), column("n")],
        publish: None,
        caution: None,
    };
    let names: Vec<String> = generated
        .inserted(&table)
        .columns
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["id", "n"], "the server computes the rest");
    assert_eq!(
        generated.identity_sql(Dialect::Postgres, "public", "t", true),
        ["ALTER TABLE \"public\".\"t\" ALTER COLUMN \"id\" SET GENERATED BY DEFAULT;"]
    );
    assert_eq!(
        generated.identity_sql(Dialect::Postgres, "public", "t", false),
        ["ALTER TABLE \"public\".\"t\" ALTER COLUMN \"id\" SET GENERATED ALWAYS;"]
    );
    assert_eq!(
        written::restart_sql("'public.s'", "41", "1").as_deref(),
        Some("SELECT setval('public.s', 41, true);")
    );
    assert_eq!(
        written::restart_sql("'public.s'", "0", "1"),
        None,
        "never used"
    );
}

#[test]
fn a_written_dump_makes_schemas_that_may_be_there_and_forgets_its_database() {
    use crate::written;
    assert_eq!(
        written::schema_statement("CREATE SCHEMA public;"),
        "CREATE SCHEMA IF NOT EXISTS public;"
    );
    assert_eq!(
        written::schema_statement("CREATE TYPE public.mood AS ENUM ('a')"),
        "CREATE TYPE public.mood AS ENUM ('a');"
    );
    assert_eq!(
        written::without_database(
            "CREATE VIEW app.v (id) AS SELECT id FROM shop.app.people JOIN \"shop\".app.t ON true",
            "shop"
        ),
        "CREATE VIEW app.v (id) AS SELECT id FROM app.people JOIN app.t ON true"
    );
    assert_eq!(
        written::without_database("SELECT myshop.app.x, shopping.y", "shop"),
        "SELECT myshop.app.x, shopping.y",
        "only the database's own name"
    );
}

#[test]
fn a_written_dump_makes_its_roles_and_grants() {
    use crate::{Dialect, Value, written};
    let t = |s: &str| Value::Text(s.into());
    assert_eq!(
        written::role_statements(
            Dialect::Postgres,
            &[
                vec![t("ops"), t("CONTROLJOB, CREATEDB, NOLOGIN"), t("{}")],
                vec![t("reader"), t("VALID UNTIL=2027-01-01"), t("{ops,team}")],
            ]
        ),
        [
            "CREATE ROLE IF NOT EXISTS \"ops\" WITH CONTROLJOB CREATEDB NOLOGIN;",
            "CREATE USER IF NOT EXISTS \"reader\" WITH VALID UNTIL '2027-01-01';",
            "GRANT \"ops\" TO \"reader\";",
            "GRANT \"team\" TO \"reader\";",
        ]
    );
    let grant = |schema: Value, object: Value, kind: &str, privilege: &str, option: &str| {
        vec![
            schema,
            object,
            t(kind),
            t("reader"),
            t(privilege),
            t(option),
        ]
    };
    assert_eq!(
        written::grant_statements(
            Dialect::Postgres,
            &[
                grant(Value::Null, Value::Null, "database", "CONNECT", "false"),
                grant(t("app"), Value::Null, "schema", "USAGE", "false"),
                grant(t("public"), t("pets"), "table", "SELECT", "true"),
                grant(t("public"), t("_mood"), "type", "USAGE", "false"),
                grant(t("app"), t("f(int8)"), "routine", "EXECUTE", "false"),
                grant(t("app"), t("wake()"), "routine", "EXECUTE", "false"),
            ],
            &[("app".to_owned(), "wake".to_owned())],
        ),
        [
            "-- On the database: GRANT CONNECT ON DATABASE <it> TO \"reader\";",
            "GRANT USAGE ON SCHEMA \"app\" TO \"reader\";",
            "GRANT SELECT ON TABLE \"public\".\"pets\" TO \"reader\" WITH GRANT OPTION;",
            "GRANT EXECUTE ON FUNCTION \"app\".\"f\"(int8) TO \"reader\";",
            "GRANT EXECUTE ON PROCEDURE \"app\".\"wake\"() TO \"reader\";",
        ]
    );
}

#[test]
fn routines_come_after_the_routines_they_call() {
    use crate::written;
    let routine = |name: &str, body: &str| ("app".to_owned(), name.to_owned(), body.to_owned());
    let order = written::in_dependency_order(vec![
        routine(
            "a_total",
            "CREATE FUNCTION app.a_total() AS 'SELECT app.z_double(1)'",
        ),
        routine(
            "b_uses",
            "CREATE FUNCTION app.b_uses() AS 'SELECT a_total()'",
        ),
        routine(
            "z_double",
            "CREATE FUNCTION app.z_double(x INT) AS 'SELECT x * 2'",
        ),
        routine("z", "CREATE FUNCTION app.z() AS 'SELECT z_doubled'"),
    ]);
    let names: Vec<&str> = order
        .iter()
        .map(|s| s.split(['(', ' ']).nth(2).unwrap_or_default())
        .collect();
    assert_eq!(
        names,
        ["app.z_double", "app.a_total", "app.b_uses", "app.z"],
        "z_doubled isn't z_double, nor z"
    );
    let circle =
        written::in_dependency_order(vec![routine("p", "SELECT q()"), routine("q", "SELECT p()")]);
    assert_eq!(circle, ["SELECT q()", "SELECT p()"]);
}

#[test]
fn a_dump_reads_back_a_statement_at_a_time() {
    use crate::{Dialect, written};
    let mut reader = written::StatementReader::default();
    let mut statements = Vec::new();
    for line in [
        "-- A dump.\n",
        "CREATE TABLE t (a STRING);\n",
        "\n",
        "INSERT INTO t VALUES ('a;b'),\n",
        "('it''s; fine');\n",
        "CREATE FUNCTION f() AS $$\n",
        "  SELECT 1;\n",
        "$$;\n",
        "-- On the database: GRANT CONNECT ON DATABASE <it> TO \"team\";\n",
        "GRANT SELECT ON TABLE t TO \"team\";\n",
        "-- On the database: GRANT CREATE ON DATABASE <it> TO \"ops\";\n",
    ] {
        statements.extend(reader.push(line));
    }
    let rest = reader.finish();
    assert_eq!(
        statements,
        [
            "-- A dump.\nCREATE TABLE t (a STRING);",
            "INSERT INTO t VALUES ('a;b'),\n('it''s; fine');",
            "CREATE FUNCTION f() AS $$\n  SELECT 1;\n$$;",
            "-- On the database: GRANT CONNECT ON DATABASE <it> TO \"team\";\nGRANT SELECT ON TABLE t TO \"team\";",
        ]
    );
    assert_eq!(
        written::database_grants(&statements[3], Dialect::Postgres, "shop2"),
        ["GRANT CONNECT ON DATABASE \"shop2\" TO \"team\";"]
    );
    let rest = rest.expect("the last grant, after every ;");
    assert!(!written::runs_anything(&rest), "only a comment");
    assert_eq!(
        written::database_grants(&rest, Dialect::Postgres, "shop2"),
        ["GRANT CREATE ON DATABASE \"shop2\" TO \"ops\";"]
    );
}

#[test]
fn a_libsql_server_is_dumped_and_restored_through_a_session() {
    let turso = ConnectionProfile {
        engine: Engine::Turso,
        host: "db-org.turso.io".into(),
        name: "notes".into(),
        database: None,
        ..profile(Engine::Turso)
    };
    assert!(offers(&turso, DumpJob::Dump) && offers(&turso, DumpJob::Restore));
    assert_eq!(dump_file_name(&turso, "2026-11-01"), "notes-2026-11-01.sql");
    let run = |job| {
        tool_run(
            &turso,
            None,
            job,
            Path::new("/tmp/d.sql"),
            None,
            RestoreFormat::PlainSql,
        )
    };
    assert_eq!(
        run(DumpJob::Dump).unwrap(),
        ToolRun::Written {
            schema_sql: sqlite::SCHEMA_SQL
        }
    );
    assert_eq!(run(DumpJob::Restore).unwrap(), ToolRun::Replay);
}

fn mongo_run(
    job: DumpJob,
    profile: &ConnectionProfile,
    password: Option<&str>,
) -> (&'static str, Vec<String>, Option<String>) {
    match tool_run(
        profile,
        password,
        job,
        Path::new("/tmp/shop.archive.gz"),
        None,
        RestoreFormat::Custom,
    )
    .unwrap()
    {
        ToolRun::Program {
            program,
            args,
            config,
            ..
        } => (program, args, config),
        other => panic!("{other:?}"),
    }
}

fn restore_run(
    profile: &ConnectionProfile,
    collections: &[(&'static str, &'static str)],
) -> Result<(&'static str, Vec<String>, Option<String>)> {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("eventco.archive.gz");
    std::fs::write(&path, super::mongo_archive::test_archive(collections)).unwrap();
    match tool_run(
        profile,
        None,
        DumpJob::Restore,
        &path,
        None,
        RestoreFormat::Custom,
    )? {
        ToolRun::Program {
            program,
            args,
            config,
            ..
        } => Ok((program, args, config)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_mongodb_archive_restores_into_the_connections_database_under_its_name() {
    let mongo = profile(Engine::Mongo);
    let (_, args, _) = restore_run(&mongo, &[("eventco", "events")]).unwrap();
    assert!(
        args.contains(&"--nsFrom=eventco.*".to_owned())
            && args.contains(&"--nsTo=shop.*".to_owned()),
        "renamed into shop: {args:?}"
    );
    assert!(!args.iter().any(|a| a.starts_with("--nsInclude")));
    let (_, args, _) = restore_run(&mongo, &[("billing", "a"), ("shop", "b")]).unwrap();
    assert!(args.contains(&"--nsInclude=shop.*".to_owned()));
    let refused = restore_run(&mongo, &[("billing", "a"), ("eventco", "b")]).unwrap_err();
    assert!(
        refused.to_string().contains("billing, eventco"),
        "{refused}"
    );
    assert!(restore_run(&mongo, &[]).is_err(), "an empty archive");
    let server = ConnectionProfile {
        database: None,
        ..profile(Engine::Mongo)
    };
    let (_, args, _) = restore_run(&server, &[("eventco", "events")]).unwrap();
    assert!(!args.iter().any(|a| a.starts_with("--ns")), "{args:?}");
}

#[test]
fn a_replacing_restore_drops_each_collection_first_under_the_same_rules() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("eventco.archive.gz");
    std::fs::write(
        &path,
        super::mongo_archive::test_archive(&[("eventco", "events")]),
    )
    .unwrap();
    let ToolRun::Program { program, args, .. } = task_run(
        &profile(Engine::Mongo),
        None,
        &ToolTask::restore(true),
        &path,
        None,
        RestoreFormat::Custom,
    )
    .unwrap() else {
        panic!("a program");
    };
    assert_eq!(program, "mongorestore");
    for arg in ["--drop", "--nsFrom=eventco.*", "--nsTo=shop.*"] {
        assert!(args.contains(&arg.to_owned()), "{arg} in {args:?}");
    }
    let postgres = task_run(
        &profile(Engine::Postgres),
        None,
        &ToolTask::restore(true),
        &path,
        None,
        RestoreFormat::Custom,
    );
    assert!(postgres.is_err(), "only MongoDB's restores replace");
    assert!(Engine::Mongo.restore_replaces() && !Engine::Postgres.restore_replaces());
    assert_eq!(
        ToolRefusal::of("error: Authentication failed."),
        Some(ToolRefusal::SignIn)
    );
    assert_eq!(
        ToolRefusal::of("Cannot specify different authSource in connection URI"),
        Some(ToolRefusal::AuthSourceClash)
    );
    assert_eq!(ToolRefusal::of("connection refused"), None);
}

#[test]
fn a_refused_sign_in_tries_the_other_authentication_database() {
    let args = |list: &[&str]| list.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
    let mongo = profile(Engine::Mongo);
    let retried = auth_retry(
        &mongo,
        &args(&["--username=app", "--authenticationDatabase=shop"]),
    );
    assert_eq!(
        retried,
        Some((
            args(&["--username=app", "--authenticationDatabase=admin"]),
            "admin".to_owned()
        ))
    );
    assert_eq!(
        auth_retry(&mongo, &args(&["--username=app", AUTH_FALLBACK])),
        None
    );
    let retried = auth_retry(&mongo, &args(&["--uri=mongodb+srv://c/", "--username=app"]));
    assert_eq!(
        retried,
        Some((
            args(&[
                "--uri=mongodb+srv://c/",
                "--username=app",
                "--authenticationDatabase=shop"
            ]),
            "shop".to_owned()
        ))
    );
    assert_eq!(
        auth_retry(&mongo, &args(&["--uri=mongodb+srv://c/"])),
        None,
        "no user"
    );
}

fn task_dump_collection(
    profile: &ConnectionProfile,
    password: Option<&str>,
    collection: &str,
    path: &Path,
    via: Option<std::net::SocketAddr>,
) -> Result<ToolRun> {
    let task = ToolTask::dump(DumpScope::Collection(collection.into()));
    task_run(profile, password, &task, path, via, RestoreFormat::Custom)
}

#[test]
fn mongorestores_closing_line_gives_its_counts() {
    assert_eq!(
        restore_counts(
            "2026-11-08T13:13:03.192+0700\t12 document(s) restored successfully. 3 document(s) \
             failed to restore."
        ),
        Some((12, 3))
    );
    assert_eq!(
        restore_counts("0 document(s) restored successfully. 0 document(s) failed to restore."),
        Some((0, 0))
    );
    assert_eq!(
        restore_counts("preparing collections to restore from"),
        None
    );
    assert_eq!(
        restore_counts("many document(s) restored successfully."),
        None
    );
}

#[test]
fn mongodb_dumps_an_archive_with_the_password_in_a_config_file() {
    let mongo = profile(Engine::Mongo);
    assert!(offers(&mongo, DumpJob::Dump) && offers(&mongo, DumpJob::Restore));
    assert!(dump_file_name(&mongo, "2026-11-08").ends_with(".archive.gz"));
    let (name, args, config) = mongo_run(DumpJob::Dump, &mongo, Some("s3\"cret"));
    assert_eq!(name, "mongodump");
    for arg in [
        "--host=db.internal",
        "--port=27017",
        "--username=app",
        "--authenticationDatabase=shop",
        "--archive=/tmp/shop.archive.gz",
        "--gzip",
        "--db=shop",
    ] {
        assert!(args.contains(&arg.to_owned()), "{arg} in {args:?}");
    }
    assert!(
        !args.iter().any(|a| a.contains("s3")),
        "never on the command line"
    );
    assert_eq!(config.as_deref(), Some("password: \"s3\\\"cret\"\n"));

    let (name, args, _) = restore_run(&mongo, &[("shop", "orders")]).unwrap();
    assert_eq!(name, "mongorestore");
    assert!(args.contains(&"--nsInclude=shop.*".to_owned()));
    let atlas = ConnectionProfile {
        srv: true,
        host: "cluster0.example.mongodb.net".into(),
        tls: TlsOptions {
            mode: TlsMode::Require,
            ..TlsOptions::default()
        },
        ..profile(Engine::Mongo)
    };
    let (_, args, config) = mongo_run(DumpJob::Dump, &atlas, None);
    assert!(args.contains(&"--uri=mongodb+srv://cluster0.example.mongodb.net/".to_owned()));
    assert!(args.contains(&"--username=app".to_owned()));
    assert!(
        !args
            .iter()
            .any(|a| a.starts_with("--authenticationDatabase")),
        "Atlas's DNS record names admin, and the tools refuse a second: {args:?}"
    );
    assert!(
        args.contains(&"--ssl".to_owned())
            && args.contains(&"--sslAllowInvalidCertificates".to_owned())
    );
    assert_eq!(config, None, "no password, no file");
    let split = ConnectionProfile {
        tls: TlsOptions {
            mode: TlsMode::VerifyFull,
            client_cert: Some("/c.pem".into()),
            client_key: Some("/k.pem".into()),
            ..TlsOptions::default()
        },
        ..profile(Engine::Mongo)
    };
    assert!(
        tool_run(
            &split,
            None,
            DumpJob::Dump,
            Path::new("/tmp/x"),
            None,
            RestoreFormat::Custom
        )
        .is_err()
    );
}

#[test]
fn one_mongodb_collection_dumps_on_its_own() {
    let mongo = profile(Engine::Mongo);
    let run =
        task_dump_collection(&mongo, None, "people", Path::new("/tmp/p.archive.gz"), None).unwrap();
    let ToolRun::Program { program, args, .. } = run else {
        panic!("a program");
    };
    assert_eq!(program, "mongodump");
    assert!(
        args.contains(&"--db=shop".to_owned()) && args.contains(&"--collection=people".to_owned())
    );
    let none = ConnectionProfile {
        database: None,
        ..profile(Engine::Mongo)
    };
    assert!(task_dump_collection(&none, None, "people", Path::new("/tmp/x"), None).is_err());
    assert!(
        task_dump_collection(
            &profile(Engine::Postgres),
            None,
            "t",
            Path::new("/tmp/x"),
            None
        )
        .is_err()
    );
}

#[test]
fn a_tunnelled_mongodb_dump_checks_the_chain_and_not_the_name() {
    let verified = ConnectionProfile {
        tls: TlsOptions {
            mode: TlsMode::VerifyFull,
            ..TlsOptions::default()
        },
        ..profile(Engine::Mongo)
    };
    let via = "127.0.0.1:40123".parse().ok();
    let ToolRun::Program { args, .. } = tool_run(
        &verified,
        None,
        DumpJob::Dump,
        Path::new("/tmp/x"),
        via,
        RestoreFormat::Custom,
    )
    .unwrap() else {
        panic!("a program");
    };
    assert!(args.contains(&"--host=127.0.0.1".to_owned()));
    assert!(args.contains(&"--sslAllowInvalidHostnames".to_owned()));
    assert!(!args.contains(&"--sslAllowInvalidCertificates".to_owned()));
    let no_db = ConnectionProfile {
        database: None,
        ..profile(Engine::Mongo)
    };
    let (_, args, _) = mongo_run(DumpJob::Dump, &no_db, None);
    assert!(args.contains(&AUTH_FALLBACK.to_owned()));
}
