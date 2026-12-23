//! The snapshot's MQTT scenes' broker: just enough MQTT 5.0 for the real driver.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
};

/// The messages it publishes: topic, payload, retained.
const MESSAGES: &[(&str, &str, bool)] = &[
    (
        "factory/line-1/press-01/status",
        r#"{"state":"running","shift":"B"}"#,
        true,
    ),
    (
        "factory/line-1/press-02/status",
        r#"{"state":"idle","shift":"B"}"#,
        true,
    ),
    ("factory/line-2/oven-01/door", "closed", true),
    (
        "factory/line-1/press-01/temp",
        r#"{"t":68.4,"unit":"C"}"#,
        false,
    ),
    (
        "factory/line-1/press-02/temp",
        r#"{"t":72.9,"unit":"C"}"#,
        false,
    ),
    (
        "factory/line-2/oven-01/temp",
        r#"{"t":181.6,"unit":"C"}"#,
        false,
    ),
    ("factory/energy/meter-a/kw", "412.7", false),
    (
        "factory/line-1/press-01/temp",
        r#"{"t":68.9,"unit":"C"}"#,
        false,
    ),
    (
        "factory/line-1/press-02/temp",
        r#"{"t":73.4,"unit":"C"}"#,
        false,
    ),
    (
        "factory/line-1/press-02/alarm",
        r#"{"code":"E214","level":"warn","msg":"oil low"}"#,
        false,
    ),
    (
        "factory/line-2/oven-01/temp",
        r#"{"t":182.0,"unit":"C"}"#,
        false,
    ),
    ("factory/energy/meter-a/kw", "415.2", false),
    (
        "factory/line-1/press-01/temp",
        r#"{"t":69.3,"unit":"C"}"#,
        false,
    ),
    (
        "factory/line-1/press-02/temp",
        r#"{"t":74.1,"unit":"C"}"#,
        false,
    ),
];

/// Starts the broker; returns where it listens.
pub fn serve() -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let address = listener.local_addr()?;
    std::thread::Builder::new()
        .name("snapshot-broker".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let _ = answer(stream);
                });
            }
        })?;
    Ok(address)
}

fn answer(mut stream: TcpStream) -> std::io::Result<()> {
    let mut published = false;
    loop {
        let mut first = [0; 1];
        stream.read_exact(&mut first)?;
        let mut length = 0usize;
        for shift in 0..4 {
            let mut byte = [0; 1];
            stream.read_exact(&mut byte)?;
            length |= usize::from(byte[0] & 0x7F) << (7 * shift);
            if byte[0] & 0x80 == 0 {
                break;
            }
        }
        let mut body = vec![0; length];
        stream.read_exact(&mut body)?;
        match first[0] >> 4 {
            // CONNECT: accepted, no session kept.
            1 => stream.write_all(&[0x20, 3, 0, 0, 0])?,
            // SUBSCRIBE: every filter granted at QoS 0, then the readings.
            8 => {
                /*
                 * Its id, an empty property list, then each filter's
                 * length, text and options.
                 */
                let mut filters = 0;
                let mut at = 3;
                while let Some(len) = body.get(at..at + 2) {
                    at += 2 + usize::from(u16::from_be_bytes([len[0], len[1]])) + 1;
                    filters += 1;
                }
                let mut suback = vec![0x90, 0, body[0], body[1], 0];
                suback.extend(std::iter::repeat_n(0, filters));
                suback[1] = u8::try_from(suback.len() - 2).unwrap_or(0);
                stream.write_all(&suback)?;
                if !published {
                    published = true;
                    for (topic, payload, retain) in MESSAGES {
                        stream.write_all(&publish(topic, payload, *retain))?;
                    }
                }
            }
            // PINGREQ.
            12 => stream.write_all(&[0xD0, 0])?,
            // DISCONNECT.
            14 => return Ok(()),
            _ => {}
        }
    }
}

/// A 5.0 PUBLISH at QoS 0, without properties.
fn publish(topic: &str, payload: &str, retain: bool) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&u16::try_from(topic.len()).unwrap_or(0).to_be_bytes());
    body.extend_from_slice(topic.as_bytes());
    body.push(0);
    body.extend_from_slice(payload.as_bytes());
    let mut packet = vec![0x30 | u8::from(retain)];
    let mut length = body.len();
    loop {
        let mut byte = u8::try_from(length & 0x7F).unwrap_or(0);
        length >>= 7;
        if length > 0 {
            byte |= 0x80;
        }
        packet.push(byte);
        if length == 0 {
            break;
        }
    }
    packet.extend_from_slice(&body);
    packet
}
