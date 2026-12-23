//! A cluster as one session sees it: its metadata and a connection to each broker a request needs.

use std::{
    cell::Cell,
    collections::HashMap,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use bytes::{Bytes, BytesMut};
use kafka_protocol::{
    error::ParseResponseErrorCode as _,
    messages::{
        BrokerId, DescribeGroupsRequest, FetchRequest, FindCoordinatorRequest, GroupId,
        ListGroupsRequest, ListOffsetsRequest, MetadataRequest, OffsetFetchRequest, ProduceRequest,
        TopicName,
        describe_groups_response::DescribedGroup,
        fetch_request::{FetchPartition, FetchTopic},
        list_groups_response::ListedGroup,
        list_offsets_request::{ListOffsetsPartition, ListOffsetsTopic},
        metadata_request::MetadataRequestTopic,
        offset_fetch_request::OffsetFetchRequestTopic,
        produce_request::{PartitionProduceData, TopicProduceData},
    },
    protocol::{Request, StrBytes},
    records::{
        Compression, Record, RecordBatchDecoder, RecordBatchEncoder, RecordEncodeOptions,
        TimestampType,
    },
};
use kagi_core::{Error, Result};
use rustls::ClientConfig;

use super::{
    conn::Conn,
    sasl::{self, Mechanism, Outcome, SignIn},
};
use crate::net::wire::{Stream, connect_socks, connect_tcp};

const UNKNOWN_TOPIC_OR_PARTITION: i16 = 3;

/// `ListOffsets`' timestamp for a partition's first offset.
pub(super) const EARLIEST: i64 = -2;
/// `ListOffsets`' timestamp for the offset the next message gets.
pub(super) const LATEST: i64 = -1;

const PARTITION_BYTES: i32 = 4 * 1024 * 1024;

/// A group's committed offsets: topic, partition, offset.
pub(super) type Committed = Vec<(String, i32, i64)>;

/// A broker the metadata names.
#[derive(Debug, Clone)]
pub(super) struct Broker {
    pub id: i32,
    pub host: String,
    pub port: u16,
    pub rack: Option<String>,
}

/// A topic and its partitions.
#[derive(Debug, Clone)]
pub(super) struct Topic {
    pub name: String,
    pub internal: bool,
    pub partitions: Vec<Partition>,
}

/// A partition: its number, leader and replicas.
#[derive(Debug, Clone)]
pub(super) struct Partition {
    pub index: i32,
    pub leader: i32,
    pub replicas: usize,
    pub in_sync: usize,
}

/// How to reach the brokers.
pub(super) struct Dial {
    /// The SOCKS5 proxy every broker is dialled through: an SSH tunnel's `-D` end.
    pub via: Option<SocketAddr>,
    pub tls: Option<Arc<ClientConfig>>,
    /// How each connection signs in; `None` where the listener asks nothing.
    pub sign_in: Option<SignIn>,
    /// The way the first sign-in settled on, used at once by the next connections.
    pub settled: Cell<Option<Mechanism>>,
}

impl Dial {
    /**
     * A connection to `host:port`.
     *
     * # Errors
     * [`Error::Connection`] when it can't be reached or isn't a broker.
     */
    pub(super) fn open(&self, host: &str, port: u16) -> Result<Conn> {
        let Some(sign_in) = &self.sign_in else {
            return self.connect(host, port);
        };
        let mut mechanism = self
            .settled
            .get()
            .unwrap_or_else(|| Mechanism::first(sign_in));
        /*
         * A broker refusing a mechanism or a sign-in closes the connection:
         * the next way is tried on a new one, each at most once.
         */
        for _ in 0..4 {
            let mut conn = self.connect(host, port)?;
            match sasl::sign_in(&mut conn, host, sign_in, mechanism, self.tls.is_some())? {
                Outcome::SignedIn => {
                    self.settled.set(Some(mechanism));
                    return Ok(conn);
                }
                Outcome::Retry(other) => mechanism = other,
            }
        }
        Err(Error::Connection(format!(
            "{host}:{port} didn't settle on a way to sign in"
        )))
    }

    fn connect(&self, host: &str, port: u16) -> Result<Conn> {
        // Through an SSH tunnel every broker is named to its SOCKS proxy.
        let tcp = match self.via {
            Some(proxy) => connect_socks(proxy, host, port)?,
            None => connect_tcp(host, port, None)?,
        };
        let stream = match &self.tls {
            Some(config) => Stream::tls(config, host, tcp)?,
            None => Stream::Plain(tcp),
        };
        Conn::open(stream, format!("{host}:{port}"))
    }
}

/// The cluster's brokers and topics, and the connections to them.
pub(super) struct Cluster {
    dial: Dial,
    bootstrap: Conn,
    bootstrap_at: (String, u16),
    conns: HashMap<i32, Conn>,
    pub brokers: Vec<Broker>,
    pub controller: i32,
    pub id: Option<String>,
    pub topics: Vec<Topic>,
}

impl Cluster {
    /**
     * The cluster `host:port` is a broker of, its metadata read.
     *
     * # Errors
     * [`Error::Connection`] when it can't be reached.
     */
    pub(super) fn connect(dial: Dial, host: &str, port: u16) -> Result<Self> {
        let bootstrap = dial.open(host, port)?;
        let mut cluster = Self {
            dial,
            bootstrap,
            bootstrap_at: (host.to_owned(), port),
            conns: HashMap::new(),
            brokers: Vec::new(),
            controller: -1,
            id: None,
            topics: Vec::new(),
        };
        cluster.refresh()?;
        Ok(cluster)
    }

    /**
     * Reads the metadata again: brokers, topics and their leaders.
     *
     * # Errors
     * [`Error::Query`] when the broker refuses.
     */
    pub(super) fn refresh(&mut self) -> Result<()> {
        // No topics named: every one.
        self.read_metadata(MetadataRequest::default().with_topics(None))
    }

    /**
     * `topic`, made on first use as Kafka's producers do (`auto.create.topics.enable` decides).
     *
     * # Errors
     * [`Error::Query`] when the cluster doesn't make it.
     */
    pub(super) fn topic_or_made(&mut self, topic: &str) -> Result<&Topic> {
        for _ in 0..20 {
            if self.topic(topic).is_ok_and(|t| {
                !t.partitions.is_empty() && t.partitions.iter().all(|p| p.leader >= 0)
            }) {
                return self.topic(topic);
            }
            let request = MetadataRequest::default()
                .with_topics(Some(vec![
                    MetadataRequestTopic::default().with_name(Some(topic_name(topic))),
                ]))
                .with_allow_auto_topic_creation(true);
            /*
             * A topic being made answers with an error until it is; one the
             * cluster won't make on first use, that it has none.
             */
            let answer = self.ask(None, &request)?;
            let refused = answer
                .topics
                .iter()
                .any(|t| t.error_code == UNKNOWN_TOPIC_OR_PARTITION);
            if refused {
                return Err(Error::Query(format!(
                    "The cluster has no topic {topic}, and doesn't make one on first use: \
                     create it first"
                )));
            }
            self.refresh()?;
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        self.topic(topic)
    }

    fn read_metadata(&mut self, request: MetadataRequest) -> Result<()> {
        let answer = self.ask(None, &request)?;
        if let Some(error) = answer.error_code.err() {
            return Err(Error::Query(format!("The cluster's metadata: {error}")));
        }
        self.brokers = answer
            .brokers
            .iter()
            .map(|b| Broker {
                id: b.node_id.0,
                host: b.host.to_string(),
                port: u16::try_from(b.port).unwrap_or(9092),
                rack: b.rack.as_ref().map(ToString::to_string),
            })
            .collect();
        self.controller = answer.controller_id.0;
        self.id = answer.cluster_id.as_ref().map(ToString::to_string);
        let mut topics: Vec<Topic> = answer
            .topics
            .iter()
            .filter_map(|t| {
                Some(Topic {
                    name: t.name.as_ref()?.0.to_string(),
                    internal: t.is_internal,
                    partitions: {
                        let mut partitions: Vec<Partition> = t
                            .partitions
                            .iter()
                            .map(|p| Partition {
                                index: p.partition_index,
                                leader: p.leader_id.0,
                                replicas: p.replica_nodes.len(),
                                in_sync: p.isr_nodes.len(),
                            })
                            .collect();
                        partitions.sort_by_key(|p| p.index);
                        partitions
                    },
                })
            })
            .collect();
        topics.sort_by(|a, b| a.name.cmp(&b.name));
        self.topics = topics;
        Ok(())
    }

    /**
     * The topic named `name`.
     *
     * # Errors
     * [`Error::Query`] when the cluster has none.
     */
    pub(super) fn topic(&self, name: &str) -> Result<&Topic> {
        self.topics
            .iter()
            .find(|t| t.name == name)
            .ok_or_else(|| Error::Query(format!("The cluster has no topic {name}")))
    }

    /// A failed connection is dropped, as its socket may hold half an answer; the next request dials.
    fn ask<R: Request>(&mut self, id: Option<i32>, request: &R) -> Result<R::Response> {
        let Some(id) = id else {
            let answer = self.bootstrap.call(request);
            if matches!(answer, Err(Error::Connection(_))) {
                let (host, port) = &self.bootstrap_at;
                if let Ok(conn) = self.dial.open(host, *port) {
                    self.bootstrap = conn;
                }
            }
            return answer;
        };
        let conn = match self.conns.entry(id) {
            std::collections::hash_map::Entry::Occupied(held) => held.into_mut(),
            std::collections::hash_map::Entry::Vacant(free) => {
                let broker = self
                    .brokers
                    .iter()
                    .find(|b| b.id == id)
                    .ok_or_else(|| Error::Query(format!("The cluster names no broker {id}")))?;
                free.insert(self.dial.open(&broker.host, broker.port)?)
            }
        };
        let answer = conn.call(request);
        if matches!(answer, Err(Error::Connection(_))) {
            self.conns.remove(&id);
        }
        answer
    }

    fn leader_of(&self, topic: &str, partition: i32) -> Result<i32> {
        self.topic(topic)?
            .partitions
            .iter()
            .find(|p| p.index == partition)
            .map(|p| p.leader)
            .ok_or_else(|| Error::Query(format!("{topic} has no partition {partition}")))
    }

    /**
     * Each partition's offset of `topic` at `timestamp`: [`EARLIEST`], [`LATEST`], or a time in
     * milliseconds (the first at or after it, `None` past the last).
     *
     * # Errors
     * [`Error::Query`] when a broker refuses.
     */
    pub(super) fn offsets(
        &mut self,
        topic: &str,
        timestamp: i64,
    ) -> Result<HashMap<i32, Option<i64>>> {
        let mut by_leader: HashMap<i32, Vec<i32>> = HashMap::new();
        for partition in &self.topic(topic)?.partitions {
            by_leader
                .entry(partition.leader)
                .or_default()
                .push(partition.index);
        }
        let mut offsets = HashMap::new();
        for (leader, partitions) in by_leader {
            let request = ListOffsetsRequest::default()
                .with_replica_id(BrokerId(-1))
                .with_topics(vec![
                    ListOffsetsTopic::default()
                        .with_name(topic_name(topic))
                        .with_partitions(
                            partitions
                                .iter()
                                .map(|&p| {
                                    ListOffsetsPartition::default()
                                        .with_partition_index(p)
                                        .with_timestamp(timestamp)
                                })
                                .collect(),
                        ),
                ]);
            let answer = self.ask(Some(leader), &request)?;
            for t in answer.topics {
                for p in t.partitions {
                    if let Some(error) = p.error_code.err() {
                        return Err(Error::Query(format!(
                            "{topic}'s partition {}: {error}",
                            p.partition_index
                        )));
                    }
                    offsets.insert(p.partition_index, (p.offset >= 0).then_some(p.offset));
                }
            }
        }
        Ok(offsets)
    }

    /**
     * Each partition of `topic` with its first offset and its end, those holding nothing left out.
     *
     * # Errors
     * [`Error::Query`] when a broker refuses.
     */
    pub(super) fn bounds(&mut self, topic: &str) -> Result<Vec<(i32, i64, i64)>> {
        let ends = self.offsets(topic, LATEST)?;
        self.bounds_to(topic, &ends)
    }

    /**
     * As [`Self::bounds`], the partitions' `ends` already read.
     *
     * # Errors
     * As [`Self::bounds`].
     */
    pub(super) fn bounds_to(
        &mut self,
        topic: &str,
        ends: &HashMap<i32, Option<i64>>,
    ) -> Result<Vec<(i32, i64, i64)>> {
        let starts = self.offsets(topic, EARLIEST)?;
        let mut bounds: Vec<(i32, i64, i64)> = ends
            .iter()
            .filter_map(|(&p, &end)| Some((p, starts.get(&p).copied().flatten()?, end?)))
            .collect();
        bounds.sort_unstable();
        Ok(bounds)
    }

    /**
     * Up to `limit` of `partition`'s messages from `from`, before `end`, until `stop` is raised.
     *
     * # Errors
     * [`Error::Cancelled`] when stopped; as [`Self::fetch`] otherwise.
     */
    pub(super) fn read(
        &mut self,
        topic: &str,
        partition: i32,
        mut from: i64,
        end: i64,
        limit: usize,
        stop: &AtomicBool,
    ) -> Result<Vec<Record>> {
        let mut records = Vec::new();
        while from < end && records.len() < limit {
            if stop.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            let (batch, next) = self.fetch(topic, partition, from, 1024 * 1024)?;
            records.extend(batch.into_iter().take_while(|r| r.offset < end));
            /*
             * Past what the fetch held, control markers too; nothing held
             * ends the read.
             */
            match next {
                Some(next) if next > from => from = next,
                _ => break,
            }
        }
        records.truncate(limit);
        Ok(records)
    }

    /// The records from `from`, control records left out, and the offset after the last it held.
    fn fetch(
        &mut self,
        topic: &str,
        partition: i32,
        from: i64,
        bytes: i32,
    ) -> Result<(Vec<Record>, Option<i64>)> {
        let leader = self.leader_of(topic, partition)?;
        let request = FetchRequest::default()
            .with_replica_id(BrokerId(-1))
            .with_max_wait_ms(0)
            .with_min_bytes(1)
            .with_max_bytes(bytes.max(PARTITION_BYTES))
            .with_session_epoch(-1)
            .with_topics(vec![
                FetchTopic::default()
                    .with_topic(topic_name(topic))
                    .with_partitions(vec![
                        FetchPartition::default()
                            .with_partition(partition)
                            .with_fetch_offset(from)
                            .with_partition_max_bytes(bytes.max(1024)),
                    ]),
            ]);
        let answer = self.ask(Some(leader), &request)?;
        if let Some(error) = answer.error_code.err() {
            return Err(Error::Query(format!("Fetching {topic}: {error}")));
        }
        let mut records = Vec::new();
        let mut next = None;
        for t in answer.responses {
            for p in t.partitions {
                if let Some(error) = p.error_code.err() {
                    return Err(Error::Query(format!(
                        "{topic}'s partition {}: {error}",
                        p.partition_index
                    )));
                }
                let Some(mut raw) = p.records else { continue };
                while !raw.is_empty() {
                    /*
                     * The size asked for cuts the last batch short: it ends
                     * the read. Any other that can't be read is said.
                     */
                    if !whole_batch(&raw) {
                        break;
                    }
                    let set = RecordBatchDecoder::decode_with_custom_compression(
                        &mut raw,
                        Some(super::records::decompress),
                    )
                    .map_err(|error| {
                        Error::Query(format!(
                            "{topic}'s partition {partition} holds a batch that can't be read: \
                             {error}"
                        ))
                    })?;
                    if let Some(last) = set.records.last() {
                        next = Some(last.offset + 1);
                    }
                    records.extend(
                        set.records
                            .into_iter()
                            .filter(|r| !r.control && r.offset >= from),
                    );
                }
            }
        }
        Ok((records, next))
    }

    /**
     * Sends one message to `topic`'s `partition`; the offset it got.
     *
     * # Errors
     * [`Error::Query`] when the broker refuses it.
     */
    pub(super) fn produce(
        &mut self,
        topic: &str,
        partition: i32,
        key: Option<Bytes>,
        value: Option<Bytes>,
    ) -> Result<i64> {
        let leader = self.leader_of(topic, partition)?;
        let now = jiff::Timestamp::now().as_millisecond();
        let record = Record {
            transactional: false,
            control: false,
            delete_horizon: false,
            partition_leader_epoch: -1,
            producer_id: -1,
            producer_epoch: -1,
            timestamp_type: TimestampType::Creation,
            offset: 0,
            sequence: -1,
            timestamp: now,
            key,
            value,
            headers: kafka_protocol::indexmap::IndexMap::default(),
        };
        let mut batch = BytesMut::new();
        RecordBatchEncoder::encode(
            &mut batch,
            std::iter::once(&record),
            &RecordEncodeOptions {
                version: 2,
                compression: Compression::None,
            },
        )
        .map_err(|error| Error::Query(format!("The message couldn't be written: {error}")))?;
        let request = ProduceRequest::default()
            .with_acks(1)
            .with_timeout_ms(30_000)
            .with_topic_data(vec![
                TopicProduceData::default()
                    .with_name(topic_name(topic))
                    .with_partition_data(vec![
                        PartitionProduceData::default()
                            .with_index(partition)
                            .with_records(Some(batch.freeze())),
                    ]),
            ]);
        let answer = self.ask(Some(leader), &request)?;
        let response = answer
            .responses
            .iter()
            .flat_map(|t| &t.partition_responses)
            .next()
            .ok_or_else(|| Error::Query("The broker didn't say where it put the message".into()))?;
        if let Some(error) = response.error_code.err() {
            let message = response
                .error_message
                .as_ref()
                .map_or_else(|| error.to_string(), ToString::to_string);
            return Err(Error::Query(format!("{topic} refused it: {message}")));
        }
        Ok(response.base_offset)
    }

    /**
     * Every consumer group, asking each broker for those it coordinates.
     *
     * # Errors
     * [`Error::Query`] when a broker refuses.
     */
    pub(super) fn groups(&mut self) -> Result<Vec<ListedGroup>> {
        let ids: Vec<i32> = self.brokers.iter().map(|b| b.id).collect();
        let mut groups = Vec::new();
        for id in ids {
            let answer = self.ask(Some(id), &ListGroupsRequest::default())?;
            if let Some(error) = answer.error_code.err() {
                return Err(Error::Query(format!("Listing consumer groups: {error}")));
            }
            groups.extend(answer.groups);
        }
        groups.sort_by(|a, b| a.group_id.0.cmp(&b.group_id.0));
        groups.dedup_by(|a, b| a.group_id == b.group_id);
        Ok(groups)
    }

    fn coordinator(&mut self, group: &str) -> Result<i32> {
        let request = FindCoordinatorRequest::default()
            .with_key(StrBytes::from_string(group.to_owned()))
            .with_key_type(0);
        let answer = self.ask(None, &request)?;
        if let Some(error) = answer.error_code.err() {
            return Err(Error::Query(format!(
                "Finding {group}'s coordinator: {error}"
            )));
        }
        Ok(answer.node_id.0)
    }

    /**
     * The offsets `group` committed and the group as its coordinator describes it.
     *
     * # Errors
     * [`Error::Query`] when it refuses.
     */
    pub(super) fn group(&mut self, group: &str) -> Result<(Committed, DescribedGroup)> {
        let coordinator = self.coordinator(group)?;
        Ok((
            self.committed(coordinator, group)?,
            self.describe(coordinator, group)?,
        ))
    }

    fn describe(&mut self, coordinator: i32, group: &str) -> Result<DescribedGroup> {
        let request = DescribeGroupsRequest::default().with_groups(vec![group_id(group)]);
        let answer = self.ask(Some(coordinator), &request)?;
        let described = answer
            .groups
            .into_iter()
            .next()
            .ok_or_else(|| Error::Query(format!("No word of consumer group {group}")))?;
        if let Some(error) = described.error_code.err() {
            return Err(Error::Query(format!("Consumer group {group}: {error}")));
        }
        Ok(described)
    }

    fn committed(&mut self, coordinator: i32, group: &str) -> Result<Committed> {
        // No topics named: every one the group committed for.
        let request = OffsetFetchRequest::default()
            .with_group_id(group_id(group))
            .with_topics(None::<Vec<OffsetFetchRequestTopic>>);
        let answer = self.ask(Some(coordinator), &request)?;
        if let Some(error) = answer.error_code.err() {
            return Err(Error::Query(format!("{group}'s offsets: {error}")));
        }
        Ok(answer
            .topics
            .iter()
            .flat_map(|t| {
                t.partitions
                    .iter()
                    .filter(|p| p.committed_offset >= 0)
                    .map(|p| (t.name.0.to_string(), p.partition_index, p.committed_offset))
            })
            .collect())
    }
}

fn topic_name(name: &str) -> TopicName {
    TopicName(StrBytes::from_string(name.to_owned()))
}

fn group_id(name: &str) -> GroupId {
    GroupId(StrBytes::from_string(name.to_owned()))
}

/**
 * Whether `raw` starts with a whole record batch: its offset (8 bytes)
 * and length (4), then that many bytes.
 */
fn whole_batch(raw: &[u8]) -> bool {
    let Some(length) = raw.get(8..12) else {
        return false;
    };
    let length = i32::from_be_bytes([length[0], length[1], length[2], length[3]]);
    usize::try_from(length).is_ok_and(|length| raw.len() >= 12 + length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_cut_short_is_told_from_a_whole_one() {
        let mut batch = vec![0; 8];
        batch.extend_from_slice(&3_i32.to_be_bytes());
        batch.extend_from_slice(&[1, 2]);
        assert!(!whole_batch(&batch), "a byte short");
        batch.push(3);
        assert!(whole_batch(&batch));
        assert!(!whole_batch(&[0; 5]));
    }
}
