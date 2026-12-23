//! Tests against a RabbitMQ server's management API (`KAGI_TEST_RABBITMQ`).

use kagi_core::{
    BrowseRequest, CompareOp, ConnectionId, ConnectionProfile, Driver as _, Error, Filter,
    QueryRequest, ResultSet, Session, UrlDraft, Value,
};
use serde_json::json;

use super::{RabbitmqDriver, api::name, tables::Place};

fn profile(vhost: Option<&str>) -> (ConnectionProfile, Option<String>) {
    let url = std::env::var("KAGI_TEST_RABBITMQ").expect("KAGI_TEST_RABBITMQ names the server");
    let url = UrlDraft::parse(&url).expect("a rabbitmq:// URL");
    let profile = ConnectionProfile {
        database: vhost.map(str::to_owned),
        ..url
            .draft
            .build(ConnectionId("rabbitmq".into()))
            .expect("complete")
    };
    (profile, url.password)
}

fn session(vhost: Option<&str>) -> Box<dyn Session> {
    let (profile, password) = profile(vhost);
    RabbitmqDriver
        .connect(&profile, password.as_deref())
        .expect("connects")
}

fn run(session: &mut dyn Session, text: &str) -> kagi_core::Result<ResultSet> {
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

struct Queue(String);

impl Queue {
    fn new(prefix: &str) -> Self {
        let queue = format!(
            "kagi-test-{prefix}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let (profile, password) = profile(None);
        let api = super::api::Api::new(&profile, password.as_deref()).unwrap();
        api.put(
            &format!("/queues/%2F/{}", name(&queue)),
            &json!({"durable": false}),
        )
        .unwrap();
        Self(queue)
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        let (profile, password) = profile(None);
        if let Ok(api) = super::api::Api::new(&profile, password.as_deref()) {
            let _ = api.delete(&format!("/queues/%2F/{}", name(&self.0)));
        }
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::Text(text) => text,
        other => panic!("{other:?} isn't text"),
    }
}

#[test]
#[ignore = "needs a RabbitMQ server: see the module docs"]
fn the_catalog_lists_queues_and_exchanges_by_kind() {
    let queue = Queue::new("catalog");
    let mut session = session(None);
    let catalog = session.catalog().unwrap();
    let names: Vec<&str> = catalog.namespaces.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["Overview", "Queues", "Exchanges"]);
    let queues = &catalog.namespaces[1];
    assert!(queues.tables.iter().any(|t| t.name == queue.0));
    assert!(
        catalog.namespaces[2]
            .tables
            .iter()
            .any(|t| t.name == "amq.default")
    );
    assert!(session.server_version().unwrap().starts_with("RabbitMQ "));
    let databases = session
        .databases()
        .unwrap()
        .expect("no virtual host was named");
    assert_eq!(databases.current, "/");
    assert!(databases.names.contains(&"/".to_owned()));
}

#[test]
#[ignore = "needs a RabbitMQ server: see the module docs"]
fn a_peek_shows_messages_and_puts_them_back() {
    let queue = Queue::new("peek");
    let mut session = session(None);
    for n in 1..=3 {
        let routed = run(
            &mut *session,
            &format!(r#"PUBLISH "" {} "{{\"n\":{n}}}""#, queue.0),
        )
        .unwrap();
        assert_eq!(text(&routed.rows[0][3]), "routed");
    }
    let place = Place::Queue(queue.0.clone());
    let page = session.browse(&request(&place, "Queues", 2)).unwrap();
    assert_eq!(page.rows.len(), 2);
    assert!(page.truncated, "a third waits");
    assert_eq!(text(&page.rows[0][1]), "amq.default");
    assert_eq!(text(&page.rows[0][2]), queue.0);
    assert_eq!(text(&page.rows[0][6]), r#"{"n":1}"#);
    assert_eq!(
        session.count(&request(&place, "Queues", 2)).unwrap(),
        3,
        "none taken"
    );
    // Taken and put back, so the next peek sees them redelivered.
    let again = session.browse(&request(&place, "Queues", 10)).unwrap();
    assert_eq!(again.rows.len(), 3);
    assert_eq!(again.rows[0][3], Value::Bool(true));
    let filtered = BrowseRequest {
        filters: vec![vec![(
            "payload".into(),
            Filter::Contains(r#""n":2"#.into()),
        )]],
        ..request(&place, "Queues", 10)
    };
    assert_eq!(session.browse(&filtered).unwrap().rows.len(), 1);
    assert_eq!(session.count(&filtered).unwrap(), 1);
    session.browse(&request(&place, "Queues", 1)).unwrap();
    assert_eq!(session.count(&filtered).unwrap(), 1);
    assert!(run(&mut *session, &format!("PEEK {} 101", queue.0)).is_err());
}

#[test]
#[ignore = "needs a RabbitMQ server: see the module docs"]
fn bytes_go_and_come_back_as_they_were() {
    let queue = Queue::new("bytes");
    let mut session = session(None);
    run(
        &mut *session,
        &format!(r#"PUBLISH amq.default {} "\x00\xff""#, queue.0),
    )
    .unwrap();
    let peeked = run(&mut *session, &format!("PEEK {} 1", queue.0)).unwrap();
    assert_eq!(peeked.rows[0][6], Value::Bytes(vec![0, 0xff]));
}

#[test]
#[ignore = "needs a RabbitMQ server: see the module docs"]
fn purge_empties_a_queue_and_read_only_refuses_writes() {
    let queue = Queue::new("purge");
    let mut session = session(None);
    run(&mut *session, &format!("PUBLISH \"\" {} one", queue.0)).unwrap();
    session.set_read_only(true).unwrap();
    assert!(matches!(
        run(&mut *session, &format!("PURGE {}", queue.0)),
        Err(Error::Query(_))
    ));
    assert!(matches!(
        run(&mut *session, &format!("PUBLISH \"\" {} two", queue.0)),
        Err(Error::Query(_))
    ));
    assert_eq!(
        run(&mut *session, &format!("PEEK {}", queue.0))
            .unwrap()
            .rows
            .len(),
        1,
        "a peek reads"
    );
    session.set_read_only(false).unwrap();
    let purged = run(&mut *session, &format!("PURGE {}", queue.0)).unwrap();
    assert_eq!(text(&purged.rows[0][1]), "purged");
    let place = Place::Queue(queue.0.clone());
    let left = session.browse(&request(&place, "Queues", 10)).unwrap();
    assert_eq!(left.rows.len(), 0);
    assert_eq!(session.count(&request(&place, "Queues", 10)).unwrap(), 0);
}

#[test]
#[ignore = "needs a RabbitMQ server: see the module docs"]
fn lists_and_bindings_read_whole() {
    let queue = Queue::new("lists");
    let mut session = session(None);
    let queues = session
        .browse(&request(&Place::Queues, "Overview", 1000))
        .unwrap();
    assert!(queues.rows.iter().any(|row| text(&row[0]) == queue.0));
    let mine = BrowseRequest {
        filters: vec![vec![(
            "name".into(),
            Filter::Compare(CompareOp::Eq, queue.0.clone()),
        )]],
        ..request(&Place::Queues, "Overview", 10)
    };
    assert_eq!(session.count(&mine).unwrap(), 1);
    // The default exchange binds every queue by its name.
    let default = Place::Exchange("amq.default".into());
    let bindings = session
        .browse(&request(&default, "Exchanges", 1000))
        .unwrap();
    assert!(bindings.rows.iter().any(|row| text(&row[3]) == queue.0));
    let overview = run(&mut *session, "OVERVIEW").unwrap();
    assert!(overview.rows.iter().any(|row| text(&row[0]) == "version"));
    let bound = run(&mut *session, "EXCHANGES\nBINDINGS amq.default").unwrap();
    assert_ne!(bound.rows.len(), 0, "the last command's rows");
}

#[test]
#[ignore = "needs a RabbitMQ server: see the module docs"]
fn a_named_virtual_host_is_the_only_one_and_a_missing_one_refuses() {
    let mut on_staging = session(Some("staging"));
    assert_eq!(on_staging.databases().unwrap(), None);
    on_staging.catalog().unwrap();
    let (missing, password) = profile(Some("kagi-no-such-vhost"));
    assert!(
        RabbitmqDriver
            .connect(&missing, password.as_deref())
            .is_err()
    );
    let (wrong, _) = profile(None);
    assert!(matches!(
        RabbitmqDriver.connect(&wrong, Some("wrong")),
        Err(Error::Connection(_))
    ));
}

#[test]
#[ignore = "needs the sandbox's RabbitMQ over TLS: KAGI_TEST_RABBITMQ_TLS (a rabbitmqs:// URL) and \
            KAGI_TEST_TLS_CA (target/sandbox/mqtt-tls/ca.crt)"]
fn tls_checks_the_certificate_and_verify_ca_the_chain_alone() {
    use kagi_core::{TlsMode, TlsOptions};

    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let url = UrlDraft::parse(&var("KAGI_TEST_RABBITMQ_TLS")).expect("a rabbitmqs:// URL");
    let password = url.password.clone();
    let base = url
        .draft
        .build(ConnectionId("tls".into()))
        .expect("complete");
    let with = |mode: TlsMode, ca: bool| ConnectionProfile {
        tls: TlsOptions {
            mode,
            ca_file: ca.then(|| var("KAGI_TEST_TLS_CA")),
            ..TlsOptions::default()
        },
        ..base.clone()
    };
    let connects =
        |profile: &ConnectionProfile| RabbitmqDriver.connect(profile, password.as_deref());
    assert!(
        connects(&with(TlsMode::VerifyFull, true)).is_ok(),
        "its CA, its name"
    );
    assert!(
        connects(&with(TlsMode::VerifyFull, false)).is_err(),
        "an unknown CA"
    );
    assert!(
        connects(&with(TlsMode::Require, false)).is_ok(),
        "require checks nothing"
    );
    let elsewhere = |mode| ConnectionProfile {
        host: "rabbit.unnamed.example".into(),
        via: Some(
            format!("127.0.0.1:{}", base.port.unwrap_or(15671))
                .parse()
                .unwrap(),
        ),
        ..with(mode, true)
    };
    assert!(
        connects(&elsewhere(TlsMode::VerifyFull)).is_err(),
        "the name is checked"
    );
    assert!(
        connects(&elsewhere(TlsMode::VerifyCa)).is_ok(),
        "the chain alone"
    );
}
