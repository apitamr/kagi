/*!
 * NATS's text protocol: the server's ops read from a byte buffer, the client's
 * written out. A header status marks the server's own replies (503: no one
 * answers; 404 and 408: a pull's batch ended).
 */

use serde::{Deserialize, Serialize};

/// The longest control line taken: past it, the server isn't speaking NATS.
const MAX_CONTROL_LINE: usize = 64 * 1024;

/// What the server says of itself on connecting.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)] // The protocol's own flags.
pub(super) struct Info {
    pub(super) server_id: String,
    pub(super) server_name: String,
    pub(super) version: String,
    /// The largest payload it takes, in bytes.
    pub(super) max_payload: i64,
    pub(super) headers: bool,
    pub(super) jetstream: bool,
    pub(super) tls_required: bool,
    pub(super) tls_available: bool,
    pub(super) auth_required: bool,
    /// What a client signing in with an `NKey` signs.
    pub(super) nonce: String,
}

/// What the client says of itself, and how it signs in.
#[derive(Debug, Clone, Serialize)]
#[allow(clippy::struct_excessive_bools)] // The protocol's own flags.
pub(super) struct Connect {
    pub(super) verbose: bool,
    pub(super) pedantic: bool,
    pub(super) tls_required: bool,
    pub(super) name: String,
    pub(super) lang: &'static str,
    pub(super) version: &'static str,
    pub(super) protocol: u8,
    pub(super) headers: bool,
    /// A request to a subject no one answers gets a 503 at once.
    pub(super) no_responders: bool,
    /// Its own publishes come back to its subscriptions, so they show.
    pub(super) echo: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pass: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) auth_token: Option<String>,
    /// A credentials file's user JWT.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) jwt: Option<String>,
    /// The public `NKey`, signing in with a seed alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) nkey: Option<String>,
    /// The server's nonce signed with the `NKey`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sig: Option<String>,
}

/// A message's headers: the status line's code and description, and the fields in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Headers {
    pub(super) status: Option<u16>,
    pub(super) description: String,
    pub(super) fields: Vec<(String, String)>,
}

impl Headers {
    /// Fields `fields`, no status.
    pub(super) fn of(fields: &[(&str, &str)]) -> Self {
        Self {
            status: None,
            description: String::new(),
            fields: fields
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    /// The block as it goes on the wire, the blank line ending it included.
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut out = b"NATS/1.0".to_vec();
        if let Some(status) = self.status {
            out.extend_from_slice(format!(" {status}").as_bytes());
            if !self.description.is_empty() {
                out.push(b' ');
                out.extend_from_slice(self.description.as_bytes());
            }
        }
        out.extend_from_slice(b"\r\n");
        for (key, value) in &self.fields {
            out.extend_from_slice(key.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(value.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out
    }

    /// Reads a header block.
    pub(super) fn read(block: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(block).map_err(|_| "headers that aren't UTF-8")?;
        let mut lines = text.split("\r\n");
        let first = lines.next().unwrap_or_default();
        let rest = first
            .strip_prefix("NATS/1.0")
            .ok_or_else(|| format!("headers starting {first:?}"))?
            .trim();
        let (status, description) = match rest.split_once(' ') {
            Some((code, text)) => (code.parse().ok(), text.trim().to_owned()),
            None if rest.is_empty() => (None, String::new()),
            None => (rest.parse().ok(), String::new()),
        };
        let fields = lines
            .filter(|line| !line.is_empty())
            .filter_map(|line| line.split_once(':'))
            .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
            .collect();
        Ok(Self {
            status,
            description,
            fields,
        })
    }
}

/// A message delivered to a subscription.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Msg {
    pub(super) subject: String,
    pub(super) sid: u64,
    pub(super) reply: Option<String>,
    pub(super) headers: Option<Headers>,
    pub(super) payload: Vec<u8>,
}

impl Msg {
    /// The status the server set, where it made the message itself.
    pub(super) fn status(&self) -> Option<u16> {
        self.headers.as_ref().and_then(|h| h.status)
    }
}

/// One thing the server said.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Op {
    Info(Box<InfoLine>),
    Msg(Msg),
    Ping,
    Pong,
    Ok,
    Err(String),
}

/// `INFO`'s JSON as received, read on demand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct InfoLine(pub(super) String);

impl InfoLine {
    /// The server's facts.
    pub(super) fn read(&self) -> Result<Info, String> {
        serde_json::from_str(&self.0).map_err(|error| format!("INFO: {error}"))
    }
}

/**
 * The first whole op in `input` and the bytes it took; `None` until one has all arrived.
 *
 * # Errors
 * A description when the bytes aren't NATS's protocol.
 */
pub(super) fn parse(input: &[u8]) -> Result<Option<(Op, usize)>, String> {
    let Some(end) = input.windows(2).position(|w| w == b"\r\n") else {
        return if input.len() > MAX_CONTROL_LINE {
            Err("a line too long".into())
        } else {
            Ok(None)
        };
    };
    let line = std::str::from_utf8(&input[..end]).map_err(|_| "a line that isn't UTF-8")?;
    let after = end + 2;
    let (verb, rest) = line.split_once([' ', '\t']).unwrap_or((line, ""));
    let rest = rest.trim();
    let op = match verb.to_ascii_uppercase().as_str() {
        "PING" => Op::Ping,
        "PONG" => Op::Pong,
        "+OK" => Op::Ok,
        "-ERR" => Op::Err(rest.trim_matches('\'').to_owned()),
        "INFO" => Op::Info(Box::new(InfoLine(rest.to_owned()))),
        "MSG" | "HMSG" => {
            let with_headers = verb.eq_ignore_ascii_case("HMSG");
            let args: Vec<&str> = rest.split_whitespace().collect();
            let sizes = if with_headers { 2 } else { 1 };
            if args.len() < 2 + sizes || args.len() > 3 + sizes {
                return Err(format!("a {verb} line of {} words", args.len()));
            }
            let number = |word: &str| {
                word.parse::<usize>()
                    .map_err(|_| format!("{verb} with a size of {word:?}"))
            };
            let total = number(args[args.len() - 1])?;
            let header_size = if with_headers {
                number(args[args.len() - 2])?
            } else {
                0
            };
            if header_size > total {
                return Err(format!("{verb} with headers larger than the message"));
            }
            let reply = (args.len() == 3 + sizes).then(|| args[2].to_owned());
            let sid = args[1]
                .parse()
                .map_err(|_| format!("{verb} for subscription {:?}", args[1]))?;
            // A size past what memory could hold is no NATS server's.
            let needed = after
                .checked_add(total)
                .and_then(|n| n.checked_add(2))
                .ok_or_else(|| format!("{verb} with a size of {total}"))?;
            if input.len() < needed {
                return Ok(None);
            }
            let body = &input[after..after + total];
            if &input[after + total..needed] != b"\r\n" {
                return Err(format!("{verb} longer than it said"));
            }
            let headers = with_headers
                .then(|| Headers::read(&body[..header_size]))
                .transpose()?;
            return Ok(Some((
                Op::Msg(Msg {
                    subject: args[0].to_owned(),
                    sid,
                    reply,
                    headers,
                    payload: body[header_size..].to_vec(),
                }),
                needed,
            )));
        }
        _ => return Err(format!("{verb:?} where an op was expected")),
    };
    Ok(Some((op, after)))
}

/// `CONNECT` then a `PING`, whose `PONG` says the server took it.
pub(super) fn connect(connect: &Connect) -> Vec<u8> {
    let json = serde_json::to_string(connect).unwrap_or_default();
    format!("CONNECT {json}\r\nPING\r\n").into_bytes()
}

/// A message to `subject`, answered on `reply` where given.
pub(super) fn publish(
    subject: &str,
    reply: Option<&str>,
    headers: Option<&Headers>,
    payload: &[u8],
) -> Vec<u8> {
    let reply = reply.map_or_default(|r| format!(" {r}"));
    let mut out = match headers {
        Some(headers) => {
            let block = headers.encode();
            let mut out = format!(
                "HPUB {subject}{reply} {} {}\r\n",
                block.len(),
                block.len() + payload.len()
            )
            .into_bytes();
            out.extend_from_slice(&block);
            out
        }
        None => format!("PUB {subject}{reply} {}\r\n", payload.len()).into_bytes(),
    };
    out.reserve(payload.len() + 2);
    out.extend_from_slice(payload);
    out.extend_from_slice(b"\r\n");
    out
}

/// A subscription to `subject` (in `queue`'s group, where given) as `sid`.
pub(super) fn subscribe(subject: &str, queue: Option<&str>, sid: u64) -> Vec<u8> {
    match queue {
        Some(queue) => format!("SUB {subject} {queue} {sid}\r\n"),
        None => format!("SUB {subject} {sid}\r\n"),
    }
    .into_bytes()
}

/// Ends subscription `sid`.
pub(super) fn unsubscribe(sid: u64) -> Vec<u8> {
    format!("UNSUB {sid}\r\n").into_bytes()
}

/// A ping, the server's pong answering it.
pub(super) const PING: &[u8] = b"PING\r\n";
/// The answer to the server's ping.
pub(super) const PONG: &[u8] = b"PONG\r\n";

/// Why `subject` can't be published to (`wildcards` false) or subscribed to.
pub(super) fn subject_problem(subject: &str, wildcards: bool) -> Option<String> {
    if subject.is_empty() {
        return Some("A subject can't be empty".into());
    }
    if subject.chars().any(char::is_whitespace) {
        return Some(format!("{subject:?}: a subject has no spaces"));
    }
    let tokens: Vec<&str> = subject.split('.').collect();
    if tokens.iter().any(|t| t.is_empty()) {
        return Some(format!("{subject:?}: a subject has no empty parts"));
    }
    for (i, token) in tokens.iter().enumerate() {
        let wild = *token == "*" || *token == ">";
        if wild && !wildcards {
            return Some(format!("{subject:?}: publish to a subject without * or >"));
        }
        if *token == ">" && i + 1 != tokens.len() {
            return Some(format!("{subject:?}: > can only end a subject"));
        }
        if !wild && (token.contains('*') || token.contains('>')) && wildcards {
            return Some(format!("{subject:?}: * and > stand alone between dots"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_parse_once_whole() {
        assert_eq!(parse(b"PI").unwrap(), None);
        assert_eq!(parse(b"PING\r\nPONG").unwrap(), Some((Op::Ping, 6)));
        assert_eq!(
            parse(b"-ERR 'Authorization Violation'\r\n").unwrap(),
            Some((Op::Err("Authorization Violation".into()), 32))
        );
        let info =
            parse(b"INFO {\"server_id\":\"x\",\"jetstream\":true,\"max_payload\":1048576}\r\n")
                .unwrap()
                .unwrap();
        let Op::Info(line) = info.0 else { panic!() };
        let info = line.read().unwrap();
        assert!(info.jetstream);
        assert_eq!(info.max_payload, 1_048_576);
        assert!(parse(b"WHAT\r\n").is_err());
    }

    #[test]
    fn messages_with_and_without_headers() {
        let input = b"MSG orders.eu 7 _INBOX.a.1 5\r\nhello\r\nPING\r\n";
        assert_eq!(parse(&input[..20]).unwrap(), None);
        assert_eq!(
            parse(&input[..36]).unwrap(),
            None,
            "the payload hasn't all come"
        );
        let (op, used) = parse(input).unwrap().unwrap();
        assert_eq!(used, input.len() - 6);
        assert_eq!(
            op,
            Op::Msg(Msg {
                subject: "orders.eu".into(),
                sid: 7,
                reply: Some("_INBOX.a.1".into()),
                headers: None,
                payload: b"hello".to_vec(),
            })
        );
        let block = b"NATS/1.0 503\r\n\r\n";
        let input = format!("HMSG _INBOX.a.2 1 {} {}\r\n", block.len(), block.len());
        let mut input = input.into_bytes();
        input.extend_from_slice(block);
        input.extend_from_slice(b"\r\n");
        let Some((Op::Msg(msg), _)) = parse(&input).unwrap() else {
            panic!()
        };
        assert_eq!(msg.status(), Some(503));
        assert_eq!(msg.payload, b"");
        assert!(
            parse(b"MSG a 1 3\r\nabcd\r\n").is_err(),
            "longer than it said"
        );
        assert!(
            parse(b"MSG a 1 18446744073709551615\r\n").is_err(),
            "a size that can't be"
        );
    }

    #[test]
    fn headers_go_out_and_come_back() {
        let headers = Headers::of(&[("KV-Operation", "DEL"), ("Nats-Msg-Id", "x y")]);
        let encoded = headers.encode();
        assert!(encoded.ends_with(b"\r\n\r\n"));
        let decoded = Headers::read(&encoded).unwrap();
        assert_eq!(decoded, headers);
        let status = Headers::read(b"NATS/1.0 404 No Messages\r\n\r\n").unwrap();
        assert_eq!(status.status, Some(404));
        assert_eq!(status.description, "No Messages");
        let out = publish("a.b", Some("r"), Some(&headers), b"xy");
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with(&format!(
            "HPUB a.b r {} {}\r\n",
            encoded.len(),
            encoded.len() + 2
        )));
        assert_eq!(publish("a", None, None, b""), b"PUB a 0\r\n\r\n");
    }

    #[test]
    fn subjects_are_checked() {
        assert_eq!(subject_problem("orders.eu", false), None);
        assert!(subject_problem("orders.*", false).is_some());
        assert_eq!(subject_problem("orders.*.>", true), None);
        assert!(subject_problem("orders.>.x", true).is_some());
        assert!(subject_problem("a..b", true).is_some());
        assert!(subject_problem("a b", true).is_some());
        assert!(subject_problem("a.b*", true).is_some());
    }
}
