/*!
 * The connection to a server: a thread of its own reads everything as it
 * arrives while the session writes at once, never waiting for the reader (see
 * `crate::net::wire`).
 *
 * A request's reply comes to `<inbox>.<token>` on one subscription to them
 * all; a stream's pull has a subscription of its own, as its messages keep
 * their own subjects. A dropped connection is made again by the thread, which
 * subscribes again.
 */

use std::{
    collections::{HashMap, VecDeque},
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::JoinHandle,
    time::Duration,
};

use jiff::Timestamp;
use kagi_core::{Arrivals, Error, Result};
use rustls::ClientConfig;

use super::{
    buffer::Buffer,
    proto::{self, Connect, Headers, Info, Msg, Op},
};
use crate::net::wire::{
    CONNECT_WITHIN, Got, Line, RETRY_AT_MOST, RETRY_FIRST, Reader, State, Stream, connect_tcp,
    idle, lock, timed_out, wait,
};

const PING_EVERY: Duration = Duration::from_secs(60);
const PINGS_AT_MOST: u8 = 2;
/// The subscription id of the inbox's, which every single reply comes on.
const INBOX_SID: u64 = 1;

/// `JetStream` API calls (a domain's too), acknowledgements and flow control: left out of the buffer as noise.
fn unlisted(subject: &str) -> bool {
    subject.strip_prefix("$JS.").is_some_and(|rest| {
        rest.starts_with("API.")
            || rest.starts_with("ACK.")
            || rest.starts_with("FC.")
            || rest
                .split_once('.')
                .is_some_and(|(_, after)| after.starts_with("API."))
    })
}

/// Where and how to connect, kept to connect again.
pub(super) struct Dial {
    pub(super) host: String,
    pub(super) port: u16,
    /// Where to dial instead (an SSH tunnel's end); TLS still checks `host`.
    pub(super) via: Option<SocketAddr>,
    pub(super) tls: Option<Arc<ClientConfig>>,
    pub(super) connect: Connect,
    /// The `NKey` that signs the server's nonce, where it signs in so.
    pub(super) signer: Option<super::nkeys::Signer>,
}

impl Dial {
    fn address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

/// A subject subscribed to, kept to subscribe again after reconnecting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Subscribed {
    pub(super) subject: String,
    pub(super) queue: Option<String>,
    pub(super) sid: u64,
}

#[derive(Default)]
struct Waiting {
    /// Single replies, by the token their reply subject ends in.
    by_token: HashMap<String, Sender<Msg>>,
    /// A pull's messages, by its subscription.
    by_sid: HashMap<u64, Sender<Msg>>,
}

/// What waits on pongs, behind a lock only ever held for a moment.
#[derive(Default)]
struct Pending {
    /**
     * Who each ping in flight answers, in order: a flushed write's
     * waiter, or `None` for a keep-alive ping.
     */
    pongs: VecDeque<Option<Answer>>,
    /// A refusal the server sent since the last pong, for the next flushed write's answer.
    refusal: Option<String>,
    pings: u8,
}

impl Pending {
    fn answer_all(&mut self, error: &dyn Fn() -> Error) {
        for answer in self.pongs.drain(..).flatten() {
            let _ = answer.send(Err(error()));
        }
    }
}

/// What the session and the thread share.
pub(super) struct Shared {
    pub(super) buffer: Mutex<Buffer>,
    state: Mutex<State>,
    pub(super) subscriptions: Mutex<Vec<Subscribed>>,
    /// The server's facts, from its latest `INFO`.
    pub(super) info: Mutex<Info>,
    /// This connection's inbox: replies come to `<inbox>.<token>`.
    inbox: String,
    last_sid: AtomicU64,
    last_token: AtomicU64,
    waiting: Mutex<Waiting>,
    /// What writes to the connection; shut while it is made again.
    line: Line,
    pending: Mutex<Pending>,
    /**
     * Held by whoever writes a ping and owes its pong a place in
     * [`Pending::pongs`], across both, so the two stay in the same
     * order; the reader only ever tries it.
     */
    pinging: Mutex<()>,
    closed: AtomicBool,
    /// Messages received and buffers cleared so far: what a live table follows.
    changes: AtomicU64,
}

impl Arrivals for Shared {
    fn count(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }

    /**
     * Only the buffer's own tables: a stream or bucket isn't read again
     * for each message on a subject.
     */
    fn reach(&self, namespace: Option<&str>, _table: &str) -> bool {
        namespace.is_none_or(|ns| ns == super::tables::SUBJECTS_NAMESPACE)
    }
}

impl Shared {
    /// Notes a change a live table should show.
    pub(super) fn changed(&self) {
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    /// A subscription id not used yet.
    pub(super) fn sid(&self) -> u64 {
        self.last_sid.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Drops whoever waits for replies, so each hears at once that the connection is gone.
    fn forget_requests(&self) {
        let mut waiting = lock(&self.waiting);
        waiting.by_token.clear();
        waiting.by_sid.clear();
    }
}

/// Where a flushed write's outcome goes.
type Answer = Sender<Result<()>>;

/// An open connection's thread, and what it shares with the session.
pub(super) struct Link {
    pub(super) shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone)]
enum Key {
    Token(String),
    Sid(u64),
}

/// Replies coming to one request; forgotten when dropped.
pub(super) struct Replies<'a> {
    link: &'a Link,
    key: Key,
    received: Receiver<Msg>,
}

impl Replies<'_> {
    /**
     * The next reply, waiting up to `within` or until `cancelled`.
     *
     * # Errors
     * [`Error::Query`] when none comes in time or the connection drops; [`Error::Cancelled`].
     */
    pub(super) fn next(&self, within: Duration, cancelled: &dyn Fn() -> bool) -> Result<Msg> {
        let gone = || {
            Error::Query("The connection dropped before the server answered: run it again.".into())
        };
        let silent = || {
            Error::Query(format!(
                "The server didn't answer within {} seconds.",
                within.as_secs()
            ))
        };
        wait(
            &self.received,
            within,
            cancelled,
            &|| self.link.check(),
            &gone,
            &silent,
        )
    }
}

impl Drop for Replies<'_> {
    fn drop(&mut self) {
        let mut waiting = lock(&self.link.shared.waiting);
        match &self.key {
            Key::Token(token) => {
                waiting.by_token.remove(token);
            }
            Key::Sid(sid) => {
                waiting.by_sid.remove(sid);
                drop(waiting);
                let _ = self.link.write(&proto::unsubscribe(*sid));
            }
        }
    }
}

impl Link {
    /**
     * Connects and starts the thread once the server has accepted.
     *
     * # Errors
     * [`Error::Connection`] when the server can't be reached, TLS fails, or it refuses us.
     */
    pub(super) fn open(dial: Dial) -> Result<Self> {
        let (stream, input, info) = establish(&dial)?;
        let (writer, reader) = split(stream)?;
        let seed = std::collections::hash_map::RandomState::new();
        let random = std::hash::BuildHasher::hash_one(&seed, std::process::id());
        let shared = Arc::new(Shared {
            buffer: Mutex::new(Buffer::default()),
            state: Mutex::new(State::Up),
            subscriptions: Mutex::new(Vec::new()),
            info: Mutex::new(info),
            inbox: format!("_INBOX.kagi{random:016x}"),
            last_sid: AtomicU64::new(INBOX_SID),
            last_token: AtomicU64::new(0),
            waiting: Mutex::new(Waiting::default()),
            line: Line::new(writer),
            pending: Mutex::new(Pending::default()),
            pinging: Mutex::new(()),
            closed: AtomicBool::new(false),
            changes: AtomicU64::new(0),
        });
        subscribe_inbox(&shared)
            .map_err(|error| Error::Connection(format!("{}: {error}", dial.address())))?;
        let mut io = Io {
            dial,
            reader,
            input,
            shared: shared.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("kagi-nats".into())
            .spawn(move || io.run())
            .map_err(|error| Error::Connection(format!("Could not start reading: {error}")))?;
        let link = Self {
            shared,
            thread: Some(thread),
        };
        // A refused inbox (a permission) says so now, not at some later write.
        link.write_flushed(b"", CONNECT_WITHIN, &|| false)
            .map_err(|error| Error::Connection(format!("Subscribing to the inbox: {error}")))?;
        Ok(link)
    }

    /**
     * Writes `bytes` now.
     *
     * # Errors
     * As [`Self::check`]'s, or [`Error::Query`] when the socket fails.
     */
    pub(super) fn write(&self, bytes: &[u8]) -> Result<()> {
        self.check()?;
        self.shared
            .line
            .write(&[bytes])
            .map_err(|error| reconnecting(&error.to_string()))
    }

    /**
     * Writes `bytes` and waits until the server has read them; an error it sends meanwhile is the answer.
     *
     * # Errors
     * [`Error::Query`] for the server's error or no answer in time, as [`Self::write`]'s, or [`Error::Cancelled`].
     */
    pub(super) fn write_flushed(
        &self,
        bytes: &[u8],
        within: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        self.check()?;
        let (answer, answered) = mpsc::channel();
        {
            let _pinging = lock(&self.shared.pinging);
            lock(&self.shared.pending).pongs.push_back(Some(answer));
            /*
             * A failed write shuts the line: the reader then answers the
             * pong owed with the reason.
             */
            self.shared
                .line
                .write(&[bytes, proto::PING])
                .map_err(|error| reconnecting(&error.to_string()))?;
        }
        let gone = || Error::lost("the reader stopped");
        let silent = || {
            Error::Query(format!(
                "The server didn't answer within {} seconds.",
                within.as_secs()
            ))
        };
        wait(
            &answered,
            within,
            cancelled,
            &|| self.check(),
            &gone,
            &silent,
        )?
    }

    /**
     * Publishes to `subject`, its one reply coming to the inbox.
     *
     * # Errors
     * As [`Self::write`]'s.
     */
    pub(super) fn ask(
        &self,
        subject: &str,
        headers: Option<&Headers>,
        payload: &[u8],
    ) -> Result<Replies<'_>> {
        let token = (self.shared.last_token.fetch_add(1, Ordering::Relaxed) + 1).to_string();
        let (sender, received) = mpsc::channel();
        lock(&self.shared.waiting)
            .by_token
            .insert(token.clone(), sender);
        let reply = format!("{}.{token}", self.shared.inbox);
        let replies = Replies {
            link: self,
            key: Key::Token(token),
            received,
        };
        self.write(&proto::publish(subject, Some(&reply), headers, payload))?;
        Ok(replies)
    }

    /**
     * Publishes to `subject` with replies on a subscription of its own (a stream's pull).
     *
     * # Errors
     * As [`Self::write`]'s.
     */
    pub(super) fn ask_many(&self, subject: &str, payload: &[u8]) -> Result<Replies<'_>> {
        let sid = self.shared.sid();
        let (sender, received) = mpsc::channel();
        lock(&self.shared.waiting).by_sid.insert(sid, sender);
        // Outside the inbox's wildcard, so it comes once.
        let reply = format!("{}s.{sid}", self.shared.inbox);
        let replies = Replies {
            link: self,
            key: Key::Sid(sid),
            received,
        };
        let mut bytes = proto::subscribe(&reply, None, sid);
        bytes.extend(proto::publish(subject, Some(&reply), None, payload));
        self.write(&bytes)?;
        Ok(replies)
    }

    /// An error while the connection is down and being made again.
    pub(super) fn check(&self) -> Result<()> {
        lock(&self.shared.state).check(reconnecting)
    }

    /// [`Error::Lost`] once the connection is gone for good, so the session is opened again.
    pub(super) fn alive(&self) -> Result<()> {
        lock(&self.shared.state).alive()
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        // Ends a read waiting on the socket.
        self.shared.line.shut();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn subscribe_inbox(shared: &Shared) -> io::Result<()> {
    let subject = format!("{}.*", shared.inbox);
    shared
        .line
        .write(&[&proto::subscribe(&subject, None, INBOX_SID)])
}

fn split(stream: Stream) -> Result<(Arc<crate::net::wire::Writer>, Reader)> {
    stream
        .split()
        .map_err(|error| Error::Connection(format!("Could not split the socket: {error}")))
}

fn reconnecting(why: &str) -> Error {
    Error::Query(format!(
        "Reconnecting to the server ({why}); the messages received so far still browse."
    ))
}

/// How a refusal to sign in starts: it gives up reconnecting.
const REFUSED: &str = "The server refused";

/// Whether `-ERR` ends the session (a sign-in refused), refuses one thing, or drops the connection.
fn err_kind(text: &str) -> ErrKind {
    let lower = text.to_ascii_lowercase();
    if lower.contains("permissions violation") || lower.contains("invalid subject") {
        ErrKind::Refusal
    } else if lower.contains("authorization")
        || lower.contains("authentication")
        || lower.contains("user authentication expired")
    {
        ErrKind::SignIn
    } else {
        ErrKind::Drop
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ErrKind {
    Refusal,
    SignIn,
    Drop,
}

/// A connection the server accepted, with what arrived after `CONNECT`'s pong.
fn establish(dial: &Dial) -> Result<(Stream, Vec<u8>, Info)> {
    let address = dial.address();
    let io_error = |error: io::Error| Error::Connection(format!("{address}: {error}"));
    let mut tcp = connect_tcp(&dial.host, dial.port, dial.via)?;
    let info = greeting(&mut tcp, &address)?;
    let mut stream = match (&dial.tls, info.tls_required) {
        (Some(config), _) => {
            if !info.tls_required && !info.tls_available {
                return Err(Error::Connection(format!(
                    "{address} doesn't offer TLS: set TLS/SSL to Disable"
                )));
            }
            Stream::tls(config, &dial.host, tcp)?
        }
        (None, true) => {
            return Err(Error::Connection(format!(
                "{address} requires TLS: set TLS/SSL to Require or a Verify mode"
            )));
        }
        (None, false) => Stream::Plain(tcp),
    };
    let connect = signed(dial, &info, &address)?;
    stream
        .write_all(&proto::connect(&connect))
        .and_then(|()| stream.flush())
        .map_err(io_error)?;
    let mut input = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        while let Some((op, used)) = proto::parse(&input)
            .map_err(|why| Error::Connection(format!("{address} sent {why}")))?
        {
            input.drain(..used);
            match op {
                Op::Pong => return Ok((stream, input, info)),
                Op::Err(why) => {
                    return Err(Error::Connection(if err_kind(&why) == ErrKind::SignIn {
                        format!("{REFUSED} to sign in: {why}")
                    } else {
                        format!("{address}: {why}")
                    }));
                }
                Op::Ping => stream.write_all(proto::PONG).map_err(io_error)?,
                _ => {}
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) => {
                return Err(Error::Connection(format!(
                    "{address} closed the connection before accepting it"
                )));
            }
            Ok(n) => input.extend_from_slice(&chunk[..n]),
            Err(error) if timed_out(&error) => {
                return Err(Error::Connection(format!(
                    "{address} didn't accept the connection in time"
                )));
            }
            Err(error) => return Err(io_error(error)),
        }
    }
}

/// The server's `INFO`, which comes in the clear, TLS or not.
fn greeting(tcp: &mut TcpStream, address: &str) -> Result<Info> {
    let mut input = Vec::new();
    loop {
        if let Some((op, _)) = proto::parse(&input)
            .map_err(|why| Error::Connection(format!("{address} isn't a NATS server: {why}")))?
        {
            return match op {
                Op::Info(line) => line.read().map_err(Error::Connection),
                _ => Err(Error::Connection(format!(
                    "{address} didn't greet as a NATS server"
                ))),
            };
        }
        let mut chunk = [0; 4096];
        match tcp.read(&mut chunk) {
            Ok(0) => {
                return Err(Error::Connection(format!(
                    "{address} closed the connection before greeting"
                )));
            }
            Ok(n) => input.extend_from_slice(&chunk[..n]),
            Err(error) if timed_out(&error) => {
                return Err(Error::Connection(format!(
                    "{address} didn't greet as a NATS server"
                )));
            }
            Err(error) => return Err(Error::Connection(format!("{address}: {error}"))),
        }
    }
}

/// `CONNECT` with the server's nonce signed, where the profile signs in with an `NKey`.
fn signed(dial: &Dial, info: &Info, address: &str) -> Result<Connect> {
    let mut connect = Connect {
        tls_required: dial.tls.is_some(),
        ..dial.connect.clone()
    };
    if let Some(signer) = &dial.signer {
        if info.nonce.is_empty() {
            return Err(Error::Connection(format!(
                "{address} sent nothing to sign: it doesn't take NKeys"
            )));
        }
        connect.sig = Some(signer.sign(&info.nonce));
        match &signer.jwt {
            Some(jwt) => connect.jwt = Some(jwt.clone()),
            None => connect.nkey = Some(signer.public_key()),
        }
    }
    Ok(connect)
}

struct Io {
    dial: Dial,
    reader: Reader,
    /// Bytes read and not yet a whole op.
    input: Vec<u8>,
    shared: Arc<Shared>,
}

enum Stop {
    Closed,
    Lost(String),
    /// The server refused us: connecting again would only repeat it.
    Ended(String),
}

impl Io {
    fn run(&mut self) {
        loop {
            let why = match self.turn() {
                Ok(()) => continue,
                Err(Stop::Closed) => return,
                Err(Stop::Lost(why)) => why,
                Err(Stop::Ended(why)) => {
                    self.drop_connection(&|| Error::lost(&why));
                    *lock(&self.shared.state) = State::Gone(why);
                    return;
                }
            };
            *lock(&self.shared.state) = State::Reconnecting(why.clone());
            self.drop_connection(&|| reconnecting(&why));
            if !self.reconnect() {
                return;
            }
        }
    }

    /// Writes are refused from now; flushed writes and requests waiting hear `error` at once.
    fn drop_connection(&self, error: &dyn Fn() -> Error) {
        self.shared.line.shut();
        lock(&self.shared.pending).answer_all(error);
        self.shared.forget_requests();
    }

    /// `true` once connected again; `false` when the session closes, the server refuses us, or a tunnel's end no longer answers.
    fn reconnect(&mut self) -> bool {
        let mut wait = RETRY_FIRST;
        loop {
            if !idle(&self.shared.closed, wait) {
                return false;
            }
            let made = establish(&self.dial).and_then(|(stream, input, info)| {
                let (writer, reader) = split(stream)?;
                Ok((writer, reader, input, info))
            });
            match made {
                Ok((writer, reader, input, info)) => {
                    self.reader = reader;
                    self.input = input;
                    *lock(&self.shared.info) = info;
                    {
                        let mut pending = lock(&self.shared.pending);
                        pending.pings = 0;
                        pending.refusal = None;
                    }
                    self.shared.line.connect(writer);
                    if self.resubscribe().is_ok() {
                        *lock(&self.shared.state) = State::Up;
                        return true;
                    }
                }
                Err(error) => {
                    let why = error.to_string();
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

    fn resubscribe(&self) -> io::Result<()> {
        subscribe_inbox(&self.shared)?;
        let subscriptions = lock(&self.shared.subscriptions).clone();
        let mut bytes = Vec::new();
        for Subscribed {
            subject,
            queue,
            sid,
        } in subscriptions
        {
            bytes.extend(proto::subscribe(&subject, queue.as_deref(), sid));
        }
        if bytes.is_empty() {
            return Ok(());
        }
        self.shared.line.write(&[&bytes])
    }

    fn turn(&mut self) -> std::result::Result<(), Stop> {
        if self.shared.closed.load(Ordering::SeqCst) {
            return Err(Stop::Closed);
        }
        match self.reader.read(&mut self.input) {
            Ok(Got::Closed) => {
                return Err(if self.shared.closed.load(Ordering::SeqCst) {
                    Stop::Closed
                } else {
                    Stop::Lost("the server closed the connection".into())
                });
            }
            Ok(Got::Bytes(_) | Got::Nothing) => {}
            Err(_) if self.shared.closed.load(Ordering::SeqCst) => return Err(Stop::Closed),
            Err(error) => return Err(Stop::Lost(error.to_string())),
        }
        let mut at = 0;
        while let Some((op, used)) = proto::parse(&self.input[at..]).map_err(Stop::Lost)? {
            at += used;
            self.handle(op)?;
        }
        self.input.drain(..at);
        self.keep_alive()
    }

    fn handle(&mut self, op: Op) -> std::result::Result<(), Stop> {
        match op {
            Op::Msg(msg) => self.deliver(msg),
            Op::Ping => self.send_now(proto::PONG)?,
            Op::Pong => {
                let mut pending = lock(&self.shared.pending);
                match pending.pongs.pop_front() {
                    Some(Some(answer)) => {
                        let result = match pending.refusal.take() {
                            Some(why) => Err(Error::Query(format!("{REFUSED}: {why}"))),
                            None => Ok(()),
                        };
                        let _ = answer.send(result);
                    }
                    Some(None) => pending.pings = 0,
                    None => {}
                }
            }
            Op::Info(line) => {
                if let Ok(info) = line.read() {
                    *lock(&self.shared.info) = info;
                }
            }
            Op::Ok => {}
            Op::Err(why) => match err_kind(&why) {
                ErrKind::Refusal => lock(&self.shared.pending).refusal = Some(why),
                ErrKind::SignIn => return Err(Stop::Ended(format!("{REFUSED}: {why}"))),
                ErrKind::Drop => return Err(Stop::Lost(format!("the server said {why}"))),
            },
        }
        Ok(())
    }

    /// A reply to whoever waits for it, else a subscription's message into the buffer.
    fn deliver(&mut self, msg: Msg) {
        {
            let waiting = lock(&self.shared.waiting);
            if msg.sid == INBOX_SID {
                let token = msg
                    .subject
                    .strip_prefix(self.shared.inbox.as_str())
                    .and_then(|rest| rest.strip_prefix('.'));
                if let Some(waiter) = token.and_then(|token| waiting.by_token.get(token)) {
                    let _ = waiter.send(msg);
                }
                return;
            }
            if let Some(waiter) = waiting.by_sid.get(&msg.sid) {
                let _ = waiter.send(msg);
                return;
            }
        }
        let ours = msg
            .subject
            .strip_prefix(self.shared.inbox.as_str())
            .is_some_and(|rest| rest.starts_with('.'));
        if ours || unlisted(&msg.subject) {
            return;
        }
        let Some(subject) = lock(&self.shared.subscriptions)
            .iter()
            .find(|s| s.sid == msg.sid)
            .map(|s| s.subject.clone())
        else {
            return;
        };
        lock(&self.shared.buffer).push(msg, subject, Timestamp::now());
        self.shared.changed();
    }

    fn keep_alive(&mut self) -> std::result::Result<(), Stop> {
        if self.shared.line.quiet() < PING_EVERY {
            return Ok(());
        }
        if lock(&self.shared.pending).pings >= PINGS_AT_MOST {
            return Err(Stop::Lost("the server stopped answering".into()));
        }
        // A write pinging now pings for this one too.
        let Ok(_pinging) = self.shared.pinging.try_lock() else {
            return Ok(());
        };
        {
            let mut pending = lock(&self.shared.pending);
            pending.pings += 1;
            pending.pongs.push_back(None);
        }
        self.send_now(proto::PING)
    }

    /// Sends `bytes` without waiting on a write under way.
    fn send_now(&self, bytes: &[u8]) -> std::result::Result<(), Stop> {
        self.shared
            .line
            .send_now(bytes)
            .map_err(|error| Stop::Lost(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jetstream_s_own_traffic_stays_out_of_the_buffer() {
        assert!(unlisted("$JS.API.STREAM.INFO.ORDERS"));
        assert!(unlisted("$JS.hub.API.CONSUMER.MSG.NEXT.ORDERS.c1"));
        assert!(unlisted("$JS.ACK.ORDERS.c1.1.2.3.4.5"));
        assert!(!unlisted("$KV.config.app"));
        assert!(!unlisted("$JS.EVENT.ADVISORY.STREAM.CREATED.ORDERS"));
        assert!(!unlisted("orders.API.x"));
    }

    #[test]
    fn errors_are_told_apart() {
        assert_eq!(
            err_kind("Permissions Violation for Publish to \"a\""),
            ErrKind::Refusal
        );
        assert_eq!(err_kind("Authorization Violation"), ErrKind::SignIn);
        assert_eq!(err_kind("Stale Connection"), ErrKind::Drop);
        assert_eq!(err_kind("Invalid Subject"), ErrKind::Refusal);
    }
}
