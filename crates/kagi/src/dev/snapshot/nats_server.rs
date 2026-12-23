//! The snapshot's NATS scenes' server: just enough NATS and `JetStream` for the real driver.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
};

const ORDERS: u64 = 240;
const FIRST_ORDER_NANOS: i64 = 1_793_998_800_000_000_000;

/// Messages sent on subjects once subscribed: subject, payload.
const LIVE: &[(&str, &str)] = &[
    ("telemetry.edge-1.cpu", r#"{"pct":41.5}"#),
    ("orders.eu.created", r#"{"id":"ord_8f21","total":129.5}"#),
    ("telemetry.edge-2.cpu", r#"{"pct":77.0}"#),
    ("orders.us.paid", r#"{"id":"ord_8f1e","total":42.0}"#),
    ("svc.time.ping", ""),
    ("orders.ap.shipped", r#"{"id":"ord_8f1a","carrier":"jne"}"#),
    ("telemetry.edge-1.mem", r#"{"mb":512}"#),
    ("orders.eu.paid", r#"{"id":"ord_8f21","total":129.5}"#),
];

/// The bucket's keys: key, value, revision.
const KEYS: &[(&str, &str, u64)] = &[
    ("app.theme", "dark", 14),
    ("app.lang", "en", 3),
    ("feature.search", "on", 22),
    ("feature.export", "off", 9),
    ("limits.rate", "100/m", 17),
    ("limits.upload_mb", "25", 5),
    ("ops.maintenance", r#"{"from":"02:00","to":"03:00"}"#, 30),
];

/// The store's objects: name, size, chunks, description.
const OBJECTS: &[(&str, u64, u64, &str)] = &[
    ("brand/logo.svg", 4_812, 1, "Logo, light and dark"),
    ("reports/2026-10.pdf", 1_482_300, 12, "October's sales"),
    ("firmware/edge-v2.4.1.bin", 7_340_032, 57, ""),
    ("exports/orders.csv", 268_114, 3, ""),
];

/// Starts the server; returns where it listens.
pub fn serve() -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let address = listener.local_addr()?;
    std::thread::Builder::new()
        .name("snapshot-nats".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let _ = answer(stream);
                });
            }
        })?;
    Ok(address)
}

struct Stored {
    seq: u64,
    subject: String,
    headers: Option<String>,
    payload: String,
}

struct Consumer {
    messages: Vec<Stored>,
    at: usize,
    stream: String,
}

fn answer(stream: TcpStream) -> std::io::Result<()> {
    let mut out = stream.try_clone()?;
    out.write_all(
        b"INFO {\"server_id\":\"NSNAP\",\"server_name\":\"edge-1\",\"version\":\"2.10.22\",\
          \"max_payload\":1048576,\"headers\":true,\"jetstream\":true,\"proto\":1}\r\n",
    )?;
    let mut input = BufReader::new(stream);
    let mut subs: HashMap<String, u64> = HashMap::new();
    let mut consumers: HashMap<String, Consumer> = HashMap::new();
    let mut sent_live = false;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.first().map(|w| w.to_ascii_uppercase()).as_deref() {
            Some("PING") => out.write_all(b"PONG\r\n")?,
            Some("SUB") => {
                let (Some(subject), Some(sid)) = (words.get(1), words.last()) else {
                    continue;
                };
                let sid = sid.parse().unwrap_or(0);
                subs.insert((*subject).to_owned(), sid);
                if !subject.starts_with("_INBOX.") && !sent_live {
                    sent_live = true;
                    for (subject, payload) in LIVE {
                        msg(&mut out, subject, sid, None, None, payload)?;
                    }
                }
            }
            Some(verb @ ("PUB" | "HPUB")) => {
                let total: usize = words.last().and_then(|n| n.parse().ok()).unwrap_or(0);
                let mut body = vec![0; total + 2];
                input.read_exact(&mut body)?;
                let body = String::from_utf8_lossy(&body[..total]).into_owned();
                let reply = match (verb, words.len()) {
                    ("PUB", 4) | ("HPUB", 5) => words.get(2).map(|r| (*r).to_owned()),
                    _ => None,
                };
                let Some(reply) = reply else { continue };
                let Some(sid) = sid_for(&subs, &reply) else {
                    continue;
                };
                let subject = words.get(1).copied().unwrap_or_default();
                api(&mut out, subject, &body, &reply, sid, &mut consumers)?;
            }
            _ => {}
        }
    }
}

/// The subscription `reply` comes to: its own, or a `prefix.*` one.
fn sid_for(subs: &HashMap<String, u64>, reply: &str) -> Option<u64> {
    subs.get(reply).copied().or_else(|| {
        let (prefix, _) = reply.rsplit_once('.')?;
        subs.get(&format!("{prefix}.*")).copied()
    })
}

fn api(
    out: &mut TcpStream,
    subject: &str,
    body: &str,
    reply: &str,
    sid: u64,
    consumers: &mut HashMap<String, Consumer>,
) -> std::io::Result<()> {
    let Some(call) = subject.strip_prefix("$JS.API.") else {
        return status(out, reply, sid, "503");
    };
    let json = match call {
        "INFO" => r#"{"memory":0,"storage":0}"#.to_owned(),
        "STREAM.LIST" => format!(
            r#"{{"total":3,"offset":0,"limit":256,"streams":[{},{},{}]}}"#,
            info("KV_config"),
            info("OBJ_assets"),
            info("ORDERS")
        ),
        call if call.starts_with("STREAM.INFO.") => info(&call["STREAM.INFO.".len()..]),
        call if call.starts_with("CONSUMER.CREATE.") => {
            let stream = call["CONSUMER.CREATE.".len()..].to_owned();
            let name = format!("snap{}", consumers.len() + 1);
            let messages = picked(&stream, body);
            let pending = messages.len();
            consumers.insert(
                name.clone(),
                Consumer {
                    messages,
                    at: 0,
                    stream,
                },
            );
            format!(r#"{{"name":"{name}","num_pending":{pending}}}"#)
        }
        call if call.starts_with("CONSUMER.MSG.NEXT.") => {
            let name = call.rsplit('.').next().unwrap_or_default();
            let batch = number_after(body, "\"batch\":").unwrap_or(1);
            let Some(consumer) = consumers.get_mut(name) else {
                return status(out, reply, sid, "404");
            };
            let mut sent = 0;
            while sent < batch
                && let Some(m) = consumer.messages.get(consumer.at)
            {
                consumer.at += 1;
                sent += 1;
                let left = consumer.messages.len() - consumer.at;
                let nanos = FIRST_ORDER_NANOS + i64::try_from(m.seq).unwrap_or(0) * 1_700_000_000;
                let ack = format!(
                    "$JS.ACK.{}.{name}.1.{}.{}.{nanos}.{left}",
                    consumer.stream, m.seq, consumer.at
                );
                msg(
                    out,
                    &m.subject,
                    sid,
                    Some(&ack),
                    m.headers.as_deref(),
                    &m.payload,
                )?;
            }
            if sent < batch {
                status(out, reply, sid, "404 No Messages")?;
            }
            return Ok(());
        }
        _ => r#"{"success":true}"#.to_owned(),
    };
    msg(out, reply, sid, None, None, &json)
}

fn info(stream: &str) -> String {
    let (subjects, messages, first, last) = match stream {
        "KV_config" => ("$KV.config.>", KEYS.len() as u64, 1, 31),
        "OBJ_assets" => ("$O.assets.>", 84, 1, 84),
        _ => ("orders.>", ORDERS, 1, ORDERS),
    };
    format!(
        r#"{{"config":{{"name":"{stream}","subjects":["{subjects}"],"storage":"file","retention":"limits","num_replicas":3}},"state":{{"messages":{messages},"bytes":{},"first_seq":{first},"last_seq":{last},"consumer_count":2,"num_subjects":{messages}}}}}"#,
        messages * 96
    )
}

fn picked(stream: &str, config: &str) -> Vec<Stored> {
    match stream {
        "KV_config" => KEYS
            .iter()
            .map(|(key, value, revision)| Stored {
                seq: *revision,
                subject: format!("$KV.config.{key}"),
                headers: None,
                payload: (*value).to_owned(),
            })
            .collect(),
        "OBJ_assets" => OBJECTS
            .iter()
            .enumerate()
            .map(|(i, (name, size, chunks, description))| Stored {
                seq: 20 * (i as u64 + 1),
                subject: format!("$O.assets.M.{i}"),
                headers: None,
                payload: format!(
                    r#"{{"name":"{name}","size":{size},"chunks":{chunks},"mtime":"2026-11-0{}T09:30:00Z","digest":"SHA-256=snap{i}","description":"{description}"}}"#,
                    i + 3
                ),
            })
            .collect(),
        _ => {
            let start = number_after(config, "\"opt_start_seq\":").unwrap_or(1) as u64;
            (start..=ORDERS).map(order).collect()
        }
    }
}

fn order(seq: u64) -> Stored {
    let region = ["eu", "us", "ap"][(seq % 3) as usize];
    let step = ["created", "paid", "shipped"][(seq / 3 % 3) as usize];
    let total = 12.0 + (seq * 37 % 300) as f64 + 0.5;
    Stored {
        seq,
        subject: format!("orders.{region}.{step}"),
        headers: seq
            .is_multiple_of(4)
            .then(|| format!("NATS/1.0\r\nNats-Msg-Id: ord-{seq}\r\n\r\n")),
        payload: format!(
            r#"{{"id":"ord_{:04x}","total":{total},"items":{}}}"#,
            0x8000 + seq,
            seq % 7 + 1
        ),
    }
}

fn number_after(json: &str, key: &str) -> Option<usize> {
    let rest = &json[json.find(key)? + key.len()..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn status(out: &mut TcpStream, reply: &str, sid: u64, status: &str) -> std::io::Result<()> {
    msg(
        out,
        reply,
        sid,
        None,
        Some(&format!("NATS/1.0 {status}\r\n\r\n")),
        "",
    )
}

fn msg(
    out: &mut TcpStream,
    subject: &str,
    sid: u64,
    reply: Option<&str>,
    headers: Option<&str>,
    payload: &str,
) -> std::io::Result<()> {
    let reply = reply.map_or_default(|r| format!(" {r}"));
    let frame = match headers {
        Some(headers) => format!(
            "HMSG {subject} {sid}{reply} {} {}\r\n{headers}{payload}\r\n",
            headers.len(),
            headers.len() + payload.len()
        ),
        None => format!(
            "MSG {subject} {sid}{reply} {}\r\n{payload}\r\n",
            payload.len()
        ),
    };
    out.write_all(frame.as_bytes())
}
