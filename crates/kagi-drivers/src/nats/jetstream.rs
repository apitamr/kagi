/*!
 * `JetStream` through its JSON API (`$JS.API.…`, or a domain's
 * `$JS.<domain>.API`): streams read through an ephemeral pull consumer that
 * acknowledges nothing, so reading changes no one's progress.
 */

use std::time::Duration;

use base64::Engine as _;
use jiff::Timestamp;
use kagi_core::{Error, Result};
use serde_json::{Value as Json, json};

use super::{
    link::{Link, Replies},
    proto::{Headers, Msg},
};

const ANSWER_WITHIN: Duration = Duration::from_secs(10);
const PULL_WITHIN: Duration = Duration::from_secs(10);
const PULL_BATCH: usize = 1_000;
/// How long an ephemeral consumer outlives its last pull, should its delete be lost.
const CONSUMER_IDLE_NANOS: u64 = 30_000_000_000;
/// The prefix of a key-value bucket's stream.
pub(super) const KV_PREFIX: &str = "KV_";
/// The prefix of an object store's stream.
pub(super) const OBJECT_PREFIX: &str = "OBJ_";

/// A stream as `STREAM.INFO` describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct StreamInfo {
    pub(super) name: String,
    pub(super) subjects: Vec<String>,
    pub(super) storage: String,
    pub(super) retention: String,
    pub(super) replicas: u64,
    pub(super) messages: u64,
    pub(super) bytes: u64,
    pub(super) first_seq: u64,
    pub(super) last_seq: u64,
    pub(super) consumers: u64,
    pub(super) subjects_count: u64,
    pub(super) description: Option<String>,
    /// When it was made, telling one made again under the same name apart.
    pub(super) created: String,
}

/// What changes whenever a stream's messages do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StreamMark {
    created: String,
    first_seq: u64,
    last_seq: u64,
    messages: u64,
}

impl StreamInfo {
    /// Where its messages stand.
    pub(super) fn mark(&self) -> StreamMark {
        StreamMark {
            created: self.created.clone(),
            first_seq: self.first_seq,
            last_seq: self.last_seq,
            messages: self.messages,
        }
    }

    fn read(json: &Json) -> Self {
        let config = &json["config"];
        let state = &json["state"];
        let n = |v: &Json| v.as_u64().unwrap_or(0);
        Self {
            name: config["name"].as_str().unwrap_or_default().to_owned(),
            subjects: config["subjects"].as_array().map_or_default(|subjects| {
                subjects
                    .iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            }),
            storage: config["storage"].as_str().unwrap_or_default().to_owned(),
            retention: config["retention"].as_str().unwrap_or_default().to_owned(),
            replicas: n(&config["num_replicas"]),
            messages: n(&state["messages"]),
            bytes: n(&state["bytes"]),
            first_seq: n(&state["first_seq"]),
            last_seq: n(&state["last_seq"]),
            consumers: n(&state["consumer_count"]),
            subjects_count: n(&state["num_subjects"]),
            description: config["description"].as_str().map(str::to_owned),
            created: json["created"].as_str().unwrap_or_default().to_owned(),
        }
    }
}

/// A message a stream holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Stored {
    pub(super) seq: u64,
    pub(super) subject: String,
    pub(super) time: Option<Timestamp>,
    pub(super) headers: Vec<(String, String)>,
    pub(super) payload: Vec<u8>,
}

impl Stored {
    /// Its header `name`'s value, ignoring case.
    pub(super) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Where a read starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum From {
    Seq(u64),
    /// The last message of each subject (a bucket's keys).
    LastPerSubject,
}

/// What a publish the stream acknowledged says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PubAck {
    pub(super) stream: String,
    pub(super) seq: u64,
}

/// `JetStream` calls over one connection.
#[derive(Clone, Copy)]
pub(super) struct JetStream<'a> {
    pub(super) link: &'a Link,
    pub(super) cancelled: &'a dyn Fn() -> bool,
    /// The API's prefix: `$JS.API`, or a domain's `$JS.<domain>.API`.
    pub(super) api: &'a str,
}

/// The API prefix for `domain`, else the account's own.
pub(super) fn api_prefix(domain: Option<&str>) -> String {
    match domain {
        Some(domain) => format!("$JS.{domain}.API"),
        None => "$JS.API".to_owned(),
    }
}

impl JetStream<'_> {
    /**
     * The answer to API call `what` (`STREAM.INFO.ORDERS`) with `body`.
     *
     * # Errors
     * [`Error::Query`] when the account has no `JetStream`, or the API refuses.
     */
    pub(super) fn api(&self, what: &str, body: &Json) -> Result<Json> {
        let payload = if body.is_null() {
            Vec::new()
        } else {
            body.to_string().into_bytes()
        };
        let replies = self
            .link
            .ask(&format!("{}.{what}", self.api), None, &payload)?;
        let reply = replies.next(ANSWER_WITHIN, self.cancelled)?;
        answer(&reply)
    }

    /**
     * Whether this account has `JetStream`: no one answering its API says not.
     *
     * # Errors
     * As [`Self::api`]'s otherwise (a timeout, a reconnect, a Stop).
     */
    pub(super) fn enabled(&self) -> Result<bool> {
        match self.api("INFO", &Json::Null) {
            Ok(_) => Ok(true),
            Err(Error::Query(why)) if why.starts_with(NO_RESPONDERS) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /**
     * Every stream, by name.
     *
     * # Errors
     * As [`Self::api`]'s.
     */
    pub(super) fn streams(&self) -> Result<Vec<StreamInfo>> {
        let mut streams = Vec::new();
        loop {
            let page = self.api("STREAM.LIST", &json!({ "offset": streams.len() }))?;
            let listed = page["streams"].as_array().cloned().unwrap_or_default();
            if listed.is_empty() {
                break;
            }
            streams.extend(listed.iter().map(StreamInfo::read));
            let total = page["total"].as_u64().unwrap_or(0);
            if streams.len() as u64 >= total {
                break;
            }
        }
        streams.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(streams)
    }

    /**
     * Stream `name`.
     *
     * # Errors
     * As [`Self::api`]'s, its description saying the stream isn't there.
     */
    pub(super) fn stream(&self, name: &str) -> Result<StreamInfo> {
        Ok(StreamInfo::read(
            &self.api(&format!("STREAM.INFO.{name}"), &Json::Null)?,
        ))
    }

    /**
     * The message `query` finds in `stream` (`{"seq": 5}`); `None` where there is none.
     *
     * # Errors
     * As [`Self::api`]'s.
     */
    pub(super) fn message(&self, stream: &str, query: &Json) -> Result<Option<Stored>> {
        match self.api(&format!("STREAM.MSG.GET.{stream}"), query) {
            Ok(answer) => Ok(Some(stored_of(&answer["message"]))),
            Err(Error::Query(why)) if why.contains("no message found") => Ok(None),
            Err(error) => Err(error),
        }
    }

    /**
     * Up to `max` messages of `stream` from `from`, of subjects `filter` matches, in order.
     *
     * # Errors
     * As [`Self::api`]'s, or the server stopping mid-batch.
     */
    pub(super) fn read(
        &self,
        stream: &str,
        from: From,
        filter: Option<&str>,
        max: usize,
    ) -> Result<Vec<Stored>> {
        let mut out = Vec::new();
        self.read_each(stream, from, filter, max, &mut |stored| {
            out.push(stored);
            Ok(())
        })?;
        Ok(out)
    }

    /**
     * [`Self::read`], each message handed to `each` as it arrives rather than kept.
     *
     * # Errors
     * As [`Self::read`]'s, or `each`'s own.
     */
    pub(super) fn read_each(
        &self,
        stream: &str,
        from: From,
        filter: Option<&str>,
        max: usize,
        each: &mut dyn FnMut(Stored) -> Result<()>,
    ) -> Result<()> {
        if max == 0 {
            return Ok(());
        }
        let mut config = json!({
            "ack_policy": "none",
            "inactive_threshold": CONSUMER_IDLE_NANOS,
            "mem_storage": true,
            "num_replicas": 1,
        });
        match from {
            From::Seq(seq) => {
                config["deliver_policy"] = json!("by_start_sequence");
                config["opt_start_seq"] = json!(seq.max(1));
            }
            From::LastPerSubject => config["deliver_policy"] = json!("last_per_subject"),
        }
        if let Some(filter) = filter {
            config["filter_subject"] = json!(filter);
        }
        let created = self.api(
            &format!("CONSUMER.CREATE.{stream}"),
            &json!({ "stream_name": stream, "config": config }),
        )?;
        let consumer = created["name"]
            .as_str()
            .ok_or_else(|| Error::Query("The server named no consumer".into()))?
            .to_owned();
        let mut pending = created["num_pending"].as_u64().unwrap_or(u64::MAX);
        let result = self.pull(stream, &consumer, max, &mut pending, each);
        // Its idle limit removes it should this be lost.
        let _ = self.link.ask(
            &format!("{}.CONSUMER.DELETE.{stream}.{consumer}", self.api),
            None,
            b"",
        );
        result
    }

    fn pull(
        &self,
        stream: &str,
        consumer: &str,
        max: usize,
        pending: &mut u64,
        each: &mut dyn FnMut(Stored) -> Result<()>,
    ) -> Result<()> {
        let mut done = 0;
        while done < max && *pending > 0 {
            let batch = (max - done).min(PULL_BATCH);
            let replies = self.link.ask_many(
                &format!("{}.CONSUMER.MSG.NEXT.{stream}.{consumer}", self.api),
                json!({ "batch": batch, "no_wait": true })
                    .to_string()
                    .as_bytes(),
            )?;
            let mut got = 0;
            while got < batch {
                if (self.cancelled)() {
                    return Err(Error::Cancelled);
                }
                let msg = replies.next(PULL_WITHIN, self.cancelled)?;
                match msg.status() {
                    // The batch ended early: nothing more for now.
                    Some(404 | 408 | 409) => {
                        *pending = 0;
                        break;
                    }
                    Some(100) => continue,
                    Some(code) => {
                        let why = msg.headers.as_ref().map_or("", |h| h.description.as_str());
                        return Err(Error::Query(format!("The stream answered {code} {why}")));
                    }
                    None => {}
                }
                let meta = Delivery::of(msg.reply.as_deref().unwrap_or_default());
                *pending = meta.map_or(*pending, |m| m.pending);
                each(Stored {
                    seq: meta.map_or(0, |m| m.seq),
                    time: meta.and_then(|m| Timestamp::from_nanosecond(m.nanos.into()).ok()),
                    subject: msg.subject,
                    headers: msg.headers.map_or_default(|h| h.fields),
                    payload: msg.payload,
                })?;
                got += 1;
                done += 1;
                if *pending == 0 {
                    break;
                }
            }
        }
        Ok(())
    }

    /**
     * Publishes to `subject` and waits for the stream holding it to acknowledge.
     *
     * # Errors
     * [`Error::Query`] when no stream holds the subject, or the stream refuses.
     */
    pub(super) fn publish(
        &self,
        subject: &str,
        headers: Option<&Headers>,
        payload: &[u8],
    ) -> Result<PubAck> {
        self.acked(self.send(subject, headers, payload)?)
    }

    /**
     * Publishes without waiting, so several can be in flight; [`Self::acked`] waits.
     *
     * # Errors
     * As [`Link::ask`]'s.
     */
    pub(super) fn send(
        &self,
        subject: &str,
        headers: Option<&Headers>,
        payload: &[u8],
    ) -> Result<Sent<'_>> {
        Ok(Sent {
            replies: self.link.ask(subject, headers, payload)?,
            subject: subject.to_owned(),
        })
    }

    /**
     * The acknowledgement of publish `sent`.
     *
     * # Errors
     * As [`Self::publish`]'s.
     */
    pub(super) fn acked(&self, sent: Sent) -> Result<PubAck> {
        self.acked_within(sent, ANSWER_WITHIN)
    }

    /**
     * [`Self::acked`], waiting up to `within`.
     *
     * # Errors
     * As [`Self::publish`]'s.
     */
    pub(super) fn acked_within(&self, sent: Sent, within: Duration) -> Result<PubAck> {
        let reply = sent.replies.next(within, self.cancelled)?;
        let answer = answer(&reply).map_err(|error| match error {
            Error::Query(why) if why.starts_with(NO_RESPONDERS) => Error::Query(format!(
                "No stream holds {}, so nothing acknowledged it",
                sent.subject
            )),
            other => other,
        })?;
        Ok(PubAck {
            stream: answer["stream"].as_str().unwrap_or_default().to_owned(),
            seq: answer["seq"].as_u64().unwrap_or(0),
        })
    }
}

/// A publish sent, its acknowledgement not yet read.
pub(super) struct Sent<'a> {
    replies: Replies<'a>,
    subject: String,
}

/// How a 503 reads: nothing answers the subject.
const NO_RESPONDERS: &str = "No one answers";

fn answer(reply: &Msg) -> Result<Json> {
    if reply.status() == Some(503) {
        return Err(Error::Query(format!(
            "{NO_RESPONDERS}: JetStream isn't enabled for this account"
        )));
    }
    let json: Json = serde_json::from_slice(&reply.payload).map_err(|error| {
        Error::Query(format!("JetStream answered something unreadable: {error}"))
    })?;
    if let Some(error) = json.get("error") {
        let why = error["description"].as_str().unwrap_or("an error");
        return Err(Error::Query(format!("JetStream refused: {why}")));
    }
    Ok(json)
}

/// A message as `STREAM.MSG.GET` returns it.
fn stored_of(message: &Json) -> Stored {
    let bytes = |key: &str| {
        message[key]
            .as_str()
            .and_then(|text| base64::engine::general_purpose::STANDARD.decode(text).ok())
            .unwrap_or_default()
    };
    let headers = bytes("hdrs");
    let headers = (!headers.is_empty())
        .then(|| Headers::read(&headers).ok())
        .flatten()
        .map_or_default(|h| h.fields);
    Stored {
        seq: message["seq"].as_u64().unwrap_or(0),
        subject: message["subject"].as_str().unwrap_or_default().to_owned(),
        time: message["time"].as_str().and_then(|t| t.parse().ok()),
        headers,
        payload: bytes("data"),
    }
}

/**
 * A delivery's reply subject:
 * `$JS.ACK.<stream>.<consumer>.<delivered>.<seq>.<cseq>.<nanos>.<pending>`,
 * or the newer form with a domain and an account before the stream and a token after.
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Delivery {
    seq: u64,
    nanos: i64,
    pending: u64,
}

impl Delivery {
    fn of(reply: &str) -> Option<Self> {
        let tokens: Vec<&str> = reply.split('.').collect();
        if tokens.first() != Some(&"$JS") || tokens.get(1) != Some(&"ACK") {
            return None;
        }
        let at = match tokens.len() {
            9 => 5,
            n if n >= 12 => 7,
            _ => return None,
        };
        Some(Self {
            seq: tokens.get(at)?.parse().ok()?,
            nanos: tokens.get(at + 2)?.parse().ok()?,
            pending: tokens.get(at + 3)?.parse().ok()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deliveries_read_both_reply_forms() {
        assert_eq!(
            Delivery::of("$JS.ACK.ORDERS.c1.1.42.1.1700000000000000000.7"),
            Some(Delivery {
                seq: 42,
                nanos: 1_700_000_000_000_000_000,
                pending: 7
            })
        );
        assert_eq!(
            Delivery::of("$JS.ACK.hub.ACC.ORDERS.c1.1.42.1.1700000000000000000.0.tok"),
            Some(Delivery {
                seq: 42,
                nanos: 1_700_000_000_000_000_000,
                pending: 0
            })
        );
        assert_eq!(Delivery::of("_INBOX.x.1"), None);
    }

    #[test]
    fn answers_carry_errors_and_streams_read_leniently() {
        let reply = Msg {
            payload: br#"{"error":{"code":404,"description":"stream not found"}}"#.to_vec(),
            ..Msg::default()
        };
        assert_eq!(
            answer(&reply).unwrap_err(),
            Error::Query("JetStream refused: stream not found".into())
        );
        let info = StreamInfo::read(&json!({
            "config": {"name": "ORDERS", "subjects": ["orders.>"], "storage": "file"},
            "state": {"messages": 3, "first_seq": 5, "last_seq": 7}
        }));
        assert_eq!(info.name, "ORDERS");
        assert_eq!(info.subjects, ["orders.>"]);
        assert_eq!((info.first_seq, info.last_seq, info.messages), (5, 7, 3));
        let stored = stored_of(&json!({
            "subject": "a", "seq": 2, "data": "aGk=", "time": "2026-11-07T10:00:00Z",
            "hdrs": "TkFUUy8xLjANCktWLU9wZXJhdGlvbjogREVMDQoNCg=="
        }));
        assert_eq!(stored.payload, b"hi");
        assert_eq!(stored.header("kv-operation"), Some("DEL"));
        assert!(stored.time.is_some());
    }
}
