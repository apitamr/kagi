/*!
 * One broker connection: length-framed requests answered in order on the same socket, each API
 * at the highest version both sides take, up to [`cap`]'s.
 */

use std::{
    collections::HashMap,
    io::{Read as _, Write as _},
};

use bytes::{Bytes, BytesMut};
use kafka_protocol::{
    messages::{ApiKey, ApiVersionsRequest, RequestHeader, ResponseHeader},
    protocol::{Decodable, Encodable, HeaderVersion, Request, StrBytes},
};
use kagi_core::{Error, Result};

use crate::net::wire::Stream;

const CLIENT_ID: &str = "kagi";

const MAX_FRAME: usize = 256 * 1024 * 1024;

/// The highest version of `key` this client writes and reads; 0 for an API it doesn't send.
fn cap(key: i16) -> i16 {
    match ApiKey::try_from(key) {
        // From 13 a fetch names topics by id.
        Ok(ApiKey::Fetch) => 12,
        Ok(ApiKey::Metadata | ApiKey::Produce) => 9,
        Ok(ApiKey::ListGroups) => 4,
        Ok(ApiKey::DescribeGroups) => 5,
        // From 4 it takes a batch of keys.
        Ok(ApiKey::FindCoordinator) => 3,
        // From 8 it takes a batch of groups.
        Ok(ApiKey::ListOffsets | ApiKey::OffsetFetch) => 7,
        Ok(ApiKey::SaslHandshake) => 1,
        Ok(ApiKey::SaslAuthenticate) => 2,
        _ => 0,
    }
}

/// A connection to one broker.
pub(super) struct Conn {
    stream: Stream,
    /// Where it goes, for messages.
    pub(super) address: String,
    versions: HashMap<i16, (i16, i16)>,
    correlation: i32,
}

impl Conn {
    /**
     * A connection over `stream` to `address`, asking the broker which versions it takes.
     *
     * # Errors
     * [`Error::Connection`] when it doesn't answer as a broker.
     */
    pub(super) fn open(stream: Stream, address: String) -> Result<Self> {
        let mut conn = Self {
            stream,
            address,
            versions: HashMap::new(),
            correlation: 0,
        };
        /*
         * ApiVersions at 2: every broker takes it, and its answer's header
         * is the plain one whatever the version.
         */
        let answer = conn
            .send(&ApiVersionsRequest::default(), 2)
            .map_err(|error| match error {
                Error::Query(message) | Error::Connection(message) => Error::Connection(format!(
                    "{} doesn't answer as a Kafka broker: {message}",
                    conn.address
                )),
                other => other,
            })?;
        if answer.error_code != 0 {
            return Err(Error::Connection(format!(
                "{} refused to say its versions (error {})",
                conn.address, answer.error_code
            )));
        }
        conn.versions = answer
            .api_keys
            .iter()
            .map(|key| (key.api_key, (key.min_version, key.max_version)))
            .collect();
        Ok(conn)
    }

    fn version<R: Request>(&self) -> Result<i16> {
        let ours = (R::VERSIONS.min, R::VERSIONS.max.min(cap(R::KEY)));
        let (min, max) = self.versions.get(&R::KEY).copied().ok_or_else(|| {
            Error::Query(format!(
                "{} doesn't take {:?} requests",
                self.address,
                ApiKey::try_from(R::KEY).ok()
            ))
        })?;
        let version = ours.1.min(max);
        if version < ours.0.max(min) {
            return Err(Error::Query(format!(
                "{} and Kafka share no version of {:?} (it takes {min} to {max})",
                self.address,
                ApiKey::try_from(R::KEY).ok()
            )));
        }
        Ok(version)
    }

    /**
     * Sends `request` at the version both take and reads its response.
     *
     * # Errors
     * [`Error::Connection`] when the socket fails, [`Error::Query`] when the response can't be read.
     */
    pub(super) fn call<R: Request>(&mut self, request: &R) -> Result<R::Response> {
        let version = self.version::<R>()?;
        self.send(request, version)
    }

    fn send<R: Request>(&mut self, request: &R, version: i16) -> Result<R::Response> {
        self.correlation = self.correlation.wrapping_add(1);
        let header = RequestHeader::default()
            .with_request_api_key(R::KEY)
            .with_request_api_version(version)
            .with_correlation_id(self.correlation)
            .with_client_id(Some(StrBytes::from_static_str(CLIENT_ID)));
        let mut body = BytesMut::new();
        header
            .encode(&mut body, R::header_version(version))
            .map_err(protocol)?;
        request.encode(&mut body, version).map_err(protocol)?;
        let size = i32::try_from(body.len())
            .map_err(|_| Error::Query("A request too large to send".into()))?;
        let lost = |error: std::io::Error| Error::Connection(format!("{}: {error}", self.address));
        self.stream
            .write_all(&size.to_be_bytes())
            .and_then(|()| self.stream.write_all(&body))
            .and_then(|()| self.stream.flush())
            .map_err(lost)?;
        let mut size = [0; 4];
        self.stream.read_exact(&mut size).map_err(lost)?;
        let size = usize::try_from(i32::from_be_bytes(size)).unwrap_or(0);
        if size > MAX_FRAME {
            return Err(Error::Connection(format!(
                "{} sent a response of {size} bytes",
                self.address
            )));
        }
        let mut frame = vec![0; size];
        self.stream.read_exact(&mut frame).map_err(lost)?;
        let mut frame = Bytes::from(frame);
        let header = ResponseHeader::decode(&mut frame, R::Response::header_version(version))
            .map_err(protocol)?;
        if header.correlation_id != self.correlation {
            return Err(Error::Connection(format!(
                "{} answered another request",
                self.address
            )));
        }
        R::Response::decode(&mut frame, version).map_err(protocol)
    }
}

fn protocol(error: impl std::fmt::Display) -> Error {
    Error::Query(format!(
        "A Kafka message couldn't be read or written: {error}"
    ))
}
