use std::{
    collections::HashMap,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Instant,
};

use super::*;
use crate::s3::{files::PART, tests::profile_at};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reply {
    /// Takes it and answers with its `ETag`, `p<part>a<attempt>`.
    Take,
    Hang,
    Refuse,
    Drop,
}

fn serve(reply: fn(u16, u32) -> Reply) -> (String, Arc<Mutex<HashMap<u16, u32>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let seen: Arc<Mutex<HashMap<u16, u32>>> = Arc::default();
    let tally = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tally = tally.clone();
            thread::spawn(move || answer(stream, reply, &tally));
        }
    });
    (format!("http://{address}"), seen)
}

fn answer(stream: TcpStream, reply: fn(u16, u32) -> Reply, seen: &Mutex<HashMap<u16, u32>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut out = stream;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let part: u16 = line
            .split("partNumber=")
            .nth(1)
            .and_then(|rest| rest.split(['&', ' ']).next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        let mut length = 0;
        let mut header = String::new();
        while reader.read_line(&mut header).unwrap_or(0) > 2 {
            if let Some((name, value)) = header.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap_or(0);
            }
            header.clear();
        }
        if std::io::copy(&mut (&mut reader).take(length), &mut std::io::sink()).is_err() {
            return;
        }
        let attempt = {
            let mut seen = seen.lock().unwrap();
            let attempts = seen.entry(part).or_default();
            *attempts += 1;
            *attempts
        };
        let written = match reply(part, attempt) {
            Reply::Take => write!(
                out,
                "HTTP/1.1 200 OK\r\nETag: \"p{part}a{attempt}\"\r\nContent-Length: 0\r\n\r\n"
            ),
            Reply::Refuse => {
                let body = "<Error><Code>AccessDenied</Code><Message>No</Message></Error>";
                write!(
                    out,
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
            }
            Reply::Drop => return,
            Reply::Hang => {
                // Kept open, never answered: closed from the other end.
                let _ = std::io::copy(&mut reader, &mut std::io::sink());
                return;
            }
        };
        if written.is_err() {
            return;
        }
    }
}

fn upload(endpoint: &str, cancel: &AtomicBool, stall: Duration) -> (Result<Vec<String>>, u64) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big.bin");
    std::fs::write(&file, vec![7u8; usize::try_from(PART).unwrap() + 1]).unwrap();
    let client = Client::new(&profile_at(endpoint, None), None).unwrap();
    let upload = Upload {
        client: &client,
        namespace: "bucket",
        key: "big.bin",
        id: "up",
        file: &file,
        size: PART + 1,
        moving: &Moved::now(),
    };
    let mut told = 0;
    let sent = send_within(&upload, cancel, stall, PARTS_AT_ONCE, &mut |bytes| {
        told = bytes;
    });
    (sent, told)
}

#[test]
fn a_stalled_part_goes_again_on_a_fresh_connection() {
    let (endpoint, seen) = serve(|part, attempt| match (part, attempt) {
        (2, 1) => Reply::Hang,
        _ => Reply::Take,
    });
    let started = Instant::now();
    // Long enough that the full part never stalls beside the other tests.
    let (sent, told) = upload(&endpoint, &AtomicBool::new(false), Duration::from_secs(1));
    assert_eq!(sent.unwrap(), ["\"p1a1\"", "\"p2a2\""]);
    assert_eq!(told, PART + 1, "the stalled try's bytes counted once");
    assert_eq!(seen.lock().unwrap().get(&2), Some(&2));
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_part_that_keeps_stalling_fails_the_upload_and_says_why() {
    let (endpoint, seen) = serve(|part, _| match part {
        2 => Reply::Hang,
        _ => Reply::Take,
    });
    let (sent, _) = upload(
        &endpoint,
        &AtomicBool::new(false),
        Duration::from_millis(200),
    );
    let error = sent.unwrap_err();
    assert!(
        matches!(&error, Error::Connection(m) if m.contains("stalled")),
        "{error}"
    );
    assert_eq!(seen.lock().unwrap().get(&2), Some(&ATTEMPTS));
}

#[test]
fn a_refused_part_is_not_sent_again() {
    let (endpoint, seen) = serve(|part, _| match part {
        1 => Reply::Refuse,
        _ => Reply::Take,
    });
    let (sent, _) = upload(&endpoint, &AtomicBool::new(false), Duration::from_secs(5));
    assert!(matches!(sent, Err(Error::Query(_))), "{sent:?}");
    assert_eq!(seen.lock().unwrap().get(&1), Some(&1));
}

#[test]
fn cancel_stops_a_part_the_server_holds() {
    let (endpoint, _) = serve(|_, _| Reply::Hang);
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let (sent, _) = thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(300));
            cancel.store(true, Ordering::Relaxed);
        });
        upload(&endpoint, &cancel, Duration::from_secs(60))
    });
    assert!(matches!(sent, Err(Error::Cancelled)), "{sent:?}");
    assert!(started.elapsed() < Duration::from_secs(5), "at once");
}

#[test]
fn a_dropped_connection_sends_the_part_again() {
    let (endpoint, seen) = serve(|part, attempt| match (part, attempt) {
        (2, 1) => Reply::Drop,
        _ => Reply::Take,
    });
    let (sent, _) = upload(&endpoint, &AtomicBool::new(false), Duration::from_secs(5));
    assert_eq!(sent.unwrap(), ["\"p1a1\"", "\"p2a2\""]);
    assert_eq!(seen.lock().unwrap().get(&2), Some(&2));
}

#[test]
fn a_refusal_ends_the_upload_at_once_while_another_part_hangs() {
    let (endpoint, _) = serve(|part, _| match part {
        1 => Reply::Hang,
        _ => Reply::Refuse,
    });
    let started = Instant::now();
    let (sent, _) = upload(&endpoint, &AtomicBool::new(false), Duration::from_secs(60));
    assert!(matches!(sent, Err(Error::Query(_))), "{sent:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the hung part closed, not waited for"
    );
}

struct SlowLink<'a> {
    api: &'a str,
    names: Vec<&'static str>,
}

impl SlowLink<'_> {
    fn on(api: &str, delay: u32, rate: u32) -> SlowLink<'_> {
        let agent = ureq::Agent::new_with_defaults();
        let mut link = SlowLink {
            api,
            names: Vec::new(),
        };
        for (name, kind, stream, attributes) in [
            (
                "delay-up",
                "latency",
                "upstream",
                format!(r#"{{"latency":{delay}}}"#),
            ),
            (
                "delay-down",
                "latency",
                "downstream",
                format!(r#"{{"latency":{delay}}}"#),
            ),
            (
                "cap-up",
                "bandwidth",
                "upstream",
                format!(r#"{{"rate":{rate}}}"#),
            ),
        ] {
            let toxic = format!(
                r#"{{"name":"{name}","type":"{kind}","stream":"{stream}","attributes":{attributes}}}"#
            );
            agent
                .post(format!("{api}/proxies/minio/toxics"))
                .header("Content-Type", "application/json")
                .send(toxic.as_str())
                .expect("Toxiproxy takes the toxic");
            link.names.push(name);
        }
        link
    }
}

impl Drop for SlowLink<'_> {
    fn drop(&mut self) {
        let agent = ureq::Agent::new_with_defaults();
        for name in &self.names {
            let _ = agent
                .delete(format!("{}/proxies/minio/toxics/{name}", self.api))
                .call();
        }
    }
}

/**
 * `KAGI_TEST_S3_SLOW` names an endpoint behind Toxiproxy,
 * `KAGI_TEST_TOXIPROXY` its API (see the module docs).
 */
#[test]
#[ignore = "needs an S3 endpoint behind Toxiproxy: set KAGI_TEST_S3_SLOW and KAGI_TEST_TOXIPROXY"]
fn parts_at_once_beat_one_at_a_time_on_a_slow_link() {
    let (endpoint, key, secret) = crate::s3::tests::server_from("KAGI_TEST_S3_SLOW");
    let api = std::env::var("KAGI_TEST_TOXIPROXY").expect("KAGI_TEST_TOXIPROXY");
    let client = Client::new(&profile_at(&endpoint, Some(&key)), Some(&secret)).unwrap();
    let size = 8 * PART;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bench.bin");
    std::fs::File::create(&file).unwrap().set_len(size).unwrap();
    let _slow = SlowLink::on(&api, 25, 8 * 1024);
    let mut took = Vec::new();
    for at_once in [1, PARTS_AT_ONCE] {
        let id = client.start_upload("sandbox", "bench.bin").unwrap();
        let upload = Upload {
            client: &client,
            namespace: "sandbox",
            key: "bench.bin",
            id: &id,
            file: &file,
            size,
            moving: &Moved::now(),
        };
        let started = Instant::now();
        let sent = send_within(
            &upload,
            &AtomicBool::new(false),
            STALL,
            at_once,
            &mut |_| {},
        );
        let elapsed = started.elapsed();
        client.abort_upload("sandbox", "bench.bin", &id).unwrap();
        assert_eq!(sent.unwrap().len(), 8);
        eprintln!(
            "{at_once} at once: {elapsed:.1?}, {:.1} MB/s",
            size as f64 / 1e6 / elapsed.as_secs_f64()
        );
        took.push(elapsed);
    }
    assert!(
        took[1] * 2 < took[0],
        "four at once at least twice as fast: {took:?}"
    );
}
