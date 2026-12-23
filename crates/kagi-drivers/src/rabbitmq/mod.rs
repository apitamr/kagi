/*!
 * RabbitMQ driver: a client of the management plugin's HTTP API (`api`), through ureq.
 *
 * RabbitMQ reads a queue only by taking its messages, so a queue's table takes the
 * ones it shows and puts them back at once (`ack_requeue_true`): they come back
 * marked redelivered, and may change order. Stream queues refuse it.
 *
 * The integration tests need a server and are ignored by default:
 *
 * ```sh
 * docker run -d --rm --name kagi-rabbitmq -p 55672:15672 \
 *   -e RABBITMQ_DEFAULT_USER=kagi -e RABBITMQ_DEFAULT_PASS=Kagi_sandbox_2026 rabbitmq:4.1-management
 * KAGI_TEST_RABBITMQ=rabbitmq://kagi:Kagi_sandbox_2026@127.0.0.1:55672 \
 *   cargo test -p kagi-drivers rabbitmq -- --ignored
 * ```
 */

mod api;
mod command;
mod rows;
mod tables;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use base64::Engine as _;
use kagi_core::{
    BrowseRequest, Canceller, Catalog, ConnectionProfile, Databases, Driver, EditTarget, Engine,
    Error, Filter, Namespace, QueryRequest, Result, ResultSet, RowChange, Session, TableDef,
    TableStructure, Value,
};
use serde_json::{Value as Json, json};

use self::{
    api::{Api, name},
    command::Command,
    rows::exchange_name,
    tables::{EXCHANGES_NAMESPACE, OVERVIEW_NAMESPACE, Place, QUEUES_NAMESPACE},
};
use crate::shared::held_rows;

/// The most messages a peek takes: each is taken and put back, so a page reaches no further.
pub(super) const PEEK_CAP: usize = 100;

const PAYLOAD_CAP: u64 = 1024 * 1024;

/// How long a page's read is kept for the count that follows it.
const KEPT_FOR: Duration = Duration::from_secs(5);

const DEFAULT_VHOST: &str = "/";

/// Opens RabbitMQ sessions.
pub struct RabbitmqDriver;

impl Driver for RabbitmqDriver {
    fn engine(&self) -> Engine {
        Engine::Rabbitmq
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        crate::rustls_ready();
        let api = Api::new(profile, password)?;
        let overview = api.get("/overview")?;
        let named = profile
            .database
            .as_deref()
            .map(str::trim)
            .filter(|vhost| !vhost.is_empty());
        let vhost = named.unwrap_or(DEFAULT_VHOST).to_owned();
        // Reaching it now says at once that it isn't there or not allowed.
        api.get(&format!("/vhosts/{}", name(&vhost)))?;
        Ok(Box::new(RabbitmqSession {
            api,
            vhost,
            lists_vhosts: named.is_none(),
            version: overview
                .get("rabbitmq_version")
                .and_then(Json::as_str)
                .map(str::to_owned),
            kept: None,
            read_only: false,
            cancelled: Arc::new(AtomicBool::new(false)),
        }))
    }
}

struct Kept {
    place: Place,
    /// The page's filters: a count with others reads again.
    filters: Vec<Vec<(String, Filter)>>,
    items: Vec<Json>,
    /// How many messages a peek left behind its last.
    left: u64,
    at: Instant,
}

struct RabbitmqSession {
    api: Api,
    vhost: String,
    lists_vhosts: bool,
    version: Option<String>,
    kept: Option<Kept>,
    read_only: bool,
    cancelled: Arc<AtomicBool>,
}

impl RabbitmqSession {
    fn path(&self, kind: &str) -> String {
        format!("/{kind}/{}", name(&self.vhost))
    }

    fn list(&self, kind: &str) -> Result<Vec<Json>> {
        array(self.api.get(&self.path(kind))?, kind)
    }

    /// Only their names are asked for, not their statistics.
    fn names(&self, kind: &str) -> Result<Vec<String>> {
        let items = array(
            self.api.get(&format!("{}?columns=name", self.path(kind)))?,
            kind,
        )?;
        let mut names: Vec<String> = items
            .iter()
            .filter_map(|item| item.get("name").and_then(Json::as_str).map(str::to_owned))
            .collect();
        names.sort();
        Ok(names)
    }

    fn bindings_from(&self, exchange: &str) -> Result<Vec<Json>> {
        let path = format!(
            "{}/{}/bindings/source",
            self.path("exchanges"),
            name(exchange_name(exchange))
        );
        array(self.api.get(&path)?, "bindings")
    }

    fn peek(&self, queue: &str, count: usize) -> Result<Vec<Json>> {
        if count > PEEK_CAP {
            return Err(Error::Query(format!(
                "A peek takes at most {PEEK_CAP} messages: each is taken and put back"
            )));
        }
        let path = format!("{}/{}/get", self.path("queues"), name(queue));
        let body = json!({
            "count": count,
            "ackmode": "ack_requeue_true",
            "encoding": "auto",
            "truncate": PAYLOAD_CAP,
        });
        array(self.api.post(&path, &body)?, "messages")
    }

    /// By the server's statistics, which lag a few seconds behind.
    fn ready(&self, queue: &str) -> Result<u64> {
        let info = self
            .api
            .get(&format!("{}/{}", self.path("queues"), name(queue)))?;
        Ok(info
            .get("messages_ready")
            .and_then(Json::as_u64)
            .unwrap_or_default())
    }

    /// The items, and how many messages a queue's peek left behind.
    fn read(&self, place: &Place, request: &BrowseRequest) -> Result<(Vec<Json>, u64)> {
        match place {
            Place::Queues => Ok((self.list("queues")?, 0)),
            Place::Exchanges => Ok((self.list("exchanges")?, 0)),
            Place::Bindings => Ok((self.list("bindings")?, 0)),
            Place::Exchange(exchange) => Ok((self.bindings_from(exchange)?, 0)),
            Place::Queue(queue) => {
                if request.offset >= PEEK_CAP {
                    return Err(Error::Query(format!(
                        "Peeking reaches only the first {PEEK_CAP} messages of a queue"
                    )));
                }
                let wanted = if held_rows::is_plain(request) {
                    request
                        .offset
                        .saturating_add(request.limit)
                        .saturating_add(1)
                        .min(PEEK_CAP)
                } else {
                    PEEK_CAP
                };
                let messages = self.peek(queue, wanted)?;
                // Each message says how many were left behind it.
                let left = messages
                    .last()
                    .and_then(|m| m.get("message_count"))
                    .and_then(Json::as_u64)
                    .unwrap_or_default();
                Ok((messages, left))
            }
        }
    }

    fn refuse_if_read_only(&self, what: &str) -> Result<()> {
        if self.read_only {
            return Err(Error::Query(format!(
                "This connection is read-only: {what} is refused"
            )));
        }
        Ok(())
    }

    fn run(&mut self, command: Command) -> Result<ResultSet> {
        let listed = |place: Place, items: Vec<Json>| {
            Ok(ResultSet {
                columns: held_rows::columns(&place.def()),
                rows: rows_of(&place, &items).collect(),
                ..ResultSet::default()
            })
        };
        match command {
            Command::Overview => Ok(overview(&self.api.get("/overview")?)),
            Command::Vhosts => Ok(held_rows::result(
                &["name"],
                self.vhosts()?
                    .into_iter()
                    .map(|v| vec![Value::Text(v)])
                    .collect(),
            )),
            Command::Queues => listed(Place::Queues, self.list("queues")?),
            Command::Exchanges => listed(Place::Exchanges, self.list("exchanges")?),
            Command::Bindings(None) => listed(Place::Bindings, self.list("bindings")?),
            Command::Bindings(Some(exchange)) => {
                listed(Place::Bindings, self.bindings_from(&exchange)?)
            }
            Command::Peek { queue, count } => {
                let messages = self.peek(&queue, count)?;
                listed(Place::Queue(queue), messages)
            }
            Command::Publish {
                exchange,
                routing_key,
                payload,
            } => self.publish(&exchange, &routing_key, &payload),
            Command::Purge(queue) => {
                self.refuse_if_read_only("purging a queue")?;
                /*
                 * The API says not how many it dropped, and its statistics
                 * lag, so no count is given.
                 */
                self.api.delete(&format!(
                    "{}/{}/contents",
                    self.path("queues"),
                    name(&queue)
                ))?;
                Ok(held_rows::result(
                    &["queue", "status"],
                    vec![vec![Value::Text(queue), Value::Text("purged".into())]],
                ))
            }
        }
    }

    fn publish(&self, exchange: &str, routing_key: &str, payload: &[u8]) -> Result<ResultSet> {
        self.refuse_if_read_only("publishing")?;
        let (payload_text, encoding) = match std::str::from_utf8(payload) {
            Ok(text) => (text.to_owned(), "string"),
            Err(_) => (
                base64::engine::general_purpose::STANDARD.encode(payload),
                "base64",
            ),
        };
        let path = format!(
            "{}/{}/publish",
            self.path("exchanges"),
            name(exchange_name(exchange))
        );
        let answer = self.api.post(
            &path,
            &json!({
                "properties": {},
                "routing_key": routing_key,
                "payload": payload_text,
                "payload_encoding": encoding,
            }),
        )?;
        let routed = answer.get("routed").and_then(Json::as_bool) == Some(true);
        Ok(held_rows::result(
            &["exchange", "routing_key", "size", "status"],
            vec![vec![
                Value::Text(exchange_name(exchange).to_owned()),
                Value::Text(routing_key.to_owned()),
                held_rows::int(payload.len() as u64),
                Value::Text(if routed { "routed" } else { "no queue took it" }.into()),
            ]],
        ))
    }

    fn vhosts(&self) -> Result<Vec<String>> {
        let vhosts = array(self.api.get("/vhosts?columns=name")?, "virtual hosts")?;
        Ok(vhosts
            .iter()
            .filter_map(|v| v.get("name").and_then(Json::as_str).map(str::to_owned))
            .collect())
    }
}

impl Session for RabbitmqSession {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(crate::FlagStop(self.cancelled.clone()))
    }

    fn catalog(&mut self) -> Result<Catalog> {
        let queues = self.names("queues")?;
        // The default exchange is listed as "", shown by its paths' name.
        let mut exchanges: Vec<String> = self
            .names("exchanges")?
            .into_iter()
            .map(|name| exchange_name(&name).to_owned())
            .collect();
        exchanges.sort();
        let namespace = |name: &str, tables: Vec<TableDef>| Namespace {
            name: name.into(),
            tables,
            ..Namespace::default()
        };
        Ok(Catalog {
            namespaces: vec![
                namespace(
                    OVERVIEW_NAMESPACE,
                    vec![
                        Place::Queues.def(),
                        Place::Exchanges.def(),
                        Place::Bindings.def(),
                    ],
                ),
                namespace(
                    QUEUES_NAMESPACE,
                    queues.into_iter().map(|q| Place::Queue(q).def()).collect(),
                ),
                namespace(
                    EXCHANGES_NAMESPACE,
                    exchanges
                        .into_iter()
                        .map(|x| Place::Exchange(x).def())
                        .collect(),
                ),
            ],
            ..Catalog::default()
        })
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        Ok(Place::of(namespace, table)?.structure())
    }

    fn server_version(&mut self) -> Option<String> {
        self.version.as_ref().map(|v| format!("RabbitMQ {v}"))
    }

    fn databases(&mut self) -> Result<Option<Databases>> {
        if !self.lists_vhosts {
            return Ok(None);
        }
        Ok(Some(Databases {
            current: self.vhost.clone(),
            names: self.vhosts()?,
        }))
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        self.cancelled.store(false, Ordering::SeqCst);
        let mut last = None;
        for line in kagi_core::command_line::lines(&request.text) {
            if self.cancelled.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            let command = command::parse(kagi_core::command_line::words(line)?)?;
            last = Some(self.run(command)?);
        }
        let mut set = last.ok_or_else(|| Error::Query(command::USAGE.into()))?;
        if let Some(limit) = request.row_limit
            && set.rows.len() > limit
        {
            set.rows.truncate(limit);
            set.truncated = true;
        }
        Ok(set)
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let place = Place::of(request.namespace.as_deref(), &request.table.name)?;
        let def = place.def();
        let (items, left) = self.read(&place, request)?;
        let mut set = held_rows::page(&def, rows_of(&place, &items), |row| row, request)?;
        /*
         * A peek stopped at its cap with messages behind: the page shows
         * only those it took.
         */
        if left > 0 && items.len() >= PEEK_CAP {
            set.scan_cap = Some(PEEK_CAP as u64);
        }
        self.kept = Some(Kept {
            place,
            filters: request.filters.clone(),
            items,
            left,
            at: Instant::now(),
        });
        Ok(set)
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let place = Place::of(request.namespace.as_deref(), &request.table.name)?;
        // The page just read, where it read what this count counts.
        let kept = self.kept.take().filter(|kept| {
            kept.place == place && kept.filters == request.filters && kept.at.elapsed() < KEPT_FOR
        });
        /*
         * A queue's plain count: those the page took and those behind them,
         * else the server's statistics, taking none; no more than a peek
         * reaches, so the pager stays where pages can be read (the queues'
         * list says how many wait).
         */
        if let Place::Queue(queue) = &place
            && request.filters.iter().all(Vec::is_empty)
        {
            let all = match kept {
                Some(kept) => kept.items.len() as u64 + kept.left,
                None => self.ready(queue)?,
            };
            return Ok(all.min(PEEK_CAP as u64));
        }
        let def = place.def();
        let items = match kept {
            Some(kept) => kept.items,
            None => self.read(&place, request)?.0,
        };
        if request.filters.iter().all(Vec::is_empty) {
            return Ok(items.len() as u64);
        }
        held_rows::count(&def, rows_of(&place, &items), |row| row, request)
    }

    fn apply(&mut self, target: &EditTarget, _changes: &[RowChange]) -> Result<u64> {
        Err(Error::Query(format!(
            "{} is only read: publish a message instead",
            target.table
        )))
    }

    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        self.read_only = read_only;
        Ok(())
    }
}

fn array(answer: Json, what: &str) -> Result<Vec<Json>> {
    match answer {
        Json::Array(items) => Ok(items),
        _ => Err(Error::Query(format!("RabbitMQ's {what} aren't a list"))),
    }
}

fn rows_of<'a>(place: &Place, items: &'a [Json]) -> Box<dyn Iterator<Item = Vec<Value>> + 'a> {
    match place {
        Place::Queues => Box::new(items.iter().map(rows::queue)),
        Place::Exchanges => Box::new(items.iter().map(rows::exchange)),
        Place::Bindings | Place::Exchange(_) => Box::new(items.iter().map(rows::binding)),
        Place::Queue(_) => Box::new(
            items
                .iter()
                .enumerate()
                .map(|(at, message)| rows::message(at + 1, message)),
        ),
    }
}

fn overview(overview: &Json) -> ResultSet {
    let facts = [
        ("version", "/rabbitmq_version"),
        ("erlang", "/erlang_version"),
        ("cluster", "/cluster_name"),
        ("node", "/node"),
        ("queues", "/object_totals/queues"),
        ("exchanges", "/object_totals/exchanges"),
        ("connections", "/object_totals/connections"),
        ("consumers", "/object_totals/consumers"),
        ("messages", "/queue_totals/messages"),
        ("ready", "/queue_totals/messages_ready"),
        ("unacked", "/queue_totals/messages_unacknowledged"),
    ];
    held_rows::result(
        &["fact", "value"],
        facts
            .iter()
            .filter_map(|(fact, at)| {
                let value = match overview.pointer(at)? {
                    Json::String(text) => text.clone(),
                    other => other.to_string(),
                };
                Some(vec![Value::Text((*fact).into()), Value::Text(value)])
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
