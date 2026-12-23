/*!
 * MQTT's control packets, 3.1.1 and 5.0, as a client writes and reads them:
 * no I/O here. 5.0's properties are read where they matter and skipped by
 * their type otherwise.
 */

/// The protocol a session speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Version {
    /// MQTT 3.1.1.
    V311,
    /// MQTT 5.0.
    V5,
}

impl Version {
    const fn level(self) -> u8 {
        match self {
            Self::V311 => 4,
            Self::V5 => 5,
        }
    }

    /// Its name, as shown.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::V311 => "MQTT 3.1.1",
            Self::V5 => "MQTT 5.0",
        }
    }
}

/// What a CONNECT packet says; kept to connect again.
#[derive(Debug, Clone)]
pub(super) struct Connect {
    pub(super) version: Version,
    pub(super) client_id: String,
    /// Seconds between packets before the broker may drop the client.
    pub(super) keep_alive: u16,
    pub(super) username: Option<String>,
    pub(super) password: Option<String>,
    /**
     * 0 starts clean; else the seconds the broker keeps the session (3.1.1:
     * for as long as it likes).
     */
    pub(super) session_expiry: u32,
    pub(super) will: Option<Will>,
    /// 5.0's enhanced authentication: its method and first data.
    pub(super) auth: Option<(String, Vec<u8>)>,
}

/// A last will, as CONNECT carries it.
#[derive(Debug, Clone)]
pub(super) struct Will {
    pub(super) topic: String,
    pub(super) payload: Vec<u8>,
    pub(super) qos: u8,
    pub(super) retain: bool,
}

/// Topic aliases a 5.0 broker may use for us.
pub(super) const TOPIC_ALIASES: u16 = 64;

/// A PUBLISH packet to send.
pub(super) struct Publish<'a> {
    pub(super) topic: &'a str,
    pub(super) payload: &'a [u8],
    pub(super) qos: u8,
    pub(super) retain: bool,
    /// For QoS 1 and 2.
    pub(super) id: Option<u16>,
}

/// A packet received.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Packet {
    /// The broker's answer to CONNECT.
    ConnAck(ConnAck),
    /// A message.
    Publish(Incoming),
    /// QoS 1's acknowledgement; `code` is 5.0's reason, 0 when absent.
    PubAck { id: u16, code: u8 },
    /// QoS 2's first acknowledgement.
    PubRec { id: u16, code: u8 },
    /// QoS 2's release, of a message received.
    PubRel { id: u16 },
    /// QoS 2's last acknowledgement.
    PubComp { id: u16, code: u8 },
    /// SUBSCRIBE's answer: a granted QoS or failure code per filter.
    SubAck { id: u16, codes: Vec<u8> },
    /// UNSUBSCRIBE's answer: 5.0's reason per filter, none from 3.1.1.
    UnsubAck { id: u16, codes: Vec<u8> },
    /// PINGREQ's answer.
    PingResp,
    /// A 5.0 broker closing the connection, with its reason.
    Disconnect { code: u8, reason: Option<String> },
    /// 5.0's enhanced authentication going on (`code` 0x18, continue).
    Auth {
        code: u8,
        data: Option<Vec<u8>>,
        reason: Option<String>,
    },
}

/// CONNACK's content.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ConnAck {
    /// Whether the broker had kept the session asked for.
    pub(super) session_present: bool,
    /// 0 accepted; else the refusal (3.1.1's return code, 5.0's reason).
    pub(super) code: u8,
    /// 5.0: the reason string, if the broker sent one.
    pub(super) reason: Option<String>,
    /// 5.0: the client id the broker chose for an empty one.
    pub(super) assigned_client_id: Option<String>,
    /// 5.0: the keep-alive the broker wants instead of the client's.
    pub(super) server_keep_alive: Option<u16>,
    /// 5.0: set when the broker says it takes no subscription identifiers.
    pub(super) no_subscription_ids: bool,
    /// 5.0: enhanced authentication's last data (SCRAM's signature).
    pub(super) auth_data: Option<Vec<u8>>,
}

/// A message received.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Incoming {
    pub(super) topic: String,
    pub(super) payload: Vec<u8>,
    pub(super) qos: u8,
    pub(super) retain: bool,
    /// For QoS 1 and 2.
    pub(super) id: Option<u16>,
    /// 5.0: its content type.
    pub(super) content_type: Option<String>,
    /// 5.0: its user properties, in order.
    pub(super) user_properties: Vec<(String, String)>,
    /**
     * 5.0: the alias for its topic, which is empty once the broker has said
     * what the alias stands for.
     */
    pub(super) topic_alias: Option<u16>,
    /// 5.0: the identifiers of the subscriptions it came for.
    pub(super) subscription_ids: Vec<u32>,
    /// The filters subscribed to that it came for, filled in by the link.
    pub(super) matched: Vec<String>,
}

/// The PINGREQ packet.
pub(super) const PINGREQ: [u8; 2] = [0xC0, 0];
/// The DISCONNECT packet (5.0's reads as "normal disconnection").
pub(super) const DISCONNECT: [u8; 2] = [0xE0, 0];

/// An acknowledgement a client sends.
#[derive(Debug, Clone, Copy)]
pub(super) enum Ack {
    /// PUBACK: QoS 1's, of a message received.
    Received,
    /// PUBREC: QoS 2's first, of a message received.
    Recorded,
    /// PUBREL: QoS 2's release, of a message sent.
    Release,
    /// PUBCOMP: QoS 2's last, of a message received.
    Complete,
}

/**
 * The largest packet a 5.0 broker may send us; it drops larger messages
 * (3.1.1 has no such limit).
 */
pub(super) const MAX_PACKET: u32 = 16 << 20;

/// The CONNECT packet.
pub(super) fn connect(connect: &Connect) -> Vec<u8> {
    let v5 = connect.version == Version::V5;
    let mut body = Vec::new();
    string(&mut body, "MQTT");
    body.push(connect.version.level());
    /*
     * A password goes after a user name: an empty one when there's none.
     * 3.1.1 requires it; 5.0 doesn't, but some brokers drop a 5.0 CONNECT
     * with a password alone, and none refuses the empty name.
     */
    let username = match (&connect.username, &connect.password) {
        (None, Some(_)) => Some(""),
        (username, _) => username.as_deref(),
    };
    let mut flags = 0;
    if connect.session_expiry == 0 {
        flags |= 0x02;
    }
    if let Some(will) = &connect.will {
        flags |= 0x04 | (will.qos << 3);
        if will.retain {
            flags |= 0x20;
        }
    }
    if username.is_some() {
        flags |= 0x80;
    }
    if connect.password.is_some() {
        flags |= 0x40;
    }
    body.push(flags);
    body.extend_from_slice(&connect.keep_alive.to_be_bytes());
    if v5 {
        let mut props = vec![0x27];
        props.extend_from_slice(&MAX_PACKET.to_be_bytes());
        props.push(0x22);
        props.extend_from_slice(&TOPIC_ALIASES.to_be_bytes());
        if connect.session_expiry > 0 {
            props.push(0x11);
            props.extend_from_slice(&connect.session_expiry.to_be_bytes());
        }
        if let Some((method, data)) = &connect.auth {
            props.push(0x15);
            string(&mut props, method);
            props.push(0x16);
            binary(&mut props, data);
        }
        varint(&mut body, props.len());
        body.extend_from_slice(&props);
    }
    string(&mut body, &connect.client_id);
    if let Some(will) = &connect.will {
        if v5 {
            body.push(0);
        }
        string(&mut body, &will.topic);
        binary(&mut body, &will.payload);
    }
    if let Some(user) = username {
        string(&mut body, user);
    }
    if let Some(password) = &connect.password {
        binary(&mut body, password.as_bytes());
    }
    framed(0x10, &body)
}

/// A PUBLISH packet.
pub(super) fn publish(version: Version, publish: &Publish) -> Vec<u8> {
    let mut body = Vec::new();
    string(&mut body, publish.topic);
    if let Some(id) = publish.id {
        body.extend_from_slice(&id.to_be_bytes());
    }
    if version == Version::V5 {
        body.push(0);
    }
    body.extend_from_slice(publish.payload);
    let first = 0x30 | (publish.qos << 1) | u8::from(publish.retain);
    framed(first, &body)
}

/**
 * A SUBSCRIBE packet; 5.0 tags it with `subscription` (1 and up), which the
 * broker puts on each message it sends for these filters.
 */
pub(super) fn subscribe(
    version: Version,
    id: u16,
    filters: &[String],
    qos: u8,
    subscription: Option<u32>,
) -> Vec<u8> {
    let mut body = id.to_be_bytes().to_vec();
    if version == Version::V5 {
        let mut props = Vec::new();
        if let Some(subscription) = subscription {
            props.push(0x0B);
            varint(&mut props, subscription as usize);
        }
        varint(&mut body, props.len());
        body.extend_from_slice(&props);
    }
    for filter in filters {
        string(&mut body, filter);
        body.push(qos);
    }
    framed(0x82, &body)
}

/// An UNSUBSCRIBE packet for `filters`.
pub(super) fn unsubscribe(version: Version, id: u16, filters: &[String]) -> Vec<u8> {
    let mut body = id.to_be_bytes().to_vec();
    if version == Version::V5 {
        body.push(0);
    }
    for filter in filters {
        string(&mut body, filter);
    }
    framed(0xA2, &body)
}

/// An acknowledgement of packet `id` (5.0's reason "success" left out).
pub(super) fn ack(ack: Ack, id: u16) -> Vec<u8> {
    let first = match ack {
        Ack::Received => 0x40,
        Ack::Recorded => 0x50,
        Ack::Release => 0x62,
        Ack::Complete => 0x70,
    };
    framed(first, &id.to_be_bytes())
}

/// A whole packet as read; `used` counts its header too.
pub(super) struct Framed<'a> {
    pub(super) first: u8,
    pub(super) body: &'a [u8],
    pub(super) used: usize,
}

/// A packet's fixed header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Header {
    pub(super) first: u8,
    pub(super) prefix: usize,
    pub(super) body_size: usize,
}

/**
 * The fixed header at the start of `input`; `None` while it hasn't all arrived.
 *
 * # Errors
 * A remaining length longer than four bytes, which no packet has.
 */
pub(super) fn header(input: &[u8]) -> Result<Option<Header>, String> {
    let Some((&first, rest)) = input.split_first() else {
        return Ok(None);
    };
    Ok(read_varint(rest)?.map(|(body_size, used)| Header {
        first,
        prefix: 1 + used,
        body_size,
    }))
}

/**
 * The first whole packet in `input`; `None` while it hasn't all arrived.
 *
 * # Errors
 * As [`header`].
 */
pub(super) fn split(input: &[u8]) -> Result<Option<Framed<'_>>, String> {
    let Some(head) = header(input)? else {
        return Ok(None);
    };
    let end = head.prefix + head.body_size;
    Ok(input.get(head.prefix..end).map(|body| Framed {
        first: head.first,
        body,
        used: end,
    }))
}

/**
 * A PUBLISH without its payload, read before the rest arrives so a message
 * too large to keep is still listed; `None` while `prefix` is too short.
 */
pub(super) fn publish_start(version: Version, first: u8, prefix: &[u8]) -> Option<Incoming> {
    let mut r = Reader {
        body: prefix,
        at: 0,
    };
    publish_head(&mut r, first, version == Version::V5).ok()
}

/**
 * The variable-length integer starting `bytes` and its size; `None` while it
 * hasn't all arrived, an error past four bytes.
 */
fn read_varint(bytes: &[u8]) -> Result<Option<(usize, usize)>, String> {
    let mut value = 0usize;
    for (i, &byte) in bytes.iter().take(4).enumerate() {
        value |= usize::from(byte & 0x7F) << (7 * i);
        if byte & 0x80 == 0 {
            return Ok(Some((value, i + 1)));
        }
    }
    if bytes.len() >= 4 {
        return Err("a length runs past four bytes".into());
    }
    Ok(None)
}

/**
 * The packet read; `None` for one a client never receives.
 *
 * # Errors
 * A body too short for its packet, or text that isn't UTF-8.
 */
pub(super) fn decode(version: Version, first: u8, body: &[u8]) -> Result<Option<Packet>, String> {
    let mut r = Reader { body, at: 0 };
    let v5 = version == Version::V5;
    let packet = match first >> 4 {
        2 => Packet::ConnAck(connack(&mut r, v5)?),
        3 => Packet::Publish(publish_in(&mut r, first, v5)?),
        4 => Packet::PubAck {
            id: r.u16()?,
            code: r.reason_code(),
        },
        5 => Packet::PubRec {
            id: r.u16()?,
            code: r.reason_code(),
        },
        6 => Packet::PubRel { id: r.u16()? },
        7 => Packet::PubComp {
            id: r.u16()?,
            code: r.reason_code(),
        },
        9 => {
            let id = r.u16()?;
            if v5 {
                r.properties(|id, r| r.skip_property(id))?;
            }
            Packet::SubAck {
                id,
                codes: r.rest().to_vec(),
            }
        }
        11 => {
            let id = r.u16()?;
            // 3.1.1's says nothing more; 5.0's has a reason per filter.
            let codes = if v5 {
                r.properties(|id, r| r.skip_property(id))?;
                r.rest().to_vec()
            } else {
                Vec::new()
            };
            Packet::UnsubAck { id, codes }
        }
        13 => Packet::PingResp,
        15 => {
            let code = r.reason_code();
            let (mut data, mut reason) = (None, None);
            if !r.done() {
                r.properties(|id, r| {
                    match id {
                        0x16 => data = Some(r.binary()?.to_vec()),
                        0x1F => reason = Some(r.string()?),
                        other => r.skip_property(other)?,
                    }
                    Ok(())
                })?;
            }
            Packet::Auth { code, data, reason }
        }
        14 => {
            let code = r.reason_code();
            let mut reason = None;
            if !r.done() {
                r.properties(|id, r| {
                    match id {
                        0x1F => reason = Some(r.string()?),
                        other => r.skip_property(other)?,
                    }
                    Ok(())
                })?;
            }
            Packet::Disconnect { code, reason }
        }
        _ => return Ok(None),
    };
    Ok(Some(packet))
}

fn connack(r: &mut Reader, v5: bool) -> Result<ConnAck, String> {
    let session_present = r.byte()? & 0x01 == 1;
    let mut ack = ConnAck {
        session_present,
        code: r.byte()?,
        ..ConnAck::default()
    };
    if v5 && !r.done() {
        r.properties(|id, r| {
            match id {
                0x12 => ack.assigned_client_id = Some(r.string()?),
                0x13 => ack.server_keep_alive = Some(r.u16()?),
                0x29 => ack.no_subscription_ids = r.byte()? == 0,
                0x16 => ack.auth_data = Some(r.binary()?.to_vec()),
                0x1F => ack.reason = Some(r.string()?),
                other => r.skip_property(other)?,
            }
            Ok(())
        })?;
    }
    Ok(ack)
}

fn publish_in(r: &mut Reader, first: u8, v5: bool) -> Result<Incoming, String> {
    let mut message = publish_head(r, first, v5)?;
    message.payload = r.rest().to_vec();
    Ok(message)
}

/// A PUBLISH up to its payload.
fn publish_head(r: &mut Reader, first: u8, v5: bool) -> Result<Incoming, String> {
    let qos = (first >> 1) & 0x03;
    let mut message = Incoming {
        topic: r.string()?,
        qos,
        retain: first & 0x01 == 1,
        ..Incoming::default()
    };
    if qos > 0 {
        message.id = Some(r.u16()?);
    }
    if v5 {
        r.properties(|id, r| {
            match id {
                0x03 => message.content_type = Some(r.string()?),
                0x26 => {
                    let pair = (r.string()?, r.string()?);
                    message.user_properties.push(pair);
                }
                0x23 => message.topic_alias = Some(r.u16()?),
                0x0B => {
                    let id = r.varint()?;
                    message
                        .subscription_ids
                        .push(u32::try_from(id).unwrap_or(u32::MAX));
                }
                other => r.skip_property(other)?,
            }
            Ok(())
        })?;
    }
    Ok(message)
}

/// An AUTH packet going on with `method`'s exchange.
pub(super) fn auth(method: &str, data: &[u8]) -> Vec<u8> {
    let mut props = vec![0x15];
    string(&mut props, method);
    props.push(0x16);
    binary(&mut props, data);
    let mut body = vec![0x18];
    varint(&mut body, props.len());
    body.extend_from_slice(&props);
    framed(0xF0, &body)
}

/// Why a broker refused a connection, by CONNACK's code.
pub(super) fn refusal(version: Version, code: u8) -> &'static str {
    match (version, code) {
        (Version::V311, 1) | (Version::V5, 0x84) => "it doesn't speak this protocol version",
        (Version::V311, 2) | (Version::V5, 0x85) => "it refused the client id",
        (Version::V311, 3) | (Version::V5, 0x88) => "the broker is unavailable",
        (Version::V311, 4) | (Version::V5, 0x86) => "the user name or password is wrong",
        (Version::V311, 5) | (Version::V5, 0x87) => "the client isn't allowed to connect",
        (Version::V5, 0x89) => "the broker is busy",
        (Version::V5, 0x8A) => "the client is banned",
        (Version::V5, 0x8C) => "it refused the authentication method",
        (Version::V5, 0x95) => "a packet was too large",
        (Version::V5, 0x97) => "a quota was exceeded",
        (Version::V5, 0x9C | 0x9D) => "it sent the client to another broker",
        _ => "it refused the connection",
    }
}

/// Why a 5.0 broker closed the connection, by DISCONNECT's reason code.
pub(super) fn disconnect_reason(code: u8) -> &'static str {
    match code {
        0x00 => "normal disconnection",
        0x87 => "not authorized",
        0x89 => "the broker is busy",
        0x8B => "the broker is shutting down",
        0x8D => "the keep-alive ran out",
        0x8E => "another client connected with the same client id",
        0x93 => "too many messages waiting for acknowledgement",
        0x95 => "a packet was too large",
        0x97 => "a quota was exceeded",
        0x98 => "an administrator closed it",
        0x9C | 0x9D => "it sent the client to another broker",
        0x9F => "connecting too often",
        _ => "a protocol error",
    }
}

/**
 * Whether connecting again would only repeat DISCONNECT's `code`: the id
 * taken over, an administrator, a refusal, another broker to use.
 */
pub(super) const fn disconnect_is_final(code: u8) -> bool {
    matches!(code, 0x87 | 0x8C | 0x8E | 0x98 | 0x9C | 0x9D)
}

/// Why a broker refused a subscription, by SUBACK's code (0x80 and up).
pub(super) fn subscribe_refusal(code: u8) -> &'static str {
    match code {
        0x87 => "not authorized",
        0x8F => "the topic filter is invalid",
        0x91 => "the packet identifier is in use",
        0x97 => "a quota was exceeded",
        0x9E => "shared subscriptions aren't supported",
        0xA1 => "subscription identifiers aren't supported",
        0xA2 => "wildcards aren't supported",
        // 3.1.1's one failure code, 5.0's "unspecified error".
        _ => "not granted",
    }
}

fn framed(first: u8, body: &[u8]) -> Vec<u8> {
    let mut packet = vec![first];
    varint(&mut packet, body.len());
    packet.extend_from_slice(body);
    packet
}

/// MQTT's variable-length integer: 7 bits a byte, low first.
fn varint(out: &mut Vec<u8>, mut value: usize) {
    loop {
        let mut byte = u8::try_from(value & 0x7F).unwrap_or_default();
        value >>= 7;
        if value > 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn string(out: &mut Vec<u8>, text: &str) {
    binary(out, text.as_bytes());
}

/**
 * Two bytes of length, then `bytes`. Longer ones are refused before they get
 * here; the cut at 65,535 only keeps the packet well formed.
 */
fn binary(out: &mut Vec<u8>, bytes: &[u8]) {
    let length = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&bytes[..usize::from(length)]);
}

struct Reader<'a> {
    body: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn done(&self) -> bool {
        self.at >= self.body.len()
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let bytes = self
            .body
            .get(self.at..self.at + n)
            .ok_or_else(|| "a packet ended early".to_owned())?;
        self.at += n;
        Ok(bytes)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn varint(&mut self) -> Result<usize, String> {
        let rest = self.body.get(self.at..).unwrap_or_default();
        let (value, used) = read_varint(rest)?.ok_or_else(|| "a packet ended early".to_owned())?;
        self.at += used;
        Ok(value)
    }

    fn binary(&mut self) -> Result<&'a [u8], String> {
        let length = self.u16()?;
        self.take(usize::from(length))
    }

    fn string(&mut self) -> Result<String, String> {
        let bytes = self.binary()?;
        String::from_utf8(bytes.to_vec()).map_err(|_| "a string isn't UTF-8".to_owned())
    }

    fn rest(&mut self) -> &'a [u8] {
        let rest = self.body.get(self.at..).unwrap_or_default();
        self.at = self.body.len();
        rest
    }

    /// 5.0's reason code after a packet id, 0 (success) when left out.
    fn reason_code(&mut self) -> u8 {
        if self.done() {
            0
        } else {
            self.byte().unwrap_or(0)
        }
    }

    /// Hands each property of a 5.0 property list to `each` by its id.
    fn properties(
        &mut self,
        mut each: impl FnMut(u8, &mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let length = self.varint()?;
        let end = self.at + length;
        if end > self.body.len() {
            return Err("a property list runs past its packet".into());
        }
        while self.at < end {
            let id = self.byte()?;
            each(id, self)?;
        }
        Ok(())
    }

    /// Skips a property's value, by the type the protocol gives its id.
    fn skip_property(&mut self, id: u8) -> Result<(), String> {
        match id {
            0x01 | 0x17 | 0x19 | 0x24 | 0x25 | 0x28 | 0x29 | 0x2A => {
                self.take(1)?;
            }
            0x13 | 0x21 | 0x22 | 0x23 => {
                self.take(2)?;
            }
            0x02 | 0x11 | 0x18 | 0x27 => {
                self.take(4)?;
            }
            0x0B => {
                self.varint()?;
            }
            0x03 | 0x08 | 0x09 | 0x12 | 0x15 | 0x16 | 0x1A | 0x1C | 0x1F => {
                self.binary()?;
            }
            0x26 => {
                self.binary()?;
                self.binary()?;
            }
            other => return Err(format!("unknown property {other:#04x}")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
