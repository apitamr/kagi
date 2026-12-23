/*!
 * Requests typed in an Elasticsearch or `OpenSearch` query tab, written as
 * their consoles write them: a line with the method and path, then the body.
 *
 * ```text
 * GET /orders/_search
 * {"query": {"term": {"status": "paid"}}}
 *
 * DELETE /orders/_doc/1
 * ```
 */

use crate::{Destruction, DestructionKind};

/// The methods a request line starts with.
pub(crate) const METHODS: [&str; 5] = ["GET", "POST", "PUT", "DELETE", "HEAD"];

/// Endpoints that only read, though sent by POST for the body they take.
const READS: [&str; 19] = [
    "_analyze",
    "_async_search",
    "_count",
    "_eql",
    "_esql",
    "_explain",
    "_field_caps",
    "_mget",
    "_msearch",
    "_mtermvectors",
    "_pit",
    "_ppl",
    "_rank_eval",
    "_render",
    "_search",
    "_sql",
    "_terms_enum",
    "_termvectors",
    "_validate",
];

const TRIPLE_QUOTE: &str = "\"\"\"";

/// Paths whose next part is the endpoint: `OpenSearch`'s plugins.
const PLUGIN_PREFIXES: [&str; 2] = ["_plugins", "_opendistro"];

/**
 * Endpoints after which the schema is read again: a document written may
 * make its index or new fields.
 */
const SCHEMA_CHANGES: [&str; 16] = [
    "_alias",
    "_aliases",
    "_bulk",
    "_clone",
    "_close",
    "_create",
    "_data_stream",
    "_doc",
    "_mapping",
    "_open",
    "_reindex",
    "_restore",
    "_rollover",
    "_shrink",
    "_split",
    "_update",
];

/// One request of a query tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElasticRequest {
    /// Its method, in capitals.
    pub method: String,
    /// Its path with any query string, from a `/`.
    pub path: String,
    /// Its body as typed; empty for none.
    pub body: String,
}

impl ElasticRequest {
    fn parts(&self) -> impl Iterator<Item = &str> {
        let path = self.path.split(['?', '#']).next().unwrap_or_default();
        path.split('/').filter(|part| !part.is_empty())
    }

    /**
     * The first part starting with `_`, past a plugin's prefix: a
     * document's id can start with one too, so `/logs/_doc/_search` is `_doc`.
     */
    fn endpoint(&self) -> Option<&str> {
        let mut parts = self.parts().filter(|part| part.starts_with('_'));
        let first = parts.next()?;
        if PLUGIN_PREFIXES.contains(&first) {
            parts.next()
        } else {
            Some(first)
        }
    }

    /// Whether it may change anything on the server.
    #[must_use]
    pub fn changes_data(&self) -> bool {
        match self.method.as_str() {
            "GET" | "HEAD" => false,
            "POST" => {
                !self.endpoint().is_some_and(|name| READS.contains(&name)) || self.deletes_by_sql()
            }
            _ => true,
        }
    }

    /**
     * A word in a string counts too: asking once too often beats running a
     * delete unasked.
     */
    fn deletes_by_sql(&self) -> bool {
        self.endpoint() == Some("_sql") && self.body.to_ascii_uppercase().contains("DELETE")
    }

    fn changes_schema(&self) -> bool {
        // Any part: a snapshot's `_restore` comes after `_snapshot`.
        self.changes_data()
            && (self.endpoint().is_none()
                || self.parts().any(|part| SCHEMA_CHANGES.contains(&part)))
    }

    /// What it destroys, if it drops an index or a data stream or deletes by a query.
    #[must_use]
    pub fn destruction(&self) -> Option<Destruction> {
        let parts: Vec<&str> = self.parts().collect();
        match (self.method.as_str(), parts.as_slice()) {
            ("DELETE", ["_data_stream", name]) => Some(Destruction {
                kind: DestructionKind::Drop("data stream".into()),
                name: (*name).to_owned(),
            }),
            // Not an endpoint (`DELETE /_pit`), but for every index.
            ("DELETE", [name]) if !name.starts_with('_') || *name == "_all" => Some(Destruction {
                kind: DestructionKind::Drop("index".into()),
                name: (*name).to_owned(),
            }),
            ("POST", [name, "_delete_by_query"]) => Some(Destruction {
                kind: DestructionKind::Truncate,
                name: (*name).to_owned(),
            }),
            _ => None,
        }
    }
}

/**
 * The requests in `text`: each starts at a line of a method and a path,
 * and what follows is its body. `#` and `//` comments are skipped, but not
 * inside a console's `"""` strings, which are written out as JSON's.
 *
 * # Errors
 * What is wrong, for the user: no request, or text before the first.
 */
pub fn elastic_requests(text: &str) -> Result<Vec<ElasticRequest>, String> {
    let mut requests: Vec<ElasticRequest> = Vec::new();
    let mut in_string = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if !in_string {
            if let Some((method, path)) = request_line(line) {
                requests.push(ElasticRequest {
                    method,
                    path,
                    body: String::new(),
                });
                continue;
            }
            if is_comment(trimmed) {
                continue;
            }
        }
        match requests.last_mut() {
            Some(request) => {
                request.body.push_str(line);
                request.body.push('\n');
                in_string ^= line.matches(TRIPLE_QUOTE).count() % 2 == 1;
            }
            None if trimmed.is_empty() => {}
            None => return Err(NOT_A_REQUEST.to_owned()),
        }
    }
    for request in &mut requests {
        request.body = json_strings(request.body.trim());
    }
    if requests.is_empty() {
        return Err(NOT_A_REQUEST.to_owned());
    }
    Ok(requests)
}

/// Whether `text`'s requests may leave other indices, aliases or fields than there were.
#[must_use]
pub(crate) fn elastic_changes_schema(text: &str) -> bool {
    elastic_requests(text).is_ok_and(|requests| requests.iter().any(ElasticRequest::changes_schema))
}

/// One left open stays, for the JSON check to report.
fn json_strings(body: &str) -> String {
    let parts: Vec<&str> = body.split(TRIPLE_QUOTE).collect();
    if parts.len().is_multiple_of(2) {
        return body.to_owned();
    }
    parts
        .iter()
        .enumerate()
        .map(|(ix, part)| {
            if ix % 2 == 1 {
                serde_json::Value::from(*part).to_string()
            } else {
                (*part).to_owned()
            }
        })
        .collect()
}

const NOT_A_REQUEST: &str =
    "Start with a method and a path, as in the console: GET /orders/_search";

fn is_comment(line: &str) -> bool {
    line.starts_with('#') || line.starts_with("//")
}

fn request_line(line: &str) -> Option<(String, String)> {
    let mut words = line.split_whitespace();
    let method = words.next()?.to_ascii_uppercase();
    let path = words.next()?;
    let rest_is_comment = words.next().is_none_or(is_comment);
    if !METHODS.contains(&method.as_str()) || !rest_is_comment {
        return None;
    }
    let path = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    Some((method, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(method: &str, path: &str) -> ElasticRequest {
        ElasticRequest {
            method: method.into(),
            path: path.into(),
            body: String::new(),
        }
    }

    #[test]
    fn reads_requests_with_their_bodies() {
        let text =
            "# the paid ones\nGET /orders/_search\n{\n  \"size\": 1\n}\n\nget _cat/indices\n";
        let requests = elastic_requests(text).unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].path, "/orders/_search");
        assert_eq!(requests[0].body, "{\n  \"size\": 1\n}");
        assert_eq!(requests[1].method, "GET");
        assert_eq!(requests[1].path, "/_cat/indices");
        assert_eq!(requests[1].body, "");
    }

    #[test]
    fn a_comment_between_requests_is_no_part_of_a_body() {
        let requests = elastic_requests("GET /a\n{\"size\":1}\n\n# next\nGET /b").unwrap();
        assert_eq!(requests[0].body, "{\"size\":1}");
        assert_eq!(requests[1].path, "/b");
    }

    #[test]
    fn a_comment_may_follow_a_requests_path() {
        let requests = elastic_requests("PUT /a\nGET /a/_doc/1 # the one\nGET /b // next").unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[1].path, "/a/_doc/1");
        assert_eq!(requests[0].body, "");
    }

    #[test]
    fn keeps_a_bulk_body_a_line_each() {
        let text = "POST /_bulk\n{\"delete\":{\"_index\":\"a\",\"_id\":\"1\"}}\n{\"index\":{}}\n";
        let requests = elastic_requests(text).unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].body.lines().count(), 2);
    }

    #[test]
    fn a_consoles_multi_line_string_is_written_as_json() {
        let text = "POST /a/_update/1\n{\"script\": {\"source\": \"\"\"\nGET /nothing\n# kept\nctx.n = \"x\";\n\"\"\"}}\nGET /b";
        let requests = elastic_requests(text).unwrap();
        assert_eq!(requests.len(), 2);
        let body: serde_json::Value = serde_json::from_str(&requests[0].body).unwrap();
        assert_eq!(
            body["script"]["source"],
            "\nGET /nothing\n# kept\nctx.n = \"x\";\n"
        );
        let open = elastic_requests("POST /a\n{\"s\": \"\"\"x}").unwrap();
        assert_eq!(open[0].body, "{\"s\": \"\"\"x}");
    }

    #[test]
    fn text_that_is_no_request_is_refused() {
        assert!(elastic_requests("").is_err());
        assert!(elastic_requests("  \n# nothing\n").is_err());
        assert!(elastic_requests("{\"query\": {}}").is_err());
        assert!(elastic_requests("FETCH /a").is_err());
    }

    #[test]
    fn a_body_line_with_three_words_starts_nothing() {
        let requests = elastic_requests("POST /a/_doc\nGET the thing\n").unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].body, "GET the thing");
    }

    #[test]
    fn reads_and_writes_are_told_apart() {
        for read in [
            request("GET", "/a/_doc/1"),
            request("HEAD", "/a"),
            request("POST", "/a/_search"),
            request("POST", "/_search/scroll"),
            request("POST", "/a/_count?pretty"),
            request("POST", "/_sql"),
            request("POST", "/_plugins/_sql"),
            request("POST", "/_opendistro/_ppl"),
        ] {
            assert!(!read.changes_data(), "{read:?}");
        }
        let sql = |body: &str| ElasticRequest {
            body: body.into(),
            ..request("POST", "/_plugins/_sql")
        };
        assert!(!sql(r#"{"query": "SELECT * FROM a"}"#).changes_data());
        assert!(sql(r#"{"query": "delete from a"}"#).changes_data());
        for write in [
            request("PUT", "/a"),
            request("DELETE", "/a/_doc/1"),
            request("POST", "/a/_doc"),
            request("POST", "/a/_doc/_search"),
            request("POST", "/_bulk"),
            request("POST", "/a/_update_by_query"),
            request("POST", "/_plugins/_ism/add/a"),
        ] {
            assert!(write.changes_data(), "{write:?}");
        }
    }

    #[test]
    fn what_changes_the_schema_is_named() {
        assert!(request("PUT", "/a").changes_schema());
        assert!(request("DELETE", "/a").changes_schema());
        assert!(request("PUT", "/a/_mapping").changes_schema());
        assert!(request("POST", "/_aliases").changes_schema());
        assert!(request("POST", "/a/_doc").changes_schema());
        assert!(request("POST", "/_bulk").changes_schema());
        assert!(request("POST", "/_snapshot/repo/snap/_restore").changes_schema());
        assert!(!request("DELETE", "/_pit").changes_schema());
        assert!(!request("POST", "/a/_search").changes_schema());
        assert!(!request("GET", "/a").changes_schema());
        assert!(elastic_changes_schema("PUT /a\n\nGET /a/_search"));
        assert!(!elastic_changes_schema("GET /a/_search"));
        assert!(!elastic_changes_schema("not a request"));
    }

    #[test]
    fn dropping_an_index_is_destruction_but_a_document_is_not() {
        let found = |method, path| request(method, path).destruction();
        assert_eq!(
            found("DELETE", "/orders?ignore_unavailable=true"),
            Some(Destruction {
                kind: DestructionKind::Drop("index".into()),
                name: "orders".into()
            })
        );
        assert_eq!(
            found("DELETE", "/_data_stream/logs").map(|d| d.name),
            Some("logs".into())
        );
        assert_eq!(
            found("POST", "/orders/_delete_by_query").map(|d| d.kind),
            Some(DestructionKind::Truncate)
        );
        assert_eq!(found("DELETE", "/orders/_doc/1"), None);
        assert_eq!(found("DELETE", "/_pit"), None);
        assert_eq!(
            found("DELETE", "/_all").map(|d| d.name),
            Some("_all".into())
        );
        assert_eq!(found("GET", "/orders"), None);
    }
}
