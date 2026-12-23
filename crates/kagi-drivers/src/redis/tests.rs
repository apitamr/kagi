/*!
 * Integration tests against a real server; ignored unless `KAGI_TEST_REDIS`
 * names one (see the module docs).
 */

use kagi_core::{
    BrowseRequest, ColumnValue, CompareOp, ConnectionId, Direction, Filter, UrlDraft, Value,
};

use super::*;

struct Scratch(Box<dyn Session>);

impl std::ops::Deref for Scratch {
    type Target = dyn Session;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

impl std::ops::DerefMut for Scratch {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = self.0.execute(&QueryRequest {
            text: "FLUSHDB".into(),
            row_limit: None,
        });
    }
}

fn profile(db: u8) -> (ConnectionProfile, Option<String>) {
    let url = std::env::var("KAGI_TEST_REDIS")
        .expect("set KAGI_TEST_REDIS to run the Redis integration tests");
    let url = UrlDraft::parse(&url).expect("a redis:// URL");
    let mut draft = url.draft;
    draft.database = db.to_string();
    (
        draft.build(ConnectionId("redis".into())).unwrap(),
        url.password,
    )
}

fn scratch(db: u8, setup: &str) -> Scratch {
    let (profile, password) = profile(db);
    let mut session = Scratch(RedisDriver.connect(&profile, password.as_deref()).unwrap());
    run(&mut session, "FLUSHDB");
    if !setup.is_empty() {
        run(&mut session, setup);
    }
    session
}

fn run(session: &mut Scratch, text: &str) -> ResultSet {
    session
        .execute(&QueryRequest {
            text: text.into(),
            row_limit: Some(1000),
        })
        .unwrap_or_else(|error| panic!("{text}: {error}"))
}

fn request(session: &mut Scratch) -> BrowseRequest {
    let catalog = session.catalog().unwrap();
    let ns = &catalog.namespaces[0];
    BrowseRequest {
        namespace: Some(ns.name.clone()),
        table: ns.tables[0].clone(),
        sort: Vec::new(),
        filters: Vec::new(),
        offset: 0,
        limit: 50,
    }
}

fn keys(result: &ResultSet) -> Vec<String> {
    result
        .rows
        .iter()
        .map(|row| row[0].cell_text().unwrap_or_default().into_owned())
        .collect()
}

#[test]
#[ignore = "needs a Redis server: see the module docs"]
fn commands_run_line_by_line_and_replies_become_rows() {
    let mut db = scratch(11, "");
    let set = run(
        &mut db,
        "# a hash\nHSET user:1 name \"Ana B\" age 33\nHGETALL user:1",
    );
    let mut fields: Vec<_> = set
        .rows
        .iter()
        .map(|r| (r[0].clone(), r[1].clone()))
        .collect();
    fields.sort_by_key(|(k, _)| k.cell_text().unwrap_or_default().into_owned());
    assert_eq!(
        fields,
        [
            (Value::Text("age".into()), Value::Text("33".into())),
            (Value::Text("name".into()), Value::Text("Ana B".into()))
        ]
    );
    assert_eq!(run(&mut db, "SET n 1").rows, [[Value::Text("OK".into())]]);
    assert_eq!(run(&mut db, "INCR n").rows, [[Value::Int(2)]]);
    assert_eq!(run(&mut db, "GET missing").rows, [[Value::Null]]);
    let Err(Error::Query(message)) = db.execute(&QueryRequest {
        text: "NOSUCHCOMMAND".into(),
        row_limit: None,
    }) else {
        panic!("an unknown command is the server's error");
    };
    assert!(message.to_lowercase().contains("unknown"), "{message}");
    assert!(db.server_version().is_some_and(|v| v.contains('.')));
    let databases = db.databases().unwrap().unwrap();
    assert_eq!(databases.current, "db11");
    assert!(databases.names.len() >= 12);
}

#[test]
#[ignore = "needs a Redis server: see the module docs"]
fn the_key_browser_filters_sorts_and_shows_each_type() {
    let mut db = scratch(
        12,
        "SET user:1 Ana\nSET user:2 Bo\nEXPIRE user:2 100\nHSET config mode dark\n\
         RPUSH queue a b c\nSADD tags red\nZADD scores 2 bo 1 ana\nXADD events 1-1 kind login",
    );
    let mut request = request(&mut db);
    let page = db.browse(&request).unwrap();
    assert_eq!(
        keys(&page),
        [
            "config", "events", "queue", "scores", "tags", "user:1", "user:2"
        ]
    );
    assert_eq!(db.count(&request).unwrap(), 7);
    let by_key = |name: &str| {
        page.rows
            .iter()
            .find(|r| r[0] == Value::Text(name.into()))
            .unwrap()
            .clone()
    };
    assert_eq!(
        by_key("user:1"),
        [
            Value::Text("user:1".into()),
            Value::Text("string".into()),
            Value::Null,
            Value::Int(3),
            Value::Text("Ana".into())
        ]
    );
    assert_eq!(
        by_key("config")[4],
        Value::Text("{\"mode\":\"dark\"}".into())
    );
    assert_eq!(
        by_key("queue")[4],
        Value::Text("[\"a\",\"b\",\"c\"]".into())
    );
    assert_eq!(by_key("queue")[3], Value::Int(3));
    assert_eq!(
        by_key("scores")[4],
        Value::Text("{\"ana\":1.0,\"bo\":2.0}".into())
    );
    assert!(matches!(&by_key("events")[4], Value::Text(json) if json.contains("login")));
    assert!(matches!(by_key("user:2")[2], Value::Int(ttl) if ttl > 0 && ttl <= 100));

    request.filters = vec![vec![("key".into(), Filter::StartsWith("user:".into()))]];
    assert_eq!(keys(&db.browse(&request).unwrap()), ["user:1", "user:2"]);
    assert_eq!(db.count(&request).unwrap(), 2);
    request.filters = vec![
        vec![("type".into(), Filter::Compare(CompareOp::Eq, "list".into()))],
        vec![("ttl".into(), Filter::NotNull)],
    ];
    assert_eq!(keys(&db.browse(&request).unwrap()), ["queue", "user:2"]);

    request.filters.clear();
    request.sort = vec![("type".into(), Direction::Descending)];
    let sorted = keys(&db.browse(&request).unwrap());
    assert_eq!(sorted[0], "scores", "zset first");
    request.sort.clear();
    request.limit = 3;
    request.offset = 6;
    let last = db.browse(&request).unwrap();
    assert_eq!(
        (keys(&last), last.truncated),
        (vec!["user:2".to_owned()], false)
    );
    request.offset = 0;
    assert!(db.browse(&request).unwrap().truncated);
}

#[test]
#[ignore = "needs a Redis server: see the module docs"]
fn edits_set_strings_ttls_and_names_all_or_nothing() {
    let mut db = scratch(13, "SET a 1\nEXPIRE a 500\nRPUSH list x\nSET b 2");
    let target = EditTarget {
        namespace: Some("db13".into()),
        table: "keys".into(),
        columns: Vec::new(),
    };
    let cv = |column: &str, value: Option<&str>| ColumnValue {
        column: column.into(),
        data_type: "text".into(),
        value: value.map(str::to_owned),
        binary: false,
    };
    let written = db
        .apply(
            &target,
            &[
                RowChange::Update {
                    key: vec![cv("key", Some("a"))],
                    set: vec![cv("value", Some("one"))],
                },
                RowChange::Update {
                    key: vec![cv("key", Some("b"))],
                    set: vec![cv("ttl", Some("60")), cv("key", Some("b2"))],
                },
                RowChange::Insert {
                    values: vec![cv("key", Some("new")), cv("value", Some("fresh"))],
                },
            ],
        )
        .unwrap();
    assert_eq!(written, 3);
    assert_eq!(run(&mut db, "GET a").rows, [[Value::Text("one".into())]]);
    assert!(
        matches!(run(&mut db, "TTL a").rows[0][0], Value::Int(ttl) if ttl > 400),
        "kept"
    );
    assert!(matches!(run(&mut db, "TTL b2").rows[0][0], Value::Int(ttl) if ttl > 0));
    assert_eq!(
        run(&mut db, "GET new").rows,
        [[Value::Text("fresh".into())]]
    );

    let failed = db.apply(
        &target,
        &[
            RowChange::Delete {
                key: vec![cv("key", Some("a"))],
            },
            RowChange::Update {
                key: vec![cv("key", Some("list"))],
                set: vec![cv("value", Some("nope"))],
            },
        ],
    );
    assert!(matches!(failed, Err(Error::Query(_))));
    assert_eq!(
        run(&mut db, "EXISTS a").rows,
        [[Value::Int(1)]],
        "not deleted"
    );
    let gone = db.apply(
        &target,
        &[RowChange::Delete {
            key: vec![cv("key", Some("missing"))],
        }],
    );
    assert!(matches!(gone, Err(Error::Query(_))), "a key gone is stale");
    assert_eq!(run(&mut db, "SET c 3").rows, [[Value::Text("OK".into())]]);
}

#[test]
#[ignore = "needs a Redis server: see the module docs"]
fn a_blocked_command_is_unblocked() {
    let db = scratch(14, "");
    let canceller = db.0.canceller();
    let session = std::sync::Arc::new(std::sync::Mutex::new(db));
    let running = {
        let session = session.clone();
        std::thread::spawn(move || {
            session.lock().unwrap().execute(&QueryRequest {
                text: "BLPOP nothing 30".into(),
                row_limit: None,
            })
        })
    };
    std::thread::sleep(Duration::from_millis(500));
    canceller.cancel().unwrap();
    let started = std::time::Instant::now();
    let result = running.join().unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(matches!(result, Err(Error::Query(_))), "{result:?}");
}

#[test]
fn database_indexes_read_with_or_without_db() {
    assert_eq!(database_index(None).unwrap(), 0);
    assert_eq!(database_index(Some("db3")).unwrap(), 3);
    assert_eq!(database_index(Some(" 7 ")).unwrap(), 7);
    assert!(database_index(Some("shop")).is_err());
}

fn items_of(db: &mut Scratch, key: &str) -> BrowseRequest {
    BrowseRequest {
        table: items::table(),
        filters: vec![vec![(
            "key".into(),
            Filter::Compare(CompareOp::Eq, key.into()),
        )]],
        ..request(db)
    }
}

#[allow(clippy::type_complexity)]
fn item_edits(
    db: u8,
) -> (
    EditTarget,
    fn(&str, Option<&str>) -> ColumnValue,
    fn(&str, &str) -> Vec<ColumnValue>,
) {
    fn cell(column: &str, value: Option<&str>) -> ColumnValue {
        ColumnValue {
            column: column.into(),
            data_type: "text".into(),
            value: value.map(str::to_owned),
            binary: false,
        }
    }
    fn row(key: &str, item: &str) -> Vec<ColumnValue> {
        vec![cell("key", Some(key)), cell("item", Some(item))]
    }
    let target = EditTarget {
        namespace: Some(format!("db{db}")),
        table: "items".into(),
        columns: items::table().columns,
    };
    (target, cell, row)
}

fn rows(result: &ResultSet) -> Vec<(String, Option<String>)> {
    result
        .rows
        .iter()
        .map(|row| {
            let text = |value: &Value| match value {
                Value::Text(text) => Some(text.clone()),
                _ => None,
            };
            (text(&row[1]).unwrap_or_default(), text(&row[2]))
        })
        .collect()
}

fn pair(item: &str, value: Option<&str>) -> (String, Option<String>) {
    (item.to_owned(), value.map(str::to_owned))
}

#[test]
#[ignore = "needs a Redis server: see the module docs"]
fn items_show_each_type_a_row_each() {
    let mut db = scratch(
        8,
        "HSET config theme dark mode fast\nRPUSH queue a b c\nSADD tags red blue\n\
         ZADD scores 10 bo 9 ana\nXADD events 1-1 kind login\nSET name Ana",
    );
    let structure = db.structure(None, "keys").unwrap();
    assert_eq!(structure.foreign_keys[0].ref_table, "items");

    let hash = items_of(&mut db, "config");
    assert_eq!(
        rows(&db.browse(&hash).unwrap()),
        [pair("mode", Some("fast")), pair("theme", Some("dark"))]
    );
    assert_eq!(db.count(&hash).unwrap(), 2);
    let list = items_of(&mut db, "queue");
    assert_eq!(
        rows(&db.browse(&list).unwrap()),
        [
            pair("0", Some("a")),
            pair("1", Some("b")),
            pair("2", Some("c"))
        ]
    );
    let set = items_of(&mut db, "tags");
    assert_eq!(
        rows(&db.browse(&set).unwrap()),
        [pair("blue", None), pair("red", None)]
    );
    let zset = items_of(&mut db, "scores");
    assert_eq!(
        rows(&db.browse(&zset).unwrap()),
        [pair("ana", Some("9")), pair("bo", Some("10"))],
        "by score"
    );
    let by_score = BrowseRequest {
        sort: vec![("value".into(), Direction::Descending)],
        ..zset.clone()
    };
    assert_eq!(
        rows(&db.browse(&by_score).unwrap())[0],
        pair("bo", Some("10"))
    );
    let stream = items_of(&mut db, "events");
    assert_eq!(
        rows(&db.browse(&stream).unwrap()),
        [pair("1-1", Some(r#"{"kind":"login"}"#))]
    );
    let both = BrowseRequest {
        filters: vec![vec![
            (
                "key".into(),
                Filter::Compare(CompareOp::Eq, "config".into()),
            ),
            ("key".into(), Filter::Compare(CompareOp::Eq, "queue".into())),
        ]],
        ..hash.clone()
    };
    assert!(db.browse(&both).unwrap().rows.is_empty(), "no key is both");
    let string = items_of(&mut db, "name");
    assert!(
        db.browse(&string)
            .unwrap_err()
            .to_string()
            .contains("string")
    );
    let filtered = BrowseRequest {
        filters: vec![vec![
            (
                "key".into(),
                Filter::Compare(CompareOp::Eq, "scores".into()),
            ),
            ("value".into(), Filter::Compare(CompareOp::Gt, "9.5".into())),
        ]],
        ..zset
    };
    assert_eq!(
        rows(&db.browse(&filtered).unwrap()),
        [pair("bo", Some("10"))]
    );
}

#[test]
#[ignore = "needs a Redis server: see the module docs"]
fn items_edit_hashes_lists_sets_sorted_sets_and_streams() {
    let mut db = scratch(
        9,
        "HSET config theme dark\nRPUSH queue a b c d\nSADD tags red\nZADD scores 1 ana\n\
         XADD events 1-1 kind login",
    );
    let (target, cell, row) = item_edits(9);
    let changes = [
        RowChange::Update {
            key: row("config", "theme"),
            set: vec![cell("item", Some("look")), cell("value", Some("light"))],
        },
        RowChange::Insert {
            values: vec![
                cell("key", Some("config")),
                cell("item", Some("lang")),
                cell("value", Some("en")),
            ],
        },
        RowChange::Update {
            key: row("queue", "0"),
            set: vec![cell("value", Some("A"))],
        },
        RowChange::Delete {
            key: row("queue", "1"),
        },
        RowChange::Delete {
            key: row("queue", "2"),
        },
        RowChange::Insert {
            values: vec![cell("key", Some("queue")), cell("value", Some("e"))],
        },
        RowChange::Update {
            key: row("scores", "ana"),
            set: vec![cell("item", Some("ana")), cell("value", Some("3"))],
        },
        RowChange::Update {
            key: row("tags", "red"),
            set: vec![cell("item", Some("green"))],
        },
        RowChange::Update {
            key: row("scores", "ana"),
            set: vec![cell("value", Some("5"))],
        },
        RowChange::Insert {
            values: vec![
                cell("key", Some("events")),
                cell("item", Some("2-1")),
                cell("value", Some(r#"{"kind": "logout"}"#)),
            ],
        },
        RowChange::Delete {
            key: row("events", "1-1"),
        },
    ];
    assert_eq!(db.apply(&target, &changes).unwrap(), changes.len() as u64);
    let shown = |db: &mut Scratch, key: &str| {
        let request = items_of(db, key);
        rows(&db.browse(&request).unwrap())
    };
    assert_eq!(
        shown(&mut db, "config"),
        [pair("lang", Some("en")), pair("look", Some("light"))]
    );
    assert_eq!(
        shown(&mut db, "queue"),
        [
            pair("0", Some("A")),
            pair("1", Some("d")),
            pair("2", Some("e"))
        ]
    );
    assert_eq!(shown(&mut db, "tags"), [pair("green", None)]);
    assert_eq!(shown(&mut db, "scores"), [pair("ana", Some("5"))]);
    assert_eq!(
        shown(&mut db, "events"),
        [pair("2-1", Some(r#"{"kind":"logout"}"#))]
    );
}

#[test]
#[ignore = "needs a Redis server: see the module docs"]
fn a_refused_item_change_saves_nothing() {
    let mut db = scratch(
        10,
        "HSET config theme dark lang en\nRPUSH queue a\nSADD tags green",
    );
    let (target, cell, row) = item_edits(10);
    let shown = |db: &mut Scratch, key: &str| {
        let request = items_of(db, key);
        rows(&db.browse(&request).unwrap())
    };
    let refused = [
        RowChange::Delete {
            key: row("config", "lang"),
        },
        RowChange::Update {
            key: row("queue", "0"),
            set: vec![cell("item", Some("7"))],
        },
    ];
    assert!(
        db.apply(&target, &refused)
            .unwrap_err()
            .to_string()
            .contains("index")
    );
    assert_eq!(shown(&mut db, "config").len(), 2);
    let gone = [RowChange::Delete {
        key: row("config", "nope"),
    }];
    assert!(
        db.apply(&target, &gone)
            .unwrap_err()
            .to_string()
            .contains("changed")
    );
    let moved = [RowChange::Update {
        key: row("tags", "green"),
        set: vec![cell("key", Some("other"))],
    }];
    assert!(
        db.apply(&target, &moved)
            .unwrap_err()
            .to_string()
            .contains("another key")
    );
}

#[test]
#[ignore = "needs a Redis server: see the module docs"]
fn activity_lists_clients_and_kill_ends_one() {
    let mut watcher = scratch(0, "");
    let mut other = scratch(0, "");
    let id = match &run(&mut other, "CLIENT ID").rows[0][0] {
        Value::Int(id) => id.to_string(),
        value => panic!("an id, got {value:?}"),
    };
    let list = watcher.0.activity().unwrap().expect("a server lists them");
    assert!(list.iter().any(|a| a.own));
    assert!(list.iter().any(|a| a.id == id && !a.own), "{list:?}");
    watcher.0.kill(&id, kagi_core::Kill::Session).unwrap();
    let after = other.0.execute(&QueryRequest {
        text: "PING".into(),
        row_limit: None,
    });
    assert!(after.is_err(), "the killed client is gone: {after:?}");
}
