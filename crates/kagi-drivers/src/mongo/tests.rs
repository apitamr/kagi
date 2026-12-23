//! Integration tests against a real server; ignored unless `KAGI_TEST_MONGO` names one.

use kagi_core::{Browse, ColumnValue, CompareOp, ConnectionId, Filter, UrlDraft, Value};

use super::*;

/// The test's own database, named after it (libtest runs each test on a thread of that name).
fn db() -> String {
    let thread = std::thread::current();
    let test = thread.name().unwrap_or("main");
    let name = test.rsplit("::").next().unwrap_or(test);
    // MongoDB names a database in at most 63 bytes.
    format!("kagi_test_{name}").chars().take(63).collect()
}

fn profile_from(var: &str) -> (ConnectionProfile, Option<String>) {
    let url = std::env::var(var).unwrap_or_else(|_| panic!("set {var}: see the module docs"));
    let parsed = UrlDraft::parse(&url).expect("a mongodb:// URL");
    let mut draft = parsed.draft;
    draft.database = db();
    (
        draft.build(ConnectionId("m".into())).unwrap(),
        parsed.password,
    )
}

fn seeded() -> Box<dyn Session> {
    let (profile, password) = profile_from("KAGI_TEST_MONGO");
    seed(MongoDriver.connect(&profile, password.as_deref()).unwrap())
}

fn seed(mut session: Box<dyn Session>) -> Box<dyn Session> {
    session.execute(&command(r#"{"drop": "people"}"#)).ok();
    let inserted = session
        .execute(&command(
            r#"{"insert": "people", "documents": [
                {"name": "Ana", "age": 31, "city": "Rome"},
                {"name": "bo", "age": 17},
                {"name": "Cy", "age": 45, "city": "Oslo", "tags": ["a", "b"]},
                {"name": "Dee", "age": 31, "city": null},
                {"name": "Eve", "age": 52, "city": "Rome", "address": {"zip": "00100"}}
            ]}"#,
        ))
        .unwrap();
    assert_eq!(inserted.rows_affected, Some(5));
    session
}

fn command(text: &str) -> QueryRequest {
    QueryRequest {
        text: text.into(),
        row_limit: Some(1000),
    }
}

fn column(result: &ResultSet, name: &str) -> Vec<Value> {
    let ix = result
        .columns
        .iter()
        .position(|c| c.name == name)
        .unwrap_or_else(|| panic!("a {name} column"));
    result.rows.iter().map(|row| row[ix].clone()).collect()
}

fn texts(values: &[&str]) -> Vec<Value> {
    values.iter().map(|v| Value::Text((*v).into())).collect()
}

#[test]
#[ignore = "needs a MongoDB server: see the module docs"]
fn catalog_browse_and_count() {
    let mut session = seeded();
    let catalog = session.catalog().unwrap();
    let names: Vec<_> = catalog.namespaces.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, [db().as_str()], "only the profile's database");
    let people = catalog
        .table(&db(), "people")
        .expect("the collection")
        .clone();
    assert_eq!(people.columns[0].name, "_id");

    let browse = |page: usize| Browse {
        sort: vec![("age".into(), kagi_core::Direction::Descending)],
        filters: vec![vec![("city".into(), Filter::Contains("rome".into()))]],
        page,
    };
    let first = session
        .browse(&browse(0).request(Some(db().as_str()), &people, 1))
        .unwrap();
    assert_eq!(column(&first, "name"), texts(&["Eve"]));
    assert!(first.truncated, "another page follows");
    let second = session
        .browse(&browse(1).request(Some(db().as_str()), &people, 1))
        .unwrap();
    assert_eq!(column(&second, "name"), texts(&["Ana"]));
    assert!(!second.truncated);

    let adults = BrowseRequest {
        filters: vec![vec![(
            "age".into(),
            Filter::Compare(CompareOp::Ge, "18".into()),
        )]],
        ..Browse::default().request(Some(db().as_str()), &people, 100)
    };
    assert_eq!(session.count(&adults).unwrap(), 4);
    let missing_city = BrowseRequest {
        filters: vec![vec![("city".into(), Filter::IsNull)]],
        ..Browse::default().request(Some(db().as_str()), &people, 100)
    };
    assert_eq!(session.count(&missing_city).unwrap(), 2, "null or missing");

    let all = session
        .browse(&Browse::default().request(Some(db().as_str()), &people, 100))
        .unwrap();
    let names: Vec<_> = all.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["_id", "name", "age", "city", "tags", "address"]);
    assert_eq!(column(&all, "tags")[2], Value::Text(r#"["a","b"]"#.into()));
}

#[test]
#[ignore = "needs a MongoDB server: see the module docs"]
fn commands_list_documents_write_and_report_errors() {
    let mut session = seeded();
    let found = session
        .execute(&QueryRequest {
            text: r#"{"find": "people", "filter": {"age": {"$gt": 30}}, "sort": {"age": 1}}"#
                .into(),
            row_limit: Some(2),
        })
        .unwrap();
    assert_eq!(column(&found, "name"), texts(&["Ana", "Dee"]));
    assert!(found.truncated, "the limit cut it");

    let grouped = session
        .execute(&command(
            r#"{"aggregate": "people", "pipeline": [
                {"$group": {"_id": "$age", "n": {"$sum": 1}}}, {"$sort": {"_id": 1}}]}"#,
        ))
        .unwrap();
    assert_eq!(column(&grouped, "_id")[1], Value::Int(31));
    assert_eq!(column(&grouped, "n")[1], Value::Int(2));

    let updated = session
        .execute(&command(
            r#"{"update": "people", "updates": [{"q": {"city": "Rome"}, "u": {"$set": {"seen": true}}, "multi": true}]}"#,
        ))
        .unwrap();
    assert_eq!(updated.rows_affected, Some(2));

    let elsewhere = session
        .execute(&command(&format!(
            r#"{{"listCollections": 1, "$db": "{}"}}"#,
            db()
        )))
        .unwrap();
    assert!(column(&elsewhere, "name").contains(&Value::Text("people".into())));

    let pinged = session.execute(&command(r#"{"ping": 1}"#)).unwrap();
    assert_eq!(column(&pinged, "ok"), [Value::Float(1.0)]);

    let Err(Error::Query(message)) = session.execute(&command(r#"{"nosuchcommand": 1}"#)) else {
        panic!("an unknown command fails");
    };
    assert!(
        message.contains("no such"),
        "the server's message: {message}"
    );
}

#[test]
#[ignore = "needs a MongoDB server: see the module docs"]
fn structure_lists_indexes_and_the_unsupported_says_so() {
    let mut session = seeded();
    session
        .execute(&command(
            r#"{"createIndexes": "people", "indexes": [
                {"key": {"name": 1}, "name": "by_name", "unique": true},
                {"key": {"city": 1, "age": -1}, "name": "by_city_age"}]}"#,
        ))
        .unwrap();
    let structure = session.structure(Some(db().as_str()), "people").unwrap();
    let indexes: Vec<_> = structure
        .indexes
        .iter()
        .map(|i| (i.name.as_str(), i.columns.join(", "), i.unique, i.primary))
        .collect();
    assert_eq!(
        indexes,
        [
            ("_id_", "_id".into(), true, true),
            ("by_name", "name".into(), true, false),
            ("by_city_age", "city, age DESC".into(), false, false),
        ]
    );
    assert_eq!(structure.columns[0].name, "_id");
    assert!(structure.columns[0].primary_key);

    assert!(
        session.canceller().cancel().is_ok(),
        "nothing running: nothing to stop"
    );
}

fn people(session: &mut dyn Session) -> TableDef {
    session
        .catalog()
        .unwrap()
        .table(&db(), "people")
        .expect("the collection")
        .clone()
}

fn id_of(session: &mut dyn Session, name: &str) -> String {
    let found = session
        .execute(&command(&format!(
            r#"{{"find": "people", "filter": {{"name": "{name}"}}}}"#
        )))
        .unwrap();
    match &column(&found, "_id")[0] {
        Value::Text(id) => id.clone(),
        other => panic!("an ObjectId's hex, got {other:?}"),
    }
}

fn key(id: &str) -> Vec<ColumnValue> {
    vec![ColumnValue {
        column: "_id".into(),
        data_type: String::new(),
        value: Some(id.into()),
        binary: false,
    }]
}

fn set(column: &str, value: &str) -> ColumnValue {
    ColumnValue {
        column: column.into(),
        data_type: String::new(),
        value: Some(value.into()),
        binary: false,
    }
}

fn target() -> EditTarget {
    EditTarget {
        namespace: Some(db()),
        table: "people".into(),
        columns: Vec::new(),
    }
}

fn count(session: &mut dyn Session, filter: &str) -> usize {
    session
        .execute(&command(&format!(
            r#"{{"find": "people", "filter": {filter}}}"#
        )))
        .unwrap()
        .rows
        .len()
}

#[test]
#[ignore = "needs a MongoDB server: see the module docs"]
fn edits_keep_types_and_a_stale_or_wrong_edit_saves_nothing() {
    let mut session = seeded();
    let (ana, dee) = (id_of(&mut *session, "Ana"), id_of(&mut *session, "Dee"));
    let written = session
        .apply(
            &target(),
            &[
                RowChange::Update {
                    key: key(&ana),
                    set: vec![set("age", "32"), set("city", "Paris")],
                },
                RowChange::Insert {
                    values: vec![
                        ColumnValue {
                            value: None,
                            ..set("_id", "")
                        },
                        set("name", "Fay"),
                        set("age", "7"),
                        set("zip", "007"),
                    ],
                },
                RowChange::Delete { key: key(&dee) },
            ],
        )
        .unwrap();
    assert_eq!(written, 3);
    assert_eq!(
        count(
            &mut *session,
            r#"{"name": "Ana", "age": {"$type": "int"}, "city": "Paris"}"#
        ),
        1,
        "the int stays an int"
    );
    assert_eq!(
        count(
            &mut *session,
            r#"{"name": "Fay", "age": 7, "zip": "007", "_id": {"$type": "objectId"}}"#
        ),
        1,
        "new values read as they look; a leading zero stays text"
    );
    assert_eq!(count(&mut *session, r#"{"name": "Dee"}"#), 0);

    let stale = session.apply(
        &target(),
        &[
            RowChange::Update {
                key: key(&ana),
                set: vec![set("city", "Lima")],
            },
            RowChange::Delete { key: key(&dee) },
        ],
    );
    assert!(matches!(stale, Err(Error::Query(m)) if m.contains("changed or was removed")));
    assert_eq!(count(&mut *session, r#"{"city": "Lima"}"#), 0);

    let wrong = session.apply(
        &target(),
        &[RowChange::Update {
            key: key(&ana),
            set: vec![set("age", "old")],
        }],
    );
    assert!(matches!(wrong, Err(Error::Query(m)) if m.contains("age")));
}

#[test]
#[ignore = "needs a MongoDB server: see the module docs"]
fn empty_results_keep_their_columns_and_write_errors_are_errors() {
    let mut session = seeded();
    let none = session
        .execute(&command(
            r#"{"find": "people", "filter": {"name": "nobody"}}"#,
        ))
        .unwrap();
    assert!(!none.columns.is_empty(), "no rows, not a write");

    let table = people(&mut *session);
    let names: Vec<_> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names[..3], ["_id", "name", "age"], "sampled fields");
    let nobody = BrowseRequest {
        filters: vec![vec![("name".into(), Filter::Contains("nobody".into()))]],
        ..Browse::default().request(Some(db().as_str()), &table, 100)
    };
    let page = session.browse(&nobody).unwrap();
    let shown: Vec<_> = page.columns.iter().map(|c| c.name.as_str()).collect();
    assert!(shown.contains(&"name"), "the filter boxes stay: {shown:?}");

    let ana = id_of(&mut *session, "Ana");
    let duplicate = session.execute(&command(&format!(
        r#"{{"insert": "people", "documents": [{{"_id": {{"$oid": "{ana}"}}}}]}}"#
    )));
    assert!(matches!(duplicate, Err(Error::Query(m)) if m.contains("duplicate key")));
}

#[test]
#[ignore = "needs a MongoDB server: see the module docs"]
fn stop_ends_a_running_command() {
    let mut session = seeded();
    let canceller = session.canceller();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        canceller.cancel()
    });
    let started = std::time::Instant::now();
    let slow = session.execute(&command(
        r#"{"find": "people", "filter": {"$where": "sleep(3000) || true"}}"#,
    ));
    assert!(stopper.join().unwrap().is_ok());
    assert!(matches!(slow, Err(Error::Query(m)) if m.contains("interrupted")));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "stopped, not finished"
    );
    assert!(
        session.execute(&command(r#"{"ping": 1}"#)).is_ok(),
        "and works on"
    );
}

#[test]
#[ignore = "needs a MongoDB server with a root user: see the module docs"]
fn a_user_in_admin_logs_in_with_another_database_set() {
    let (profile, password) = profile_from("KAGI_TEST_MONGO_AUTH");
    assert_eq!(profile.database.as_deref(), Some(db().as_str()));
    let mut session = MongoDriver.connect(&profile, password.as_deref()).unwrap();
    assert!(session.execute(&command(r#"{"ping": 1}"#)).is_ok());

    let wrong = MongoDriver.connect(&profile, Some("not the password"));
    assert!(matches!(wrong, Err(Error::Connection(m)) if !m.contains("not the password")));
}

#[test]
#[ignore = "needs a MongoDB replica set: see the module docs"]
fn on_a_replica_set_a_failed_save_rolls_back() {
    let (mut profile, _) = profile_from("KAGI_TEST_MONGO_RS");
    /*
     * Straight to the one member, as through a tunnel: its own name inside
     * the container isn't reachable from here.
     */
    let port = profile.port.unwrap_or(27017);
    profile.via = Some(std::net::SocketAddr::from(([127, 0, 0, 1], port)));
    let mut session = MongoDriver.connect(&profile, None).unwrap();
    // A fresh set needs starting; an initiated one says so, which is fine.
    session
        .execute(&command(r#"{"replSetInitiate": {}, "$db": "admin"}"#))
        .ok();
    std::thread::sleep(Duration::from_secs(3));
    let mut session = seed(session);
    let ana = id_of(&mut *session, "Ana");
    let failed = session.apply(
        &target(),
        &[
            RowChange::Delete { key: key(&ana) },
            RowChange::Update {
                key: key(&ana),
                set: vec![set("city", "Lima")],
            },
        ],
    );
    assert!(matches!(failed, Err(Error::Query(_))), "{failed:?}");
    assert_eq!(
        count(&mut *session, r#"{"name": "Ana"}"#),
        1,
        "the delete was undone"
    );
}

#[test]
#[ignore = "needs a MongoDB server: see the module docs"]
fn activity_lists_operations_and_kill_needs_one() {
    let (profile, password) = profile_from("KAGI_TEST_MONGO");
    let mut watcher = MongoDriver.connect(&profile, password.as_deref()).unwrap();
    let list = watcher.activity().unwrap().expect("a server lists them");
    assert!(list.iter().any(|a| a.own), "{list:?}");
    assert!(
        watcher.kill("1", kagi_core::Kill::Session).is_err(),
        "no connection kill"
    );
    // An operation that's gone ends without complaint (killOp is idempotent).
    assert!(watcher.kill("999999999", kagi_core::Kill::Query).is_ok());
}

#[test]
#[ignore = "needs a MongoDB server: see the module docs"]
fn edited_documents_set_unset_insert_and_delete() {
    let mut session = seeded();
    let find = |session: &mut Box<dyn Session>, filter: &str| {
        session
            .execute(&command(&format!(
                r#"{{"find": "people", "filter": {filter}}}"#
            )))
            .unwrap()
            .documents
            .unwrap_or_default()
    };
    let ana = find(&mut session, r#"{"name": "Ana"}"#);
    assert!(ana[0].contains(r#""$oid""#), "{}", ana[0]);
    let bo = find(&mut session, r#"{"name": "bo"}"#);
    // Ana: age changed, city removed, nick added; Bo gone; Fay new.
    let ana_edited = ana[0]
        .replace(r#""age":31"#, r#""age":32"#)
        .replace(r#","city":"Rome""#, r#","nick":"A""#);
    let edited = format!(r#"[{ana_edited},{{"name":"Fay","age":20}}]"#);
    let originals = [ana[0].clone(), bo[0].clone()];
    let changes = kagi_core::document_edits(&originals, &edited).unwrap();
    assert_eq!(session.apply_documents(&target(), &changes).unwrap(), 3);

    let ana = find(&mut session, r#"{"name": "Ana"}"#);
    assert!(ana[0].contains(r#""age":32"#), "{}", ana[0]);
    assert!(
        ana[0].contains(r#""nick":"A""#) && !ana[0].contains("city"),
        "{}",
        ana[0]
    );
    assert_eq!(
        find(&mut session, r#"{"name": "bo"}"#),
        Vec::<String>::new()
    );
    assert_eq!(find(&mut session, r#"{"name": "Fay"}"#).len(), 1);
    assert_eq!(
        count(&mut *session, r#"{"name": "Ana", "age": {"$type": "int"}}"#),
        1
    );

    let stale =
        kagi_core::document_edits(&ana, &ana[0].replace(r#""age":32"#, r#""age":33"#)).unwrap();
    session
        .execute(&command(
            r#"{"delete": "people", "deletes": [{"q": {"name": "Ana"}, "limit": 1}]}"#,
        ))
        .unwrap();
    assert!(session.apply_documents(&target(), &stale).is_err());
}

#[test]
#[ignore = "needs a MongoDB server: see the module docs"]
fn a_type_written_out_is_the_type_saved() {
    let mut session = seeded();
    let ana = session
        .execute(&command(r#"{"find": "people", "filter": {"name": "Ana"}}"#))
        .unwrap()
        .documents
        .unwrap_or_default();
    /*
     * Ana's age is an Int32; written as an Int64 it becomes one, where a
     * bare number would have kept the field's own type.
     */
    let edited = ana[0].replace(r#""age":31"#, r#""age":{"$numberLong":"31"}"#);
    let changes = kagi_core::document_edits(&ana, &edited).unwrap();
    assert_eq!(session.apply_documents(&target(), &changes).unwrap(), 1);
    assert_eq!(
        count(
            &mut *session,
            r#"{"name": "Ana", "age": {"$type": "long"}}"#
        ),
        1
    );
}

#[test]
#[ignore = "needs a MongoDB server: see the module docs"]
fn without_transactions_a_failed_save_says_what_stayed() {
    let mut session = seeded();
    // The second insert takes the first's _id: the first stays written.
    let new = |name: &str| kagi_core::DocumentChange::Insert {
        document: format!(r#"{{"_id": "twin", "name": "{name}"}}"#),
    };
    let failed = session.apply_documents(&target(), &[new("One"), new("Two")]);
    let Err(Error::PartlySaved { done: 1, message }) = failed else {
        panic!("{failed:?}");
    };
    assert!(message.contains("no transactions"), "{message}");
    assert_eq!(count(&mut *session, r#"{"_id": "twin"}"#), 1);
}

#[test]
#[ignore = "needs a MongoDB server with a password (KAGI_TEST_MONGO_DUMP) and its tools on PATH: \
            scripts/sandbox/mongo-tools runs the mongo image's"]
fn a_dump_restores_what_was_dropped() {
    use std::sync::atomic::AtomicBool;

    let (profile, password) = profile_from("KAGI_TEST_MONGO_DUMP");
    let mut session = seed(MongoDriver.connect(&profile, password.as_deref()).unwrap());
    let dir = tempfile::tempdir_in(std::env::temp_dir()).unwrap();
    let file = dir.path().join("dump.archive.gz");
    let mut said = Vec::new();
    let stop = AtomicBool::new(false);
    crate::run_tool(
        &profile,
        password.as_deref(),
        kagi_core::DumpJob::Dump,
        &file,
        &mut |line| said.push(line),
        &stop,
    )
    .unwrap_or_else(|error| panic!("{error}: {said:?}"));
    assert!(file.metadata().unwrap().len() > 0, "an archive was written");
    session.execute(&command(r#"{"drop": "people"}"#)).unwrap();
    crate::run_tool(
        &profile,
        password.as_deref(),
        kagi_core::DumpJob::Restore,
        &file,
        &mut |_| {},
        &stop,
    )
    .unwrap();
    let count = session.execute(&command(r#"{"count": "people"}"#)).unwrap();
    assert!(
        format!("{:?}", count.rows).contains('5'),
        "the five people came back: {:?}",
        count.rows
    );
    let left = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(&format!("kagi-mongodump-{}-", std::process::id()))
        });
    assert!(!left, "the config file went");
}

#[test]
#[ignore = "needs a MongoDB server with a password (KAGI_TEST_MONGO_DUMP) and its tools on PATH: \
            scripts/sandbox/mongo-tools runs the mongo image's"]
fn a_dump_restores_into_a_database_of_another_name() {
    use std::sync::atomic::AtomicBool;

    let (profile, password) = profile_from("KAGI_TEST_MONGO_DUMP");
    seed(MongoDriver.connect(&profile, password.as_deref()).unwrap());
    let dir = tempfile::tempdir_in(std::env::temp_dir()).unwrap();
    let file = dir.path().join("dump.archive.gz");
    let stop = AtomicBool::new(false);
    crate::run_tool(
        &profile,
        password.as_deref(),
        kagi_core::DumpJob::Dump,
        &file,
        &mut |_| {},
        &stop,
    )
    .unwrap();
    let copy = ConnectionProfile {
        database: Some(format!("{}_copy", db())),
        ..profile
    };
    let mut target = MongoDriver.connect(&copy, password.as_deref()).unwrap();
    target.execute(&command(r#"{"dropDatabase": 1}"#)).unwrap();
    let mut said = Vec::new();
    crate::run_tool(
        &copy,
        password.as_deref(),
        kagi_core::DumpJob::Restore,
        &file,
        &mut |line| said.push(line),
        &stop,
    )
    .unwrap_or_else(|error| panic!("{error}: {said:?}"));
    let people = target.execute(&command(r#"{"count": "people"}"#)).unwrap();
    assert!(
        format!("{:?}", people.rows).contains('5'),
        "the five people came into the copy: {:?}",
        people.rows
    );
    assert!(
        said.iter()
            .any(|line| kagi_core::restore_counts(line) == Some((5, 0))),
        "mongorestore's count is read: {said:?}"
    );
    target.execute(&command(r#"{"dropDatabase": 1}"#)).unwrap();
}

#[test]
#[ignore = "needs a MongoDB server with a password (KAGI_TEST_MONGO_DUMP) and its tools on PATH: \
            scripts/sandbox/mongo-tools runs the mongo image's"]
fn a_replacing_restore_puts_back_what_changed_since() {
    use std::sync::atomic::AtomicBool;

    let (profile, password) = profile_from("KAGI_TEST_MONGO_DUMP");
    let mut session = seed(MongoDriver.connect(&profile, password.as_deref()).unwrap());
    let dir = tempfile::tempdir_in(std::env::temp_dir()).unwrap();
    let file = dir.path().join("dump.archive.gz");
    let stop = AtomicBool::new(false);
    crate::run_tool(
        &profile,
        password.as_deref(),
        kagi_core::DumpJob::Dump,
        &file,
        &mut |_| {},
        &stop,
    )
    .unwrap();
    session
        .execute(&command(
            r#"{"insert": "people", "documents": [{"name": "Extra"}]}"#,
        ))
        .unwrap();
    session
        .execute(&command(
            r#"{"update": "people", "updates": [{"q": {}, "u": {"$set": {"name": "X"}}, "multi": true}]}"#,
        ))
        .unwrap();
    let mut said = Vec::new();
    let report = crate::run_task(
        &profile,
        password.as_deref(),
        &kagi_core::ToolTask::restore(true),
        &file,
        &mut |line| said.push(line),
        &stop,
    )
    .unwrap_or_else(|error| panic!("{error}: {said:?}"));
    assert_eq!(report.restored, Some((5, 0)), "the run reports its counts");
    let count = session.execute(&command(r#"{"count": "people"}"#)).unwrap();
    assert!(
        format!("{:?}", count.rows).contains('5'),
        "the extra one went: {:?}",
        count.rows
    );
    let renamed = session
        .execute(&command(r#"{"count": "people", "query": {"name": "X"}}"#))
        .unwrap();
    assert!(
        format!("{:?}", renamed.rows).contains('0'),
        "the names came back: {:?}",
        renamed.rows
    );
    assert!(
        said.iter()
            .any(|line| kagi_core::restore_counts(line) == Some((5, 0))),
        "nothing skipped: {said:?}"
    );
}

#[test]
#[ignore = "needs a MongoDB server with a password (KAGI_TEST_MONGO_DUMP) and its tools on PATH: \
            scripts/sandbox/mongo-tools runs the mongo image's"]
fn one_collection_dumps_alone_and_restores() {
    use std::sync::atomic::AtomicBool;

    let (profile, password) = profile_from("KAGI_TEST_MONGO_DUMP");
    let mut session = seed(MongoDriver.connect(&profile, password.as_deref()).unwrap());
    session
        .execute(&command(r#"{"insert": "other", "documents": [{"x": 1}]}"#))
        .unwrap();
    let dir = tempfile::tempdir_in(std::env::temp_dir()).unwrap();
    let file = dir.path().join("people.archive.gz");
    let stop = AtomicBool::new(false);
    crate::run_task(
        &profile,
        password.as_deref(),
        &kagi_core::ToolTask::dump(kagi_core::DumpScope::Collection("people".into())),
        &file,
        &mut |_| {},
        &stop,
    )
    .unwrap();
    session.execute(&command(r#"{"drop": "people"}"#)).unwrap();
    session.execute(&command(r#"{"drop": "other"}"#)).unwrap();
    crate::run_tool(
        &profile,
        password.as_deref(),
        kagi_core::DumpJob::Restore,
        &file,
        &mut |_| {},
        &stop,
    )
    .unwrap();
    let people = session.execute(&command(r#"{"count": "people"}"#)).unwrap();
    assert!(
        format!("{:?}", people.rows).contains('5'),
        "{:?}",
        people.rows
    );
    let other = session.execute(&command(r#"{"count": "other"}"#)).unwrap();
    assert!(
        format!("{:?}", other.rows).contains('0'),
        "only people was dumped: {:?}",
        other.rows
    );
}
