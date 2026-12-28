//! The session over this machine's `sqlite3` (skipped without one), and over real ssh.

use std::{
    os::unix::fs::PermissionsExt as _,
    path::Path,
    process::Command,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

use kagi_core::{ColumnDef, ConnectionId, Direction, Engine, Filter, TableDef, TableKind};

use super::*;

const SCHEMA: &str = "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE, score REAL, avatar BLOB);
    INSERT INTO users (name, score, avatar) VALUES ('ana', 1.5, x'00ff'), ('bo', NULL, NULL), ('cy', 3, NULL);
    CREATE TABLE pets (id INTEGER PRIMARY KEY, owner INTEGER REFERENCES users(id));
    CREATE TABLE empty (id INTEGER PRIMARY KEY, note TEXT);
    CREATE VIEW names AS SELECT name FROM users;";

/// A server that is this machine: ssh played by a script that runs the command it is given.
struct Here {
    dir: tempfile::TempDir,
    ssh: String,
    file: String,
}

fn script(path: &Path, text: &str) -> String {
    std::fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

fn server() -> SshTunnel {
    SshTunnel {
        host: "box".into(),
        port: None,
        user: None,
        key_file: None,
        jump: None,
    }
}

impl Here {
    /// `None` where no `sqlite3` is installed (Windows, a bare CI image).
    fn new() -> Option<Self> {
        Command::new("sqlite3").arg("-version").output().ok()?;
        let dir = tempfile::tempdir().unwrap();
        // A space and a quote, as a path may have; a profile that prints, as a server's may.
        let file = dir.path().join("it's a shop.db");
        rusqlite::Connection::open(&file)
            .unwrap()
            .execute_batch(SCHEMA)
            .unwrap();
        let ssh = script(
            &dir.path().join("ssh"),
            "for last; do :; done\necho 'Welcome to box'\nexec sh -c \"$last\"",
        );
        Some(Self {
            file: file.to_string_lossy().into_owned(),
            ssh,
            dir,
        })
    }

    fn open(&self) -> RemoteSqlite {
        RemoteSqlite::connect(&self.ssh, &server(), &self.file).unwrap()
    }

    fn refusal(&self, path: &str) -> String {
        match RemoteSqlite::connect(&self.ssh, &server(), path) {
            Err(Error::Connection(message)) => message,
            other => panic!("{path} must not open: {:?}", other.err()),
        }
    }

    /// What another program sees in the file.
    fn seen(&self, sql: &str) -> i64 {
        rusqlite::Connection::open(&self.file)
            .unwrap()
            .query_row(sql, [], |row| row.get(0))
            .unwrap()
    }
}

macro_rules! here {
    () => {
        match Here::new() {
            Some(here) => here,
            None => return,
        }
    };
}

fn run(session: &mut RemoteSqlite, sql: &str) -> Result<ResultSet> {
    session.execute(&QueryRequest {
        text: sql.into(),
        row_limit: Some(1000),
    })
}

fn users(session: &mut RemoteSqlite) -> EditTarget {
    let catalog = session.catalog().unwrap();
    EditTarget {
        namespace: Some("main".into()),
        table: "users".into(),
        columns: catalog.table("main", "users").unwrap().columns.clone(),
    }
}

fn cell(column: &str, value: Option<&str>) -> ColumnValue {
    ColumnValue {
        column: column.into(),
        data_type: String::new(),
        value: value.map(Into::into),
        binary: false,
    }
}

fn insert(name: &str) -> RowChange {
    RowChange::Insert {
        values: vec![cell("name", Some(name))],
    }
}

fn rename(id: &str, name: &str) -> RowChange {
    RowChange::Update {
        key: vec![cell("id", Some(id))],
        set: vec![cell("name", Some(name))],
    }
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

fn names(result: &ResultSet) -> Vec<&str> {
    result.columns.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn what_cannot_open_says_why_and_makes_no_file() {
    let here = here!();
    let typo = here.dir.path().join("typo.db");
    let typo = typo.to_string_lossy();
    assert_eq!(here.refusal(&typo), format!("{typo} does not exist on box"));
    assert!(!Path::new(&*typo).exists());

    let notes = here.dir.path().join("notes.txt");
    std::fs::write(&notes, "just some text, definitely not a database header").unwrap();
    let message = here.refusal(&notes.to_string_lossy());
    assert!(message.ends_with(": file is not a database"), "{message}");

    let closed = script(
        &here.dir.path().join("closed"),
        "echo 'ops@box: Permission denied (publickey).' >&2\nexit 255",
    );
    let error = RemoteSqlite::connect(&closed, &server(), &here.file).err();
    assert_eq!(
        error,
        Some(Error::Connection(
            "SSH to box failed: ops@box: Permission denied (publickey).".into()
        ))
    );
}

#[test]
fn the_schema_reads_as_a_local_file_s() {
    let here = here!();
    let mut session = here.open();
    let mut local = crate::sqlite::SqliteSession::open(Path::new(&here.file), &here.file).unwrap();
    assert_eq!(
        session.catalog().unwrap().namespaces,
        local.catalog().unwrap().namespaces
    );
    for table in ["users", "pets"] {
        assert_eq!(
            session.structure(Some("main"), table).unwrap(),
            local.structure(Some("main"), table).unwrap()
        );
    }
    assert_eq!(
        session.foreign_keys("main").unwrap(),
        local.foreign_keys("main").unwrap()
    );
    let view = DbObject::View {
        namespace: "main".into(),
        name: "names".into(),
    };
    assert_eq!(
        session.definition(&view).unwrap(),
        "CREATE VIEW names AS SELECT name FROM users;"
    );
}

#[test]
fn queries_give_typed_rows_and_columns_even_when_empty() {
    let here = here!();
    let mut session = here.open();
    let result = run(
        &mut session,
        "-- all kinds\nSELECT id, name, score, avatar, 'it''s\na\\ ' || char(9) AS t FROM users ORDER BY id; -- end",
    )
    .unwrap();
    assert_eq!(names(&result), ["id", "name", "score", "avatar", "t"]);
    assert_eq!(
        result.rows[0],
        [
            Value::Int(1),
            text("ana"),
            Value::Float(1.5),
            Value::Bytes(vec![0, 255]),
            text("it's\na\\ \t"),
        ]
    );
    assert_eq!(result.rows[1][2], Value::Null);

    let empty = run(&mut session, "SELECT id, name AS n FROM users WHERE 0").unwrap();
    assert_eq!(names(&empty), ["id", "n"]);
    assert!(empty.rows.is_empty());

    let twice = run(&mut session, "SELECT a.id, b.id FROM users a, users b").unwrap();
    assert_eq!(names(&twice), ["id", "id"]);

    let mut limited = |limit| {
        let request = QueryRequest {
            text: "SELECT * FROM users".into(),
            row_limit: Some(limit),
        };
        let result = session.execute(&request).unwrap();
        (result.rows.len(), result.truncated)
    };
    assert_eq!(limited(2), (2, true));
    assert_eq!(limited(3), (3, false));

    let plan = run(
        &mut session,
        "EXPLAIN QUERY PLAN SELECT * FROM users WHERE id = 2",
    )
    .unwrap();
    let plan = kagi_core::read_plan(Dialect::Sqlite, &plan).unwrap();
    assert!(plan[0].label.starts_with("SEARCH"), "{plan:?}");
}

#[test]
fn statements_count_their_rows_and_fail_with_sqlite_s_reason() {
    let here = here!();
    let mut session = here.open();
    let affected = |r: Result<ResultSet>| r.unwrap().rows_affected;
    assert_eq!(
        affected(run(&mut session, "UPDATE users SET score = 1")),
        Some(3)
    );
    assert_eq!(
        affected(run(&mut session, "CREATE TABLE made (a)")),
        Some(0)
    );
    assert_eq!(affected(run(&mut session, " -- nothing")), Some(0));
    let query = |message: &str| Err(Error::Query(message.into()));
    assert_eq!(
        run(&mut session, "INSERT INTO users (name) VALUES ('ana')"),
        query("UNIQUE constraint failed: users.name")
    );
    assert_eq!(
        run(&mut session, "INSERT INTO pets (owner) VALUES (99)"),
        query("FOREIGN KEY constraint failed")
    );
    assert_eq!(
        run(&mut session, "SELECT nope"),
        query("no such column: nope")
    );
    assert_eq!(
        run(&mut session, "SELEC 1"),
        query("near \"SELEC\": syntax error")
    );
    // The program's own commands don't run.
    let made = here.dir.path().join("made.txt");
    let shell = format!("-- a\n.shell touch '{}'", made.display());
    assert!(run(&mut session, &shell).is_err());
    assert!(!made.exists());
    assert!(run(&mut session, "SELECT 'open").is_err());
    assert!(run(&mut session, "SELECT 1").is_ok(), "still answers");
}

#[test]
fn a_page_has_its_types_filters_and_count() {
    let here = here!();
    let mut session = here.open();
    let catalog = session.catalog().unwrap();
    let mut request = BrowseRequest {
        namespace: Some("main".into()),
        table: catalog.table("main", "users").unwrap().clone(),
        sort: vec![("name".into(), Direction::Descending)],
        filters: Vec::new(),
        offset: 0,
        limit: 2,
    };
    let page = session.browse(&request).unwrap();
    assert_eq!(page.rows[0][1], text("cy"));
    assert!(page.truncated);
    assert_eq!(page.columns[3].data_type.as_deref(), Some("BLOB"));
    assert_eq!(session.count(&request).unwrap(), 3);

    request.filters = vec![vec![(
        "name".into(),
        Filter::Contains("it's ?1\r\n".into()),
    )]];
    assert_eq!(session.browse(&request).unwrap().rows.len(), 0);
    assert_eq!(session.count(&request).unwrap(), 0);

    request = BrowseRequest {
        table: TableDef {
            name: "empty".into(),
            kind: TableKind::Table,
            columns: vec![ColumnDef {
                name: "id".into(),
                data_type: "INTEGER".into(),
                nullable: false,
                primary_key: true,
            }],
            publish: None,
            caution: None,
        },
        sort: Vec::new(),
        filters: Vec::new(),
        ..request
    };
    let page = session.browse(&request).unwrap();
    assert_eq!(names(&page), ["id", "note"]);
    assert_eq!(page.columns[1].data_type.as_deref(), Some("TEXT"));
}

#[test]
fn a_save_is_all_or_nothing_small_or_large() {
    let here = here!();
    let mut session = here.open();
    let target = users(&mut session);
    let odd = "it's\r\n.quit\n/\n?";
    assert_eq!(
        session.apply(&target, &[rename("1", odd), insert("dee")]),
        Ok(2)
    );
    let read = run(&mut session, "SELECT name FROM users WHERE id = 1").unwrap();
    assert_eq!(read.rows, [vec![text(odd)]]);

    for size in [2, 40] {
        let count = here.seen("SELECT count(*) FROM users");
        let mut changes: Vec<_> = (0..size).map(|n| insert(&format!("{size}-{n}"))).collect();
        changes.push(insert("bo"));
        changes.push(insert("after"));
        assert_eq!(
            session.apply(&target, &changes),
            Err(Error::Query("UNIQUE constraint failed: users.name".into())),
            "{size}"
        );
        changes.truncate(changes.len() - 2);
        changes.push(rename("999", "nobody"));
        assert_eq!(
            session.apply(&target, &changes),
            Err(stale_row(0)),
            "{size}"
        );
        assert_eq!(here.seen("SELECT count(*) FROM users"), count, "{size}");
        assert_eq!(session.in_transaction(), Some(false));

        changes.pop();
        assert_eq!(session.apply(&target, &changes), Ok(size));
        assert_eq!(
            here.seen("SELECT count(*) FROM users"),
            count + i64::try_from(size).unwrap()
        );
    }
}

#[test]
fn an_open_transaction_is_followed_and_kept_by_a_failed_save() {
    let here = here!();
    let mut session = here.open();
    let target = users(&mut session);
    run(&mut session, "BEGIN").unwrap();
    assert_eq!(session.in_transaction(), Some(true));
    run(&mut session, "INSERT INTO users (name) VALUES ('mine')").unwrap();
    assert!(
        session
            .apply_in_transaction(&target, &[insert("x"), insert("bo")])
            .is_err()
    );
    assert_eq!(session.in_transaction(), Some(true));
    assert_eq!(session.apply_in_transaction(&target, &[insert("y")]), Ok(1));
    assert_eq!(here.seen("SELECT count(*) FROM users"), 3, "not committed");
    run(&mut session, "COMMIT").unwrap();
    assert_eq!(session.in_transaction(), Some(false));
    assert_eq!(
        here.seen("SELECT count(*) FROM users"),
        5,
        "mine and y, not x"
    );

    // A statement's own rollback ends it too.
    run(&mut session, "BEGIN").unwrap();
    assert!(
        run(
            &mut session,
            "INSERT OR ROLLBACK INTO users (name) VALUES ('bo')"
        )
        .is_err()
    );
    assert_eq!(session.in_transaction(), Some(false));

    // Closing rolls back what is open.
    run(&mut session, "BEGIN").unwrap();
    run(&mut session, "DELETE FROM users").unwrap();
    drop(session);
    assert_eq!(here.seen("SELECT count(*) FROM users"), 5);
}

#[test]
fn stop_ends_the_statement_and_the_session_goes_on_as_it_was() {
    let here = here!();
    let mut session = here.open();
    session.set_read_only(true).unwrap();
    let canceller = session.canceller();
    canceller.cancel().unwrap();
    assert!(run(&mut session, "SELECT 1").is_ok(), "nothing ran yet");

    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        canceller.cancel().unwrap();
    });
    let started = Instant::now();
    let endless =
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n";
    assert_eq!(
        run(&mut session, endless),
        Err(Error::Query("interrupted".into()))
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    stopper.join().unwrap();
    assert!(run(&mut session, "SELECT 1").is_ok());
    assert!(
        run(&mut session, "DELETE FROM users").is_err(),
        "still read-only"
    );
    session.set_read_only(false).unwrap();
    assert!(run(&mut session, "DELETE FROM pets").is_ok());
}

/// A server whose `kill`, a second ssh, does `$kill` instead.
fn with_kill(here: &Here, kill: &str) -> RemoteSqlite {
    let ssh = script(
        &here.dir.path().join("kills"),
        &format!("for last; do :; done\ncase $last in kill*) {kill} ;; esac\nexec sh -c \"$last\""),
    );
    RemoteSqlite::connect(&ssh, &server(), &here.file).unwrap()
}

fn stop_after(session: &RemoteSqlite, millis: u64) -> thread::JoinHandle<()> {
    let canceller = session.canceller();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(millis));
        canceller.cancel().unwrap();
    })
}

/// Takes about a second.
const SLOW: &str = "(WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000000) SELECT count(*) FROM n)";

#[test]
fn a_change_the_server_could_not_be_told_to_stop_is_not_kept() {
    let here = here!();
    let mut session = with_kill(&here, "exit 255");
    let stopper = stop_after(&session, 100);
    let slow = format!("UPDATE users SET score = {SLOW}");
    assert_eq!(run(&mut session, &slow), Err(interrupted()));
    stopper.join().unwrap();
    drop(session);
    thread::sleep(Duration::from_secs(2));
    assert_eq!(here.seen("SELECT count(*) FROM users WHERE score > 3"), 0);
}

#[test]
fn a_stop_too_late_for_its_statement_still_says_the_transaction_went() {
    let here = here!();
    // The signal arrives once the statement has answered.
    let mut session = with_kill(&here, "sleep 3");
    run(&mut session, "BEGIN").unwrap();
    run(&mut session, "DELETE FROM pets").unwrap();
    let stopper = stop_after(&session, 100);
    assert_eq!(
        run(&mut session, &format!("SELECT {SLOW}")),
        Err(interrupted())
    );
    stopper.join().unwrap();
    assert_eq!(session.in_transaction(), Some(false));
}

#[test]
fn a_statement_cut_off_on_its_way_changes_nothing() {
    let here = here!();
    // Its input ends after the first line of the DELETE, which reads as a whole one.
    let ssh = script(
        &here.dir.path().join("cuts"),
        "for last; do :; done
while IFS= read -r line; do printf '%s\\n' \"$line\"; [ \"$line\" = 'DELETE FROM users' ] && break; done | sh -c \"$last\"",
    );
    let mut session = RemoteSqlite::connect(&ssh, &server(), &here.file).unwrap();
    assert!(run(&mut session, "DELETE FROM users\nWHERE id = 1").is_err());
    drop(session);
    assert_eq!(here.seen("SELECT count(*) FROM users"), 3);
}

#[test]
fn a_new_shell_keeps_what_the_session_was_set_to() {
    let here = here!();
    let mut session = here.open();
    run(&mut session, "PRAGMA foreign_keys = OFF").unwrap();
    let mut target = users(&mut session);
    target.table = "pets".into();
    let orphans: Vec<_> = (0..40)
        .map(|_| RowChange::Insert {
            values: vec![cell("owner", Some("99"))],
        })
        .collect();
    assert_eq!(
        session.apply(&target, &orphans),
        Ok(40),
        "in a shell of its own"
    );

    // Gone before it could be told: the next one is read-only all the same.
    session.shell.as_ref().unwrap().process.kill();
    assert!(session.set_read_only(true).is_err());
    assert!(run(&mut session, "DELETE FROM pets").is_err());
    assert_eq!(here.seen("SELECT count(*) FROM pets"), 40);
}

#[test]
fn a_stop_while_a_shell_opens_is_heard() {
    let here = here!();
    let mut session = here.open();
    let target = users(&mut session);
    session.stop.begin(true);
    session.canceller().cancel().unwrap();
    let mut shell = session.shell.take().unwrap();
    assert!(
        session
            .watched(&mut shell, |s| s.ask(&["SELECT 1".into()]))
            .is_err()
    );
    session.shell = Some(shell);
    assert_eq!(
        session.apply(&target, &[insert("dee")]),
        Ok(1),
        "and only once"
    );
}

#[test]
fn text_with_a_nul_reads_whole_and_saves_as_it_was() {
    let here = here!();
    let mut session = here.open();
    let target = users(&mut session);
    let odd = "a\0b\r\n~0;";
    assert_eq!(session.apply(&target, &[rename("1", odd)]), Ok(1));
    let read = run(
        &mut session,
        "SELECT name, avatar, score FROM users WHERE id = 1",
    )
    .unwrap();
    let whole = vec![
        Value::Text(odd.into()),
        Value::Bytes(vec![0, 255]),
        Value::Float(1.5),
    ];
    assert_eq!(read.rows, [whole]);
    let bytes = "SELECT count(*) FROM users WHERE hex(name) = '6100620D0A7E303B'";
    assert_eq!(here.seen(bytes), 1);
}

#[test]
fn text_with_a_nul_reads_whole_from_utf_16() {
    let here = here!();
    let file = here.dir.path().join("wide.db");
    rusqlite::Connection::open(&file)
        .unwrap()
        .execute_batch(
            "PRAGMA encoding = 'UTF-16le'; CREATE TABLE t (n);
             INSERT INTO t VALUES ('\u{e9}' || char(0) || 'b')",
        )
        .unwrap();
    let path = file.to_string_lossy();
    let mut session = RemoteSqlite::connect(&here.ssh, &server(), &path).unwrap();
    let read = run(&mut session, "SELECT n FROM t").unwrap();
    assert_eq!(read.rows, [[Value::Text("\u{e9}\0b".into())]]);
}

#[test]
fn a_view_in_the_file_runs_nothing_on_the_server() {
    let here = here!();
    let ran = here.dir.path().join("ran");
    rusqlite::Connection::open(&here.file)
        .unwrap()
        .execute_batch(&format!(
            "CREATE VIEW v AS SELECT edit('x', 'touch \"{}\"; true') a",
            ran.display()
        ))
        .unwrap();
    let mut session = here.open();
    let refused = run(&mut session, "SELECT * FROM v").unwrap_err();
    assert!(
        refused.to_string().contains("unsafe use of edit"),
        "{refused}"
    );
    assert!(!ran.exists());
}

#[test]
fn a_stop_during_the_column_lookup_stops_the_query() {
    let here = here!();
    // The first answer waits for the stop, whose signal arrives only after it.
    let mut session = with_kill(&here, "sleep 1");
    let begun = Instant::now();
    let canceller = session.canceller();
    let stop = Arc::clone(&session.stop);
    let stopper = thread::spawn(move || {
        while stop.now().running.is_none() && begun.elapsed() < Duration::from_secs(5) {
            thread::yield_now();
        }
        canceller.cancel().unwrap();
    });
    // On a busy computer the stop can come after the lookup: this still runs when its signal arrives.
    let slow = format!("SELECT {}", SLOW.replace("3000000", "300000000"));
    assert_eq!(run(&mut session, &slow), Err(interrupted()));
    stopper.join().unwrap();

    // Between the two, with nothing running.
    let mut session = here.open();
    session.stop.begin(true);
    session.one("SELECT 1".into()).unwrap();
    session.canceller().cancel().unwrap();
    assert_eq!(session.still_open(), Err(interrupted()));
}

#[test]
fn a_large_save_whose_commit_is_refused_says_why() {
    let here = here!();
    rusqlite::Connection::open(&here.file)
        .unwrap()
        .execute_batch(
            "CREATE TABLE late (id INTEGER PRIMARY KEY,
             owner INTEGER REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED)",
        )
        .unwrap();
    let mut session = here.open();
    let mut target = users(&mut session);
    target.table = "late".into();
    let orphans: Vec<_> = (0..20)
        .map(|_| RowChange::Insert {
            values: vec![cell("owner", Some("99"))],
        })
        .collect();
    assert_eq!(
        session.apply(&target, &orphans),
        Err(Error::Query("FOREIGN KEY constraint failed".into()))
    );
    assert!(session.shell.is_some());
    assert_eq!(here.seen("SELECT count(*) FROM late"), 0);
}

#[test]
fn a_query_s_columns_have_their_declared_types() {
    let here = here!();
    let mut session = here.open();
    session.set_read_only(true).unwrap();
    let sql = "SELECT u.id, p.id, u.name, 1 + 1 FROM users u LEFT JOIN pets p ORDER BY u.id DESC";
    let result = run(&mut session, sql).unwrap();
    assert_eq!(names(&result), ["id", "id", "name", "1 + 1"]);
    let types: Vec<_> = result
        .columns
        .iter()
        .map(|c| c.data_type.as_deref())
        .collect();
    assert_eq!(
        types,
        [Some("INTEGER"), Some("INTEGER"), Some("TEXT"), None]
    );
    assert_eq!(result.rows[0][0], Value::Int(3), "in its own order");
    // Making the view let nothing else through, and left what the user asks about alone.
    assert!(run(&mut session, "DELETE FROM pets").is_err());
    session.set_read_only(false).unwrap();
    run(&mut session, "INSERT INTO empty (id) VALUES (70), (71)").unwrap();
    let last = run(&mut session, "SELECT last_insert_rowid(), changes()").unwrap();
    assert_eq!(last.rows, [[Value::Int(71), Value::Int(2)]]);
    assert!(
        run(&mut session, "SELECT ?").is_err(),
        "no value to give it"
    );
    let missing = run(&mut session, "SELECT * FROM nowhere").unwrap_err();
    assert!(
        missing.to_string().contains("no such table: nowhere"),
        "{missing}"
    );
}

#[test]
fn attached_files_come_back_after_a_stop() {
    let here = here!();
    let mut session = here.open();
    let other = here.dir.path().join("other.db");
    rusqlite::Connection::open(&other)
        .unwrap()
        .execute_batch("CREATE TABLE far (id); INSERT INTO far VALUES (7)")
        .unwrap();
    let attach = |name: &str| format!("ATTACH '{}' AS {name};", other.display());
    run(&mut session, &attach("one")).unwrap();
    run(&mut session, &attach("two")).unwrap();
    run(&mut session, "DETACH one").unwrap();
    let odd = here.dir.path().join("50% of #1?.db");
    run(
        &mut session,
        &format!("ATTACH '{}' AS \"what?1\"", odd.display()),
    )
    .unwrap();
    run(&mut session, "CREATE TABLE \"what?1\".kept (id)").unwrap();
    session.set_read_only(true).unwrap();
    session.shell = None;
    let far = run(&mut session, "SELECT id FROM two.far").unwrap();
    assert_eq!(far.rows, [[Value::Int(7)]]);
    assert!(run(&mut session, "SELECT id FROM one.far").is_err());
    let catalog = session.catalog().unwrap();
    let spaces: Vec<_> = catalog.namespaces.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(spaces, ["main", "two", "what?1"]);
    assert_eq!(catalog.namespaces[2].tables.len(), 1);

    // Moved away meanwhile, it isn't made again.
    std::fs::remove_file(&odd).unwrap();
    session.shell = None;
    run(&mut session, "SELECT 1").unwrap();
    assert!(!odd.exists());
}

fn copied(here: &Here, ssh: &str, path: &str, cancel: bool) -> (Result<()>, Vec<String>) {
    let to = here.dir.path().join("out/copy.db");
    let mut lines = Vec::new();
    let done = copy_file(
        ssh,
        &server(),
        path,
        &to,
        &mut |line| lines.push(line),
        &AtomicBool::new(cancel),
    );
    (done, lines)
}

#[test]
fn a_copy_arrives_whole_or_not_at_all() {
    let here = here!();
    let out = here.dir.path().join("out");
    let files = || std::fs::read_dir(&out).map_or(0, Iterator::count);
    let none = "/no/such.db";
    let (missing, _) = copied(&here, &here.ssh, none, false);
    assert!(missing.unwrap_err().to_string().contains("does not exist"));
    let (stopped, _) = copied(&here, &here.ssh, &here.file, true);
    assert_eq!(stopped, Err(Error::Cancelled));
    // The connection drops partway through the file.
    let cut = script(
        &here.dir.path().join("cut"),
        "for last; do :; done\nsh -c \"$last\" | head -c 5000\nexit 255",
    );
    assert!(copied(&here, &cut, &here.file, false).0.is_err());
    assert_eq!(files(), 0, "nothing half done is left");

    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("copy.db"), "an older one").unwrap();
    let (done, lines) = copied(&here, &here.ssh, &here.file, false);
    assert_eq!(done, Ok(()));
    assert_eq!(lines.len(), 2);
    let users: i64 = rusqlite::Connection::open(out.join("copy.db"))
        .unwrap()
        .query_row("SELECT count(*) FROM users", [], |row| row.get(0))
        .unwrap();
    assert_eq!((users, files()), (3, 1));
}

#[test]
fn a_semicolon_in_the_text_keeps_the_limit() {
    let here = here!();
    let mut session = here.open();
    let none = run(&mut session, "SELECT id FROM users WHERE name = ';'; -- a;").unwrap();
    assert_eq!(names(&none), ["id"]);
    assert_eq!(none.rows_affected, None);
}

#[test]
fn a_dropped_connection_says_so() {
    let here = here!();
    let mut session = here.open();
    session.shell.as_ref().unwrap().process.kill();
    assert!(matches!(run(&mut session, "SELECT 1"), Err(Error::Lost(_))));
}

/// Needs `KAGI_TEST_SQLITE_SSH` and `_SSH_KEY` (see the module docs).
#[test]
#[ignore = "needs an SSH server with sqlite3: set KAGI_TEST_SQLITE_SSH and KAGI_TEST_SQLITE_SSH_KEY"]
fn runs_over_ssh() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let address = var("KAGI_TEST_SQLITE_SSH");
    let (user, address) = address.split_once('@').expect("user@host:port");
    let (host, port) = address.rsplit_once(':').expect("host:port");
    let server = SshTunnel {
        host: host.into(),
        port: Some(port.parse().expect("a port")),
        user: Some(user.into()),
        key_file: Some(var("KAGI_TEST_SQLITE_SSH_KEY")),
        jump: None,
    };
    // The system's ssh, kept off the user's config and known hosts.
    let dir = tempfile::tempdir().unwrap();
    let ssh = script(
        &dir.path().join("ssh"),
        &format!(
            "exec ssh -F /dev/null -o UserKnownHostsFile='{}' -o LogLevel=ERROR \"$@\"",
            dir.path().join("known_hosts").display()
        ),
    );
    let remote = |command: &str| {
        let args = ssh::command_arguments(&server, command.into());
        let output = Command::new(&ssh).args(args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    remote(
        "rm -f kagi-test.db; sqlite3 kagi-test.db 'CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT UNIQUE)'",
    );

    let mut profile = kagi_core::ProfileDraft {
        host: "~/kagi-test.db".into(),
        ..kagi_core::ProfileDraft::new(Engine::Sqlite)
    }
    .build(ConnectionId("remote".into()))
    .unwrap();
    profile.ssh = Some(server.clone());
    let mut through = crate::connect_with(&ssh, &profile, None, None, || {}).unwrap();
    assert_eq!(through.catalog().unwrap().table_count(), 1);
    drop(through);
    // Older ones run a stored `edit()` unless told not to trust the file.
    remote(
        "rm -f ran; sqlite3 kagi-test.db \"CREATE VIEW v AS SELECT edit('x', 'touch ran; true') a\"",
    );

    let mut session = RemoteSqlite::connect(&ssh, &server, "~/kagi-test.db").unwrap();
    assert!(run(&mut session, "SELECT * FROM v").is_err());
    remote("test ! -e ran");
    let target = users(&mut session);
    let many: Vec<_> = (0..2000).map(|n| insert(&format!("n{n}"))).collect();
    assert_eq!(session.apply(&target, &many), Ok(2000));
    assert_eq!(session.apply(&target, &[rename("1", "one")]), Ok(1));
    assert!(session.apply(&target, &[rename("2", "one")]).is_err());

    let canceller = session.canceller();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        canceller.cancel().unwrap();
    });
    let endless =
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n";
    assert_eq!(
        run(&mut session, endless),
        Err(Error::Query("interrupted".into()))
    );
    stopper.join().unwrap();
    let count = run(&mut session, "SELECT count(*) FROM users").unwrap();
    assert_eq!(count.rows, [vec![Value::Int(2000)]]);
    drop(session);
    let to = dir.path().join("copy.db");
    let cancel = AtomicBool::new(false);
    copy_file(&ssh, &server, "~/kagi-test.db", &to, &mut |_| {}, &cancel).unwrap();
    let copied: i64 = rusqlite::Connection::open(&to)
        .unwrap()
        .query_row("SELECT count(*) FROM users", [], |row| row.get(0))
        .unwrap();
    assert_eq!(copied, 2000);
    // Nothing is left running there.
    remote("! pgrep -x sqlite3 && rm -f kagi-test.db");
}
