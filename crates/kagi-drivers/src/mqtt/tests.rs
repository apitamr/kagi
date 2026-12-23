use std::time::{Duration, Instant};

use kagi_core::{
    BrowseRequest, ConnectionId, ConnectionProfile, Driver as _, Error, Filter, MqttOptions,
    MqttVersion, QueryRequest, Session, UrlDraft, Value,
};

use super::{Granted, MqttDriver, Table, subscribe_to};

mod brokers;

use self::brokers::{flapping_broker, old_broker, refusing_broker, scram_broker};

#[test]
fn a_subscription_partly_refused_says_which() {
    let granted = Granted::of(
        vec!["a/#".into(), "secret/#".into(), "b".into()],
        &[1, 0x87],
    );
    assert_eq!(granted.subscribed, [("a/#".to_owned(), 1)]);
    assert_eq!(
        granted.refused,
        ["secret/#: not authorized", "b: not granted"]
    );
    assert_eq!(
        granted.rows[1][2],
        Value::Text("refused: not authorized".into())
    );
}

#[test]
fn subscribe_to_reads_the_database_field() {
    assert_eq!(subscribe_to(None), ["#"]);
    assert_eq!(subscribe_to(Some("  ")), ["#"]);
    assert_eq!(
        subscribe_to(Some("a/#\n b/+/c \n\n$SYS/#")),
        ["a/#", "b/+/c", "$SYS/#"]
    );
    assert_eq!(
        subscribe_to(Some("sensors/a,b/#")),
        ["sensors/a,b/#"],
        "a comma is part of a topic"
    );
}

#[test]
fn client_ids_differ_and_fit_every_broker() {
    let (a, b) = (super::client_id(), super::client_id());
    assert_ne!(a, b);
    // 3.1.1 brokers need only take 23 characters of [0-9a-zA-Z].
    assert!(a.len() <= 23 && a.starts_with("kagi-"), "{a}");
}

#[test]
fn a_kept_session_without_a_client_id_keeps_one_of_the_profiles() {
    let id = super::kept_client_id("profile-1");
    assert_eq!(id, super::kept_client_id("profile-1"));
    assert_ne!(id, super::kept_client_id("profile-2"));
    assert!(id.len() <= 23 && id.starts_with("kagi-"), "{id}");
}

#[test]
fn a_field_too_long_for_mqtt_is_refused_not_cut() {
    let profile = profile("mqtt://127.0.0.1:1", "");
    let long = "p".repeat(kagi_core::MQTT_FIELD_MAX + 1);
    assert!(matches!(
        MqttDriver.connect(&profile, Some(&long)),
        Err(Error::Connection(m)) if m.starts_with("The password")
    ));
}

#[test]
fn an_unreachable_broker_is_a_connection_error() {
    let profile = profile("mqtt://127.0.0.1:1", "");
    assert!(matches!(
        MqttDriver.connect(&profile, None),
        Err(Error::Connection(_))
    ));
}

fn profile(url: &str, subscribe: &str) -> ConnectionProfile {
    let draft = UrlDraft::parse(url).expect("an mqtt:// URL");
    ConnectionProfile {
        database: Some(subscribe.into()),
        ..draft
            .draft
            .build(ConnectionId("mqtt".into()))
            .expect("complete")
    }
}

fn session(subscribe: &str) -> Box<dyn Session> {
    with(subscribe, MqttOptions::default())
}

fn with(subscribe: &str, options: MqttOptions) -> Box<dyn Session> {
    let url = std::env::var("KAGI_TEST_MQTT").expect("KAGI_TEST_MQTT names the broker");
    let profile = ConnectionProfile {
        mqtt: Some(options),
        ..profile(&url, subscribe)
    };
    MqttDriver.connect(&profile, None).expect("connects")
}

fn run(session: &mut dyn Session, text: &str) -> kagi_core::Result<kagi_core::ResultSet> {
    session.execute(&QueryRequest {
        text: text.into(),
        row_limit: None,
    })
}

fn page(
    session: &mut dyn Session,
    table: Table,
    filters: Vec<(String, Filter)>,
) -> Vec<Vec<Value>> {
    let request = BrowseRequest {
        namespace: None,
        table: table.def(),
        sort: Vec::new(),
        filters: if filters.is_empty() {
            Vec::new()
        } else {
            vec![filters]
        },
        offset: 0,
        limit: 100,
    };
    session.browse(&request).expect("browses").rows
}

fn arrived(session: &mut dyn Session, topic: &str, want: usize) -> Vec<Vec<Value>> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let rows = page(
            session,
            Table::Messages,
            vec![(
                "topic".into(),
                Filter::Compare(kagi_core::CompareOp::Eq, topic.into()),
            )],
        );
        if rows.len() >= want || Instant::now() > deadline {
            return rows;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "needs a broker: see the module docs"]
fn published_messages_arrive_at_every_qos() {
    let topic = format!("kagi-test/{}", super::client_id());
    let mut reader = session(&format!("{topic}/#"));
    let mut writer = session("kagi-test/none");
    for qos in 0..3 {
        let done = run(
            writer.as_mut(),
            &format!("PUBLISH {topic}/q{qos} '{{\"qos\": {qos}}}' QOS {qos}"),
        )
        .unwrap();
        assert_eq!(done.rows[0][1], Value::Int(qos));
    }
    for qos in 0..3 {
        let rows = arrived(reader.as_mut(), &format!("{topic}/q{qos}"), 1);
        assert_eq!(rows.len(), 1, "QoS {qos}");
        assert_eq!(rows[0][5], Value::Text(format!("{{\"qos\": {qos}}}")));
    }
    let topics = page(reader.as_mut(), Table::Topics, Vec::new());
    assert_eq!(topics.len(), 3);
}

#[test]
#[ignore = "needs a broker: see the module docs"]
fn retained_messages_come_on_subscribing_and_clear() {
    let topic = format!("kagi-test/{}/state", super::client_id());
    let mut writer = session("kagi-test/none");
    run(writer.as_mut(), &format!("PUBLISH {topic} on RETAIN QOS 1")).unwrap();
    let mut late = session("kagi-test/none");
    run(late.as_mut(), &format!("SUBSCRIBE {topic} QOS 1")).unwrap();
    let rows = arrived(late.as_mut(), &topic, 1);
    assert_eq!(rows[0][4], Value::Bool(true), "sent as retained");
    let cleared = run(writer.as_mut(), &format!("PUBLISH {topic} '' RETAIN QOS 1")).unwrap();
    assert_eq!(
        cleared.rows[0][3],
        Value::Text("retained message cleared".into())
    );
    let subscribed = run(late.as_mut(), "SUBSCRIPTIONS").unwrap();
    assert!(
        subscribed
            .rows
            .iter()
            .any(|row| row[0] == Value::Text(topic.clone()))
    );
    run(late.as_mut(), &format!("UNSUBSCRIBE {topic}")).unwrap();
    assert_eq!(run(late.as_mut(), "CLEAR").unwrap().rows_affected, Some(2));
}

#[test]
#[ignore = "needs a broker: see the module docs"]
fn read_only_refuses_publishing() {
    let mut session = session("kagi-test/none");
    session.set_read_only(true).unwrap();
    assert!(matches!(
        run(session.as_mut(), "PUBLISH kagi-test/x y"),
        Err(Error::Query(m)) if m.contains("read-only")
    ));
    assert!(run(session.as_mut(), "SUBSCRIBE kagi-test/x").is_ok());
}

#[test]
#[ignore = "needs a broker: see the module docs"]
fn three_one_one_works_when_pinned() {
    let mut session = with(
        "kagi-test/none",
        MqttOptions {
            version: MqttVersion::V311,
            ..MqttOptions::default()
        },
    );
    assert_eq!(
        session.server_version().unwrap().split(" as ").next(),
        Some("MQTT 3.1.1")
    );
    let topic = format!("kagi-test/{}/v3", super::client_id());
    run(session.as_mut(), &format!("SUBSCRIBE {topic} QOS 2")).unwrap();
    run(session.as_mut(), &format!("PUBLISH {topic} hi QOS 2")).unwrap();
    assert_eq!(arrived(session.as_mut(), &topic, 1).len(), 1);
}

#[test]
#[ignore = "needs a broker: see the module docs"]
fn a_dropped_connection_comes_back_subscribed() {
    let id = super::client_id();
    let topic = format!("kagi-test/{id}/back");
    // 3.1.1 just closes the first connection of an id taken over, as a network drop does.
    let as_311 = |id: &str| MqttOptions {
        client_id: Some(id.to_owned()),
        version: MqttVersion::V311,
        ..MqttOptions::default()
    };
    let mut reader = with(&topic, as_311(&id));
    let intruder = with("kagi-test/none", as_311(&id));
    drop(intruder);
    let mut writer = session("kagi-test/none");
    let deadline = Instant::now() + Duration::from_secs(8);
    while arrived(reader.as_mut(), &topic, 1).is_empty() && Instant::now() < deadline {
        let _ = run(writer.as_mut(), &format!("PUBLISH {topic} again"));
    }
    assert!(
        !arrived(reader.as_mut(), &topic, 1).is_empty(),
        "back and subscribed"
    );
}

#[test]
#[ignore = "needs a broker: see the module docs"]
fn a_kept_session_gets_what_it_missed() {
    let id = super::client_id();
    let topic = format!("kagi-test/{id}/kept");
    let kept = MqttOptions {
        client_id: Some(id),
        keep_session: true,
        ..MqttOptions::default()
    };
    let mut first = with("kagi-test/none", kept.clone());
    run(first.as_mut(), &format!("SUBSCRIBE {topic} QOS 1")).unwrap();
    drop(first);
    let mut writer = session("kagi-test/none");
    run(writer.as_mut(), &format!("PUBLISH {topic} missed QOS 1")).unwrap();
    let mut again = with("kagi-test/none", kept);
    let rows = arrived(again.as_mut(), &topic, 1);
    assert_eq!(rows.len(), 1, "queued while away");
    assert_eq!(rows[0][5], Value::Text("missed".into()));
}

fn secure_host() -> String {
    std::env::var("KAGI_TEST_MQTT_SECURE").expect("KAGI_TEST_MQTT_SECURE names the broker's host")
}

#[test]
#[ignore = "needs the sandbox broker: KAGI_TEST_MQTT_SECURE=127.0.0.1"]
fn a_user_logs_in_with_its_password() {
    let url = format!("mqtt://kagi@{}:51884", secure_host());
    let wrong = MqttDriver.connect(&profile(&url, "kagi-test/none"), Some("wrong"));
    assert!(
        matches!(&wrong, Err(Error::Connection(m)) if m.contains("password") || m.contains("allowed")),
        "{:?}",
        wrong.err()
    );
    let mut session = MqttDriver
        .connect(&profile(&url, "kagi-test/none"), Some("Kagi_sandbox_2026"))
        .expect("logs in");
    let topic = format!("kagi-test/{}/user", super::client_id());
    run(session.as_mut(), &format!("SUBSCRIBE {topic} QOS 1")).unwrap();
    run(session.as_mut(), &format!("PUBLISH {topic} mine QOS 1")).unwrap();
    assert_eq!(arrived(session.as_mut(), &topic, 1).len(), 1);
}

#[test]
#[ignore = "needs the sandbox broker: KAGI_TEST_MQTT_SECURE=127.0.0.1"]
fn tls_checks_the_brokers_certificate() {
    use kagi_core::{TlsMode, TlsOptions};
    let host = secure_host();
    let ca = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/sandbox/mqtt-tls/ca.crt"
    );
    let tls = |mode, ca_file: Option<&str>| ConnectionProfile {
        tls: TlsOptions {
            mode,
            ca_file: ca_file.map(str::to_owned),
            ..TlsOptions::default()
        },
        ..profile(&format!("mqtt://{host}:58883"), "kagi-test/none")
    };
    let unknown = MqttDriver.connect(&tls(TlsMode::VerifyFull, None), None);
    assert!(
        matches!(unknown, Err(Error::Connection(_))),
        "its CA isn't Mozilla's"
    );
    for mode in [TlsMode::Require, TlsMode::VerifyCa, TlsMode::VerifyFull] {
        let mut session = MqttDriver
            .connect(&tls(mode, Some(ca)), None)
            .unwrap_or_else(|error| panic!("{mode:?}: {error}"));
        let topic = format!("kagi-test/{}/tls", super::client_id());
        run(session.as_mut(), &format!("SUBSCRIBE {topic} QOS 1")).unwrap();
        run(session.as_mut(), &format!("PUBLISH {topic} sealed QOS 1")).unwrap();
        assert_eq!(arrived(session.as_mut(), &topic, 1).len(), 1, "{mode:?}");
    }
}

#[test]
#[ignore = "needs a broker: see the module docs"]
fn each_message_says_which_subscription_brought_it() {
    let id = super::client_id();
    let (a, b) = (format!("kagi-test/{id}/a/+"), format!("kagi-test/{id}/#"));
    let mut reader = session("kagi-test/none");
    run(reader.as_mut(), &format!("SUBSCRIBE {a}")).unwrap();
    run(reader.as_mut(), &format!("SUBSCRIBE {b}")).unwrap();
    let listed = run(reader.as_mut(), "SUBSCRIPTIONS").unwrap();
    assert!(
        listed
            .rows
            .iter()
            .all(|row| matches!(row[2], Value::Int(_))),
        "5.0 tags each: {listed:?}"
    );
    let mut writer = session("kagi-test/none");
    let one = format!("kagi-test/{id}/a/1");
    let other = format!("kagi-test/{id}/b");
    run(writer.as_mut(), &format!("PUBLISH {one} x")).unwrap();
    run(writer.as_mut(), &format!("PUBLISH {other} y")).unwrap();
    // A broker sends one copy tagged with both, or (Mosquitto) a copy each.
    let matched = |rows: Vec<Vec<Value>>| {
        let mut filters: Vec<String> = rows
            .iter()
            .filter_map(|row| match &row[10] {
                Value::Text(text) => Some(text.split(", ").map(str::to_owned).collect::<Vec<_>>()),
                _ => None,
            })
            .flatten()
            .collect();
        filters.sort();
        filters.dedup();
        filters
    };
    let mut both = vec![a.clone(), b.clone()];
    both.sort();
    assert_eq!(matched(arrived(reader.as_mut(), &one, 2)), both);
    assert_eq!(matched(arrived(reader.as_mut(), &other, 1)), [b]);
}

#[test]
fn a_broker_refusing_some_filters_says_which_on_either_version() {
    let address = refusing_broker();
    for version in [MqttVersion::V5, MqttVersion::V311] {
        let at = |subscribe: &str| ConnectionProfile {
            mqtt: Some(MqttOptions {
                version,
                ..MqttOptions::default()
            }),
            ..profile(&format!("mqtt://{address}"), subscribe)
        };
        let refused = MqttDriver.connect(&at("ok/#\nsecret/#"), None);
        assert!(
            matches!(&refused, Err(Error::Connection(m)) if m.contains("secret/#") && !m.contains("ok/#")),
            "{version:?}: {:?}",
            refused.err()
        );
        let mut session = MqttDriver.connect(&at("ok/#"), None).expect("connects");
        let partly = run(session.as_mut(), "SUBSCRIBE fine/x secret/x QOS 1").unwrap();
        assert_eq!(partly.rows[0][2], Value::Text("subscribed".into()));
        let why = if version == MqttVersion::V5 {
            "refused: not authorized"
        } else {
            "refused: not granted"
        };
        assert_eq!(partly.rows[1][2], Value::Text(why.into()), "{version:?}");
        let listed = run(session.as_mut(), "SUBSCRIPTIONS").unwrap();
        let filters: Vec<_> = listed.rows.iter().map(|row| row[0].clone()).collect();
        assert_eq!(
            filters,
            [Value::Text("ok/#".into()), Value::Text("fine/x".into())],
            "only what was granted is kept"
        );
        assert!(
            matches!(run(session.as_mut(), "SUBSCRIBE secret/a"), Err(Error::Query(m)) if m.contains("secret/a")),
            "all refused is an error"
        );
    }
}

#[test]
fn scram_signs_in_without_sending_the_password() {
    let address = scram_broker();
    let at = |user: &str, version| ConnectionProfile {
        mqtt: Some(MqttOptions {
            auth: kagi_core::MqttAuth::ScramSha256,
            version,
            ..MqttOptions::default()
        }),
        ..profile(&format!("mqtt://{user}@{address}"), "a/#")
    };
    let mut session = MqttDriver
        .connect(&at("user", MqttVersion::Auto), Some("pencil"))
        .expect("signs in");
    assert!(run(session.as_mut(), "SUBSCRIPTIONS").is_ok());
    let wrong = MqttDriver.connect(&at("user", MqttVersion::Auto), Some("crayon"));
    assert!(
        matches!(&wrong, Err(Error::Connection(m)) if m.contains("password")),
        "{:?}",
        wrong.err()
    );
    assert!(matches!(
        MqttDriver.connect(&at("user", MqttVersion::V311), Some("pencil")),
        Err(Error::Connection(m)) if m.contains("5.0")
    ));
    assert!(matches!(
        MqttDriver.connect(&at("user", MqttVersion::Auto), None),
        Err(Error::Connection(m)) if m.contains("password")
    ));
}

#[test]
#[ignore = "needs EMQX with SCRAM: KAGI_TEST_MQTT_SCRAM=mqtt://kagi:password@host:port"]
fn scram_signs_in_to_emqx() {
    let url = std::env::var("KAGI_TEST_MQTT_SCRAM").expect("KAGI_TEST_MQTT_SCRAM names EMQX");
    let draft = UrlDraft::parse(&url).expect("an mqtt:// URL");
    let password = draft.password.clone();
    let profile = ConnectionProfile {
        mqtt: Some(MqttOptions {
            auth: kagi_core::MqttAuth::ScramSha256,
            ..MqttOptions::default()
        }),
        database: Some("kagi-test/#".into()),
        ..draft
            .draft
            .build(ConnectionId("emqx".into()))
            .expect("complete")
    };
    let mut session = MqttDriver
        .connect(&profile, password.as_deref())
        .expect("signs in by SCRAM");
    let topic = format!("kagi-test/{}/scram", super::client_id());
    run(session.as_mut(), &format!("PUBLISH {topic} proven QOS 1")).unwrap();
    assert_eq!(arrived(session.as_mut(), &topic, 1).len(), 1);
    let wrong = MqttDriver.connect(&profile, Some("not it"));
    assert!(
        matches!(wrong, Err(Error::Connection(_))),
        "a wrong password"
    );
}

#[test]
#[ignore = "needs EMQX with SCRAM: KAGI_TEST_MQTT_SCRAM=mqtt://kagi:password@host:port"]
fn emqx_refuses_part_of_a_subscription() {
    let url = std::env::var("KAGI_TEST_MQTT_SCRAM").expect("KAGI_TEST_MQTT_SCRAM names EMQX");
    let draft = UrlDraft::parse(&url).expect("an mqtt:// URL");
    let password = draft.password.clone();
    let profile = ConnectionProfile {
        mqtt: Some(MqttOptions {
            auth: kagi_core::MqttAuth::ScramSha256,
            ..MqttOptions::default()
        }),
        database: Some("kagi-test/none".into()),
        ..draft
            .draft
            .build(ConnectionId("emqx".into()))
            .expect("complete")
    };
    let mut session = MqttDriver
        .connect(&profile, password.as_deref())
        .expect("signs in");
    // EMQX's default ACL denies `#` itself (and `$SYS/#`) to all but localhost.
    let partly = run(session.as_mut(), "SUBSCRIBE kagi-test/x #").unwrap();
    assert_eq!(partly.rows[0][2], Value::Text("subscribed".into()));
    assert_eq!(
        partly.rows[1][2],
        Value::Text("refused: not authorized".into())
    );
}

#[test]
#[ignore = "needs a broker: see the module docs"]
fn a_client_id_taken_over_on_five_ends_rather_than_fighting_back() {
    let id = super::client_id();
    let options = MqttOptions {
        client_id: Some(id),
        ..MqttOptions::default()
    };
    let mut first = with("kagi-test/none", options.clone());
    let _second = with("kagi-test/none", options);
    std::thread::sleep(Duration::from_millis(300));
    let request = BrowseRequest {
        namespace: None,
        table: Table::Messages.def(),
        sort: Vec::new(),
        filters: Vec::new(),
        offset: 0,
        limit: 10,
    };
    assert!(
        matches!(first.browse(&request), Err(Error::Lost(m)) if m.contains("same client id")),
        "lost, to be opened again by hand, not taken back"
    );
}

#[test]
fn auto_falls_back_to_three_one_one_and_qos_2_delivers_once() {
    let address = old_broker();
    let mut session = MqttDriver
        .connect(&profile(&format!("mqtt://{address}"), "q"), None)
        .expect("falls back to 3.1.1");
    assert_eq!(
        session.server_version().unwrap().split(" as ").next(),
        Some("MQTT 3.1.1")
    );
    let pinned = ConnectionProfile {
        mqtt: Some(MqttOptions {
            version: MqttVersion::V5,
            ..MqttOptions::default()
        }),
        ..profile(&format!("mqtt://{address}"), "q")
    };
    assert!(
        matches!(MqttDriver.connect(&pinned, None), Err(Error::Connection(m)) if m.contains("closed")),
        "pinned to 5.0, its own error"
    );
    let rows = arrived(session.as_mut(), "q", 2);
    let payloads: Vec<_> = rows.iter().map(|row| row[5].clone()).collect();
    assert_eq!(
        payloads,
        [Value::Text("two".into()), Value::Text("one".into())],
        "the copy sent again isn't kept twice; a new one after release is"
    );
}

#[test]
fn a_connection_that_keeps_dropping_as_soon_as_its_made_is_given_up() {
    let address = flapping_broker();
    let at = |client_id: Option<&str>| ConnectionProfile {
        mqtt: Some(MqttOptions {
            client_id: client_id.map(str::to_owned),
            ..MqttOptions::default()
        }),
        ..profile(&format!("mqtt://{address}"), "q")
    };
    let mut own = MqttDriver.connect(&at(None), None).expect("connects");
    let mut session = MqttDriver
        .connect(&at(Some("plant-ops")), None)
        .expect("connects at first");
    let request = BrowseRequest {
        namespace: None,
        table: Table::Messages.def(),
        sort: Vec::new(),
        filters: Vec::new(),
        offset: 0,
        limit: 10,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let lost = loop {
        match session.browse(&request) {
            Err(Error::Lost(why)) => break why,
            _ if Instant::now() > deadline => panic!("still reconnecting"),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    assert!(lost.contains("same client id"), "{lost}");
    assert!(
        !matches!(own.browse(&request), Err(Error::Lost(_))),
        "Kagi's own id is still being reconnected"
    );
}
