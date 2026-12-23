/*!
 * ClickHouse's HTTP interface: each statement is one `POST`, answered as `JSONCompact`.
 * 64-bit integers and decimals come quoted so no digit is lost; a statement without rows answers an empty body and a summary header.
 */

use std::sync::atomic::{AtomicU64, Ordering};

use kagi_core::{Column, ConnectionProfile, Error, Result, TlsMode};
use serde_json::Value as Json;
use ureq::Agent;

use super::values;
use crate::net::ureq_tls::{client_config, session_tag, tls_config, url_host};

static QUERIES: AtomicU64 = AtomicU64::new(0);

/// Results are cut at the row limit long before, so a bigger answer is a mistake.
const MAX_ANSWER: u64 = 512 * 1024 * 1024;

/// A ClickHouse server and how to reach it, shared by a session and its canceller.
pub(super) struct Http {
    agent: Agent,
    url: String,
    user: Option<String>,
    password: Option<String>,
    /// The database statements run in; the server's default without one.
    pub database: Option<String>,
    /// Starts this session's query ids, so the Activity tab can tell its own statements.
    prefix: String,
}

/// What a statement answered.
pub(super) struct Answer {
    pub columns: Vec<Column>,
    /// Each column's ClickHouse type, as `columns` has it.
    pub types: Vec<String>,
    pub rows: Vec<Vec<Json>>,
    /// Rows written, for a statement that writes.
    pub written: Option<u64>,
}

/// One statement to send.
pub(super) struct Statement<'a> {
    pub sql: &'a str,
    /// `{name:Type}` parameters by name, sent as text.
    pub params: Vec<(String, String)>,
    /// Settings for this statement only.
    pub settings: Vec<(&'static str, String)>,
    /// Rows to send after the statement (`INSERT … FORMAT TabSeparated`).
    pub data: Option<String>,
    pub query_id: String,
}

impl Http {
    /**
     * Reaches the server `profile` names (or its tunnel's end), sending nothing yet.
     *
     * # Errors
     * [`Error::Connection`] for unreadable TLS files, or verifying a certificate through a tunnel.
     */
    pub fn new(profile: &ConnectionProfile, password: Option<&str>) -> Result<Self> {
        let secure = profile.tls.mode != TlsMode::Disable && profile.tls.mode != TlsMode::Prefer;
        let verify = matches!(profile.tls.mode, TlsMode::VerifyCa | TlsMode::VerifyFull);
        if secure && verify && profile.via.is_some() {
            return Err(Error::Connection(
                "Through an SSH tunnel ClickHouse can't check its certificate's host name; \
                 use TLS mode require there"
                    .into(),
            ));
        }
        // A port left out is the HTTP interface's: 8443 with TLS.
        let port = profile.port.unwrap_or(if secure { 8443 } else { 8123 });
        let address = match profile.via {
            Some(via) => via.to_string(),
            None => format!("{}:{port}", url_host(&profile.host)),
        };
        let scheme = if secure { "https" } else { "http" };
        let config = client_config(tls_config(&profile.tls, verify)?).build();
        Ok(Self {
            agent: config.into(),
            url: format!("{scheme}://{address}/"),
            user: profile.username.clone().filter(|user| !user.is_empty()),
            password: password.map(str::to_owned),
            database: profile.database.clone().filter(|db| !db.is_empty()),
            prefix: format!("{}-", session_tag()),
        })
    }

    /// A query id for a statement of this session.
    pub fn query_id(&self) -> String {
        format!("{}{}", self.prefix, QUERIES.fetch_add(1, Ordering::Relaxed))
    }

    /// Whether `query_id` is one of this session's.
    pub fn is_own(&self, query_id: &str) -> bool {
        query_id.starts_with(&self.prefix)
    }

    /**
     * Sends `statement` and reads its answer.
     *
     * # Errors
     * [`Error::Connection`] when unreachable, [`Error::Query`] with the server's message when it refuses.
     */
    pub fn send(&self, statement: Statement<'_>) -> Result<Answer> {
        let mut request = self
            .agent
            .post(&self.url)
            .query("default_format", "JSONCompact")
            .query("output_format_json_quote_64bit_integers", "1")
            .query("output_format_json_quote_decimals", "1")
            .query("query_id", &statement.query_id);
        if let Some(database) = &self.database {
            request = request.query("database", database);
        }
        for (name, value) in &statement.settings {
            request = request.query(*name, value);
        }
        for (name, value) in &statement.params {
            request = request.query(format!("param_{name}"), value);
        }
        if let Some(user) = &self.user {
            request = request.header("X-ClickHouse-User", user);
        }
        if let Some(password) = &self.password {
            request = request.header("X-ClickHouse-Key", password);
        }
        let body = match statement.data {
            Some(data) => format!("{}\n{data}", statement.sql),
            None => statement.sql.to_owned(),
        };
        let mut response = request
            .send(body)
            .map_err(|error| self.unreachable(&error))?;
        let status = response.status();
        let written = response
            .headers()
            .get("X-ClickHouse-Summary")
            .and_then(|summary| summary.to_str().ok())
            .and_then(written_rows);
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_string()
            .map_err(|error| self.unreachable(&error))?;
        if !status.is_success() {
            return Err(refused(&text));
        }
        Ok(answer(&text, written))
    }

    fn unreachable(&self, error: &ureq::Error) -> Error {
        let place = self.url.trim_end_matches('/');
        Error::Connection(format!("Could not reach ClickHouse at {place}: {error}"))
    }
}

/// From the `X-ClickHouse-Summary` header's JSON, whose numbers come quoted.
fn written_rows(summary: &str) -> Option<u64> {
    let summary: Json = serde_json::from_str(summary).ok()?;
    let written = match summary.get("written_rows")? {
        Json::String(text) => text.parse().ok()?,
        Json::Number(n) => n.as_u64()?,
        _ => return None,
    };
    (written > 0).then_some(written)
}

/// Without the code and version around the message: `Code: 60. DB::Exception: Unknown table … (UNKNOWN_TABLE) (version …)`.
fn refused(text: &str) -> Error {
    let message = text.trim();
    let message = message
        .split_once("DB::Exception: ")
        .map_or(message, |(_, rest)| rest);
    let message = message
        .rsplit_once(" (version ")
        .map_or(message, |(message, _)| message);
    Error::Query(message.trim().to_owned())
}

/// Anything not `JSONCompact` (the statement named its own `FORMAT`) reads as lines of text.
fn answer(text: &str, written: Option<u64>) -> Answer {
    let empty = Answer {
        columns: Vec::new(),
        types: Vec::new(),
        rows: Vec::new(),
        written,
    };
    if text.trim().is_empty() {
        return empty;
    }
    let mut parsed: Option<Json> = serde_json::from_str(text).ok();
    let mut take = |key: &str| {
        parsed
            .as_mut()
            .and_then(|json| json.get_mut(key))
            .map(Json::take)
    };
    let (Some(Json::Array(meta)), Some(Json::Array(data))) = (take("meta"), take("data")) else {
        return Answer {
            columns: vec![Column {
                name: "result".into(),
                data_type: None,
            }],
            types: vec!["String".into()],
            rows: text
                .lines()
                .map(|line| vec![Json::String(line.to_owned())])
                .collect(),
            written,
        };
    };
    let (columns, types) = meta
        .iter()
        .map(|column| {
            let name = column
                .get("name")
                .and_then(Json::as_str)
                .unwrap_or_default();
            let ty = column
                .get("type")
                .and_then(Json::as_str)
                .unwrap_or_default();
            (
                Column {
                    name: name.to_owned(),
                    data_type: Some(values::base_type(ty).to_owned()),
                },
                ty.to_owned(),
            )
        })
        .unzip();
    let rows = data
        .into_iter()
        .filter_map(|row| match row {
            Json::Array(cells) => Some(cells),
            _ => None,
        })
        .collect();
    Answer {
        columns,
        types,
        rows,
        written,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_keeps_only_the_message() {
        let text = "Code: 60. DB::Exception: Unknown table expression identifier 'nope' \
                    in scope SELECT * FROM nope. (UNKNOWN_TABLE) (version 25.8.1.1)\n";
        assert_eq!(
            refused(text),
            Error::Query(
                "Unknown table expression identifier 'nope' in scope SELECT * FROM nope. \
                 (UNKNOWN_TABLE)"
                    .into()
            )
        );
        assert_eq!(refused(" plain "), Error::Query("plain".into()));
    }

    #[test]
    fn answers_are_rows_nothing_or_lines() {
        let json =
            r#"{"meta":[{"name":"n","type":"Nullable(UInt64)"}],"data":[["1"],[null]],"rows":2}"#;
        let rows = answer(json, None);
        assert_eq!(rows.columns[0].data_type.as_deref(), Some("UInt64"));
        assert_eq!(rows.types, ["Nullable(UInt64)"]);
        assert_eq!(rows.rows.len(), 2);

        let written = answer("", Some(3));
        assert_eq!((written.columns.len(), written.written), (0, Some(3)));

        let csv = answer("1,a\n2,b\n", None);
        assert_eq!(csv.columns[0].name, "result");
        assert_eq!(csv.rows.len(), 2);
    }

    #[test]
    fn the_summary_says_rows_written() {
        assert_eq!(
            written_rows(r#"{"read_rows":"0","written_rows":"3"}"#),
            Some(3)
        );
        assert_eq!(written_rows(r#"{"written_rows":"0"}"#), None);
        assert_eq!(written_rows("not json"), None);
    }
}
