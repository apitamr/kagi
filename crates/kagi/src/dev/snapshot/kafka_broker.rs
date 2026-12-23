//! A made-up Kafka broker for the snapshot's `kafka-*` scenes, so the real driver talks to it.

use std::{
    io::{Read as _, Write as _},
    net::{SocketAddr, TcpListener, TcpStream},
};

use bytes::{Bytes, BytesMut};
use kafka_protocol::{
    messages::{
        ApiKey, ApiVersionsResponse, BrokerId, DescribeGroupsResponse, FetchRequest, FetchResponse,
        FindCoordinatorResponse, GroupId, ListGroupsResponse, ListOffsetsRequest,
        ListOffsetsResponse, MetadataResponse, OffsetFetchResponse, ResponseHeader, TopicName,
        api_versions_response::ApiVersion,
        describe_groups_response::{DescribedGroup, DescribedGroupMember},
        fetch_response::{FetchableTopicResponse, PartitionData},
        list_groups_response::ListedGroup,
        list_offsets_response::{ListOffsetsPartitionResponse, ListOffsetsTopicResponse},
        metadata_response::{
            MetadataResponseBroker, MetadataResponsePartition, MetadataResponseTopic,
        },
        offset_fetch_response::{OffsetFetchResponsePartition, OffsetFetchResponseTopic},
    },
    protocol::{Decodable, Encodable, StrBytes, decode_request_header_from_buffer},
    records::{Compression, Record, RecordBatchEncoder, RecordEncodeOptions, TimestampType},
};

/// The topics: name and how many messages each partition holds.
const TOPICS: [(&str, &[i64]); 3] = [
    ("orders", &[201_877, 198_004, 200_950]),
    ("payments", &[48_120]),
    ("user-events", &[1_204_331]),
];

/// When the newest message was written, in milliseconds.
const NEWEST: i64 = 1_793_960_527_912;

/// Starts the broker; returns where it listens.
pub fn serve() -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let address = listener.local_addr()?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                // A broken connection is the client's.
                let _ = serve_one(stream, address);
            });
        }
    });
    Ok(address)
}

fn serve_one(mut stream: TcpStream, address: SocketAddr) -> anyhow::Result<()> {
    loop {
        let mut size = [0; 4];
        stream.read_exact(&mut size)?;
        let mut frame = vec![0; usize::try_from(i32::from_be_bytes(size))?];
        stream.read_exact(&mut frame)?;
        let mut frame = Bytes::from(frame);
        let header = decode_request_header_from_buffer(&mut frame)?;
        let version = header.request_api_version;
        let key = ApiKey::try_from(header.request_api_key).map_err(|()| anyhow::anyhow!("key"))?;
        let mut body = BytesMut::new();
        ResponseHeader::default()
            .with_correlation_id(header.correlation_id)
            .encode(&mut body, key.response_header_version(version))?;
        match key {
            ApiKey::ApiVersions => versions().encode(&mut body, version)?,
            ApiKey::Metadata => metadata(address).encode(&mut body, version)?,
            ApiKey::ListOffsets => {
                offsets(&ListOffsetsRequest::decode(&mut frame, version)?)
                    .encode(&mut body, version)?;
            }
            ApiKey::Fetch => {
                fetch(&FetchRequest::decode(&mut frame, version)?)?.encode(&mut body, version)?;
            }
            ApiKey::ListGroups => groups().encode(&mut body, version)?,
            ApiKey::FindCoordinator => FindCoordinatorResponse::default()
                .with_node_id(BrokerId(1))
                .with_host(StrBytes::from_string(address.ip().to_string()))
                .with_port(i32::from(address.port()))
                .encode(&mut body, version)?,
            ApiKey::DescribeGroups => describe().encode(&mut body, version)?,
            ApiKey::OffsetFetch => committed().encode(&mut body, version)?,
            _ => anyhow::bail!("not a request the scenes send"),
        }
        stream.write_all(&i32::try_from(body.len())?.to_be_bytes())?;
        stream.write_all(&body)?;
    }
}

fn versions() -> ApiVersionsResponse {
    let keys = [
        (ApiKey::Produce, 3, 9),
        (ApiKey::Fetch, 4, 12),
        (ApiKey::ListOffsets, 1, 7),
        (ApiKey::Metadata, 4, 9),
        (ApiKey::FindCoordinator, 1, 3),
        (ApiKey::ListGroups, 1, 4),
        (ApiKey::DescribeGroups, 1, 5),
        (ApiKey::OffsetFetch, 1, 7),
        (ApiKey::ApiVersions, 0, 3),
    ];
    ApiVersionsResponse::default().with_api_keys(
        keys.into_iter()
            .map(|(key, min, max)| {
                ApiVersion::default()
                    .with_api_key(key as i16)
                    .with_min_version(min)
                    .with_max_version(max)
            })
            .collect(),
    )
}

fn metadata(address: SocketAddr) -> MetadataResponse {
    MetadataResponse::default()
        .with_cluster_id(Some(StrBytes::from_static_str("orders-cluster")))
        .with_controller_id(BrokerId(1))
        .with_brokers(vec![
            MetadataResponseBroker::default()
                .with_node_id(BrokerId(1))
                .with_host(StrBytes::from_string(address.ip().to_string()))
                .with_port(i32::from(address.port())),
        ])
        .with_topics(
            TOPICS
                .iter()
                .map(|(name, ends)| {
                    MetadataResponseTopic::default()
                        .with_name(Some(topic(name)))
                        .with_partitions(
                            (0..ends.len())
                                .map(|p| {
                                    MetadataResponsePartition::default()
                                        .with_partition_index(i32::try_from(p).unwrap_or(0))
                                        .with_leader_id(BrokerId(1))
                                        .with_replica_nodes(vec![BrokerId(1)])
                                        .with_isr_nodes(vec![BrokerId(1)])
                                })
                                .collect(),
                        )
                })
                .collect(),
        )
}

fn offsets(request: &ListOffsetsRequest) -> ListOffsetsResponse {
    ListOffsetsResponse::default().with_topics(
        request
            .topics
            .iter()
            .map(|t| {
                let ends = ends_of(&t.name.0);
                ListOffsetsTopicResponse::default()
                    .with_name(t.name.clone())
                    .with_partitions(
                        t.partitions
                            .iter()
                            .map(|p| {
                                let end = usize::try_from(p.partition_index)
                                    .ok()
                                    .and_then(|i| ends.get(i))
                                    .copied()
                                    .unwrap_or(0);
                                ListOffsetsPartitionResponse::default()
                                    .with_partition_index(p.partition_index)
                                    .with_offset(if p.timestamp == -2 { 0 } else { end })
                            })
                            .collect(),
                    )
            })
            .collect(),
    )
}

fn fetch(request: &FetchRequest) -> anyhow::Result<FetchResponse> {
    let mut responses = Vec::new();
    for t in &request.topics {
        let ends = ends_of(&t.topic.0);
        let mut partitions = Vec::new();
        for p in &t.partitions {
            let end = usize::try_from(p.partition)
                .ok()
                .and_then(|i| ends.get(i))
                .copied()
                .unwrap_or(0);
            let records: Vec<Record> = (p.fetch_offset..end)
                .take(400)
                .map(|offset| message(&t.topic.0, p.partition, offset, end))
                .collect();
            let mut batch = BytesMut::new();
            RecordBatchEncoder::encode(
                &mut batch,
                records.iter(),
                &RecordEncodeOptions {
                    version: 2,
                    compression: Compression::None,
                },
            )?;
            partitions.push(
                PartitionData::default()
                    .with_partition_index(p.partition)
                    .with_high_watermark(end)
                    .with_records(Some(batch.freeze())),
            );
        }
        responses.push(
            FetchableTopicResponse::default()
                .with_topic(t.topic.clone())
                .with_partitions(partitions),
        );
    }
    Ok(FetchResponse::default().with_responses(responses))
}

fn message(topic: &str, partition: i32, offset: i64, end: i64) -> Record {
    let back = end - offset;
    let id = format!("ord_{:x}", 0x8f21 - back * 3 - i64::from(partition));
    let statuses = ["created", "paid", "shipped", "cancelled", "refunded"];
    let status = statuses[usize::try_from(back % 5).unwrap_or(0)];
    let value = match topic {
        "orders" => format!(
            r#"{{"status":"{status}","total":{}.5,"items":{}}}"#,
            (back * 37 + i64::from(partition) * 11) % 300 + 12,
            back % 7 + 1
        ),
        _ => format!(r#"{{"event":"{status}","n":{offset}}}"#),
    };
    Record {
        transactional: false,
        control: false,
        delete_horizon: false,
        partition_leader_epoch: 0,
        producer_id: -1,
        producer_epoch: -1,
        timestamp_type: TimestampType::Creation,
        offset,
        sequence: -1,
        timestamp: NEWEST - back * 640 - i64::from(partition) * 217,
        key: Some(Bytes::from(id)),
        value: Some(Bytes::from(value)),
        headers: [(
            StrBytes::from_static_str("trace-id"),
            Some(Bytes::from_static(b"4bf92f35")),
        )]
        .into_iter()
        .collect(),
    }
}

fn groups() -> ListGroupsResponse {
    let group = |name: &str, state: &str| {
        ListedGroup::default()
            .with_group_id(GroupId(StrBytes::from_string(name.to_owned())))
            .with_protocol_type(StrBytes::from_static_str("consumer"))
            .with_group_state(StrBytes::from_string(state.to_owned()))
    };
    ListGroupsResponse::default().with_groups(vec![
        group("analytics", "Stable"),
        group("billing-svc", "Stable"),
        group("search-indexer", "Empty"),
    ])
}

fn describe() -> DescribeGroupsResponse {
    DescribeGroupsResponse::default().with_groups(vec![
        DescribedGroup::default()
            .with_group_id(GroupId(StrBytes::from_static_str("billing-svc")))
            .with_group_state(StrBytes::from_static_str("Stable"))
            .with_protocol_type(StrBytes::from_static_str("consumer"))
            .with_members(vec![
                DescribedGroupMember::default()
                    .with_client_id(StrBytes::from_static_str("billing-1"))
                    .with_client_host(StrBytes::from_static_str("/10.0.4.12")),
            ]),
    ])
}

fn committed() -> OffsetFetchResponse {
    let behind = [193, 1_412, 307];
    let (name, ends) = TOPICS[0];
    OffsetFetchResponse::default().with_topics(vec![
        OffsetFetchResponseTopic::default()
            .with_name(topic(name))
            .with_partitions(
                ends.iter()
                    .zip(behind)
                    .enumerate()
                    .map(|(p, (end, behind))| {
                        OffsetFetchResponsePartition::default()
                            .with_partition_index(i32::try_from(p).unwrap_or(0))
                            .with_committed_offset(end - behind)
                    })
                    .collect(),
            ),
    ])
}

fn topic(name: &str) -> TopicName {
    TopicName(StrBytes::from_string(name.to_owned()))
}

fn ends_of(name: &str) -> &'static [i64] {
    TOPICS
        .iter()
        .find(|(topic, _)| *topic == name)
        .map_or(&[], |(_, ends)| ends)
}
