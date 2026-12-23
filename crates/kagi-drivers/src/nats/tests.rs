/*!
 * Tests against a NATS server with `JetStream` (`KAGI_TEST_NATS`, a
 * `nats://` URL; see the module docs), but the first, which needs none.
 */

use std::time::{Duration, Instant};

use kagi_core::{
    BrowseRequest, ColumnValue, CompareOp, ConnectionId, ConnectionProfile, Driver as _,
    EditTarget, Error, Filter, QueryRequest, RowChange, Session as _, UrlDraft, Value,
};
use serde_json::json;

use super::{NatsDriver, NatsSession, open, tables::Place};

fn profile(url: &str, subscribe: &str) -> ConnectionProfile {
    let draft = UrlDraft::parse(url).expect("a nats:// URL");
    ConnectionProfile {
        database: Some(subscribe.into()),
        ..draft
            .draft
            .build(ConnectionId("nats".into()))
            .expect("complete")
    }
}

fn session(subscribe: &str) -> NatsSession {
    let url = std::env::var("KAGI_TEST_NATS").expect("KAGI_TEST_NATS names the server");
    open(&profile(&url, subscribe), None).expect("connects")
}

fn run(session: &mut NatsSession, text: &str) -> kagi_core::Result<kagi_core::ResultSet> {
    session.execute(&QueryRequest {
        text: text.into(),
        row_limit: None,
    })
}

fn request(place: &Place, namespace: &str, limit: usize) -> BrowseRequest {
    BrowseRequest {
        namespace: Some(namespace.into()),
        table: place.def(),
        sort: Vec::new(),
        filters: Vec::new(),
        offset: 0,
        limit,
    }
}

fn eventually(mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < until, "never happened");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A name of this run's own, so runs don't meet.
fn unique(prefix: &str) -> String {
    format!(
        "{prefix}{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    )
}

#[test]
fn an_unreachable_server_is_a_connection_error() {
    let profile = profile("nats://127.0.0.1:1", "");
    assert!(matches!(
        NatsDriver.connect(&profile, None),
        Err(Error::Connection(_))
    ));
}

#[test]
#[ignore = "needs a NATS server: KAGI_TEST_NATS"]
fn published_messages_arrive_and_browse() {
    let root = unique("kagi.test");
    let mut session = session(&format!("{root}.>"));
    run(&mut session, &format!("PUB {root}.a hello")).unwrap();
    run(&mut session, &format!("PUB {root}.b '{{\"n\": 1}}'")).unwrap();
    let messages = request(&Place::Messages, "Subjects", 10);
    eventually(|| session.count(&messages).unwrap() == 2);
    let page = session.browse(&messages).unwrap();
    assert_eq!(page.rows[0][2], Value::Text(format!("{root}.b")));
    assert_eq!(page.rows[1][5], Value::Text("hello".into()));
    let subjects = session
        .browse(&request(&Place::Subjects, "Subjects", 10))
        .unwrap();
    assert_eq!(subjects.rows.len(), 2);
    assert!(
        run(&mut session, "REQ kagi.nobody.home")
            .unwrap_err()
            .to_string()
            .contains("No one answers")
    );
    session.set_read_only(true).unwrap();
    assert!(run(&mut session, &format!("PUB {root}.a x")).is_err());
}

#[test]
#[ignore = "needs a NATS server with JetStream: KAGI_TEST_NATS"]
fn a_stream_pages_newest_first_and_filters_by_subject() {
    let name = unique("KAGITEST");
    let subject = name.to_lowercase();
    let mut session = session("kagi.none");
    session
        .with_js(|js| {
            js.api(
                &format!("STREAM.CREATE.{name}"),
                &json!({"name": name, "subjects": [format!("{subject}.>")], "storage": "memory"}),
            )
        })
        .unwrap();
    for i in 1..=5 {
        let part = if i % 2 == 0 { "even" } else { "odd" };
        session
            .with_js(|js| {
                js.publish(
                    &format!("{subject}.{part}"),
                    None,
                    format!("m{i}").as_bytes(),
                )
            })
            .unwrap();
    }
    let place = Place::Stream(name.clone());
    let mut asked = request(&place, "Streams", 2);
    let page = session.browse(&asked).unwrap();
    assert_eq!(page.rows[0][0], Value::Int(5));
    assert_eq!(page.rows[1][0], Value::Int(4));
    assert!(page.truncated);
    assert_eq!(session.count(&asked).unwrap(), 5);
    asked.offset = 4;
    let last = session.browse(&asked).unwrap();
    assert_eq!(last.rows.len(), 1);
    assert!(!last.truncated);
    asked.offset = 0;
    asked.limit = 10;
    asked.filters = vec![vec![(
        "subject".into(),
        Filter::Compare(CompareOp::Eq, format!("{subject}.even")),
    )]];
    let even = session.browse(&asked).unwrap();
    assert_eq!(even.rows.len(), 2);
    assert_eq!(even.rows[0][4], Value::Text("m4".into()));
    let catalog = session.catalog().unwrap();
    assert!(
        catalog
            .namespaces
            .iter()
            .any(|ns| ns.name == "Streams" && ns.tables.iter().any(|t| t.name == name))
    );
    let shown = run(&mut session, &format!("STREAM {name} LAST 2")).unwrap();
    assert_eq!(shown.rows.len(), 2);
    session
        .with_js(|js| js.api(&format!("STREAM.DELETE.{name}"), &serde_json::Value::Null))
        .unwrap();
}

#[test]
#[ignore = "needs a NATS server with JetStream: KAGI_TEST_NATS"]
fn a_bucket_saves_only_over_the_revision_read() {
    let bucket = unique("kagitest");
    let mut session = session("kagi.none");
    session
        .with_js(|js| {
            js.api(
                &format!("STREAM.CREATE.KV_{bucket}"),
                &json!({
                    "name": format!("KV_{bucket}"),
                    "subjects": [format!("$KV.{bucket}.>")],
                    "max_msgs_per_subject": 5,
                    "allow_rollup_hdrs": true,
                    "deny_delete": true,
                    "allow_direct": true,
                    "discard": "new",
                    "storage": "memory",
                }),
            )
        })
        .unwrap();
    run(&mut session, &format!("KV PUT {bucket} app.theme dark")).unwrap();
    run(&mut session, &format!("KV CREATE {bucket} app.lang en")).unwrap();
    assert!(run(&mut session, &format!("KV CREATE {bucket} app.lang fr")).is_err());
    let place = Place::Bucket(bucket.clone());
    let page = session.browse(&request(&place, "Key-value", 10)).unwrap();
    assert_eq!(page.rows.len(), 2);
    assert_eq!(page.rows[0][0], Value::Text("app.lang".into()));
    let revision = page.rows[1][2].clone();
    let column = |column: &str, value: String| ColumnValue {
        column: column.into(),
        data_type: "text".into(),
        value: Some(value),
        binary: false,
    };
    let Value::Int(revision) = revision else {
        panic!()
    };
    let target = EditTarget {
        namespace: Some("Key-value".into()),
        table: bucket.clone(),
        columns: place.def().columns,
    };
    let update = |rev: i64, value: &str| RowChange::Update {
        key: vec![
            column("key", "app.theme".into()),
            column("revision", rev.to_string()),
        ],
        set: vec![column("value", value.into())],
    };
    session
        .apply(&target, &[update(revision, "light")])
        .unwrap();
    let stale = session
        .apply(&target, &[update(revision, "blue")])
        .unwrap_err();
    assert!(stale.to_string().contains("changed since"), "{stale}");
    let after = session.browse(&request(&place, "Key-value", 10)).unwrap();
    assert_eq!(
        after.rows[1][1],
        Value::Text("light".into()),
        "a write reads the bucket again"
    );
    let got = run(&mut session, &format!("KV GET {bucket} app.theme")).unwrap();
    assert_eq!(got.rows[0][1], Value::Text("light".into()));
    run(&mut session, &format!("KV DEL {bucket} app.lang")).unwrap();
    run(&mut session, &format!("KV CREATE {bucket} app.lang fr")).unwrap();
    let history = run(&mut session, &format!("KV HISTORY {bucket} app.lang")).unwrap();
    assert_eq!(history.rows.len(), 3);
    session
        .with_js(|js| {
            js.api(
                &format!("STREAM.DELETE.KV_{bucket}"),
                &serde_json::Value::Null,
            )
        })
        .unwrap();
}

#[test]
#[ignore = "needs a NATS server with JetStream: KAGI_TEST_NATS"]
fn a_store_s_files_upload_list_preview_download_and_delete() {
    use std::sync::atomic::AtomicBool;

    use kagi_core::Download;

    let store = unique("kagistore");
    let mut session = session("kagi.none");
    make_store(&session, &store);
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.bin");
    let bytes: Vec<u8> = (0..300_000_u32).map(|n| (n % 251) as u8).collect();
    std::fs::write(&big, &bytes).unwrap();
    let note = dir.path().join("note.txt");
    std::fs::write(&note, "hello").unwrap();
    let files = session.files().expect("a session's files");
    let named = files.store("Object stores", &store).unwrap();
    assert_eq!(named, store);
    assert_eq!(files.store("Key-value", "config"), None);
    let cancel = AtomicBool::new(false);
    upload_two(files.as_ref(), &store, &big, &note, &cancel);
    assert_eq!(
        files
            .existing(&store, &["note.txt".into(), "nope".into()])
            .unwrap(),
        ["note.txt"]
    );
    let place = Place::Store(store.clone());
    let top = session
        .browse(&request(&place, "Object stores", 10))
        .unwrap();
    let listed: Vec<_> = top.rows.iter().map(|row| row[0].clone()).collect();
    assert_eq!(
        listed,
        [Value::Text("bin/".into()), Value::Text("note.txt".into())],
        "folders first"
    );
    let mut one = request(&place, "Object stores", 10);
    one.filters = vec![vec![(
        "folder".into(),
        Filter::Compare(CompareOp::Eq, "note.txt".into()),
    )]];
    let file = session.browse(&one).unwrap();
    let content = file
        .columns
        .iter()
        .position(|c| c.name == "content")
        .unwrap();
    assert_eq!(file.rows[0][content], Value::Bytes(b"hello".to_vec()));
    let back = dir.path().join("back");
    files
        .download(
            &store,
            &[Download {
                path: "bin/".into(),
                to: back.clone(),
                replace: false,
            }],
            &mut |_| {},
            &cancel,
            &|_| true,
        )
        .unwrap();
    assert_eq!(std::fs::read(back.join("big.bin")).unwrap(), bytes);
    let target = EditTarget {
        namespace: Some("Object stores".into()),
        table: store.clone(),
        columns: place.def().columns,
    };
    let path = |p: &str| ColumnValue {
        column: "path".into(),
        data_type: "text".into(),
        value: Some(p.into()),
        binary: false,
    };
    session
        .apply(
            &target,
            &[RowChange::Delete {
                key: vec![path("bin/")],
            }],
        )
        .unwrap();
    let left = session
        .browse(&request(&place, "Object stores", 10))
        .unwrap();
    assert_eq!(left.rows.len(), 1, "the folder went with its file");
    session
        .with_js(|js| {
            js.api(
                &format!("STREAM.DELETE.OBJ_{store}"),
                &serde_json::Value::Null,
            )
        })
        .unwrap();
}

fn make_store(session: &NatsSession, store: &str) {
    session
        .with_js(|js| {
            js.api(
                &format!("STREAM.CREATE.OBJ_{store}"),
                &json!({
                    "name": format!("OBJ_{store}"),
                    "subjects": [format!("$O.{store}.C.>"), format!("$O.{store}.M.>")],
                    "allow_rollup_hdrs": true,
                    "discard": "new",
                    "storage": "memory",
                }),
            )
        })
        .unwrap();
}

fn upload_two(
    files: &dyn kagi_core::Files,
    store: &str,
    big: &std::path::Path,
    note: &std::path::Path,
    cancel: &std::sync::atomic::AtomicBool,
) {
    use kagi_core::Upload;
    let sent = files
        .upload(
            store,
            &[
                Upload {
                    from: big.to_path_buf(),
                    key: "bin/big.bin".into(),
                },
                Upload {
                    from: note.to_path_buf(),
                    key: "note.txt".into(),
                },
            ],
            &mut |_| {},
            cancel,
        )
        .unwrap();
    assert_eq!(sent.files, 2);
    assert_eq!(sent.bytes, 300_005);
}

/**
 * A server that greets and accepts, then hangs up on the first request
 * it is sent, every time it is connected to.
 */
fn hanging_up_server() -> std::net::SocketAddr {
    use std::io::{BufRead as _, Write as _};
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut out = stream.try_clone().unwrap();
                let _ = out.write_all(b"INFO {\"server_id\":\"x\",\"version\":\"2.10.0\"}\r\n");
                let mut lines = std::io::BufReader::new(stream);
                let mut line = String::new();
                while lines.read_line(&mut line).unwrap_or(0) > 0 {
                    if line.starts_with("PING") {
                        let _ = out.write_all(b"PONG\r\n");
                    }
                    // A publish with a reply subject: a request.
                    if line.starts_with("PUB ") && line.split_whitespace().count() == 4 {
                        return;
                    }
                    line.clear();
                }
            });
        }
    });
    address
}

#[test]
fn a_request_cut_off_by_a_dropped_connection_says_so_at_once() {
    let address = hanging_up_server();
    let mut session = open(&profile(&format!("nats://{address}"), "a"), None).unwrap();
    let started = Instant::now();
    let error = run(&mut session, "REQ svc.time").unwrap_err().to_string();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "not after the wait ran out"
    );
    assert!(
        error.contains("Reconnecting") || error.contains("dropped"),
        "{error}"
    );
}

/// The sandbox's `NKey` user's seed (`scripts/sandbox/nats/nkey.conf`).
const SANDBOX_SEED: &str = "SUAHRHW4IF4PWBYWYSADSBWRABY6PEAGCMY5RZBPFKHXKJFQILJMUT4JUU";

fn nkey_profile(domain: Option<&str>) -> ConnectionProfile {
    let url = std::env::var("KAGI_TEST_NATS_NKEY").expect("KAGI_TEST_NATS_NKEY names the server");
    ConnectionProfile {
        nats: Some(kagi_core::NatsOptions {
            credentials: None,
            domain: domain.map(str::to_owned),
        }),
        ..profile(&url, "kagi.none")
    }
}

#[test]
#[ignore = "needs the sandbox's NKey server: KAGI_TEST_NATS_NKEY"]
fn an_nkey_signs_in_and_a_domain_reaches_its_jetstream() {
    assert!(
        open(&nkey_profile(None), None).is_err(),
        "no key, no way in"
    );
    assert!(open(&nkey_profile(None), Some("a-token")).is_err());
    let mut session = open(&nkey_profile(Some("hub")), Some(SANDBOX_SEED)).expect("signs in");
    let name = unique("KAGIHUB");
    session
        .with_js(|js| {
            js.api(
                &format!("STREAM.CREATE.{name}"),
                &json!({"name": name, "subjects": [format!("{}.>", name.to_lowercase())], "storage": "memory"}),
            )
        })
        .unwrap();
    assert_eq!(session.api, "$JS.hub.API");
    let catalog = session.catalog().unwrap();
    assert!(catalog.namespaces.iter().any(|ns| ns.name == "Streams"));
    let mut elsewhere = open(&nkey_profile(Some("nowhere")), Some(SANDBOX_SEED)).unwrap();
    let catalog = elsewhere.catalog().unwrap();
    assert!(
        catalog.namespaces.iter().all(|ns| ns.name != "Streams"),
        "no JetStream answers that domain"
    );
    session
        .with_js(|js| js.api(&format!("STREAM.DELETE.{name}"), &serde_json::Value::Null))
        .unwrap();
}

#[test]
fn a_missing_credentials_file_says_which() {
    let profile = ConnectionProfile {
        nats: Some(kagi_core::NatsOptions {
            credentials: Some("/nowhere/kagi.creds".into()),
            domain: None,
        }),
        ..profile("nats://127.0.0.1:1", "")
    };
    let Err(Error::Connection(why)) = open(&profile, None) else {
        panic!("refused")
    };
    assert!(why.contains("/nowhere/kagi.creds"), "{why}");
}

#[test]
#[ignore = "needs the sandbox's operator server: KAGI_TEST_NATS_CREDS"]
fn a_credentials_file_signs_in_and_a_mismatched_one_is_refused() {
    let url = std::env::var("KAGI_TEST_NATS_CREDS").expect("KAGI_TEST_NATS_CREDS names the server");
    let creds = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/sandbox/nats/kagi.creds"
    );
    let with = |path: &str| ConnectionProfile {
        nats: Some(kagi_core::NatsOptions {
            credentials: Some(path.to_owned()),
            domain: None,
        }),
        ..profile(&url, "kagi.none")
    };
    let mut session = open(&with(creds), None).expect("signs in");
    assert!(run(&mut session, "INFO").is_ok());
    // The sandbox's NKey user's seed with this user's JWT.
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.creds");
    let text = std::fs::read_to_string(creds).unwrap();
    let seed = text.lines().find(|line| line.starts_with("SU")).unwrap();
    std::fs::write(&bad, text.replace(seed, SANDBOX_SEED)).unwrap();
    let refused = open(&with(&bad.to_string_lossy()), None)
        .err()
        .map(|e| e.to_string());
    assert!(
        refused
            .as_deref()
            .is_some_and(|why| why.contains("refused")),
        "{refused:?}"
    );
}

#[test]
#[ignore = "needs a NATS server with JetStream: KAGI_TEST_NATS"]
fn a_stopped_upload_says_so_and_leaves_no_chunks() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let store = unique("kagistop");
    let session = session("kagi.none");
    make_store(&session, &store);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big");
    std::fs::write(&file, vec![1_u8; 8 << 20]).unwrap();
    let cancel = AtomicBool::new(false);
    let stopped = session.files().unwrap().upload(
        &store,
        &[kagi_core::Upload {
            from: file,
            key: "big".into(),
        }],
        &mut |moved| {
            if moved.bytes > 0 {
                cancel.store(true, Ordering::SeqCst);
            }
        },
        &cancel,
    );
    assert!(matches!(stopped, Err(Error::Cancelled)), "{stopped:?}");
    let left = session
        .with_js(|js| js.stream(&format!("OBJ_{store}")))
        .unwrap();
    assert_eq!(left.messages, 0, "its chunks were purged");
    session
        .with_js(|js| {
            js.api(
                &format!("STREAM.DELETE.OBJ_{store}"),
                &serde_json::Value::Null,
            )
        })
        .unwrap();
}

#[test]
#[ignore = "needs the sandbox's TLS server: KAGI_TEST_NATS_TLS"]
fn over_tls_reads_and_writes_go_both_ways_at_once() {
    let url = std::env::var("KAGI_TEST_NATS_TLS").expect("KAGI_TEST_NATS_TLS names the server");
    let ca = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/sandbox/mqtt-tls/ca.crt"
    );
    let base = profile(&url, "kagi.tls.>");
    let mut tls = base.tls.clone();
    tls.mode = kagi_core::TlsMode::VerifyFull;
    tls.ca_file = Some(ca.into());
    let plain = ConnectionProfile {
        tls: kagi_core::TlsOptions::default(),
        ..base.clone()
    };
    assert!(open(&plain, None).is_err(), "it takes TLS only");
    let mut session = open(&ConnectionProfile { tls, ..base }, None).expect("connects over TLS");
    run(&mut session, "PUB kagi.tls.a hello").unwrap();
    let messages = request(&Place::Messages, "Subjects", 10);
    eventually(|| session.count(&messages).unwrap() == 1);
    let store = unique("kagitls");
    make_store(&session, &store);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big");
    let bytes: Vec<u8> = (0..3_000_000_u32).map(|n| (n % 253) as u8).collect();
    std::fs::write(&file, &bytes).unwrap();
    let files = session.files().unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    files
        .upload(
            &store,
            &[kagi_core::Upload {
                from: file,
                key: "big".into(),
            }],
            &mut |_| {},
            &cancel,
        )
        .unwrap();
    let back = dir.path().join("back");
    files
        .download(
            &store,
            &[kagi_core::Download {
                path: "big".into(),
                to: back.clone(),
                replace: false,
            }],
            &mut |_| {},
            &cancel,
            &|_| true,
        )
        .unwrap();
    assert_eq!(std::fs::read(back).unwrap(), bytes, "3 MB both ways intact");
    session
        .with_js(|js| {
            js.api(
                &format!("STREAM.DELETE.OBJ_{store}"),
                &serde_json::Value::Null,
            )
        })
        .unwrap();
}
