use super::*;

fn plain(version: Version, client_id: &str, keep_alive: u16) -> Connect {
    Connect {
        version,
        client_id: client_id.into(),
        keep_alive,
        username: None,
        password: None,
        session_expiry: 0,
        will: None,
        auth: None,
    }
}

fn decoded(version: Version, bytes: &[u8]) -> Packet {
    let framed = split(bytes).unwrap().unwrap();
    assert_eq!(framed.used, bytes.len());
    decode(version, framed.first, framed.body).unwrap().unwrap()
}

#[test]
fn connect_carries_level_flags_and_credentials() {
    let bytes = connect(&Connect {
        username: Some("ana".into()),
        password: Some("pw".into()),
        ..plain(Version::V311, "kagi", 60)
    });
    assert_eq!(
        bytes,
        [
            0x10, 25, 0, 4, b'M', b'Q', b'T', b'T', 4, 0xC2, 0, 60, 0, 4, b'k', b'a', b'g', b'i',
            0, 3, b'a', b'n', b'a', 0, 2, b'p', b'w'
        ]
    );
    let v5 = connect(&plain(Version::V5, "", 30));
    assert_eq!(
        v5,
        [
            0x10, 21, 0, 4, b'M', b'Q', b'T', b'T', 5, 0x02, 0, 30, 8, 0x27, 1, 0, 0, 0, 0x22, 0,
            64, 0, 0
        ]
    );
    let password_only = connect(&Connect {
        password: Some("t".into()),
        ..plain(Version::V311, "", 30)
    });
    assert_eq!(password_only[9], 0xC2, "an empty user name before it");
    assert_eq!(&password_only[14..], [0, 0, 0, 1, b't']);
    let five = connect(&Connect {
        password: Some("t".into()),
        ..plain(Version::V5, "", 30)
    });
    assert_eq!(five[9], 0xC2, "on 5.0 too");
    assert!(five.ends_with(&[0, 0, 0, 0, 1, b't']));
}

#[test]
fn a_publish_goes_out_and_comes_back() {
    for version in [Version::V311, Version::V5] {
        let bytes = publish(
            version,
            &Publish {
                topic: "a/b",
                payload: b"{\"t\":1}",
                qos: 1,
                retain: true,
                id: Some(7),
            },
        );
        assert_eq!(bytes[0], 0x33);
        let Packet::Publish(message) = decoded(version, &bytes) else {
            panic!("a publish");
        };
        assert_eq!(message.topic, "a/b");
        assert_eq!(message.payload, b"{\"t\":1}");
        assert_eq!(
            (message.qos, message.retain, message.id),
            (1, true, Some(7))
        );
    }
}

#[test]
fn five_reads_content_type_and_user_properties_and_skips_the_rest() {
    let mut body = Vec::new();
    string(&mut body, "s/1");
    let mut props = vec![0x01, 1, 0x02, 0, 0, 0, 9, 0x03];
    string(&mut props, "application/json");
    props.push(0x26);
    string(&mut props, "site");
    string(&mut props, "jkt");
    props.extend_from_slice(&[0x0B, 0x81, 0x01]);
    body.push(u8::try_from(props.len()).unwrap());
    body.extend_from_slice(&props);
    body.extend_from_slice(b"hi");
    let Packet::Publish(message) = decoded(Version::V5, &framed(0x30, &body)) else {
        panic!("a publish");
    };
    assert_eq!(message.content_type.as_deref(), Some("application/json"));
    assert_eq!(message.user_properties, [("site".into(), "jkt".into())]);
    assert_eq!(message.payload, b"hi");
    assert_eq!(message.id, None, "QoS 0 has none");
}

#[test]
fn connack_reads_its_code_and_five_its_properties() {
    assert_eq!(
        decoded(Version::V311, &[0x20, 2, 0, 5]),
        Packet::ConnAck(ConnAck {
            code: 5,
            ..ConnAck::default()
        })
    );
    let mut props = vec![0x13, 0, 20, 0x12];
    string(&mut props, "auto-1");
    let mut body = vec![0, 0, u8::try_from(props.len()).unwrap()];
    body.extend_from_slice(&props);
    let Packet::ConnAck(ack) = decoded(Version::V5, &framed(0x20, &body)) else {
        panic!("a connack");
    };
    assert_eq!(ack.server_keep_alive, Some(20));
    assert_eq!(ack.assigned_client_id.as_deref(), Some("auto-1"));
    assert_eq!(refusal(Version::V311, 4), refusal(Version::V5, 0x86));
}

#[test]
fn acknowledgements_and_subacks() {
    assert_eq!(ack(Ack::Release, 300), [0x62, 2, 1, 44]);
    assert_eq!(
        decoded(Version::V5, &[0x40, 3, 0, 9, 0x10]),
        Packet::PubAck { id: 9, code: 0x10 }
    );
    assert_eq!(
        decoded(Version::V311, &[0x50, 2, 0, 9]),
        Packet::PubRec { id: 9, code: 0 }
    );
    assert_eq!(
        decoded(Version::V311, &[0x90, 4, 0, 1, 1, 0x80]),
        Packet::SubAck {
            id: 1,
            codes: vec![1, 0x80]
        }
    );
    assert_eq!(
        decoded(Version::V5, &[0x90, 4, 0, 1, 0, 2]),
        Packet::SubAck {
            id: 1,
            codes: vec![2]
        }
    );
    assert_eq!(decoded(Version::V5, &[0xD0, 0]), Packet::PingResp);
    assert_eq!(
        decoded(Version::V5, &[0xB0, 4, 0, 3, 0, 0x11]),
        Packet::UnsubAck {
            id: 3,
            codes: vec![0x11]
        }
    );
    let sub = subscribe(Version::V311, 2, &["a/#".into()], 1, Some(7));
    assert_eq!(sub, [0x82, 8, 0, 2, 0, 3, b'a', b'/', b'#', 1]);
}

#[test]
fn split_waits_for_whole_packets_and_long_lengths() {
    assert!(split(&[]).unwrap().is_none());
    assert!(split(&[0x30]).unwrap().is_none());
    assert!(split(&[0x30, 3, 0, 1]).unwrap().is_none(), "a byte short");
    let big = framed(0x30, &[0; 200]);
    assert_eq!(&big[1..3], [0xC8, 0x01]);
    assert_eq!(
        split(&big).unwrap().map(|f| (f.body.len(), f.used)),
        Some((200, 203))
    );
    assert!(split(&[0x30, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F]).is_err());
}

#[test]
fn bad_bodies_are_errors_not_panics() {
    assert!(decode(Version::V311, 0x30, &[0, 9, b'a']).is_err());
    assert!(decode(Version::V5, 0x30, &[0, 1, b'a', 5, 0x03]).is_err());
    assert!(decode(Version::V5, 0x30, &[0, 1, b'a', 2, 0x7E, 0]).is_err());
    assert!(decode(Version::V311, 0x30, &[0, 2, 0xFF, 0xFE]).is_err());
    assert_eq!(decode(Version::V311, 0x10, &[]).unwrap(), None);
}

#[test]
fn a_kept_session_and_a_will_go_in_connect() {
    let will = Will {
        topic: "w".into(),
        payload: b"bye".to_vec(),
        qos: 1,
        retain: true,
    };
    let v311 = connect(&Connect {
        session_expiry: 60,
        will: Some(will.clone()),
        ..plain(Version::V311, "c", 10)
    });
    assert_eq!(v311[9], 0x2C, "will, QoS 1, retained, not clean");
    assert_eq!(
        &v311[12..],
        [0, 1, b'c', 0, 1, b'w', 0, 3, b'b', b'y', b'e']
    );
    let v5 = connect(&Connect {
        session_expiry: 60,
        will: Some(will),
        ..plain(Version::V5, "c", 10)
    });
    assert_eq!(v5[9], 0x2C);
    assert_eq!(
        &v5[13..26],
        [0x27, 1, 0, 0, 0, 0x22, 0, 64, 0x11, 0, 0, 0, 60]
    );
    assert_eq!(v5[29], 0, "no will properties");
}

#[test]
fn a_publish_too_large_tells_its_id_from_its_start() {
    let start = |first, prefix: &[u8]| {
        publish_start(Version::V5, first, prefix).map(|m| (m.topic, m.id, m.topic_alias))
    };
    assert_eq!(
        start(0x30, &[0, 1, b'a', 0]),
        Some(("a".into(), None, None))
    );
    assert_eq!(start(0x32, &[0, 1, b'a']), None, "not there yet");
    assert_eq!(
        start(0x32, &[0, 1, b'a', 1, 2, 3, 0x23, 0, 9]),
        Some(("a".into(), Some(258), Some(9)))
    );
    let head = header(&[0x30, 0x80, 0x80, 0x08]).unwrap().unwrap();
    assert_eq!((head.prefix, head.body_size), (4, 8 << 14));
    assert_eq!(header(&[0x30, 0x80]).unwrap(), None);
}

#[test]
fn five_reads_a_topic_alias() {
    let mut body = vec![0, 0, 3, 0x23, 0, 7];
    body.extend_from_slice(b"x");
    let Packet::Publish(message) = decoded(Version::V5, &framed(0x30, &body)) else {
        panic!("a publish");
    };
    assert_eq!((message.topic.as_str(), message.topic_alias), ("", Some(7)));
}

#[test]
fn five_tags_a_subscription_and_reads_the_tags_back() {
    let sub = subscribe(Version::V5, 2, &["a".into()], 0, Some(300));
    assert_eq!(&sub[2..8], [0, 2, 3, 0x0B, 0xAC, 0x02]);
    let untagged = subscribe(Version::V5, 2, &["a".into()], 0, None);
    assert_eq!(untagged[4], 0, "no properties");
    let body = [0, 1, b't', 4, 0x0B, 1, 0x0B, 9, b'x'];
    let Packet::Publish(message) = decoded(Version::V5, &framed(0x30, &body)) else {
        panic!("a publish");
    };
    assert_eq!(message.subscription_ids, [1, 9]);
    let Packet::ConnAck(ack) = decoded(Version::V5, &[0x20, 5, 0, 0, 2, 0x29, 0]) else {
        panic!("a connack");
    };
    assert!(ack.no_subscription_ids);
}

#[test]
fn enhanced_authentication_goes_out_and_comes_back() {
    let v5 = connect(&Connect {
        auth: Some(("SCRAM-SHA-256".into(), b"n,,n=u,r=x".to_vec())),
        ..plain(Version::V5, "c", 10)
    });
    let text = String::from_utf8_lossy(&v5);
    assert!(text.contains("SCRAM-SHA-256") && text.contains("n,,n=u,r=x"));
    let packet = auth("SCRAM-SHA-256", b"c=biws");
    assert_eq!(packet[0], 0xF0);
    let Packet::Auth { code, data, .. } = decoded(Version::V5, &packet) else {
        panic!("an auth");
    };
    assert_eq!((code, data.as_deref()), (0x18, Some(&b"c=biws"[..])));
    let mut ack = vec![0, 0, 5, 0x16, 0, 2, b'v', b'='];
    ack[2] = 5;
    let Packet::ConnAck(ack) = decoded(Version::V5, &framed(0x20, &ack)) else {
        panic!("a connack");
    };
    assert_eq!(ack.auth_data.as_deref(), Some(&b"v="[..]));
}
