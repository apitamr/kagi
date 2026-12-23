//! Trino's client protocol: `POST /v1/statement`, then each `nextUri`; Presto's headers are `X-Presto-…`.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use kagi_core::{Column, ConnectionProfile, Error, Result, TlsMode};
use serde_json::Value as Json;
use ureq::Agent;

use crate::net::ureq_tls::{client_config, session_tag, tls_config, url_host};

/// The most one answer may hold: a page of rows is far less.
const MAX_ANSWER: u64 = 256 * 1024 * 1024;
const BUSY_RETRIES: usize = 8;
/// The pause before asking again for a query with no rows yet, doubling up to [`MAX_POLL`].
const FIRST_POLL: Duration = Duration::from_millis(20);
const MAX_POLL: Duration = Duration::from_secs(1);

/// Which of the two speaks: the headers' prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Flavor {
    Trino,
    Presto,
}

impl Flavor {
    fn header(self, name: &str) -> String {
        match self {
            Self::Trino => format!("X-Trino-{name}"),
            Self::Presto => format!("X-Presto-{name}"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Trino => "Trino",
            Self::Presto => "Presto",
        }
    }
}

/// A server and how to reach it: shared by a session and its canceller.
pub(super) struct Http {
    agent: Agent,
    /// `http(s)://host:port`.
    base: String,
    pub flavor: Flavor,
    user: String,
    /// `Basic …`, where a password was given.
    authorization: Option<String>,
    /// Where the running statement's next page is, for Stop.
    pub running: Arc<Mutex<Option<String>>>,
    /// What its queries name as their source (`kagi-<pid>-<n>`), so Activity can tell this session's own.
    pub source: String,
}

/// The catalog and schema a statement runs in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Place {
    pub catalog: Option<String>,
    pub schema: Option<String>,
}

/// What a statement answered.
#[derive(Debug, Default)]
pub(super) struct Answer {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Json>>,
    /// Rows written or changed, for a statement that writes.
    pub updated: Option<u64>,
    /// Whether rows past the limit were left unread.
    pub truncated: bool,
    /// The catalog or schema a `USE` moved to.
    pub moved: Place,
}

impl Http {
    /**
     * Reaches the server `profile` names (or its tunnel's end), without sending anything yet.
     *
     * # Errors
     * [`Error::Connection`] for unreadable TLS files, or verifying a certificate through a tunnel.
     */
    pub fn new(
        profile: &ConnectionProfile,
        password: Option<&str>,
        flavor: Flavor,
    ) -> Result<Self> {
        let secure = !matches!(profile.tls.mode, TlsMode::Disable | TlsMode::Prefer);
        let verify = matches!(profile.tls.mode, TlsMode::VerifyCa | TlsMode::VerifyFull);
        if secure && verify && profile.via.is_some() {
            return Err(Error::Connection(format!(
                "Through an SSH tunnel {} can't check its certificate's host name; \
                 use TLS mode require there",
                flavor.label()
            )));
        }
        /*
         * Basic authentication sends the password as it is: only over
         * HTTPS, or a tunnel's encrypted hop (as the server takes it).
         */
        if !secure && profile.via.is_none() && password.is_some_and(|p| !p.is_empty()) {
            return Err(Error::Connection(format!(
                "{} takes a password over HTTPS only: choose TLS mode require (or \
                 connect through SSH)",
                flavor.label()
            )));
        }
        let port = profile.port.unwrap_or(if secure { 8443 } else { 8080 });
        let address = match profile.via {
            Some(via) => via.to_string(),
            None => format!("{}:{port}", url_host(&profile.host)),
        };
        let scheme = if secure { "https" } else { "http" };
        let config = client_config(tls_config(&profile.tls, verify)?).build();
        let user = profile
            .username
            .clone()
            .filter(|user| !user.is_empty())
            .unwrap_or_else(|| "trino".into());
        let authorization = password
            .filter(|p| !p.is_empty())
            .map(|password| crate::net::ureq_tls::basic_authorization(&user, password));
        Ok(Self {
            agent: config.into(),
            base: format!("{scheme}://{address}"),
            flavor,
            user,
            authorization,
            running: Arc::new(Mutex::new(None)),
            source: session_tag(),
        })
    }

    /**
     * Runs `sql` in `place`, reading rows until the end or past `limit` (then stopping it).
     *
     * # Errors
     * [`Error::Connection`] when the server can't be reached, [`Error::Query`] when it refuses.
     */
    pub fn run(&self, sql: &str, place: &Place, limit: Option<usize>) -> Result<Answer> {
        let mut request = self.headers(self.agent.post(format!("{}/v1/statement", self.base)));
        request = request.header(self.flavor.header("Source"), &self.source);
        if self.flavor == Flavor::Presto {
            // Presto reads OFFSET, which browsing pages with, only so asked.
            request = request.header("X-Presto-Session", "offset_clause_enabled=true");
        }
        if let Some(catalog) = &place.catalog {
            request = request.header(self.flavor.header("Catalog"), catalog);
        }
        if let Some(schema) = &place.schema {
            request = request.header(self.flavor.header("Schema"), schema);
        }
        let mut answer = Answer::default();
        let mut poll = FIRST_POLL;
        let response = request.send(sql);
        let mut page = self.page(response, &mut answer);
        loop {
            let mut json = match page {
                Ok(json) => json,
                Err(error) => {
                    // Whatever went wrong, the query mustn't run on.
                    self.stop()?;
                    return Err(error);
                }
            };
            if let Some(error) = json.get("error") {
                return Err(refused(error));
            }
            let read = answer.rows.len();
            read_page(&mut json, &mut answer);
            let Some(next) = json.get("nextUri").and_then(Json::as_str) else {
                return Ok(answer);
            };
            if limit.is_some_and(|limit| answer.rows.len() > limit) {
                answer.truncated = true;
                // The rest isn't wanted: the server stops the query.
                self.stop()?;
                return Ok(answer);
            }
            // Queued or still working: ask again after a growing pause, as Trino's own clients do.
            if answer.rows.len() == read {
                std::thread::sleep(poll);
                poll = (poll * 2).min(MAX_POLL);
            } else {
                poll = FIRST_POLL;
            }
            page = self.next(next, &mut answer);
        }
    }

    /// Retried while the server says it is busy, as Trino's own clients do.
    fn next(&self, next: &str, answer: &mut Answer) -> Result<Json> {
        let mut wait = Duration::from_millis(100);
        for _ in 0..BUSY_RETRIES {
            let response = self.headers(self.agent.get(next)).call();
            let busy = response
                .as_ref()
                .is_ok_and(|response| matches!(response.status().as_u16(), 502..=504));
            if !busy {
                return self.page(response, answer);
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(2));
        }
        Err(Error::Query(format!(
            "{} stayed too busy to answer",
            self.flavor.label()
        )))
    }

    /// Stops the running statement, if any.
    pub fn stop(&self) -> Result<()> {
        let next = self.running.lock().map_err(|_| poisoned())?.take();
        if let Some(next) = next {
            self.headers(self.agent.delete(&next)).call().ok();
        }
        Ok(())
    }

    fn headers<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        let request = request.header(self.flavor.header("User"), &self.user);
        match &self.authorization {
            Some(authorization) => request.header("Authorization", authorization),
            None => request,
        }
    }

    /// Notes the `USE` headers and where the next page is, for Stop, before anything else.
    fn page(
        &self,
        response: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
        answer: &mut Answer,
    ) -> Result<Json> {
        let mut response = response.map_err(|error| self.unreachable(&error))?;
        let status = response.status();
        let header = |name: &str| {
            response
                .headers()
                .get(self.flavor.header(name))
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        if let Some(catalog) = header("Set-Catalog") {
            answer.moved.catalog = Some(catalog);
        }
        if let Some(schema) = header("Set-Schema") {
            answer.moved.schema = Some(schema);
        }
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_string()
            .map_err(|error| self.unreachable(&error))?;
        if status == 401 {
            return Err(Error::Connection(format!(
                "{} refused the user name or password",
                self.flavor.label()
            )));
        }
        let json: Json = serde_json::from_str(&text).map_err(|_| {
            let message = text.trim();
            if message.is_empty() {
                Error::Query(format!(
                    "{} answered {status} without a message",
                    self.flavor.label()
                ))
            } else {
                Error::Query(message.chars().take(500).collect())
            }
        })?;
        let next = json
            .get("nextUri")
            .and_then(Json::as_str)
            .map(str::to_owned);
        *self.running.lock().map_err(|_| poisoned())? = next;
        Ok(json)
    }

    fn unreachable(&self, error: &ureq::Error) -> Error {
        Error::Connection(format!(
            "Could not reach {} at {}: {error}",
            self.flavor.label(),
            self.base
        ))
    }
}

fn read_page(page: &mut Json, answer: &mut Answer) {
    if answer.columns.is_empty()
        && let Some(Json::Array(columns)) = page.get("columns")
    {
        for column in columns {
            let name = column
                .get("name")
                .and_then(Json::as_str)
                .unwrap_or_default();
            let ty = column
                .get("type")
                .and_then(Json::as_str)
                .unwrap_or_default();
            answer.columns.push(Column {
                name: name.to_owned(),
                data_type: Some(ty.to_owned()),
            });
        }
    }
    if let Some(Json::Array(rows)) = page.get_mut("data").map(Json::take) {
        answer
            .rows
            .extend(rows.into_iter().filter_map(|row| match row {
                Json::Array(cells) => Some(cells),
                _ => None,
            }));
    }
    if let Some(count) = page.get("updateCount").and_then(Json::as_u64) {
        answer.updated = Some(count);
    }
}

/// The server's refusal: its message, without the stack it sends along.
fn refused(error: &Json) -> Error {
    let message = error
        .get("message")
        .and_then(Json::as_str)
        .unwrap_or("The statement failed");
    Error::Query(message.to_owned())
}

pub(super) fn poisoned() -> Error {
    Error::Query("A statement of this session failed while it held the session".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_add_up_and_columns_come_once() {
        let mut answer = Answer::default();
        let mut first: Json =
            serde_json::from_str(r#"{"columns":[{"name":"n","type":"bigint"}],"data":[[1]]}"#)
                .unwrap();
        read_page(&mut first, &mut answer);
        let mut second: Json =
            serde_json::from_str(r#"{"columns":[{"name":"n","type":"bigint"}],"data":[[2],[3]]}"#)
                .unwrap();
        read_page(&mut second, &mut answer);
        assert_eq!(answer.columns.len(), 1);
        assert_eq!(answer.rows.len(), 3);
        let mut written: Json = serde_json::from_str(r#"{"updateCount":4}"#).unwrap();
        read_page(&mut written, &mut answer);
        assert_eq!(answer.updated, Some(4));
    }

    #[test]
    fn a_refusal_is_its_message_alone() {
        let error: Json = serde_json::from_str(
            r#"{"message":"line 1:8: Column 'nope' cannot be resolved","failureInfo":{"stack":["a"]}}"#,
        )
        .unwrap();
        assert_eq!(
            refused(&error),
            Error::Query("line 1:8: Column 'nope' cannot be resolved".into())
        );
    }
}
