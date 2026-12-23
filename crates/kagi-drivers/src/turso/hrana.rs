/*!
 * The Hrana protocol over HTTP (`POST /v3/pipeline`): pipelines on a stream the server names by a baton.
 * The server drops a stream idle for about ten seconds, so one holding a transaction is kept alive ([`Link::keep_alive`]).
 *
 * A request runs on a thread of its own, so Stop returns at once and gives the stream up: HTTP can't stop a statement.
 */

use std::{
    sync::{
        Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use base64::{
    Engine as _,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use kagi_core::{
    Canceller, Column, ConnectionProfile, Engine, EngineForm, Error, Result, ResultSet, TlsMode,
    Value,
};
use serde_json::{Value as Json, json};
use ureq::Agent;

use crate::net::ureq_tls::{
    Waited, client_config, tls_config, tunnelled_agent, url_host, wait_for,
};

const WATCH_EVERY: Duration = Duration::from_millis(50);

/// How long the keep-alive's and closing requests may take, so a stalled server doesn't hold the stream's turn.
const SHORT: Duration = Duration::from_secs(5);

/// Well inside the ten seconds the server keeps an idle stream.
const KEEP_ALIVE_AFTER: Duration = Duration::from_secs(4);

/// Past it a request opens a new stream rather than be refused first.
const STALE_AFTER: Duration = Duration::from_secs(8);

/// The most an answer may hold, so a runaway result can't take all memory.
const MAX_ANSWER: u64 = 512 * 1024 * 1024;

/// Blobs: padded when sent, either way when read (the server leaves the padding out).
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// The server, and the stream open on it.
pub(super) struct Link {
    agent: Agent,
    /// `http(s)://host:port`, without a path.
    url: String,
    token: Option<String>,
    stream: Mutex<Stream>,
    /// Held while a request is out, so requests (the keep-alive's too) take turns on the stream.
    turn: Mutex<()>,
    /// Set by Stop; looked at while a request waits.
    stop: AtomicBool,
}

#[derive(Default)]
struct Stream {
    /// None before the first request or after the stream was given up.
    baton: Option<String>,
    /// Where the server asked the stream's next requests to go.
    base_url: Option<String>,
    /// Bumped when the stream is given up, so a stopped request's late answer doesn't bring it back.
    generation: u64,
    in_transaction: bool,
    used: Option<Instant>,
}

impl Link {
    /**
     * The server `profile` names, with `token`; through an SSH tunnel TLS still checks the host's name.
     *
     * # Errors
     * [`Error::Connection`] for TLS files that can't be read.
     */
    pub(super) fn new(profile: &ConnectionProfile, token: Option<&str>) -> Result<Self> {
        // Plain HTTP only when asked: Turso is HTTPS, and Prefer means it.
        let mode = profile.tls.mode;
        let secure = mode != TlsMode::Disable;
        let verify = !matches!(mode, TlsMode::Require | TlsMode::Disable);
        let port = profile
            .port
            .or(EngineForm(Engine::Turso).port_for_tls(mode))
            .unwrap_or(443);
        let host = url_host(&profile.host);
        let scheme = if secure { "https" } else { "http" };
        let config = client_config(tls_config(&profile.tls, verify)?).build();
        let agent = tunnelled_agent(config, profile.via);
        Ok(Self {
            agent,
            url: format!("{scheme}://{host}:{port}"),
            token: token.filter(|t| !t.is_empty()).map(str::to_owned),
            stream: Mutex::new(Stream::default()),
            turn: Mutex::new(()),
            stop: AtomicBool::new(false),
        })
    }

    /// Whether a transaction is open on the stream.
    pub(super) fn in_transaction(&self) -> bool {
        lock(&self.stream).in_transaction
    }

    /**
     * Runs `requests` in turn on the stream; each one's result (`response`) or error, in order.
     * Stop reaches it only when `stoppable`; inside a transaction it rolls that back, as the stream goes with it.
     *
     * # Errors
     * [`Error::Cancelled`] when stopped, [`Error::Connection`], [`Error::Lost`] for a transaction the server ended, [`Error::Query`].
     */
    pub(super) fn pipeline(
        &self,
        mut requests: Vec<Json>,
        stoppable: bool,
    ) -> Result<Vec<Result<Json>>> {
        let _turn = lock(&self.turn);
        // A Stop sent for an earlier request is not this one's.
        self.stop.store(false, Ordering::SeqCst);
        requests.push(json!({"type": "get_autocommit"}));
        let mut results = match self.send(&requests, stoppable, None) {
            // Nothing was held on it: a new stream does as well.
            Err(Refusal::StreamGone { held: false }) => self.send(&requests, stoppable, None),
            answer => answer,
        }
        .map_err(Refusal::into_error)?;
        let autocommit = results
            .pop()
            .and_then(Result::ok)
            .and_then(|response| response.get("is_autocommit").and_then(Json::as_bool));
        if let Some(autocommit) = autocommit {
            lock(&self.stream).in_transaction = !autocommit;
        }
        Ok(results)
    }

    /// Touches the stream while it holds a transaction and sits idle, until `link` is dropped.
    pub(super) fn keep_alive(link: Weak<Self>) {
        thread::spawn(move || {
            loop {
                thread::sleep(KEEP_ALIVE_AFTER / 2);
                let Some(link) = link.upgrade() else {
                    return;
                };
                let idle = {
                    let stream = lock(&link.stream);
                    stream.in_transaction
                        && stream
                            .used
                            .is_none_or(|used| used.elapsed() >= KEEP_ALIVE_AFTER)
                };
                // A request out keeps it alive itself.
                if idle && let Ok(_turn) = link.turn.try_lock() {
                    let _ = link.send(&[json!({"type": "get_autocommit"})], false, Some(SHORT));
                }
            }
        });
    }

    /// Closes the stream, as the server would only after a while.
    pub(super) fn close(&self) {
        let _turn = lock(&self.turn);
        if lock(&self.stream).baton.is_some() {
            let _ = self.send(&[json!({"type": "close"})], false, Some(SHORT));
        }
    }

    /// Stopping gives up the stream, so a transaction open on it is rolled back.
    fn send(
        &self,
        requests: &[Json],
        stoppable: bool,
        limit: Option<Duration>,
    ) -> Result<Vec<Result<Json>>, Refusal> {
        let (baton, base_url, generation, held) = {
            let mut stream = lock(&self.stream);
            if !stream.in_transaction && stream.used.is_some_and(|u| u.elapsed() > STALE_AFTER) {
                stream.baton = None;
            }
            (
                stream.baton.clone(),
                stream.base_url.clone(),
                stream.generation,
                stream.in_transaction,
            )
        };
        let url = format!(
            "{}/v3/pipeline",
            base_url
                .as_deref()
                .unwrap_or(&self.url)
                .trim_end_matches('/')
        );
        let body = json!({"baton": baton, "requests": requests}).to_string();
        let (agent, token) = (self.agent.clone(), self.token.clone());
        let (done, answer) = mpsc::channel();
        thread::spawn(move || {
            let _ = done.send(post(&agent, &url, token.as_deref(), body, limit));
        });
        let give_up = || stoppable && self.stop.swap(false, Ordering::SeqCst);
        let reply = match wait_for(&answer, WATCH_EVERY, give_up) {
            Waited::Answered(reply) => reply,
            Waited::GaveUp => {
                self.give_up(generation);
                return Err(Refusal::Error(Error::Cancelled));
            }
            Waited::Lost => {
                return Err(Refusal::Error(Error::Connection(
                    "The request to the server stopped".into(),
                )));
            }
        };
        let mut reply = match reply {
            Err(Refusal::StreamGone { .. }) => {
                self.give_up(generation);
                return Err(Refusal::StreamGone { held });
            }
            reply => reply?,
        };
        let mut stream = lock(&self.stream);
        if stream.generation == generation {
            stream.baton = reply.get("baton").and_then(Json::as_str).map(str::to_owned);
            if let Some(base) = reply.get("base_url").and_then(Json::as_str) {
                stream.base_url = Some(base.to_owned());
            }
            stream.used = Some(Instant::now());
        }
        drop(stream);
        Ok(match reply.get_mut("results").map(Json::take) {
            Some(Json::Array(results)) => results.into_iter().map(outcome).collect(),
            _ => Vec::new(),
        })
    }

    /// Forgets the stream (and its transaction), unless another already replaced it.
    fn give_up(&self, generation: u64) {
        let mut stream = lock(&self.stream);
        if stream.generation == generation {
            *stream = Stream {
                generation: generation + 1,
                ..Stream::default()
            };
        }
    }
}

impl Canceller for Link {
    fn cancel(&self) -> Result<()> {
        self.stop.store(true, Ordering::SeqCst);
        Ok(())
    }
}

enum Refusal {
    /// `held` when the stream held a transaction, now rolled back.
    StreamGone {
        held: bool,
    },
    Error(Error),
}

impl Refusal {
    fn into_error(self) -> Error {
        match self {
            Self::StreamGone { held: true } => {
                Error::Lost("The server ended the open transaction, and rolled it back.".into())
            }
            Self::StreamGone { held: false } => {
                Error::Query("The server keeps dropping the connection's stream".into())
            }
            Self::Error(error) => error,
        }
    }
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Self::Error(error)
    }
}

fn post(
    agent: &Agent,
    url: &str,
    token: Option<&str>,
    body: String,
    limit: Option<Duration>,
) -> Result<Json, Refusal> {
    let mut request = agent
        .post(url)
        .header("Content-Type", "application/json")
        .config()
        .timeout_global(limit)
        .build();
    if let Some(token) = token {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    let mut response = request
        .send(body)
        .map_err(|error| Error::Connection(format!("Could not reach {url} ({error})")))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER)
        .read_to_string()
        .map_err(Error::lost)?;
    let json: Json = serde_json::from_str(&text).unwrap_or(Json::Null);
    match status {
        200 => Ok(json),
        401 | 403 => Err(Error::Connection(
            "The server refused the auth token (Turso's come from turso db tokens create)".into(),
        )
        .into()),
        _ if json.get("code").and_then(Json::as_str) == Some("STREAM_EXPIRED")
            || text.contains("invalid baton") =>
        {
            Err(Refusal::StreamGone { held: false })
        }
        _ => Err(
            Error::Query(json.get("message").and_then(Json::as_str).map_or_else(
                || format!("The server answered {status}: {text}"),
                str::to_owned,
            ))
            .into(),
        ),
    }
}

fn outcome(mut result: Json) -> Result<Json> {
    match result.get("type").and_then(Json::as_str) {
        Some("ok") => Ok(result.get_mut("response").map_or_default(Json::take)),
        _ => Err(statement_error(result.get("error"))),
    }
}

/// A statement's error as the server words it, without its parser's preamble.
pub(super) fn statement_error(error: Option<&Json>) -> Error {
    let message = error
        .and_then(|e| e.get("message"))
        .and_then(Json::as_str)
        .unwrap_or("The statement failed");
    let message = message.strip_prefix("SQLite error: ").unwrap_or(message);
    Error::Query(message.to_owned())
}

/// An `execute` request for `sql` with `args`.
pub(super) fn execute(sql: &str, args: Vec<Json>) -> Json {
    json!({"type": "execute", "stmt": {"sql": sql, "args": args}})
}

/// A text argument.
pub(super) fn text_arg(text: &str) -> Json {
    json!({"type": "text", "value": text})
}

/// Text arguments, one for each of `params`.
pub(super) fn text_args<S: AsRef<str>>(params: &[S]) -> Vec<Json> {
    params.iter().map(|p| text_arg(p.as_ref())).collect()
}

/// A blob argument.
pub(super) fn blob_arg(bytes: &[u8]) -> Json {
    json!({"type": "blob", "base64": BASE64.encode(bytes)})
}

/// The null argument.
pub(super) fn null_arg() -> Json {
    json!({"type": "null"})
}

/// A statement's result as a result set of at most `row_limit` rows, vectors as their floats.
pub(super) fn result_set(result: &Json, row_limit: Option<usize>) -> ResultSet {
    let columns: Vec<Column> = result
        .get("cols")
        .and_then(Json::as_array)
        .map_or_default(|cols| {
            cols.iter()
                .map(|col| Column {
                    name: col
                        .get("name")
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    data_type: col
                        .get("decltype")
                        .and_then(Json::as_str)
                        .map(str::to_owned),
                })
                .collect()
        });
    let rows = result.get("rows").and_then(Json::as_array);
    let mut set = ResultSet {
        rows_affected: columns.is_empty().then(|| affected(result)),
        columns,
        ..ResultSet::default()
    };
    for row in rows.into_iter().flatten() {
        if row_limit.is_some_and(|limit| set.rows.len() >= limit) {
            set.truncated = true;
            break;
        }
        set.rows.push(
            row.as_array()
                .map_or_default(|cells| cells.iter().map(value).collect()),
        );
    }
    super::vector::show(&mut set);
    set
}

/// The rows a statement's result says it changed.
pub(super) fn affected(result: &Json) -> u64 {
    result
        .get("affected_row_count")
        .and_then(Json::as_u64)
        .unwrap_or_default()
}

/// Integers come as text (they may not fit a JSON number), blobs as base64.
fn value(cell: &Json) -> Value {
    let text = || cell.get("value").and_then(Json::as_str);
    let read = match cell.get("type").and_then(Json::as_str) {
        Some("null") => Some(Value::Null),
        Some("integer") => text().and_then(|t| t.parse().ok()).map(Value::Int),
        Some("float") => cell.get("value").and_then(Json::as_f64).map(Value::Float),
        Some("text") => Some(Value::Text(text().unwrap_or_default().to_owned())),
        Some("blob") => cell
            .get("base64")
            .and_then(Json::as_str)
            .and_then(|b| BASE64.decode(b).ok())
            .map(Value::Bytes),
        _ => None,
    };
    read.unwrap_or_else(|| Value::Text(cell.to_string()))
}

/// Usable even if a thread panicked holding it: a baton is at worst stale, which the server refuses.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_read_as_values() {
        let cell = |j: Json| value(&j);
        assert_eq!(
            cell(json!({"type": "integer", "value": "9223372036854775807"})),
            Value::Int(i64::MAX)
        );
        assert_eq!(
            cell(json!({"type": "float", "value": 1.5})),
            Value::Float(1.5)
        );
        assert_eq!(
            cell(json!({"type": "text", "value": "h\u{e9}"})),
            Value::Text("h\u{e9}".into())
        );
        assert_eq!(
            cell(json!({"type": "blob", "base64": "/w"})),
            Value::Bytes(vec![255])
        );
        assert_eq!(
            cell(json!({"type": "blob", "base64": "AAEC"})),
            Value::Bytes(vec![0, 1, 2])
        );
        assert_eq!(cell(json!({"type": "null"})), Value::Null);
    }

    #[test]
    fn results_keep_their_types_and_their_limit() {
        let result = json!({
            "cols": [{"name": "id", "decltype": "INTEGER"}, {"name": "n", "decltype": null}],
            "rows": [
                [{"type": "integer", "value": "1"}, {"type": "null"}],
                [{"type": "integer", "value": "2"}, {"type": "null"}],
            ],
            "affected_row_count": 0,
        });
        let set = result_set(&result, Some(1));
        assert_eq!(set.columns[0].data_type.as_deref(), Some("INTEGER"));
        assert_eq!(set.columns[1].data_type, None);
        assert_eq!(set.rows, [vec![Value::Int(1), Value::Null]]);
        assert!(set.truncated);
        assert_eq!(set.rows_affected, None);

        let write = json!({"cols": [], "rows": [], "affected_row_count": 3});
        assert_eq!(result_set(&write, None).rows_affected, Some(3));
    }

    #[test]
    fn errors_drop_the_preamble() {
        let error = json!({"message": "SQLite error: no such table: t", "code": "SQLITE_UNKNOWN"});
        assert_eq!(
            statement_error(Some(&error)),
            Error::Query("no such table: t".into())
        );
        assert_eq!(
            blob_arg(&[0, 1, 2]),
            json!({"type": "blob", "base64": "AAEC"})
        );
    }
}
