/*!
 * The server over REST. Every request names the session in `X-Opaque-Id`, so Stop finds its tasks, and goes on a thread of its own:
 * a search may rightly take minutes, so none has a time limit, but Stop stops waiting for a server that no longer answers.
 */

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use base64::Engine as _;
use kagi_core::{ConnectionProfile, Error, Result};
use serde_json::Value as Json;
use ureq::Agent;

use super::sign::{Service, Signer};
use crate::net::{
    percent::percent_encoded,
    ureq_tls::{Waited, agent_for, session_tag, url_host, wait_for},
};

const DEFAULT_PORT: u16 = 9200;
/// For requests made along the way: a server silent for this long isn't there.
const SHORT_LIMIT: Duration = Duration::from_secs(15);
/// How often a waiting request looks at Stop.
const WATCH: Duration = Duration::from_millis(50);
/// How long Stop leaves the server to end the request itself, which tells what became of it.
const STOP_GRACE: Duration = Duration::from_secs(3);
const MAX_ANSWER: u64 = 256 * 1024 * 1024;
/// Why a 401 fails: the server answered, so TLS isn't what's wrong.
const REFUSED: &str = "The server refused the user name, password or API key";

/// What a request's body is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Body {
    Json,
    /// A JSON value a line, `_bulk`'s and `_msearch`'s.
    Lines,
}

/// A server's answer.
#[derive(Debug)]
pub(super) struct Reply {
    pub status: u16,
    pub text: String,
}

impl Reply {
    /// The answer as JSON, if it is.
    pub fn json(&self) -> Option<Json> {
        serde_json::from_str(&self.text).ok()
    }
}

/// A server and how to reach it: shared by a session and its canceller.
pub(super) struct Http {
    agent: Agent,
    base: String,
    authorization: Option<String>,
    /// Signs each request instead, for Amazon.
    signer: Option<Arc<Signer>>,
    /// What its requests name as their `X-Opaque-Id` (`kagi-<pid>-<n>`).
    pub tag: String,
    /// Presses of Stop: what began before the last press is what it stops, so nothing needs resetting.
    stops: AtomicU64,
}

struct Call {
    agent: Agent,
    method: String,
    url: String,
    body: String,
    kind: Body,
    tag: Option<String>,
    authorization: Option<String>,
    signer: Option<Arc<Signer>>,
    limit: Option<Duration>,
}

impl Call {
    fn signature(&self) -> Option<super::sign::Signed> {
        let signer = self.signer.as_ref()?;
        let (scheme, rest) = self.url.split_once("://")?;
        let at = rest.find('/').unwrap_or(rest.len());
        let (authority, path) = rest.split_at(at);
        // As `ureq` writes the host header: no port when it's the scheme's.
        let default = if scheme == "https" { ":443" } else { ":80" };
        let host = authority.strip_suffix(default).unwrap_or(authority);
        let date = jiff::Timestamp::now()
            .strftime("%Y%m%dT%H%M%SZ")
            .to_string();
        Some(signer.sign(&self.method, host, path, &self.body, &date))
    }

    fn send(self) -> std::result::Result<Reply, ureq::Error> {
        let signature = self.signature();
        let url = &self.url;
        let mut request = match self.method.as_str() {
            "GET" => self.agent.get(url).force_send_body(),
            "HEAD" => self.agent.head(url).force_send_body(),
            "DELETE" => self.agent.delete(url).force_send_body(),
            "PUT" => self.agent.put(url),
            _ => self.agent.post(url),
        }
        .config()
        .timeout_global(self.limit)
        .build();
        if !self.body.is_empty() {
            request = request.header(
                "Content-Type",
                match self.kind {
                    Body::Json => "application/json",
                    Body::Lines => "application/x-ndjson",
                },
            );
        }
        if let Some(tag) = &self.tag {
            request = request.header("X-Opaque-Id", tag);
        }
        if let Some(authorization) = &self.authorization {
            request = request.header("Authorization", authorization);
        }
        if let Some(signed) = signature {
            request = request
                .header("Authorization", signed.authorization)
                .header("X-Amz-Date", signed.date)
                .header("X-Amz-Content-SHA256", signed.body_hash);
        }
        let mut response = request.send(&self.body)?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_string()?;
        Ok(Reply { status, text })
    }
}

impl Http {
    /**
     * Reaches the server `profile` names, sending nothing yet.
     * Through an SSH tunnel its end is dialled while the URL keeps the host, so the certificate is checked against the host's name.
     *
     * # Errors
     * [`Error::Connection`] for TLS files that can't be read.
     */
    pub fn new(profile: &ConnectionProfile, password: Option<&str>, secure: bool) -> Result<Self> {
        let scheme = if secure { "https" } else { "http" };
        let base = format!("{scheme}://{}", address(&profile.host, profile.port));
        let agent = agent_for(profile, secure, |config| config)?;
        let signer = signer_of(profile, password)?;
        Ok(Self {
            agent,
            base,
            authorization: authorization(profile.username.as_deref(), password)
                .filter(|_| signer.is_none()),
            signer: signer.map(Arc::new),
            tag: session_tag(),
            stops: AtomicU64::new(0),
        })
    }

    /// How many times Stop was pressed so far: the count a run begins at.
    pub fn stops(&self) -> u64 {
        self.stops.load(Ordering::SeqCst)
    }

    /// Whether Stop was pressed since the count was `began`.
    pub fn stopped_since(&self, began: u64) -> bool {
        self.stops() != began
    }

    /// Stops what is running, once its requests look.
    pub fn stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }

    /**
     * Sends a request and reads its answer, whatever its status but 401.
     *
     * # Errors
     * [`Error::Connection`] when unreachable or refusing who asks, [`Error::Cancelled`] when it doesn't end after Stop.
     */
    pub fn send(
        &self,
        method: &str,
        path: &str,
        body: impl Into<String>,
        kind: Body,
    ) -> Result<Reply> {
        self.request(method, path, body.into(), kind, Some(&self.tag), None)
    }

    /**
     * Sends a request that should be quick and that Stop's search for the session's tasks must not find.
     *
     * # Errors
     * As [`Self::send`], and [`Error::Connection`] past [`SHORT_LIMIT`].
     */
    pub fn send_short(&self, method: &str, path: &str, body: &str) -> Result<Reply> {
        self.request(
            method,
            path,
            body.to_owned(),
            Body::Json,
            None,
            Some(SHORT_LIMIT),
        )
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        body: String,
        kind: Body,
        tag: Option<&str>,
        limit: Option<Duration>,
    ) -> Result<Reply> {
        let began = self.stops();
        let call = Call {
            agent: self.agent.clone(),
            method: method.to_owned(),
            url: format!("{}{path}", self.base),
            body,
            kind,
            tag: tag.map(str::to_owned),
            authorization: self.authorization.clone(),
            signer: self.signer.clone(),
            limit,
        };
        let (answer, answered) = mpsc::channel();
        thread::Builder::new()
            .name("elastic-request".into())
            .spawn(move || answer.send(call.send()).ok())
            .map_err(|error| Error::Connection(error.to_string()))?;
        let mut given_up_at = None;
        let give_up = || {
            let now = Instant::now();
            self.stopped_since(began) && *given_up_at.get_or_insert(now + STOP_GRACE) <= now
        };
        let outcome = match wait_for(&answered, WATCH, give_up) {
            Waited::Answered(outcome) => outcome,
            Waited::GaveUp => return Err(Error::Cancelled),
            Waited::Lost => {
                return Err(Error::Connection("The request ended unanswered".into()));
            }
        };
        let reply = outcome.map_err(|error| self.failed(&error))?;
        if reply.status == 401 {
            return Err(Error::Connection(REFUSED.into()));
        }
        Ok(reply)
    }

    /**
     * A request whose answer must be JSON and a success.
     *
     * # Errors
     * As [`Self::send`], and [`Error::Query`] with the server's reason when it refuses.
     */
    pub fn json(&self, method: &str, path: &str, body: &Json) -> Result<Json> {
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let reply = self.send(method, path, body, Body::Json)?;
        checked(&reply)
    }

    fn failed(&self, error: &ureq::Error) -> Error {
        if matches!(error, ureq::Error::BodyExceedsLimit(_)) {
            return Error::Query(format!(
                "The answer is over {} MiB: ask for less of it",
                MAX_ANSWER / (1024 * 1024)
            ));
        }
        Error::Connection(format!("Could not reach {}: {error}", self.base))
    }
}

/// `host` may be written as a cloud service shows it (`https://name:9243/`, with a proxy's path too); a port it holds wins over `port`.
fn address(host: &str, port: Option<u16>) -> String {
    let host = host.trim();
    let host = host
        .strip_prefix("https://")
        .or_else(|| host.strip_prefix("http://"))
        .unwrap_or(host)
        .trim_end_matches('/');
    let (authority, prefix) = match host.split_once('/') {
        Some((authority, path)) => (authority, format!("/{path}")),
        None => (host, String::new()),
    };
    let (name, own_port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let (name, rest) = bracketed.split_once(']').unwrap_or((bracketed, ""));
        (name, rest.strip_prefix(':'))
    } else if authority.matches(':').count() == 1 {
        let (name, own) = authority.split_once(':').unwrap_or((authority, ""));
        (name, Some(own))
    } else {
        (authority, None)
    };
    let port = own_port
        .and_then(|own| own.parse().ok())
        .or(port)
        .unwrap_or(DEFAULT_PORT);
    format!("{}:{port}{prefix}", url_host(name))
}

/// A connection with an Amazon region signs, its user the access key and its password the secret.
fn signer_of(profile: &ConnectionProfile, password: Option<&str>) -> Result<Option<Signer>> {
    let region = profile
        .object_store
        .as_ref()
        .map(|store| store.region.trim())
        .filter(|region| !region.is_empty());
    let Some(region) = region else {
        return Ok(None);
    };
    let access_key = profile.username.as_deref().filter(|user| !user.is_empty());
    let secret = password.filter(|password| !password.is_empty());
    let (Some(access_key), Some(secret)) = (access_key, secret) else {
        return Err(Error::Connection(
            "With an Amazon region, the user is an access key and the password its secret".into(),
        ));
    };
    Ok(Some(Signer {
        access_key: access_key.to_owned(),
        secret: secret.to_owned(),
        region: region.to_owned(),
        service: Service::of(&profile.host),
    }))
}

/// Whether the server couldn't be reached at all, rather than refusing who asked.
pub(super) fn unreached(outcome: &Result<Reply>) -> bool {
    matches!(outcome, Err(Error::Connection(why)) if why != REFUSED)
}

/// A password with no user is an API key, already encoded as the server gives it.
fn authorization(user: Option<&str>, password: Option<&str>) -> Option<String> {
    let password = password.filter(|p| !p.is_empty())?;
    Some(match user.filter(|u| !u.is_empty()) {
        Some(user) => format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
        ),
        None => format!("ApiKey {password}"),
    })
}

/**
 * `reply` as JSON when it is a success.
 *
 * # Errors
 * [`Error::Query`] with the server's reason.
 */
pub(super) fn checked(reply: &Reply) -> Result<Json> {
    if reply.status >= 400 {
        return Err(refused(reply));
    }
    reply
        .json()
        .ok_or_else(|| Error::Query(format!("The server's answer isn't JSON: {}", shown(reply))))
}

/// The server's refusal: its reason, without the stack it sends along.
pub(super) fn refused(reply: &Reply) -> Error {
    let reason = reply
        .json()
        .as_ref()
        .and_then(|json| json.get("error"))
        .map(reason_of);
    Error::Query(reason.unwrap_or_else(|| {
        let text = shown(reply);
        if text.is_empty() {
            format!("The server answered {} without a message", reply.status)
        } else {
            text
        }
    }))
}

/// What the `error` of an answer or a bulk item says: the reason, and the cause under it.
pub(super) fn reason_of(error: &Json) -> String {
    let Some(reason) = error.get("reason").and_then(Json::as_str) else {
        return error
            .as_str()
            .map_or_else(|| error.to_string(), str::to_owned);
    };
    let cause = error
        .get("caused_by")
        .or_else(|| error.pointer("/root_cause/0"))
        .and_then(|cause| cause.get("reason"))
        .and_then(Json::as_str)
        .filter(|cause| *cause != reason);
    match cause {
        Some(cause) => format!("{reason}: {cause}"),
        None => reason.to_owned(),
    }
}

fn shown(reply: &Reply) -> String {
    reply.text.trim().chars().take(500).collect()
}

/// `part` as one piece of a URL's path.
pub(super) fn encoded(part: &str) -> String {
    percent_encoded(part, b"")
}

/// An index pattern as a URL's path: a list of names, its `*`s kept.
pub(super) fn encoded_pattern(pattern: &str) -> String {
    let names: Vec<String> = pattern
        .split(',')
        .map(|name| percent_encoded(name.trim(), b"*"))
        .collect();
    names.join(",")
}

/// A typed `path` made safe in a URL, its `/`, `?` and `&` kept: a date-math index or a name in another alphabet isn't by itself.
pub(super) fn safe_path(path: &str) -> String {
    percent_encoded(path, b"!$&'()*+,;=:@/?%")
}

#[cfg(test)]
mod tests {
    use std::{net::TcpListener, sync::Arc};

    use kagi_core::{ConnectionId, Engine, ProfileDraft};
    use serde_json::json;

    use super::*;

    fn reply(status: u16, text: &str) -> Reply {
        Reply {
            status,
            text: text.into(),
        }
    }

    #[test]
    fn a_user_signs_in_by_password_and_no_user_by_api_key() {
        assert_eq!(
            authorization(Some("elastic"), Some("secret")).as_deref(),
            Some("Basic ZWxhc3RpYzpzZWNyZXQ=")
        );
        assert_eq!(
            authorization(Some(""), Some("a2V5")).as_deref(),
            Some("ApiKey a2V5")
        );
        assert_eq!(authorization(Some("elastic"), Some("")), None);
        assert_eq!(authorization(None, None), None);
    }

    #[test]
    fn a_refusal_says_its_reason_and_cause() {
        let text = r#"{"error":{"root_cause":[{"type":"x","reason":"no such index [a]"}],
            "type":"index_not_found_exception","reason":"no such index [a]"},"status":404}"#;
        assert_eq!(
            refused(&reply(404, text)),
            Error::Query("no such index [a]".into())
        );
        let error = json!({"reason": "failed to parse", "caused_by": {"reason": "not a long"}});
        assert_eq!(reason_of(&error), "failed to parse: not a long");
        assert_eq!(reason_of(&json!("plain")), "plain");
    }

    #[test]
    fn an_answer_that_isnt_json_is_shown_cut() {
        assert_eq!(
            refused(&reply(502, "Bad Gateway\n")),
            Error::Query("Bad Gateway".into())
        );
        assert_eq!(
            refused(&reply(503, "")),
            Error::Query("The server answered 503 without a message".into())
        );
        assert!(checked(&reply(200, "green")).is_err());
    }

    #[test]
    fn a_refused_sign_in_is_no_failure_to_reach() {
        assert!(!unreached(&Ok(reply(200, "{}"))));
        assert!(!unreached(&Err(Error::Connection(REFUSED.into()))));
        assert!(unreached(&Err(Error::Connection("refused".into()))));
    }

    #[test]
    fn an_address_may_be_written_as_a_url() {
        assert_eq!(address("es.local", None), "es.local:9200");
        assert_eq!(address("es.local", Some(9300)), "es.local:9300");
        assert_eq!(address("::1", None), "[::1]:9200");
        assert_eq!(address("[::1]", Some(9300)), "[::1]:9300");
        assert_eq!(address("[::1]:9243", None), "[::1]:9243");
        assert_eq!(
            address(" https://abc.es.cloud:9243/ ", Some(9200)),
            "abc.es.cloud:9243"
        );
        assert_eq!(
            address("http://proxy.local/es/", Some(80)),
            "proxy.local:80/es"
        );
    }

    #[test]
    fn a_pattern_and_a_typed_path_are_safe_in_a_url() {
        assert_eq!(encoded_pattern("logs-*, orders"), "logs-*,orders");
        assert_eq!(encoded_pattern("*,-.*"), "*,-.*");
        assert_eq!(encoded_pattern("a b"), "a%20b");
        assert_eq!(
            safe_path("/<logs-{now/d}>/_search?q=é&size=1"),
            "/%3Clogs-%7Bnow/d%7D%3E/_search?q=%C3%A9&size=1"
        );
        assert_eq!(safe_path("/a%20b/_doc/1"), "/a%20b/_doc/1");
    }

    fn silent_server() -> (TcpListener, Http) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut draft = ProfileDraft::new(Engine::Elastic);
        draft.host = "127.0.0.1".into();
        draft.port = listener.local_addr().unwrap().port().to_string();
        draft.name = "silent".into();
        let profile = draft.build(ConnectionId("silent".into())).unwrap();
        (listener, Http::new(&profile, None, false).unwrap())
    }

    #[test]
    fn stop_gives_up_on_a_server_that_doesnt_answer() {
        let (_listener, http) = silent_server();
        let http = Arc::new(http);
        let stopper = http.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            stopper.stop();
        });
        let started = Instant::now();
        let outcome = http.send("GET", "/_search", "", Body::Json);
        assert!(matches!(outcome, Err(Error::Cancelled)), "{outcome:?}");
        assert!(started.elapsed() < STOP_GRACE + Duration::from_secs(2));
    }

    #[test]
    fn a_stop_before_a_request_leaves_it_alone() {
        let (_listener, http) = silent_server();
        http.stop();
        let began = http.stops();
        assert_eq!(began, 1);
        let outcome = http.request(
            "GET",
            "/",
            String::new(),
            Body::Json,
            None,
            Some(Duration::from_millis(200)),
        );
        assert!(matches!(outcome, Err(Error::Connection(_))), "{outcome:?}");
    }

    #[test]
    fn a_path_part_is_encoded() {
        assert_eq!(encoded("logs-2026.11"), "logs-2026.11");
        assert_eq!(encoded("a b/c"), "a%20b%2Fc");
        assert_eq!(encoded("é"), "%C3%A9");
    }
}
