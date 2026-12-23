/*!
 * Kafka driver: its own client of Kafka's protocol, blocking like the others, over TCP or TLS.
 * Messages are fetched without joining a group, so no one's committed offsets change.
 *
 * The integration tests need a broker and are ignored by default; the
 * sandbox's (`make sandbox`) is Redpanda:
 *
 * ```sh
 * docker run -d --rm --name kagi-redpanda -p 59092:19092 redpandadata/redpanda:v24.2.18 \
 *   redpanda start --mode=dev-container --smp=1 \
 *   --kafka-addr=internal://0.0.0.0:9092,external://0.0.0.0:19092 \
 *   --advertise-kafka-addr=internal://localhost:9092,external://127.0.0.1:59092
 * KAGI_TEST_KAFKA=kafka://127.0.0.1:59092 cargo test -p kagi-drivers kafka -- --ignored
 * ```
 */

mod cluster;
mod command;
mod conn;
mod partitioner;
mod records;
mod registry;
mod sasl;
mod tables;

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use bytes::Bytes;
use kafka_protocol::records::Record;
use kagi_core::{
    BrowseRequest, Canceller, Catalog, ConnectionProfile, Driver, EditTarget, Engine, Error,
    Namespace, QueryRequest, Result, ResultSet, RowChange, Session, TableDef, TableStructure,
    Value,
};

use self::{
    cluster::{Cluster, Dial, LATEST},
    command::{Command, From},
    tables::{GROUPS_NAMESPACE, OVERVIEW_NAMESPACE, Place, TOPICS_NAMESPACE},
};
use crate::shared::held_rows::{self, result};

/// The most messages a topic's table reads: its newest, across partitions.
pub(super) const WINDOW: usize = 1000;

/// Opens Kafka sessions.
pub struct KafkaDriver;

impl Driver for KafkaDriver {
    fn engine(&self) -> Engine {
        Engine::Kafka
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        self.connect_secrets(profile, password, None)
    }

    fn connect_secrets(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
        registry_secret: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        crate::rustls_ready();
        let dial = Dial {
            via: profile.via,
            tls: crate::net::rustls_config::config(&profile.tls)?,
            sign_in: sign_in_of(profile, password),
            settled: std::cell::Cell::new(None),
        };
        let port = profile.port.unwrap_or(9092);
        let registry = registry_of(profile, password, registry_secret)?;
        let cluster = Cluster::connect(dial, &profile.host, port)?;
        Ok(Box::new(KafkaSession {
            cluster,
            prefix: profile
                .database
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_owned),
            window: None,
            registry,
            produced: 0,
            read_only: false,
            cancelled: Arc::new(AtomicBool::new(false)),
        }))
    }
}

/// A topic's newest messages, kept while its partitions stand where they did.
struct Window {
    topic: String,
    ends: HashMap<i32, Option<i64>>,
    total: u64,
    /// The messages, newest first.
    records: Vec<Message>,
}

/// `decoded` is NULL without a Schema Registry, or for a payload not in its framing.
struct Message {
    partition: i32,
    record: Record,
    decoded: Value,
}

struct KafkaSession {
    cluster: Cluster,
    /// The topics shown: those starting with it.
    prefix: Option<String>,
    window: Option<Window>,
    registry: Option<registry::Registry>,
    /// Messages produced without a key, spread over the partitions.
    produced: u32,
    read_only: bool,
    cancelled: Arc<AtomicBool>,
}

impl KafkaSession {
    fn decoded(&mut self, records: Vec<(i32, Record)>) -> Vec<Message> {
        records
            .into_iter()
            .map(|(partition, record)| {
                let decoded = match (&mut self.registry, &record.value) {
                    (Some(registry), Some(value)) => registry
                        .decode(value)
                        .map_or(Value::Null, |json| Value::Text(json.to_string())),
                    _ => Value::Null,
                };
                Message {
                    partition,
                    record,
                    decoded,
                }
            })
            .collect()
    }

    fn refuse_if_read_only(&self, what: &str) -> Result<()> {
        if self.read_only {
            return Err(Error::Query(format!(
                "This connection is read-only: {what} is refused"
            )));
        }
        Ok(())
    }

    fn stopped(&self) -> Result<()> {
        if self.cancelled.load(Ordering::SeqCst) {
            return Err(Error::Cancelled);
        }
        Ok(())
    }

    fn shown_topics(&self) -> impl Iterator<Item = &cluster::Topic> {
        self.cluster.topics.iter().filter(|t| {
            !t.internal
                && !t.name.starts_with("__")
                && self.prefix.as_deref().is_none_or(|p| t.name.starts_with(p))
        })
    }

    /// `topic`'s newest [`WINDOW`] messages, read again only when a partition moved on.
    fn window(&mut self, topic: &str) -> Result<&Window> {
        let ends = self.cluster.offsets(topic, LATEST)?;
        if let Some(window) = self.window.take_if(|w| w.topic == topic && w.ends == ends) {
            return Ok(self.window.insert(window));
        }
        let mut records = Vec::new();
        let mut total = 0;
        for (partition, start, end) in self.cluster.bounds_to(topic, &ends)? {
            total += u64::try_from(end - start).unwrap_or(0);
            let from = start.max(end - i64::try_from(WINDOW).unwrap_or(i64::MAX));
            let read = self
                .cluster
                .read(topic, partition, from, end, WINDOW, &self.cancelled)?;
            records.extend(read.into_iter().map(|record| (partition, record)));
        }
        newest_first(&mut records);
        records.truncate(WINDOW);
        let records = self.decoded(records);
        Ok(self.window.insert(Window {
            topic: topic.to_owned(),
            ends,
            total,
            records,
        }))
    }

    fn list(&mut self, place: &Place) -> Result<Vec<Vec<Value>>> {
        Ok(match place {
            Place::Topics => self
                .shown_topics()
                .map(|t| {
                    vec![
                        Value::Text(t.name.clone()),
                        held_rows::int(t.partitions.len() as u64),
                        held_rows::int(
                            t.partitions.iter().map(|p| p.replicas).max().unwrap_or(0) as u64
                        ),
                        held_rows::int(
                            t.partitions.iter().map(|p| p.in_sync).min().unwrap_or(0) as u64
                        ),
                        Value::Bool(t.internal),
                    ]
                })
                .collect(),
            Place::Groups => self
                .cluster
                .groups()?
                .iter()
                .map(|g| {
                    let text = |s: &kafka_protocol::protocol::StrBytes| {
                        Some(s.to_string())
                            .filter(|s| !s.is_empty())
                            .map_or(Value::Null, Value::Text)
                    };
                    vec![
                        Value::Text(g.group_id.0.to_string()),
                        text(&g.group_state),
                        text(&g.protocol_type),
                    ]
                })
                .collect(),
            Place::Brokers => self
                .cluster
                .brokers
                .iter()
                .map(|b| {
                    vec![
                        held_rows::int(u64::try_from(b.id).unwrap_or(0)),
                        Value::Text(b.host.clone()),
                        Value::Int(i64::from(b.port)),
                        b.rack.clone().map_or(Value::Null, Value::Text),
                        Value::Bool(b.id == self.cluster.controller),
                    ]
                })
                .collect(),
            Place::Topic(topic) => {
                let window = self.window(topic)?;
                rows_of(&window.topic, &window.records).collect()
            }
            Place::Group(group) => self.lag(group)?,
        })
    }

    fn lag(&mut self, group: &str) -> Result<Vec<Vec<Value>>> {
        let (committed, described) = self.cluster.group(group)?;
        /*
         * A member's partitions are in its assignment, not decoded here: a
         * lone member consumes them all, else only how many there are.
         */
        let consumer = match described.members.as_slice() {
            [] => None,
            [member] => Some(format!(
                "{}@{}",
                member.client_id,
                member.client_host.trim_start_matches('/')
            )),
            members => Some(format!("one of {} members", members.len())),
        };
        let mut ends: HashMap<String, HashMap<i32, Option<i64>>> = HashMap::new();
        let mut rows = Vec::new();
        for (topic, partition, at) in committed {
            // A topic gone since keeps the group's offsets for a while.
            if self.cluster.topic(&topic).is_err() {
                continue;
            }
            if !ends.contains_key(&topic) {
                let offsets = self.cluster.offsets(&topic, LATEST)?;
                ends.insert(topic.clone(), offsets);
            }
            let end = ends
                .get(&topic)
                .and_then(|e| e.get(&partition).copied().flatten());
            rows.push(vec![
                Value::Text(topic),
                Value::Int(i64::from(partition)),
                Value::Int(at),
                end.map_or(Value::Null, Value::Int),
                end.map_or(Value::Null, |end| Value::Int((end - at).max(0))),
                consumer.clone().map_or(Value::Null, Value::Text),
            ]);
        }
        Ok(rows)
    }

    fn run(&mut self, command: Command) -> Result<ResultSet> {
        let listed = |place: Place, rows: Vec<Vec<Value>>| ResultSet {
            columns: held_rows::columns(&place.def()),
            rows,
            ..ResultSet::default()
        };
        match command {
            Command::Topics => {
                self.cluster.refresh()?;
                Ok(listed(Place::Topics, self.list(&Place::Topics)?))
            }
            Command::Groups => Ok(listed(Place::Groups, self.list(&Place::Groups)?)),
            Command::Brokers => Ok(listed(Place::Brokers, self.list(&Place::Brokers)?)),
            Command::Lag(group) => Ok(listed(Place::Group(group.clone()), self.lag(&group)?)),
            Command::Consume {
                topic,
                partition,
                from,
                limit,
            } => self.consume(&topic, partition, from, limit.min(WINDOW)),
            Command::Produce {
                topic,
                key,
                partition,
                payload,
            } => self.produce(&topic, key, partition, payload),
        }
    }

    fn consume(
        &mut self,
        topic: &str,
        partition: Option<i32>,
        from: From,
        limit: usize,
    ) -> Result<ResultSet> {
        let bounds = self.cluster.bounds(topic)?;
        if let Some(p) = partition
            && !bounds.iter().any(|(at, ..)| *at == p)
        {
            return Err(Error::Query(format!("{topic} has no partition {p}")));
        }
        let mut records = Vec::new();
        for (p, start, end) in bounds {
            if partition.is_some_and(|only| only != p) {
                continue;
            }
            let first = match from {
                From::Earliest => start,
                From::Last(n) => start.max(end - n),
                From::Offset(offset) => offset.clamp(start, end),
            };
            // One more than asked, to tell whether more follow.
            let read = self
                .cluster
                .read(topic, p, first, end, limit + 1, &self.cancelled)?;
            records.extend(read.into_iter().map(|r| (p, r)));
        }
        // Oldest first: by time, then partition, then offset.
        records.sort_by(|(pa, a), (pb, b)| {
            a.timestamp
                .cmp(&b.timestamp)
                .then(pa.cmp(pb))
                .then(a.offset.cmp(&b.offset))
        });
        let truncated = records.len() > limit;
        records.truncate(limit);
        let records = self.decoded(records);
        Ok(ResultSet {
            columns: held_rows::columns(&Place::Topic(topic.to_owned()).def()),
            rows: rows_of(topic, &records).collect(),
            truncated,
            ..ResultSet::default()
        })
    }

    fn produce(
        &mut self,
        topic: &str,
        key: Option<Vec<u8>>,
        partition: Option<i32>,
        payload: Vec<u8>,
    ) -> Result<ResultSet> {
        self.refuse_if_read_only("producing")?;
        let count = self.cluster.topic_or_made(topic)?.partitions.len();
        let partition = partition.unwrap_or_else(|| {
            if key.is_none() {
                self.produced = self.produced.wrapping_add(1);
            }
            partitioner::pick(count, key.as_deref(), self.produced)
        });
        let size = payload.len();
        let offset = self.cluster.produce(
            topic,
            partition,
            key.map(Bytes::from),
            Some(Bytes::from(payload)),
        )?;
        Ok(result(
            &["topic", "partition", "offset", "size"],
            vec![vec![
                Value::Text(topic.to_owned()),
                Value::Int(i64::from(partition)),
                Value::Int(offset),
                held_rows::int(size as u64),
            ]],
        ))
    }
}

impl Session for KafkaSession {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(crate::FlagStop(self.cancelled.clone()))
    }

    fn catalog(&mut self) -> Result<Catalog> {
        self.cancelled.store(false, Ordering::SeqCst);
        self.cluster.refresh()?;
        let topics: Vec<TableDef> = self
            .shown_topics()
            .map(|t| Place::Topic(t.name.clone()).def())
            .collect();
        let groups: Vec<TableDef> = self
            .cluster
            .groups()?
            .iter()
            .map(|g| Place::Group(g.group_id.0.to_string()).def())
            .collect();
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
                        Place::Topics.def(),
                        Place::Groups.def(),
                        Place::Brokers.def(),
                    ],
                ),
                namespace(TOPICS_NAMESPACE, topics),
                namespace(GROUPS_NAMESPACE, groups),
            ],
            ..Catalog::default()
        })
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        Ok(Place::of(namespace, table)?.structure())
    }

    fn server_version(&mut self) -> Option<String> {
        Some(match &self.cluster.id {
            Some(id) => format!("Kafka cluster {id}, {} brokers", self.cluster.brokers.len()),
            None => format!("Kafka, {} brokers", self.cluster.brokers.len()),
        })
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        self.cancelled.store(false, Ordering::SeqCst);
        let mut last = None;
        for line in kagi_core::command_line::lines(&request.text) {
            self.stopped()?;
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
        self.cancelled.store(false, Ordering::SeqCst);
        let place = Place::of(request.namespace.as_deref(), &request.table.name)?;
        let def = place.def();
        // A topic's page makes rows of its own messages only.
        if let Place::Topic(topic) = &place {
            let window = self.window(topic)?;
            let mut set = held_rows::page(
                &def,
                window.records.iter(),
                |message| message_row(&window.topic, message),
                request,
            )?;
            if window.total > WINDOW as u64 {
                set.scan_cap = Some(WINDOW as u64);
            }
            return Ok(set);
        }
        let rows = self.list(&place)?;
        held_rows::page(&def, rows.into_iter(), |row| row, request)
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let place = Place::of(request.namespace.as_deref(), &request.table.name)?;
        let def = place.def();
        // The page just read counts, its topic not asked again.
        if let Place::Topic(topic) = &place {
            let held = self.window.as_ref().filter(|w| w.topic == *topic);
            let window = match held {
                Some(window) => window,
                None => self.window(topic)?,
            };
            return held_rows::count(
                &def,
                window.records.iter(),
                |message| message_row(&window.topic, message),
                request,
            );
        }
        let rows = self.list(&place)?;
        held_rows::count(&def, rows.into_iter(), |row| row, request)
    }

    fn apply(&mut self, target: &EditTarget, _changes: &[RowChange]) -> Result<u64> {
        Err(Error::Query(format!(
            "{} is only read: produce a message instead",
            target.table
        )))
    }

    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        self.read_only = read_only;
        Ok(())
    }
}

/**
 * Signed in to with its own user and `registry_secret` where the profile names one (Confluent
 * Cloud's key), else with the connection's user and `password`, unless that signs in by IAM.
 */
fn registry_of(
    profile: &ConnectionProfile,
    password: Option<&str>,
    registry_secret: Option<&str>,
) -> Result<Option<registry::Registry>> {
    let Some(options) = profile.kafka.as_ref() else {
        return Ok(None);
    };
    let Some(base) = options.schema_registry.as_deref() else {
        return Ok(None);
    };
    let iam = signs_in_by_iam(profile);
    let (user, secret) = match options.registry_user.as_deref() {
        Some(user) => (Some(user), registry_secret),
        None => (profile.username.as_deref().filter(|_| !iam), password),
    };
    Ok(Some(registry::Registry::new(
        base,
        user,
        secret,
        &profile.tls,
        profile.via,
    )?))
}

/// Amazon MSK's IAM: the profile names a region.
fn signs_in_by_iam(profile: &ConnectionProfile) -> bool {
    profile
        .object_store
        .as_ref()
        .is_some_and(|store| !store.region.is_empty())
}

/// By IAM the user is the access key and `password` the secret; `None` without a user.
fn sign_in_of(profile: &ConnectionProfile, password: Option<&str>) -> Option<sasl::SignIn> {
    let user = profile.username.clone().filter(|u| !u.is_empty())?;
    let password = password.unwrap_or_default().to_owned();
    Some(match &profile.object_store {
        Some(store) if signs_in_by_iam(profile) => sasl::SignIn::Iam {
            access_key: user,
            secret: password,
            region: store.region.clone(),
        },
        _ => sasl::SignIn::Password { user, password },
    })
}

fn message_row(topic: &str, message: &Message) -> Vec<Value> {
    let Message {
        partition,
        record,
        decoded,
    } = message;
    let bytes = |b: &Option<Bytes>| b.as_ref().map_or(Value::Null, |b| held_rows::payload(b));
    let headers: Vec<(String, String)> = record
        .headers
        .iter()
        .map(|(name, value)| {
            (
                name.to_string(),
                value
                    .as_ref()
                    .map_or_default(|v| String::from_utf8_lossy(v).into_owned()),
            )
        })
        .collect();
    let size = record.value.as_ref().map_or(0, Bytes::len);
    vec![
        Value::Int(i64::from(*partition)),
        Value::Int(record.offset),
        jiff::Timestamp::from_millisecond(record.timestamp)
            .map_or(Value::Null, |at| Value::Text(held_rows::when(at))),
        bytes(&record.key),
        bytes(&record.value),
        decoded.clone(),
        held_rows::headers(&headers),
        held_rows::int(size as u64),
        Value::Text(topic.to_owned()),
    ]
}

fn rows_of<'a>(topic: &'a str, messages: &'a [Message]) -> impl Iterator<Item = Vec<Value>> + 'a {
    messages
        .iter()
        .map(move |message| message_row(topic, message))
}

fn newest_first(records: &mut [(i32, Record)]) {
    records.sort_by(|(pa, a), (pb, b)| {
        b.timestamp
            .cmp(&a.timestamp)
            .then(b.offset.cmp(&a.offset))
            .then(pa.cmp(pb))
    });
}

#[cfg(test)]
mod tests;
