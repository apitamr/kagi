//! Tests against a Kafka broker (`KAGI_TEST_KAFKA`, a `kafka://` URL; see the module docs).

use kagi_core::{
    BrowseRequest, CompareOp, ConnectionId, ConnectionProfile, Driver as _, Error, Filter,
    QueryRequest, ResultSet, Session, UrlDraft, Value,
};

use super::{KafkaDriver, tables::Place};

fn profile(prefix: Option<&str>) -> ConnectionProfile {
    let url = std::env::var("KAGI_TEST_KAFKA").expect("KAGI_TEST_KAFKA names the broker");
    let url = UrlDraft::parse(&url).expect("a kafka:// URL");
    ConnectionProfile {
        database: prefix.map(str::to_owned),
        ..url
            .draft
            .build(ConnectionId("kafka".into()))
            .expect("complete")
    }
}

fn session() -> Box<dyn Session> {
    KafkaDriver.connect(&profile(None), None).expect("connects")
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

fn unique(prefix: &str) -> String {
    format!(
        "kagi-test-{prefix}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}

fn text(value: &Value) -> &str {
    match value {
        Value::Text(text) => text,
        other => panic!("{other:?} isn't text"),
    }
}

#[test]
#[ignore = "needs a Kafka broker: see the module docs"]
fn produced_messages_browse_newest_first_and_consume_in_order() {
    let topic = unique("browse");
    let mut session = session();
    for n in 1..=5 {
        let produced = run(
            &mut *session,
            &format!(r#"PRODUCE {topic} KEY k{n} "{{\"n\":{n}}}""#),
        )
        .unwrap();
        assert_eq!(text(&produced.rows[0][0]), topic);
    }
    session.catalog().unwrap();
    let place = Place::Topic(topic.clone());
    let page = session.browse(&request(&place, "Topics", 3)).unwrap();
    assert_eq!(page.rows.len(), 3);
    assert!(page.truncated);
    assert_eq!(text(&page.rows[0][4]), r#"{"n":5}"#, "newest first");
    assert_eq!(text(&page.rows[0][3]), "k5");
    assert_eq!(session.count(&request(&place, "Topics", 3)).unwrap(), 5);
    let filtered = BrowseRequest {
        filters: vec![vec![(
            "key".into(),
            Filter::Compare(CompareOp::Eq, "k2".into()),
        )]],
        ..request(&place, "Topics", 10)
    };
    assert_eq!(session.browse(&filtered).unwrap().rows.len(), 1);
    assert_eq!(session.count(&filtered).unwrap(), 1);
    let consumed = run(
        &mut *session,
        &format!("CONSUME {topic} FROM earliest LIMIT 2"),
    )
    .unwrap();
    assert_eq!(consumed.rows.len(), 2);
    assert!(consumed.truncated);
    assert_eq!(text(&consumed.rows[0][4]), r#"{"n":1}"#, "oldest first");
}

#[test]
#[ignore = "needs a Kafka broker: see the module docs"]
fn a_key_lands_on_one_partition_and_bytes_come_back_as_they_went() {
    let topic = unique("keys");
    let mut session = session();
    run(&mut *session, &format!("PRODUCE {topic} KEY same one")).unwrap();
    let first = run(&mut *session, &format!("PRODUCE {topic} KEY same two")).unwrap();
    let second = run(
        &mut *session,
        &format!(r#"PRODUCE {topic} KEY same "\x00\xff""#),
    )
    .unwrap();
    assert_eq!(
        first.rows[0][1], second.rows[0][1],
        "one key, one partition"
    );
    let consumed = run(&mut *session, &format!("CONSUME {topic} FROM earliest")).unwrap();
    assert_eq!(consumed.rows.len(), 3);
    assert_eq!(consumed.rows[2][4], Value::Bytes(vec![0, 0xff]));
}

#[test]
#[ignore = "needs a Kafka broker: see the module docs"]
fn the_catalog_lists_topics_groups_and_brokers() {
    let topic = unique("catalog");
    let mut session = session();
    run(&mut *session, &format!("PRODUCE {topic} hello")).unwrap();
    let catalog = session.catalog().unwrap();
    let names: Vec<&str> = catalog.namespaces.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["Overview", "Topics", "Consumer groups"]);
    assert!(catalog.namespaces[1].tables.iter().any(|t| t.name == topic));
    assert!(
        catalog.namespaces[1]
            .tables
            .iter()
            .all(|t| !t.name.starts_with("__")),
        "the cluster's own topics are left out"
    );
    let brokers = session
        .browse(&request(&Place::Brokers, "Overview", 10))
        .unwrap();
    assert_ne!(brokers.rows.len(), 0);
    assert!(session.server_version().unwrap().contains("broker"));
    let mut narrowed = KafkaDriver
        .connect(&profile(Some("kagi-test-catalog")), None)
        .unwrap();
    let catalog = narrowed.catalog().unwrap();
    assert!(
        catalog.namespaces[1]
            .tables
            .iter()
            .all(|t| t.name.starts_with("kagi-test-catalog"))
    );
}

#[test]
#[ignore = "needs a Kafka broker: see the module docs"]
fn read_only_refuses_producing_and_mistakes_are_said() {
    let mut session = session();
    session.set_read_only(true).unwrap();
    assert!(matches!(
        run(&mut *session, &format!("PRODUCE {} x", unique("ro"))),
        Err(Error::Query(_))
    ));
    session.set_read_only(false).unwrap();
    assert!(run(&mut *session, "CONSUME kagi-no-such-topic").is_err());
    assert!(run(&mut *session, "TOPICS\nBROKERS").is_ok());
}

#[test]
#[ignore = "needs the sandbox's redpanda-sasl: KAGI_TEST_KAFKA_SASL, a kafka://user:password@ URL"]
fn a_scram_user_signs_in_and_a_wrong_password_is_refused() {
    let url = std::env::var("KAGI_TEST_KAFKA_SASL").expect("KAGI_TEST_KAFKA_SASL names the broker");
    let url = UrlDraft::parse(&url).expect("a kafka:// URL");
    let profile = url
        .draft
        .build(ConnectionId("sasl".into()))
        .expect("complete");
    /*
     * The sandbox's user has SCRAM-SHA-256's credentials: SHA-512's are
     * tried first, refused, then SHA-256's.
     */
    let mut session = KafkaDriver
        .connect(&profile, url.password.as_deref())
        .expect("signs in");
    let topic = unique("sasl");
    run(&mut *session, &format!("PRODUCE {topic} signed-in")).unwrap();
    let consumed = run(&mut *session, &format!("CONSUME {topic} FROM earliest")).unwrap();
    assert_eq!(text(&consumed.rows[0][4]), "signed-in");
    assert!(matches!(
        KafkaDriver.connect(&profile, Some("wrong")),
        Err(Error::Connection(_))
    ));
}

#[test]
#[ignore = "needs the sandbox's Redpanda, its billing group fed by redpanda-feed"]
fn a_groups_lag_is_its_partitions_end_less_where_it_is() {
    let mut session = session();
    let lag = run(&mut *session, "LAG billing").unwrap();
    assert!(!lag.rows.is_empty(), "billing committed some orders");
    for row in &lag.rows {
        let (Value::Int(at), Value::Int(end), Value::Int(behind)) = (&row[2], &row[3], &row[4])
        else {
            panic!("{row:?}");
        };
        assert_eq!(*behind, end - at);
    }
    let groups = run(&mut *session, "GROUPS").unwrap();
    assert!(groups.rows.iter().any(|row| text(&row[0]) == "billing"));
}

fn register(base: &str, subject: &str, kind: &str, schema: &str) -> u32 {
    let body = serde_json::json!({ "schema": schema, "schemaType": kind }).to_string();
    let answer = ureq::post(format!("{base}/subjects/{subject}/versions"))
        .header("Content-Type", "application/vnd.schemaregistry.v1+json")
        .send(body)
        .expect("registers")
        .body_mut()
        .read_to_string()
        .unwrap();
    let id = serde_json::from_str::<serde_json::Value>(&answer).unwrap()["id"].as_u64();
    u32::try_from(id.expect("an id")).unwrap()
}

#[test]
#[ignore = "needs the sandbox's Redpanda and its Schema Registry: KAGI_TEST_KAFKA and KAGI_TEST_KAFKA_REGISTRY"]
fn the_registry_decodes_avro_and_protobuf_payloads() {
    let base =
        std::env::var("KAGI_TEST_KAFKA_REGISTRY").expect("KAGI_TEST_KAFKA_REGISTRY names it");
    let topic = unique("registry");
    let avro = register(
        &base,
        &format!("{topic}-value"),
        "AVRO",
        r#"{"type":"record","name":"Order","fields":[{"name":"id","type":"string"}]}"#,
    );
    let proto = register(
        &base,
        &format!("{topic}-proto"),
        "PROTOBUF",
        "syntax = \"proto3\";\nmessage Reading { int32 celsius = 1; }",
    );
    let framed = |id: u32, body: &[u8]| {
        let mut payload = vec![0];
        payload.extend_from_slice(&id.to_be_bytes());
        payload.extend_from_slice(body);
        payload
    };
    let profile = ConnectionProfile {
        kafka: Some(kagi_core::KafkaOptions {
            schema_registry: Some(base.clone()),
            ..kagi_core::KafkaOptions::default()
        }),
        ..profile(None)
    };
    let mut session = KafkaDriver.connect(&profile, None).expect("connects");
    // "ord_1" in Avro (length 5, zigzag 10); celsius = 21 after a lone 0 index.
    let mut avro_body = vec![10];
    avro_body.extend_from_slice(b"ord_1");
    for payload in [
        framed(avro, &avro_body),
        framed(proto, &[0, 0x08, 21]),
        b"plain".to_vec(),
        framed(999_999, b"?"),
    ] {
        run(
            &mut *session,
            &kagi_core::produce_command(&topic, None, &payload),
        )
        .unwrap();
    }
    let consumed = run(&mut *session, &format!("CONSUME {topic} FROM earliest")).unwrap();
    let decoded: Vec<&Value> = consumed.rows.iter().map(|row| &row[5]).collect();
    assert_eq!(decoded[0], &Value::Text(r#"{"id":"ord_1"}"#.into()));
    assert_eq!(decoded[1], &Value::Text(r#"{"celsius":21}"#.into()));
    assert_eq!(decoded[2], &Value::Null, "not in the registry's framing");
    assert!(
        text(decoded[3]).contains("undecoded"),
        "a schema the registry hasn't"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "needs a broker and SSH: set KAGI_TEST_KAFKA_SSH (user@host:port), KAGI_TEST_KAFKA_SSH_KEY and KAGI_TEST_KAFKA_BEHIND (the broker's URL as the SSH server sees it)"]
fn every_broker_is_reached_through_an_ssh_tunnel() {
    use std::os::unix::fs::PermissionsExt;

    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let server = var("KAGI_TEST_KAFKA_SSH");
    let (user, address) = server.split_once('@').expect("user@host:port");
    let (host, port) = address.rsplit_once(':').expect("host:port");
    let behind = UrlDraft::parse(&var("KAGI_TEST_KAFKA_BEHIND")).expect("a URL");
    let mut profile = behind
        .draft
        .build(ConnectionId("tunnel".into()))
        .expect("a complete URL");
    profile.ssh = Some(kagi_core::SshTunnel {
        host: host.into(),
        port: Some(port.parse().expect("a port")),
        user: Some(user.into()),
        key_file: Some(var("KAGI_TEST_KAFKA_SSH_KEY")),
        jump: None,
    });
    // The system's ssh, kept off the user's config and known hosts.
    let dir = tempfile::tempdir().unwrap();
    let ssh = dir.path().join("ssh");
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &ssh,
        format!(
            "#!/bin/sh\nexec ssh -F /dev/null -o UserKnownHostsFile='{}' -o StrictHostKeyChecking=accept-new -o LogLevel=ERROR \"$@\"\n",
            known.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();

    // The broker names itself by the name only the SSH server resolves.
    let mut session =
        crate::connect_with(&ssh.to_string_lossy(), &profile, None, None, || {}).unwrap();
    let topic = unique("tunnel");
    run(&mut *session, &format!("PRODUCE {topic} through")).unwrap();
    let consumed = run(&mut *session, &format!("CONSUME {topic} FROM earliest")).unwrap();
    assert_eq!(text(&consumed.rows[0][4]), "through");
}

#[test]
fn a_password_goes_to_a_registry_over_https_only() {
    let url = UrlDraft::parse("kafka://ana:pw@127.0.0.1:1").unwrap();
    let profile = ConnectionProfile {
        kafka: Some(kagi_core::KafkaOptions {
            schema_registry: Some("http://registry.example:8081".into()),
            ..kagi_core::KafkaOptions::default()
        }),
        ..url.draft.build(ConnectionId("plain".into())).unwrap()
    };
    assert!(matches!(
        KafkaDriver.connect(&profile, Some("pw")),
        Err(Error::Connection(m)) if m.contains("https://")
    ));
}

#[test]
fn a_registry_key_of_its_own_signs_in_over_https_only() {
    let url = UrlDraft::parse("kafka://127.0.0.1:1").unwrap();
    let keyed = |registry: &str| ConnectionProfile {
        kafka: Some(kagi_core::KafkaOptions {
            schema_registry: Some(registry.into()),
            registry_user: Some("SRKEY".into()),
            registry_secret: None,
        }),
        ..url
            .draft
            .clone()
            .build(ConnectionId("keyed".into()))
            .unwrap()
    };
    assert!(matches!(
        KafkaDriver.connect_secrets(&keyed("http://registry.example"), None, Some("s")),
        Err(Error::Connection(m)) if m.contains("https://")
    ));
    assert!(matches!(
        KafkaDriver.connect_secrets(&keyed("https://registry.example"), None, Some("s")),
        Err(Error::Connection(m)) if !m.contains("https://")
    ));
}

#[test]
#[ignore = "needs the sandbox's Redpanda over TLS: KAGI_TEST_KAFKA_TLS (a kafkas:// URL) and \
            KAGI_TEST_TLS_CA (target/sandbox/mqtt-tls/ca.crt)"]
fn a_tls_listener_reads_and_writes_and_an_unknown_ca_is_refused() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let url = UrlDraft::parse(&var("KAGI_TEST_KAFKA_TLS")).expect("a kafkas:// URL");
    let base = url
        .draft
        .build(ConnectionId("tls".into()))
        .expect("complete");
    let with_ca = ConnectionProfile {
        tls: kagi_core::TlsOptions {
            ca_file: Some(var("KAGI_TEST_TLS_CA")),
            ..base.tls.clone()
        },
        ..base.clone()
    };
    let mut session = KafkaDriver
        .connect(&with_ca, None)
        .expect("connects over TLS");
    let topic = unique("tls");
    run(&mut *session, &format!("PRODUCE {topic} sealed")).unwrap();
    let consumed = run(&mut *session, &format!("CONSUME {topic} FROM earliest")).unwrap();
    assert_eq!(text(&consumed.rows[0][4]), "sealed");
    assert!(KafkaDriver.connect(&base, None).is_err(), "an unknown CA");
}
