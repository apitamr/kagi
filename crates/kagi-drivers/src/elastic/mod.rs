/*!
 * Elasticsearch driver, and `OpenSearch`'s, over their REST APIs (`ureq`, TLS through rustls on ring).
 *
 * - Elasticsearch 7 and later, any `OpenSearch`; before 7.10 text filters match case as it is.
 * - TLS mode prefer tries HTTPS first, as Elasticsearch 8 serves it unless told not to, and falls back to HTTP.
 * - Verify-CA checks the chain alone through a connector of its own (`ureq_tls`), as `ureq` checks all or nothing.
 * - Sorting ends with `_doc` and every search names the session as its `preference`, so pages stay stable.
 * - Past the result window a page is reached by scrolling through ids, then read by id.
 * - No transactions: documents are read first and written under their sequence numbers and routing (`write`).
 * - Stop cancels the tasks carrying the session's `X-Opaque-Id`; a user without the `monitor` privilege can't see them, so the server finishes that search by itself.
 *
 * The integration tests need a server and are ignored by default (the sandbox's, `make sandbox`):
 *
 * ```sh
 * KAGI_TEST_ELASTIC=elasticsearch://elastic:sandbox@127.0.0.1:59200 \
 *     cargo test -p kagi-drivers elastic -- --ignored --test-threads=1
 * KAGI_TEST_ELASTIC=opensearch://127.0.0.1:59201 \
 *     cargo test -p kagi-drivers elastic -- --ignored --test-threads=1
 * ```
 */

mod activity;
mod catalog;
mod http;
mod query;
mod sign;
#[cfg(test)]
mod tests;
mod values;
mod write;

use std::{borrow::Cow, collections::HashMap, sync::Arc};

use kagi_core::{
    Activity, BrowseRequest, Canceller, Catalog, Column, ConnectionProfile, DocumentChange, Driver,
    EditTarget, ElasticRequest, Engine, Error, Kill, OPENSEARCH, QueryRequest, Result, ResultSet,
    RowChange, SchemaKey, Session, TableStructure, TlsMode, elastic_requests,
};
use serde_json::{Value as Json, json};

use self::{
    catalog::Field,
    http::{Body, Http, Reply, checked, encoded, reason_of, refused, safe_path, unreached},
};

/// `index.max_result_window`'s default: how deep `from` and `size` reach unless an index says less.
const MAX_WINDOW: usize = 10_000;
const SCROLL_KEPT: &str = "1m";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavor {
    Elasticsearch,
    OpenSearch,
}

impl Flavor {
    const fn label(self) -> &'static str {
        match self {
            Self::Elasticsearch => "Elasticsearch",
            Self::OpenSearch => "OpenSearch",
        }
    }
}

/// Opens Elasticsearch and `OpenSearch` sessions.
pub struct ElasticDriver;

impl Driver for ElasticDriver {
    fn engine(&self) -> Engine {
        Engine::Elastic
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        crate::rustls_ready();
        let (http, reply) = reach(profile, password)?;
        let picked = if profile.database_type.as_deref() == Some(OPENSEARCH) {
            Flavor::OpenSearch
        } else {
            Flavor::Elasticsearch
        };
        // A user may be kept from this and still read indices.
        let about = (reply.status != 403)
            .then(|| checked(&reply))
            .transpose()
            .map_err(|error| Error::Connection(error.to_string()))?;
        let number = about
            .as_ref()
            .and_then(|about| about.pointer("/version/number"));
        if about.is_some() && number.is_none() {
            return Err(Error::Connection(
                "This address answers, but not as Elasticsearch or OpenSearch".into(),
            ));
        }
        let flavor = about.as_ref().map_or(picked, flavor_of);
        let version = number.and_then(Json::as_str).map(str::to_owned);
        let release = version.as_deref().and_then(release_of);
        if flavor == Flavor::Elasticsearch && release.is_some_and(|(major, _)| major < 7) {
            return Err(Error::Connection(format!(
                "Kagi reads Elasticsearch 7 and later: this server is {}",
                version.as_deref().unwrap_or_default()
            )));
        }
        Ok(Box::new(ElasticSession {
            flavor,
            version,
            fold_case: flavor == Flavor::OpenSearch
                || release.is_none_or(|release| release >= (7, 10)),
            pattern: profile
                .database
                .as_deref()
                .map(str::trim)
                .filter(|pattern| !pattern.is_empty())
                .map(str::to_owned),
            fields: HashMap::new(),
            windows: HashMap::new(),
            http: Arc::new(http),
        }))
    }
}

/// Prefer takes HTTP only when HTTPS can't be reached, so a password goes in the clear only to a server that offers nothing else.
fn reach(profile: &ConnectionProfile, password: Option<&str>) -> Result<(Http, Reply)> {
    let about = |secure| -> Result<(Http, Result<Reply>)> {
        let http = Http::new(profile, password, secure)?;
        let reply = http.send_short("GET", "/", "");
        Ok((http, reply))
    };
    let (http, reply) = match profile.tls.mode {
        TlsMode::Disable => about(false)?,
        TlsMode::Prefer => match about(true)? {
            (_, reply) if unreached(&reply) => about(false)?,
            reached => reached,
        },
        _ => about(true)?,
    };
    Ok((http, reply?))
}

fn release_of(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split('.').map(str::parse);
    Some((parts.next()?.ok()?, parts.next()?.ok()?))
}

fn flavor_of(about: &Json) -> Flavor {
    if about
        .pointer("/version/distribution")
        .and_then(Json::as_str)
        == Some("opensearch")
    {
        Flavor::OpenSearch
    } else {
        Flavor::Elasticsearch
    }
}

/// A session on a cluster: stateless REST, so only what it has learned.
pub struct ElasticSession {
    http: Arc<Http>,
    flavor: Flavor,
    version: Option<String>,
    fold_case: bool,
    /// `None` for all.
    pattern: Option<String>,
    fields: HashMap<String, Vec<Field>>,
    windows: HashMap<String, usize>,
}

impl ElasticSession {
    fn run(&mut self, request: &ElasticRequest) -> Result<ResultSet> {
        let kind = body_kind(request)?;
        let path = safe_path(&with_json_format(&request.path));
        // What takes a line each wants its last one ended too.
        let body = match kind {
            Body::Lines => Cow::Owned(format!("{}\n", request.body)),
            Body::Json => Cow::Borrowed(request.body.as_str()),
        };
        let outcome = self.http.send(&request.method, &path, body, kind);
        // Stopped or refused, it may still have done some of it.
        if request.changes_data() {
            self.forget();
        }
        let reply = outcome?;
        if request.method == "HEAD" {
            return Ok(values::reply_result(&json!({ "status": reply.status })));
        }
        let Some(json) = reply.json() else {
            if reply.status >= 400 {
                return Err(refused(&reply));
            }
            return Ok(text_result(&reply.text));
        };
        // A document not found comes with a 404 and says so itself.
        if reply.status >= 400 && (reply.status != 404 || json.get("error").is_some()) {
            return Err(refused(&reply));
        }
        if let Some(problem) = bulk_problem(&json) {
            return Err(Error::Query(problem));
        }
        Ok(values::reply_result(&json))
    }

    /// A page past the result window: ids by scrolling, `window` at a time and without their sources, then those of the page read by id.
    fn deep_page(
        &self,
        index: &str,
        search: &Json,
        request: &BrowseRequest,
        window: usize,
    ) -> Result<Vec<Json>> {
        let mut body = search.clone();
        body["size"] = json!(window);
        body["_source"] = json!(false);
        let path = format!(
            "/{index}/_search?scroll={SCROLL_KEPT}&preference={}",
            self.http.tag
        );
        let began = self.http.stops();
        let reply = self.http.json("POST", &path, &body)?;
        let mut scroll_id = reply.get("_scroll_id").cloned();
        let found = self.scroll_to(reply, &mut scroll_id, request, began);
        // Kept a minute otherwise, against a cluster-wide limit.
        let close = json!({ "scroll_id": [scroll_id] }).to_string();
        self.http
            .send("DELETE", "/_search/scroll", &close, Body::Json)
            .ok();
        let found = found?;
        if found.is_empty() {
            return Ok(found);
        }
        let mut reply = self
            .http
            .json("POST", "/_mget", &json!({ "docs": found }))?;
        let mut documents = Vec::with_capacity(found.len());
        for document in taken_list(&mut reply, "/docs") {
            if let Some(error) = document.get("error") {
                return Err(Error::Query(reason_of(error)));
            }
            // One deleted since its id was read isn't on the page any more.
            if document.get("found").and_then(Json::as_bool) == Some(true) {
                documents.push(document);
            }
        }
        Ok(documents)
    }

    /// Scrolls on from `reply` to `request`'s page; stops when Stop was pressed since `began`.
    fn scroll_to(
        &self,
        mut reply: Json,
        scroll_id: &mut Option<Json>,
        request: &BrowseRequest,
        began: u64,
    ) -> Result<Vec<Json>> {
        let wanted = request.limit.saturating_add(1);
        let mut skipped = 0;
        let mut found: Vec<Json> = Vec::with_capacity(wanted);
        loop {
            if self.http.stopped_since(began) {
                return Err(Error::Cancelled);
            }
            let hits = hits_of(&reply);
            if hits.is_empty() {
                return Ok(found);
            }
            let skip = (request.offset - skipped).min(hits.len());
            skipped += skip;
            found.extend(
                hits.iter()
                    .skip(skip)
                    .take(wanted - found.len())
                    .map(place_of),
            );
            if found.len() == wanted {
                return Ok(found);
            }
            let scroll = json!({"scroll": SCROLL_KEPT, "scroll_id": scroll_id});
            reply = self.http.json("POST", "/_search/scroll", &scroll)?;
            if let Some(id) = reply.get("_scroll_id") {
                *scroll_id = Some(id.clone());
            }
        }
    }
}

/// A document routed by hand isn't where its id alone leads.
fn place_of(hit: &Json) -> Json {
    let mut place = json!({"_index": hit.get("_index"), "_id": hit.get("_id")});
    if let Some(routing) = hit.get("_routing") {
        place["routing"] = routing.clone();
    }
    place
}

fn taken_list(reply: &mut Json, pointer: &str) -> Vec<Json> {
    match reply.pointer_mut(pointer).map(Json::take) {
        Some(Json::Array(items)) => items,
        _ => Vec::new(),
    }
}

fn hits_of(reply: &Json) -> &[Json] {
    reply
        .pointer("/hits/hits")
        .and_then(Json::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A line each for what takes that, else it must be JSON, which the server would refuse less clearly.
fn body_kind(request: &ElasticRequest) -> Result<Body> {
    let path = request.path.split('?').next().unwrap_or_default();
    if ["/_bulk", "/_msearch", "/_msearch/template"]
        .iter()
        .any(|end| path.ends_with(end))
    {
        return Ok(Body::Lines);
    }
    if !request.body.is_empty()
        && let Err(error) = serde_json::from_str::<Json>(&request.body)
    {
        return Err(Error::Query(format!("The body isn't JSON: {error}")));
    }
    Ok(Body::Json)
}

/// `path`, a `_cat` one asked for as JSON, which shows as a table.
fn with_json_format(path: &str) -> String {
    if !path.starts_with("/_cat/") || path.contains("format=") {
        return path.to_owned();
    }
    let separator = if path.contains('?') { '&' } else { '?' };
    format!("{path}{separator}format=json")
}

fn text_result(text: &str) -> ResultSet {
    ResultSet {
        columns: vec![Column {
            name: "reply".into(),
            data_type: None,
        }],
        rows: text
            .lines()
            .map(|line| vec![kagi_core::Value::Text(line.to_owned())])
            .collect(),
        ..ResultSet::default()
    }
}

/// Says which requests before `ix` ran, for a refusal; others (Stop, a lost server) say enough.
fn in_a_run(error: Error, ix: usize, count: usize) -> Error {
    match error {
        Error::Query(why) if ix > 0 => Error::Query(format!(
            "Request {} of {count}: {why}. The ones before it ran",
            ix + 1
        )),
        other => other,
    }
}

/// What failed of a `_bulk` that answers 200 whatever its items did.
fn bulk_problem(reply: &Json) -> Option<String> {
    if reply.get("errors").and_then(Json::as_bool) != Some(true) {
        return None;
    }
    let items = reply.get("items")?.as_array()?;
    let errors: Vec<&Json> = items
        .iter()
        .filter_map(Json::as_object)
        .filter_map(|item| item.values().next()?.get("error"))
        .collect();
    let first = errors.first()?;
    Some(format!(
        "{} of {} items failed; the others were written. The first: {}",
        errors.len(),
        items.len(),
        reason_of(first)
    ))
}

impl Session for ElasticSession {
    fn canceller(&self) -> Arc<dyn Canceller> {
        self.http.clone()
    }

    fn catalog(&mut self) -> Result<Catalog> {
        self.read_catalog()
    }

    fn structure(&mut self, _namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        self.read_structure(table)
    }

    /// Indices have no foreign keys.
    fn foreign_keys(&mut self, _namespace: &str) -> Result<Option<Vec<SchemaKey>>> {
        Ok(Some(Vec::new()))
    }

    fn server_version(&mut self) -> Option<String> {
        self.version.clone()
    }

    fn database_type(&self) -> Option<&'static str> {
        (self.flavor == Flavor::OpenSearch).then_some(OPENSEARCH)
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        let requests = elastic_requests(&request.text).map_err(Error::Query)?;
        let began = self.http.stops();
        let mut result = ResultSet::default();
        for (ix, typed) in requests.iter().enumerate() {
            if self.http.stopped_since(began) {
                return Err(Error::Cancelled);
            }
            result = self
                .run(typed)
                .map_err(|error| in_a_run(error, ix, requests.len()))?;
        }
        Ok(values::limited(result, request.row_limit))
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let name = request.table.name.clone();
        let fold_case = self.fold_case;
        let fields = self.fields_of(&name)?;
        let search = json!({
            "query": query::query(&request.filters, fields, fold_case)?,
            "sort": query::sort(&request.sort, fields)?,
        });
        let window = self.window_of(&name);
        let index = encoded(&name);
        let wanted = request.limit.saturating_add(1);
        let mut hits = if request.offset.saturating_add(wanted) <= window {
            let mut body = search;
            body["from"] = json!(request.offset);
            body["size"] = json!(wanted);
            // Not for a scroll, which refuses it.
            body["track_total_hits"] = json!(false);
            let path = format!("/{index}/_search?preference={}", self.http.tag);
            taken_list(&mut self.http.json("POST", &path, &body)?, "/hits/hits")
        } else {
            self.deep_page(&index, &search, request, window)?
        };
        let truncated = hits.len() > request.limit;
        hits.truncate(request.limit);
        let known = request
            .table
            .columns
            .iter()
            .map(|column| Column {
                name: column.name.clone(),
                data_type: Some(column.data_type.clone()),
            })
            .collect();
        Ok(values::hits_result(&hits, known, truncated))
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let name = request.table.name.clone();
        let fold_case = self.fold_case;
        let fields = self.fields_of(&name)?;
        let body = json!({ "query": query::query(&request.filters, fields, fold_case)? });
        let path = format!("/{}/_count", encoded(&name));
        let reply = self.http.json("POST", &path, &body)?;
        reply
            .get("count")
            .and_then(Json::as_u64)
            .ok_or_else(|| Error::Query("The server's answer has no count".into()))
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        self.write_rows(target, changes)
    }

    fn apply_documents(&mut self, target: &EditTarget, changes: &[DocumentChange]) -> Result<u64> {
        self.write_documents(target, changes)
    }

    fn activity(&mut self) -> Result<Option<Vec<Activity>>> {
        activity::read(&self.http).map(Some)
    }

    fn kill(&mut self, id: &str, kill: Kill) -> Result<()> {
        activity::kill(&self.http, id, kill)
    }
}
