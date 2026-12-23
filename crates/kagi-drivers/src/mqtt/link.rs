/*!
 * The connection to a broker: a thread of its own reads every packet, answers
 * QoS acknowledgements and pings, while the session writes its own packets.
 *
 * When the connection drops, the thread connects and subscribes again by
 * itself; meanwhile the buffer still browses. A message larger than
 * [`packet::MAX_PACKET`] is listed without its payload and never held.
 */

use std::{
    collections::{HashMap, HashSet},
    io::{self, Read, Write},
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use jiff::Timestamp;
use kagi_core::{Arrivals, Error, MqttVersion, Result};
use rustls::ClientConfig;

use crate::net::scram::{Hash, Scram};
use crate::net::wire::{
    Got, Line, RETRY_AT_MOST, RETRY_FIRST, Reader, State, Stream, Writer, connect_tcp, idle, lock,
    timed_out,
};

use super::{
    buffer::Buffer,
    packet::{self, Ack, ConnAck, Connect, Incoming, Packet, Version},
};

const QUICK_DROP: Duration = Duration::from_secs(10);
/**
 * Quick drops in a row that stop the reconnecting: a 3.1.1 broker closes each
 * connection, saying nothing, while another client keeps taking the same
 * client id; coming back would only kick that client out in turn.
 */
const QUICK_DROPS_AT_MOST: u8 = 3;

/// Where and how to connect, kept to connect again.
pub(super) struct Dial {
    pub(super) host: String,
    pub(super) port: u16,
    /// Where to dial instead (an SSH tunnel's end); TLS still checks `host`.
    pub(super) via: Option<SocketAddr>,
    pub(super) tls: Option<Arc<ClientConfig>>,
    /// Its version is replaced by what `versions` finds.
    pub(super) connect: Connect,
    pub(super) versions: MqttVersion,
    /**
     * Whether another client could use the client id too (the profile's own,
     * or a kept session's): only such an id can be taken over.
     */
    pub(super) shared_id: bool,
    /**
     * SCRAM's hash and the password, where it signs in by 5.0's enhanced
     * authentication rather than in CONNECT (whose password is then `None`).
     */
    pub(super) scram: Option<(Hash, String)>,
}

impl Dial {
    fn address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

/// What the session and the thread share.
pub(super) struct Shared {
    pub(super) buffer: Mutex<Buffer>,
    state: Mutex<State>,
    /// In order: subscribed to again after reconnecting.
    pub(super) subscriptions: Mutex<Vec<Subscribed>>,
    last_tag: Mutex<u32>,
    last_id: Mutex<u16>,
    /// Messages received and buffers cleared: what a live table follows.
    changes: AtomicU64,
    /// Shut while the connection is made again.
    line: Line,
    waiting: Mutex<HashMap<u16, (Wait, Answer)>>,
    closed: AtomicBool,
}

impl Arrivals for Shared {
    fn count(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }
}

/// A filter subscribed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Subscribed {
    pub(super) filter: String,
    /// As the broker granted.
    pub(super) qos: u8,
    /// 5.0: the identifier its SUBSCRIBE carried.
    pub(super) tag: Option<u32>,
}

impl Shared {
    /// A new subscription identifier: never 0.
    pub(super) fn tag(&self) -> u32 {
        let mut last = lock(&self.last_tag);
        *last = last.checked_add(1).unwrap_or(1);
        *last
    }

    /**
     * The filters `message` came for: by the identifiers it carries (5.0),
     * else by its topic.
     */
    fn matched(&self, message: &Incoming) -> Vec<String> {
        lock(&self.subscriptions)
            .iter()
            .filter(|s| {
                let tagged = message.subscription_ids.is_empty()
                    || s.tag
                        .is_some_and(|tag| message.subscription_ids.contains(&tag));
                tagged && super::series::filter_matches(&s.filter, &message.topic)
            })
            .map(|s| s.filter.clone())
            .collect()
    }

    /// Notes a change a live table should show.
    pub(super) fn changed(&self) {
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    /// The next packet identifier: never 0, wrapping.
    pub(super) fn packet_id(&self) -> u16 {
        let mut last = lock(&self.last_id);
        *last = last.checked_add(1).unwrap_or(1);
        *last
    }
}

/// An open connection's thread, and what it shares with the session.
pub(super) struct Link {
    pub(super) shared: Arc<Shared>,
    pub(super) version: Version,
    /// The broker's, when it chose one.
    pub(super) client_id: String,
    /// Whether subscriptions carry identifiers (a 5.0 broker that takes them).
    pub(super) tags: bool,
    thread: Option<JoinHandle<()>>,
}

/// Carries SUBACK's and 5.0 UNSUBACK's codes, else nothing.
type Answer = Sender<Result<Vec<u8>>>;

/// What a packet sent waits for before its answer.
#[derive(Debug, Clone, Copy)]
pub(super) enum Wait {
    /// Nothing (QoS 0).
    Nothing,
    /// PUBACK of this id (QoS 1).
    PubAck(u16),
    /// PUBREC, then PUBCOMP, of this id (QoS 2).
    PubComp(u16),
    /// SUBACK of this id: answered with its codes.
    SubAck(u16),
    /// UNSUBACK of this id.
    UnsubAck(u16),
}

impl Wait {
    const fn id(self) -> Option<u16> {
        match self {
            Self::Nothing => None,
            Self::PubAck(id) | Self::PubComp(id) | Self::SubAck(id) | Self::UnsubAck(id) => {
                Some(id)
            }
        }
    }
}

impl Link {
    /**
     * Connects, trying the versions `dial` allows, and starts the thread.
     *
     * # Errors
     * [`Error::Connection`] when the broker can't be reached or refuses.
     */
    pub(super) fn open(mut dial: Dial) -> Result<Self> {
        let (conn, ack, version, writer) = establish(&dial, dial.versions)?;
        dial.connect.version = version;
        if let Some(assigned) = &ack.assigned_client_id {
            dial.connect.client_id.clone_from(assigned);
        }
        let client_id = dial.connect.client_id.clone();
        let tags = version == Version::V5 && !ack.no_subscription_ids;
        let shared = Arc::new(Shared {
            buffer: Mutex::new(Buffer::default()),
            state: Mutex::new(State::Up),
            subscriptions: Mutex::new(Vec::new()),
            last_tag: Mutex::new(0),
            last_id: Mutex::new(0),
            changes: AtomicU64::new(0),
            line: Line::new(writer),
            waiting: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
        });
        let mut io = Io {
            dial,
            conn,
            shared: shared.clone(),
            unreleased: HashSet::new(),
            quick_drops: 0,
        };
        let thread = std::thread::Builder::new()
            .name("kagi-mqtt".into())
            .spawn(move || io.run())
            .map_err(|error| Error::Connection(format!("Could not start reading: {error}")))?;
        Ok(Self {
            shared,
            version,
            client_id,
            tags,
            thread: Some(thread),
        })
    }

    /**
     * Sends `bytes` and waits for `wait`'s acknowledgement, answering with
     * SUBACK's codes, else nothing.
     *
     * # Errors
     * [`Error::Query`] while reconnecting, unanswered or refused; [`Error::Lost`]; [`Error::Cancelled`].
     */
    pub(super) fn send(
        &self,
        bytes: Vec<u8>,
        wait: Wait,
        within: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>> {
        self.check()?;
        let (answer, answered) = mpsc::channel();
        // Waited for before it goes, so its acknowledgement finds it.
        let id = wait.id();
        if let Some(id) = id {
            lock(&self.shared.waiting).insert(id, (wait, answer));
        }
        if let Err(error) = self.shared.line.write(&[&bytes]) {
            if let Some(id) = id {
                lock(&self.shared.waiting).remove(&id);
            }
            return Err(reconnecting(&error.to_string()));
        }
        if id.is_none() {
            return Ok(Vec::new());
        }
        let gone = || Error::lost("the reader stopped");
        let silent = || {
            Error::Query(format!(
                "The broker didn't answer within {} seconds.",
                within.as_secs()
            ))
        };
        crate::net::wire::wait(
            &answered,
            within,
            cancelled,
            &|| self.check(),
            &gone,
            &silent,
        )?
    }

    /// An error while the connection is down and being made again.
    pub(super) fn check(&self) -> Result<()> {
        lock(&self.shared.state).check(reconnecting)
    }

    /// [`Error::Lost`] once the connection is gone for good; not while it reconnects.
    pub(super) fn alive(&self) -> Result<()> {
        lock(&self.shared.state).alive()
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        let _ = self.shared.line.send_now(&packet::DISCONNECT);
        // Ends a read waiting on the socket.
        self.shared.line.shut();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn reconnecting(why: &str) -> Error {
    Error::Query(format!(
        "Reconnecting to the broker ({why}); the messages received so far still browse."
    ))
}

/// Tries `versions` in turn: 5.0, then 3.1.1 for a broker that refuses 5.0.
fn establish(dial: &Dial, versions: MqttVersion) -> Result<(Conn, ConnAck, Version, Arc<Writer>)> {
    let tried: &[Version] = match versions {
        MqttVersion::Auto => &[Version::V5, Version::V311],
        MqttVersion::V5 => &[Version::V5],
        MqttVersion::V311 => &[Version::V311],
    };
    let mut why = None;
    for &version in tried {
        match dial_once(dial, version)? {
            Dialed::Accepted(accepted) => {
                let (conn, ack, writer) = *accepted;
                return Ok((conn, ack, version, writer));
            }
            Dialed::NotSpoken(error) => why = Some(error),
        }
    }
    Err(why.unwrap_or_else(|| Error::Connection(format!("{} refused us", dial.address()))))
}

enum Dialed {
    Accepted(Box<(Conn, ConnAck, Arc<Writer>)>),
    /**
     * The broker refused this version, or hung up on 5.0's CONNECT as a
     * 3.1.1 broker may: worth trying the next.
     */
    NotSpoken(Error),
}

fn dial_once(dial: &Dial, version: Version) -> Result<Dialed> {
    let address = dial.address();
    let io_error = |error: io::Error| Error::Connection(format!("{address}: {error}"));
    let tcp = connect_tcp(&dial.host, dial.port, dial.via)?;
    let mut stream = match &dial.tls {
        Some(config) => Stream::tls(config, &dial.host, tcp)?,
        None => Stream::Plain(tcp),
    };
    // A fresh SCRAM exchange each time, its nonce new.
    let mut scram = match &dial.scram {
        Some((hash, password)) => {
            let user = dial.connect.username.as_deref().unwrap_or_default();
            Some(Scram::new(*hash, user, password)?)
        }
        None => None,
    };
    let connect = Connect {
        version,
        auth: scram
            .as_ref()
            .zip(dial.scram.as_ref())
            .map(|(scram, (hash, _))| (hash.method().to_owned(), scram.first())),
        ..dial.connect.clone()
    };
    stream
        .write_all(&packet::connect(&connect))
        .and_then(|()| stream.flush())
        .map_err(io_error)?;
    let (ack, input) = match connack(&mut stream, version, &address, scram.as_mut()) {
        Ok(answered) => answered,
        /*
         * A 3.1.1 broker may hang up on a 5.0 CONNECT, or answer it with
         * something else; SCRAM's errors are its own.
         */
        Err(error) if version == Version::V5 && scram.is_none() => {
            return Ok(Dialed::NotSpoken(error));
        }
        Err(error) => return Err(error),
    };
    // 3.1.1's "unacceptable protocol version", or 5.0's.
    if version == Version::V5 && matches!(ack.code, 1 | 0x84) {
        return Ok(Dialed::NotSpoken(Error::Connection(format!(
            "{address}: it doesn't speak MQTT 5.0"
        ))));
    }
    refused(version, &ack)?;
    if let Some(scram) = &scram {
        scram.verify(ack.auth_data.as_deref().unwrap_or_default())?;
    }
    let (writer, reader) = stream.split().map_err(io_error)?;
    let keep_alive = ack.server_keep_alive.unwrap_or(connect.keep_alive);
    let conn = Conn {
        reader,
        input,
        keep_alive: Duration::from_secs(u64::from(keep_alive)),
        ping_sent: None,
        aliases: HashMap::new(),
        skip: 0,
        opened: Instant::now(),
    };
    Ok(Dialed::Accepted(Box::new((conn, ack, writer))))
}

/// The broker's CONNACK with what arrived after it; answers SCRAM's challenge on the way.
fn connack(
    stream: &mut Stream,
    version: Version,
    address: &str,
    mut scram: Option<&mut Scram>,
) -> Result<(ConnAck, Vec<u8>)> {
    let mut input = Vec::new();
    loop {
        if let Some(framed) = packet::split(&input)
            .map_err(|why| Error::Connection(format!("{address} sent a broken packet: {why}")))?
        {
            let packet = packet::decode(version, framed.first, framed.body)
                .map_err(|why| Error::Connection(format!("{address}: {why}")))?;
            let used = framed.used;
            input.drain(..used);
            match (packet, scram.as_deref_mut()) {
                (Some(Packet::ConnAck(ack)), _) => return Ok((ack, input)),
                (
                    Some(Packet::Auth {
                        code: 0x18, data, ..
                    }),
                    Some(scram),
                ) => {
                    let proof = scram.answer(data.as_deref().unwrap_or_default())?;
                    stream
                        .write_all(&packet::auth(scram.method(), &proof))
                        .and_then(|()| stream.flush())
                        .map_err(|error| Error::Connection(format!("{address}: {error}")))?;
                }
                (Some(Packet::Auth { reason, .. }), _) => {
                    return Err(Error::Connection(format!(
                        "{REFUSED}: the sign-in went wrong{}",
                        reason.map_or_default(|r| format!(" ({r})"))
                    )));
                }
                _ => {}
            }
            continue;
        }
        let mut chunk = [0; 512];
        match stream.read(&mut chunk) {
            Ok(0) => {
                return Err(Error::Connection(format!(
                    "{address} closed the connection before accepting it: is it the broker's MQTT port (1883, or 8883 with TLS)?"
                )));
            }
            Ok(n) => input.extend_from_slice(&chunk[..n]),
            Err(error) if timed_out(&error) => {
                return Err(Error::Connection(format!(
                    "{address} didn't answer as an MQTT broker"
                )));
            }
            Err(error) => return Err(Error::Connection(format!("{address}: {error}"))),
        }
    }
}

/// How a refusal by CONNACK starts: it gives up reconnecting.
const REFUSED: &str = "The broker refused";

fn refused(version: Version, ack: &ConnAck) -> Result<()> {
    if ack.code == 0 {
        return Ok(());
    }
    let why = packet::refusal(version, ack.code);
    Err(Error::Connection(match &ack.reason {
        Some(reason) => format!("{REFUSED}: {why} ({reason})"),
        None => format!("{REFUSED}: {why}"),
    }))
}

struct Conn {
    reader: Reader,
    /// Bytes read and not yet a whole packet.
    input: Vec<u8>,
    keep_alive: Duration,
    ping_sent: Option<Instant>,
    /// 5.0: the topics the broker's aliases stand for.
    aliases: HashMap<u16, String>,
    /// Bytes still to pass over of a message too large to keep.
    skip: usize,
    opened: Instant,
}

struct Io {
    dial: Dial,
    conn: Conn,
    shared: Arc<Shared>,
    /**
     * QoS 2 messages kept whose release hasn't come: one sent again under
     * the same id is the same message.
     */
    unreleased: HashSet<u16>,
    /// Connections in a row that dropped within [`QUICK_DROP`].
    quick_drops: u8,
}

enum Stop {
    Closed,
    Lost(String),
    /**
     * The broker closed it on purpose (the id taken over, a refusal):
     * connecting again would only repeat it.
     */
    Ended(String),
}

impl Io {
    fn run(&mut self) {
        loop {
            let why = match self.turn() {
                Ok(()) => continue,
                Err(Stop::Closed) => return,
                Err(Stop::Lost(why)) => {
                    if self.conn.opened.elapsed() < QUICK_DROP {
                        self.quick_drops += 1;
                    } else {
                        self.quick_drops = 0;
                    }
                    /*
                     * A broker that keeps restarting, dropping Kagi's own
                     * id, is reconnected to however often it drops.
                     */
                    if self.dial.shared_id && self.quick_drops >= QUICK_DROPS_AT_MOST {
                        self.end(format!(
                            "{why}; it drops as soon as it's made, as when another client \
                             uses the same client id"
                        ));
                        return;
                    }
                    why
                }
                Err(Stop::Ended(why)) => {
                    self.end(why);
                    return;
                }
            };
            self.drop_connection(&|| reconnecting(&why));
            if !self.reconnect(why) {
                return;
            }
        }
    }

    /// Gives the connection up for good: the session reports it lost.
    fn end(&mut self, why: String) {
        self.drop_connection(&|| Error::lost(&why));
        *lock(&self.shared.state) = State::Gone(why);
    }

    /// Refuses writes from now and tells whoever waits with `error`.
    fn drop_connection(&self, error: &dyn Fn() -> Error) {
        self.shared.line.shut();
        for (_, (_, answer)) in lock(&self.shared.waiting).drain() {
            let _ = answer.send(Err(error()));
        }
    }

    /// Connects again until it works (`true`), the session closes, or it can't.
    fn reconnect(&mut self, why: String) -> bool {
        *lock(&self.shared.state) = State::Reconnecting(why);
        let mut wait = RETRY_FIRST;
        loop {
            if !idle(&self.shared.closed, wait) {
                return false;
            }
            // The version that worked first, never another.
            let version = match self.dial.connect.version {
                Version::V5 => MqttVersion::V5,
                Version::V311 => MqttVersion::V311,
            };
            match establish(&self.dial, version) {
                Ok((conn, ack, _, writer)) => {
                    self.conn = conn;
                    self.shared.line.connect(writer);
                    // A new session knows nothing of releases the old owed.
                    if !ack.session_present {
                        self.unreleased.clear();
                    }
                    // A session the broker kept still has its subscriptions.
                    let failed = !ack.session_present && self.resubscribe().is_err();
                    if !failed {
                        *lock(&self.shared.state) = State::Up;
                        return true;
                    }
                }
                Err(error) => {
                    let why = error.to_string();
                    // Waiting won't undo a refusal, nor bring a tunnel's ssh back.
                    if why.starts_with(REFUSED) || self.dial.via.is_some() {
                        *lock(&self.shared.state) = State::Gone(why);
                        return false;
                    }
                    *lock(&self.shared.state) = State::Reconnecting(why);
                }
            }
            wait = (wait * 2).min(RETRY_AT_MOST);
        }
    }

    /// Subscribes again to every filter, not waiting for the SUBACKs.
    fn resubscribe(&mut self) -> std::result::Result<(), Stop> {
        let subscriptions = lock(&self.shared.subscriptions).clone();
        for Subscribed { filter, qos, tag } in subscriptions {
            let id = self.shared.packet_id();
            let bytes = packet::subscribe(self.dial.connect.version, id, &[filter], qos, tag);
            self.write(&bytes)?;
        }
        Ok(())
    }

    fn turn(&mut self) -> std::result::Result<(), Stop> {
        let closed = || self.shared.closed.load(Ordering::SeqCst);
        if closed() {
            return Err(Stop::Closed);
        }
        match self.conn.reader.read(&mut self.conn.input) {
            Ok(Got::Bytes(_) | Got::Nothing) => {}
            // Closing the session shuts the socket: the read's end is that.
            _ if closed() => return Err(Stop::Closed),
            Ok(Got::Closed) => return Err(Stop::Lost("the broker closed the connection".into())),
            Err(error) => return Err(Stop::Lost(error.to_string())),
        }
        let at = self.read_packets()?;
        self.conn.input.drain(..at);
        self.keep_alive()
    }

    /// Handles every whole packet in the input; how many bytes they took.
    fn read_packets(&mut self) -> std::result::Result<usize, Stop> {
        let version = self.dial.connect.version;
        let mut at = 0;
        loop {
            if self.conn.skip > 0 {
                let passed = self.conn.skip.min(self.conn.input.len() - at);
                at += passed;
                self.conn.skip -= passed;
                if self.conn.skip > 0 {
                    return Ok(at);
                }
            }
            let rest = &self.conn.input[at..];
            let Some(head) = packet::header(rest).map_err(Stop::Lost)? else {
                return Ok(at);
            };
            if head.body_size > packet::MAX_PACKET as usize {
                // Only a message is ever that large; noted, then passed over.
                if head.first >> 4 != 3 {
                    return Err(Stop::Lost("the broker sent a packet too large".into()));
                }
                let Some(message) =
                    packet::publish_start(version, head.first, &rest[head.prefix..])
                else {
                    return Ok(at);
                };
                self.too_large(message, head.body_size)?;
                self.conn.skip = head.prefix + head.body_size;
                continue;
            }
            let Some(framed) = packet::split(rest).map_err(Stop::Lost)? else {
                return Ok(at);
            };
            let packet = packet::decode(version, framed.first, framed.body).map_err(Stop::Lost)?;
            at += framed.used;
            if let Some(packet) = packet {
                self.handle(packet)?;
            }
        }
    }

    /// Lists a message without its payload, acknowledged so the broker doesn't send it again.
    fn too_large(
        &mut self,
        mut message: Incoming,
        body_size: usize,
    ) -> std::result::Result<(), Stop> {
        self.acknowledge(message.qos, message.id)?;
        self.follow_alias(&mut message);
        message.matched = self.shared.matched(&message);
        lock(&self.shared.buffer).push_sized(message, body_size, Timestamp::now());
        self.shared.changed();
        Ok(())
    }

    /// 5.0: notes what a topic alias stands for, or fills in the topic it stands for.
    fn follow_alias(&mut self, message: &mut Incoming) {
        if let Some(alias) = message.topic_alias {
            if message.topic.is_empty() {
                message.topic = self.conn.aliases.get(&alias).cloned().unwrap_or_default();
            } else {
                self.conn.aliases.insert(alias, message.topic.clone());
            }
        }
    }

    fn acknowledge(&mut self, qos: u8, id: Option<u16>) -> std::result::Result<(), Stop> {
        match (qos, id) {
            (1, Some(id)) => self.write(&packet::ack(Ack::Received, id)),
            (2, Some(id)) => self.write(&packet::ack(Ack::Recorded, id)),
            _ => Ok(()),
        }
    }

    fn handle(&mut self, packet: Packet) -> std::result::Result<(), Stop> {
        match packet {
            Packet::Publish(mut message) => {
                self.acknowledge(message.qos, message.id)?;
                // QoS 2: a copy sent again before its release is acknowledged, not kept again.
                if let (2, Some(id)) = (message.qos, message.id)
                    && !self.unreleased.insert(id)
                {
                    return Ok(());
                }
                self.follow_alias(&mut message);
                message.matched = self.shared.matched(&message);
                lock(&self.shared.buffer).push(message, Timestamp::now());
                self.shared.changed();
            }
            Packet::PubRel { id } => {
                self.unreleased.remove(&id);
                self.write(&packet::ack(Ack::Complete, id))?;
            }
            Packet::PubAck { id, code } => self.answer(id, code, Vec::new()),
            Packet::PubRec { id, code } if code < 0x80 => {
                self.write(&packet::ack(Ack::Release, id))?;
            }
            Packet::PubRec { id, code } | Packet::PubComp { id, code } => {
                self.answer(id, code, Vec::new());
            }
            Packet::SubAck { id, codes } | Packet::UnsubAck { id, codes } => {
                self.answer(id, 0, codes);
            }
            Packet::PingResp => self.conn.ping_sent = None,
            Packet::Disconnect { code, reason } => {
                let why = packet::disconnect_reason(code);
                let why = match reason {
                    Some(reason) => format!("the broker disconnected: {why} ({reason})"),
                    None => format!("the broker disconnected: {why}"),
                };
                return Err(if packet::disconnect_is_final(code) {
                    Stop::Ended(why)
                } else {
                    Stop::Lost(why)
                });
            }
            Packet::ConnAck(_) => {}
            Packet::Auth { .. } => {
                return Err(Stop::Lost("the broker asked to sign in again".into()));
            }
        }
        Ok(())
    }

    fn answer(&mut self, id: u16, code: u8, codes: Vec<u8>) {
        let waiter = lock(&self.shared.waiting).remove(&id);
        if let Some((_, answer)) = waiter {
            let result = if code >= 0x80 {
                Err(Error::Query(format!(
                    "The broker refused the message (reason {code:#04x})."
                )))
            } else {
                Ok(codes)
            };
            let _ = answer.send(result);
        }
    }

    /// Pings after most of a quiet keep-alive; gives up on an unanswered ping.
    fn keep_alive(&mut self) -> std::result::Result<(), Stop> {
        let conn = &self.conn;
        if conn.keep_alive.is_zero() {
            return Ok(());
        }
        if let Some(sent) = conn.ping_sent
            && sent.elapsed() > conn.keep_alive
        {
            return Err(Stop::Lost("the broker stopped answering".into()));
        }
        let quiet = self.shared.line.quiet();
        if conn.ping_sent.is_none() && quiet >= conn.keep_alive * 3 / 4 {
            self.write(&packet::PINGREQ)?;
            self.conn.ping_sent = Some(Instant::now());
        }
        Ok(())
    }

    /// The reader never waits on a write under way.
    fn write(&self, bytes: &[u8]) -> std::result::Result<(), Stop> {
        self.shared
            .line
            .send_now(bytes)
            .map_err(|error| Stop::Lost(error.to_string()))
    }
}
