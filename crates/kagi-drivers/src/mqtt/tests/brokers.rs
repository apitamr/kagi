//! Brokers on local ports, each doing one thing the sandbox's Mosquitto doesn't.

/// Refuses any filter under `secret/`, as brokers with subscribe ACLs do.
pub(super) fn refusing_broker() -> std::net::SocketAddr {
    use std::io::{Read as _, Write as _};

    fn read_packet(stream: &mut std::net::TcpStream) -> Option<(u8, Vec<u8>)> {
        let mut first = [0; 1];
        stream.read_exact(&mut first).ok()?;
        let mut length = 0usize;
        for shift in 0..4 {
            let mut byte = [0; 1];
            stream.read_exact(&mut byte).ok()?;
            length |= usize::from(byte[0] & 0x7F) << (7 * shift);
            if byte[0] & 0x80 == 0 {
                break;
            }
        }
        let mut body = vec![0; length];
        stream.read_exact(&mut body).ok()?;
        Some((first[0], body))
    }

    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut v5 = false;
                while let Some((first, body)) = read_packet(&mut stream) {
                    let reply = match first >> 4 {
                        1 => {
                            v5 = body.get(6) == Some(&5);
                            if v5 {
                                vec![0x20, 3, 0, 0, 0]
                            } else {
                                vec![0x20, 2, 0, 0]
                            }
                        }
                        8 => {
                            let mut at = 2;
                            if v5 {
                                at += 1 + usize::from(body[2]);
                            }
                            let mut codes = Vec::new();
                            while let Some(len) = body.get(at..at + 2) {
                                let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
                                let filter = &body[at + 2..at + 2 + len];
                                let refused = filter.starts_with(b"secret/");
                                codes.push(match (refused, v5) {
                                    (true, true) => 0x87,
                                    (true, false) => 0x80,
                                    (false, _) => 0,
                                });
                                at += 2 + len + 1;
                            }
                            let mut reply = vec![0x90, 0, body[0], body[1]];
                            if v5 {
                                reply.push(0);
                            }
                            reply.extend(codes);
                            reply[1] = u8::try_from(reply.len() - 2).unwrap();
                            reply
                        }
                        12 => vec![0xD0, 0],
                        _ => continue,
                    };
                    if stream.write_all(&reply).is_err() {
                        break;
                    }
                }
            });
        }
    });
    address
}

const SALT: &[u8] = b"kagi-salt";

/**
 * A 5.0 broker that signs `user` in by SCRAM-SHA-256 with `pencil`, and
 * refuses a CONNECT carrying the password itself.
 */
pub(super) fn scram_broker() -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || scram_session(stream));
        }
    });
    address
}

fn scram_session(mut stream: std::net::TcpStream) {
    // The client's first message and the challenge: what the proof is checked against.
    let mut exchange = (String::new(), String::new());
    while let Some((first, body)) = whole_packet(&mut stream) {
        match first >> 4 {
            1 if body[7] & 0x40 != 0 => reply(&mut stream, 0x20, &[0, 0x86, 0]),
            1 => {
                let (bare, challenge) = scram_challenge(&body);
                reply(&mut stream, 0xF0, &auth_body(&challenge));
                exchange = (bare, challenge);
            }
            15 => {
                let verdict = scram_verdict(&body, &exchange.0, &exchange.1);
                reply(&mut stream, 0x20, &verdict);
            }
            8 => reply(&mut stream, 0x90, &[body[0], body[1], 0, 0]),
            12 => reply(&mut stream, 0xD0, &[]),
            _ => {}
        }
    }
}

fn scram_challenge(body: &[u8]) -> (String, String) {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let props = &body[11..11 + usize::from(body[10])];
    let data = property(props, 0x16).unwrap();
    let bare = String::from_utf8(data[3..].to_vec()).unwrap();
    let nonce = bare.split(",r=").nth(1).unwrap().to_owned();
    let challenge = format!("r={nonce}SRV,s={},i=4096", STANDARD.encode(SALT));
    (bare, challenge)
}

fn scram_verdict(body: &[u8], bare: &str, challenge: &str) -> Vec<u8> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use ring::{digest, hmac, pbkdf2};
    let props = &body[2..2 + usize::from(body[1])];
    let last = String::from_utf8(property(props, 0x16).unwrap()).unwrap();
    let (without_proof, proof) = last.split_once(",p=").unwrap();
    let mut salted = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        std::num::NonZeroU32::new(4096).unwrap(),
        SALT,
        b"pencil",
        &mut salted,
    );
    let sign = |key: &[u8], text: &[u8]| {
        hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), text)
            .as_ref()
            .to_vec()
    };
    let client_key = sign(&salted, b"Client Key");
    let stored = digest::digest(&digest::SHA256, &client_key);
    let message = format!("{bare},{challenge},{without_proof}");
    let signature = sign(stored.as_ref(), message.as_bytes());
    let expected: Vec<u8> = client_key
        .iter()
        .zip(&signature)
        .map(|(k, s)| k ^ s)
        .collect();
    if !bare.starts_with("n=user,") || STANDARD.decode(proof).ok() != Some(expected) {
        return vec![0, 0x86, 0];
    }
    let server = sign(&sign(&salted, b"Server Key"), message.as_bytes());
    let last = format!("v={}", STANDARD.encode(server));
    let mut props = vec![0x16];
    props.extend_from_slice(&u16::try_from(last.len()).unwrap().to_be_bytes());
    props.extend_from_slice(last.as_bytes());
    let mut out = vec![0, 0, u8::try_from(props.len()).unwrap()];
    out.extend_from_slice(&props);
    out
}

fn auth_body(challenge: &str) -> Vec<u8> {
    let mut props = vec![0x15, 0, 13];
    props.extend_from_slice(b"SCRAM-SHA-256");
    props.push(0x16);
    props.extend_from_slice(&u16::try_from(challenge.len()).unwrap().to_be_bytes());
    props.extend_from_slice(challenge.as_bytes());
    let mut out = vec![0x18, u8::try_from(props.len()).unwrap()];
    out.extend_from_slice(&props);
    out
}

fn whole_packet(stream: &mut std::net::TcpStream) -> Option<(u8, Vec<u8>)> {
    use std::io::Read as _;
    let mut input = Vec::new();
    loop {
        if let Ok(Some(framed)) = crate::mqtt::packet::split(&input) {
            return Some((framed.first, framed.body.to_vec()));
        }
        let mut byte = [0; 1];
        stream.read_exact(&mut byte).ok()?;
        input.push(byte[0]);
    }
}

fn property(props: &[u8], id: u8) -> Option<Vec<u8>> {
    let mut at = 0;
    while at < props.len() {
        let this = props[at];
        at += 1;
        at += match this {
            0x11 | 0x27 => 4,
            0x21 | 0x22 => 2,
            _ => {
                let len = usize::from(u16::from_be_bytes([props[at], props[at + 1]]));
                if this == id {
                    return Some(props[at + 2..at + 2 + len].to_vec());
                }
                2 + len
            }
        };
    }
    None
}

fn reply(stream: &mut std::net::TcpStream, first: u8, body: &[u8]) {
    use std::io::Write as _;
    let mut packet = vec![first, u8::try_from(body.len()).unwrap()];
    packet.extend_from_slice(body);
    let _ = stream.write_all(&packet);
}

/**
 * A 3.1.1 broker that hangs up on a 5.0 CONNECT, and on a subscription sends
 * a QoS 2 message, the same again under its id, then another once released.
 */
pub(super) fn old_broker() -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || old_session(stream));
        }
    });
    address
}

fn old_session(mut stream: std::net::TcpStream) {
    let publish = |dup: bool, payload: &[u8]| {
        let mut body = vec![0, 1, b'q', 0, 7];
        body.extend_from_slice(payload);
        (0x34 | if dup { 0x08 } else { 0 }, body)
    };
    let mut released = false;
    while let Some((first, body)) = whole_packet(&mut stream) {
        match first >> 4 {
            1 if body.get(6) == Some(&5) => return,
            1 => reply(&mut stream, 0x20, &[0, 0]),
            8 => {
                reply(&mut stream, 0x90, &[body[0], body[1], 0]);
                let (first, body) = publish(false, b"one");
                reply(&mut stream, first, &body);
                let (first, body) = publish(true, b"one");
                reply(&mut stream, first, &body);
            }
            // PUBREC: released; the first time, the id used again for another.
            5 => {
                reply(&mut stream, 0x62, &[0, 7]);
                if !released {
                    released = true;
                    let (first, body) = publish(false, b"two");
                    reply(&mut stream, first, &body);
                }
            }
            12 => reply(&mut stream, 0xD0, &[]),
            _ => {}
        }
    }
}

/// A 3.1.1 broker that closes each connection just after its subscription, saying nothing.
pub(super) fn flapping_broker() -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                while let Some((first, body)) = whole_packet(&mut stream) {
                    match first >> 4 {
                        1 if body.get(6) == Some(&5) => return,
                        1 => reply(&mut stream, 0x20, &[0, 0]),
                        8 => {
                            reply(&mut stream, 0x90, &[body[0], body[1], 0]);
                            std::thread::sleep(std::time::Duration::from_millis(100));
                            return;
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    address
}
