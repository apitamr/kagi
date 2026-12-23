/*!
 * RabbitMQ's management HTTP API: JSON under `/api`, signed in with HTTP basic auth.
 * Every name in a path is percent-encoded whole, `/` too (the default virtual host
 * is `%2F`).
 */

use std::time::Duration;

use kagi_core::{ConnectionProfile, EngineForm, Error, Result, TlsMode};
use serde_json::Value as Json;
use ureq::Agent;

use crate::net::ureq_tls::{agent_for, url_host};

/**
 * How long a request may take in all: the API answers at once, so a
 * server silent past this is given up on rather than holding the session.
 */
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// A peek is capped long before, so a bigger answer is a mistake.
const MAX_ANSWER: u64 = 256 * 1024 * 1024;

/// A server's management API and how to reach it.
pub(super) struct Api {
    agent: Agent,
    /// `http(s)://host:port/api`.
    base: String,
    /// `Basic …`, where a user was given.
    authorization: Option<String>,
}

impl Api {
    /**
     * Reaches the server `profile` names, without sending anything yet. Through an SSH
     * tunnel its end is dialled while the URL keeps the host, so TLS checks its name.
     *
     * # Errors
     * [`Error::Connection`] for TLS files that can't be read.
     */
    pub(super) fn new(profile: &ConnectionProfile, password: Option<&str>) -> Result<Self> {
        let mode = profile.tls.mode;
        let secure = !matches!(mode, TlsMode::Disable | TlsMode::Prefer);
        let port = profile
            .port
            .or(EngineForm(kagi_core::Engine::Rabbitmq).port_for_tls(mode))
            .unwrap_or(15672);
        let scheme = if secure { "https" } else { "http" };
        let agent = agent_for(profile, secure, |config| {
            config.timeout_global(Some(ANSWER_WITHIN))
        })?;
        let authorization = profile
            .username
            .as_deref()
            .filter(|user| !user.is_empty())
            .map(|user| {
                crate::net::ureq_tls::basic_authorization(user, password.unwrap_or_default())
            });
        Ok(Self {
            agent,
            base: format!("{scheme}://{}:{port}/api", url_host(&profile.host)),
            authorization,
        })
    }

    /**
     * `GET`s `path` (under `/api`, its names already encoded by [`name`]).
     *
     * # Errors
     * As [`Self::send`].
     */
    pub(super) fn get(&self, path: &str) -> Result<Json> {
        self.send("GET", path, None)
    }

    /**
     * `POST`s `body` to `path`.
     *
     * # Errors
     * As [`Self::send`].
     */
    pub(super) fn post(&self, path: &str, body: &Json) -> Result<Json> {
        self.send("POST", path, Some(body))
    }

    /// `PUT`s `body` at `path`: the tests' own queues.
    #[cfg(test)]
    pub(super) fn put(&self, path: &str, body: &Json) -> Result<Json> {
        self.send("PUT", path, Some(body))
    }

    /**
     * `DELETE`s `path`.
     *
     * # Errors
     * As [`Self::send`].
     */
    pub(super) fn delete(&self, path: &str) -> Result<Json> {
        self.send("DELETE", path, None)
    }

    /**
     * Sends `method` to `path` with `body`, and reads the answer's JSON
     * (`null` for an empty one).
     *
     * # Errors
     * [`Error::Connection`] when the server can't be reached or refuses the user;
     * [`Error::Query`] with the server's reason when it refuses the request.
     */
    fn send(&self, method: &str, path: &str, body: Option<&Json>) -> Result<Json> {
        let url = format!("{}{path}", self.base);
        let request = ureq::http::Request::builder().method(method).uri(&url);
        let request = match &self.authorization {
            Some(authorization) => request.header("Authorization", authorization),
            None => request,
        };
        let sent = match body {
            Some(body) => request
                .header("Content-Type", "application/json")
                .body(body.to_string())
                .map(|request| self.agent.run(request)),
            None => request.body(()).map(|request| self.agent.run(request)),
        };
        let mut response = sent
            .map_err(|error| Error::Query(error.to_string()))?
            .map_err(|error| self.unreachable(&error))?;
        let status = response.status();
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_string()
            .map_err(|error| self.unreachable(&error))?;
        if status.as_u16() == 401 {
            return Err(Error::Connection(
                "RabbitMQ refused the user name or password (a fresh server's guest signs in \
                 from its own host only)"
                    .into(),
            ));
        }
        if !status.is_success() {
            return Err(refused(status.as_u16(), &text));
        }
        if text.trim().is_empty() {
            return Ok(Json::Null);
        }
        serde_json::from_str(&text)
            .map_err(|error| Error::Query(format!("RabbitMQ's answer isn't JSON: {error}")))
    }

    fn unreachable(&self, error: &ureq::Error) -> Error {
        let place = self.base.trim_end_matches("/api");
        Error::Connection(format!(
            "Could not reach RabbitMQ's management API at {place}: {error}"
        ))
    }
}

/// `text` as one path segment, `/` encoded too, as the API reads a virtual host's name.
pub(super) fn name(text: &str) -> String {
    crate::net::percent::percent_encoded(text, b"")
}

fn refused(status: u16, text: &str) -> Error {
    let answer: Option<Json> = serde_json::from_str(text).ok();
    let field = |key: &str| {
        answer
            .as_ref()
            .and_then(|answer| answer.get(key))
            .and_then(Json::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let message = field("reason")
        .or_else(|| field("error"))
        .unwrap_or_else(|| format!("RabbitMQ answered {status}"));
    Error::Query(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_encoded_whole() {
        assert_eq!(name("/"), "%2F");
        assert_eq!(name("orders.created"), "orders.created");
        assert_eq!(name("a b/ü"), "a%20b%2F%C3%BC");
    }

    #[test]
    fn a_refusal_says_the_servers_reason() {
        let error = refused(404, r#"{"error":"Object Not Found","reason":"Not Found"}"#);
        assert!(matches!(error, Error::Query(m) if m == "Not Found"));
        let error = refused(400, r#"{"error":"bad_request","reason":""}"#);
        assert!(matches!(error, Error::Query(m) if m == "bad_request"));
        assert!(matches!(refused(502, "<html>"), Error::Query(m) if m.contains("502")));
    }
}
