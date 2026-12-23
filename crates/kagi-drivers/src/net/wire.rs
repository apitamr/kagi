/*!
 * A connection's socket, plain or in TLS, split so one thread reads while any thread writes: MQTT's and NATS's links.
 *
 * A writer takes the socket's write lock, one at a time, and may wait on it while the other end is slow to read.
 * The reader never waits on a write: its own sends go out at once, or queued for the write under way to send after its own.
 * TLS's state is behind its own lock, never held across a socket write, so the reader decrypts while a writer waits.
 */

use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs as _},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, TryLockError,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use kagi_core::{Error, Result};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

/// How long to wait for the other end to answer while connecting.
pub(crate) const CONNECT_WITHIN: Duration = Duration::from_secs(10);
/// How long a read waits before the thread looks at whether it should ping or stop.
pub(crate) const READ_WAIT: Duration = Duration::from_millis(250);
/// How often a waiter looks at whether it was stopped.
pub(crate) const WAIT_STEP: Duration = Duration::from_millis(100);
/// How long a write may wait for an end that stops reading.
pub(crate) const WRITE_WITHIN: Duration = Duration::from_secs(10);
/// The first wait before connecting again, doubled each try.
pub(crate) const RETRY_FIRST: Duration = Duration::from_secs(1);
/// The longest wait between tries.
pub(crate) const RETRY_AT_MOST: Duration = Duration::from_secs(30);
const CHUNK: usize = 64 * 1024;

/// `mutex` locked, a poisoned one too.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/**
 * A TCP connection to `host:port`, or to `via` (an SSH tunnel's end).
 *
 * # Errors
 * [`Error::Connection`] naming the address.
 */
pub(crate) fn connect_tcp(host: &str, port: u16, via: Option<SocketAddr>) -> Result<TcpStream> {
    let address = format!("{host}:{port}");
    let io_error = |error: io::Error| Error::Connection(format!("{address}: {error}"));
    let targets: Vec<SocketAddr> = match via {
        Some(via) => vec![via],
        None => (host, port).to_socket_addrs().map_err(io_error)?.collect(),
    };
    // Each address a name has, in turn (`localhost` is often `::1` first), within one budget; the first error is the one said.
    let deadline = std::time::Instant::now() + CONNECT_WITHIN;
    let mut first_error = None;
    let mut tcp = None;
    for target in targets {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match TcpStream::connect_timeout(&target, left) {
            Ok(stream) => {
                tcp = Some(stream);
                break;
            }
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    let tcp = tcp.ok_or_else(|| match first_error {
        Some(error) => io_error(error),
        None => Error::Connection(format!("{address} has no address")),
    })?;
    configure(&tcp).map_err(io_error)?;
    Ok(tcp)
}

/// Nagle off, as each request waits for its answer.
fn configure(tcp: &TcpStream) -> io::Result<()> {
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(CONNECT_WITHIN))?;
    tcp.set_write_timeout(Some(WRITE_WITHIN))
}

/**
 * A connection to `host:port` through the SOCKS5 proxy at `proxy` (an SSH tunnel's `-D` end), which resolves `host`.
 *
 * # Errors
 * [`Error::Connection`] when the proxy can't be reached or can't reach `host:port`.
 */
#[cfg(feature = "kafka")]
pub(crate) fn connect_socks(proxy: SocketAddr, host: &str, port: u16) -> Result<TcpStream> {
    let address = format!("{host}:{port}");
    let failed =
        |why: String| Error::Connection(format!("{address} through the SSH tunnel: {why}"));
    let io = |error: io::Error| failed(error.to_string());
    let mut tcp = TcpStream::connect_timeout(&proxy, CONNECT_WITHIN).map_err(io)?;
    configure(&tcp).map_err(io)?;
    // Version 5, one method: none (ssh asks for no sign-in).
    tcp.write_all(&[5, 1, 0]).map_err(io)?;
    let mut chosen = [0; 2];
    tcp.read_exact(&mut chosen).map_err(io)?;
    if chosen != [5, 0] {
        return Err(failed("the proxy wants a sign-in".into()));
    }
    // CONNECT to an address as it is, else to a name the proxy resolves.
    let mut request = vec![5, 1, 0];
    match host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            request.push(1);
            request.extend_from_slice(&ip.octets());
        }
        Ok(std::net::IpAddr::V6(ip)) => {
            request.push(4);
            request.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            let name = u8::try_from(host.len())
                .map_err(|_| failed("a host name too long for SOCKS".into()))?;
            request.extend_from_slice(&[3, name]);
            request.extend_from_slice(host.as_bytes());
        }
    }
    request.extend_from_slice(&port.to_be_bytes());
    tcp.write_all(&request).map_err(io)?;
    let mut reply = [0; 4];
    tcp.read_exact(&mut reply).map_err(io)?;
    if reply[1] != 0 {
        return Err(failed(format!(
            "the proxy couldn't connect (SOCKS reply {})",
            reply[1]
        )));
    }
    // The bound address that follows, by its type, then the port.
    let bound = match reply[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut length = [0; 1];
            tcp.read_exact(&mut length).map_err(io)?;
            usize::from(length[0])
        }
        other => return Err(failed(format!("an address type {other} SOCKS hasn't"))),
    };
    let mut rest = vec![0; bound + 2];
    tcp.read_exact(&mut rest).map_err(io)?;
    Ok(tcp)
}

/// A socket as connecting uses it, before it is split: one thread reads and writes through the handshakes.
pub(crate) enum Stream {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Stream {
    /**
     * `tcp` in TLS by `config`, checking the certificate names `host`.
     *
     * # Errors
     * [`Error::Connection`] when `host` can't be checked or TLS can't start.
     */
    pub(crate) fn tls(config: &Arc<ClientConfig>, host: &str, tcp: TcpStream) -> Result<Self> {
        let name = crate::net::rustls_config::server_name(host)?;
        let tls = ClientConnection::new(config.clone(), name)
            .map_err(|error| Error::Connection(format!("TLS: {error}")))?;
        Ok(Self::Tls(Box::new(StreamOwned::new(tls, tcp))))
    }

    /**
     * Splits it into what writes and what reads, its reads waiting [`READ_WAIT`].
     *
     * # Errors
     * When the socket can't be duplicated.
     */
    pub(crate) fn split(self) -> io::Result<(Arc<Writer>, Reader)> {
        let (tcp, tls) = match self {
            Self::Plain(tcp) => (tcp, None),
            Self::Tls(tls) => {
                let StreamOwned { conn, sock } = *tls;
                (sock, Some(conn))
            }
        };
        let read = tcp.try_clone()?;
        read.set_read_timeout(Some(READ_WAIT))?;
        let writer = Arc::new(Writer {
            tcp: Mutex::new(tcp),
            tls: tls.map(Mutex::new),
            queued: Mutex::new(Vec::new()),
        });
        Ok((
            writer.clone(),
            Reader {
                tcp: read,
                writer,
                raw: vec![0; CHUNK],
            },
        ))
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(tcp) => tcp.read(buf),
            Self::Tls(tls) => tls.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(tcp) => tcp.write(buf),
            Self::Tls(tls) => tls.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(tcp) => tcp.flush(),
            Self::Tls(tls) => tls.flush(),
        }
    }
}

/// The writing side, shared with the reader (TLS's state is one).
pub(crate) struct Writer {
    /// The socket's writing handle: held by one write at a time.
    tcp: Mutex<TcpStream>,
    tls: Option<Mutex<ClientConnection>>,
    /// What the reader sent while a write held the socket, for that write to send after its own.
    queued: Mutex<Vec<u8>>,
}

impl Writer {
    /**
     * Sends `parts` one after another, whole, from whichever thread.
     *
     * # Errors
     * When the socket fails or times out.
     */
    pub(crate) fn write(&self, parts: &[&[u8]]) -> io::Result<()> {
        {
            let mut tcp = lock(&self.tcp);
            self.send(&mut tcp, &std::mem::take(&mut *lock(&self.queued)))?;
            for part in parts {
                self.send(&mut tcp, part)?;
            }
            self.send_queued(&mut tcp)?;
        }
        // Queued as the socket was let go: sent now unless another write took it, which sends it.
        self.try_send_queued()
    }

    /**
     * Sends `bytes` without waiting for a write under way: queued behind it when one holds the socket.
     *
     * # Errors
     * When the socket fails.
     */
    pub(crate) fn send_now(&self, bytes: &[u8]) -> io::Result<()> {
        lock(&self.queued).extend_from_slice(bytes);
        self.try_send_queued()
    }

    /// Sends what is queued, and TLS's own records, unless a write holds the socket (which sends them).
    fn try_send_queued(&self) -> io::Result<()> {
        let mut tcp = match self.tcp.try_lock() {
            Ok(tcp) => tcp,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return Ok(()),
        };
        self.send_queued(&mut tcp)
    }

    fn send_queued(&self, tcp: &mut TcpStream) -> io::Result<()> {
        loop {
            let queued = std::mem::take(&mut *lock(&self.queued));
            self.send(tcp, &queued)?;
            if lock(&self.queued).is_empty() {
                return Ok(());
            }
        }
    }

    /// In TLS a piece at a time, each encrypted under TLS's lock and sent after it is let go.
    fn send(&self, tcp: &mut TcpStream, bytes: &[u8]) -> io::Result<()> {
        let Some(tls) = &self.tls else {
            return tcp.write_all(bytes);
        };
        let mut rest = bytes;
        let mut sealed = Vec::new();
        loop {
            sealed.clear();
            {
                let mut conn = lock(tls);
                let piece = &rest[..rest.len().min(CHUNK)];
                let took = if piece.is_empty() {
                    0
                } else {
                    conn.writer().write(piece)?
                };
                rest = &rest[took..];
                while conn.wants_write() {
                    conn.write_tls(&mut sealed)?;
                }
                if took == 0 && sealed.is_empty() && !rest.is_empty() {
                    return Err(io::ErrorKind::WriteZero.into());
                }
            }
            tcp.write_all(&sealed)?;
            if rest.is_empty() {
                return Ok(());
            }
        }
    }

    /// Ends the connection, so a read waiting on it returns.
    pub(crate) fn shut(&self) {
        let _ = lock(&self.tcp).shutdown(Shutdown::Both);
    }
}

/// What a read gave.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Got {
    /// This many bytes, added to the input.
    Bytes(usize),
    /// Nothing within the read's wait, or only TLS's own records.
    Nothing,
    /// The other end closed the connection.
    Closed,
}

/// The reading side, owned by one thread.
pub(crate) struct Reader {
    tcp: TcpStream,
    writer: Arc<Writer>,
    raw: Vec<u8>,
}

impl Reader {
    /**
     * Reads what arrives within the wait onto `input`, decrypted; what came before a close is given first.
     *
     * # Errors
     * When the socket fails, or what arrived isn't sound TLS.
     */
    pub(crate) fn read(&mut self, input: &mut Vec<u8>) -> io::Result<Got> {
        let n = match self.tcp.read(&mut self.raw) {
            Ok(0) => return Ok(Got::Closed),
            Ok(n) => n,
            Err(error) if timed_out(&error) => return Ok(Got::Nothing),
            Err(error) => return Err(error),
        };
        let Some(tls) = &self.writer.tls else {
            input.extend_from_slice(&self.raw[..n]);
            return Ok(Got::Bytes(n));
        };
        let before = input.len();
        let mut closed = false;
        let pending = {
            let mut conn = lock(tls);
            // Decrypted as it goes in: TLS holds so much plaintext at a time.
            let mut arrived = &self.raw[..n];
            while !arrived.is_empty() && !closed {
                conn.read_tls(&mut arrived)?;
                conn.process_new_packets()
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                let had = input.len();
                match conn.reader().read_to_end(input) {
                    Ok(0) if input.len() == had => closed = true,
                    Ok(_) => {}
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(error) => return Err(error),
                }
            }
            conn.wants_write()
        };
        if pending {
            self.writer.try_send_queued()?;
        }
        Ok(match input.len() - before {
            0 if closed => Got::Closed,
            0 => Got::Nothing,
            read => Got::Bytes(read),
        })
    }
}

/// What a link writes through, shared by its threads; its locks are never held across a write.
pub(crate) struct Line {
    writer: Mutex<Option<Arc<Writer>>>,
    last_sent: Mutex<Instant>,
}

impl Line {
    /// A line writing through `writer`.
    pub(crate) fn new(writer: Arc<Writer>) -> Self {
        Self {
            writer: Mutex::new(Some(writer)),
            last_sent: Mutex::new(Instant::now()),
        }
    }

    fn writer(&self) -> io::Result<Arc<Writer>> {
        lock(&self.writer)
            .clone()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "reconnecting"))
    }

    /**
     * Writes `parts` in turn; a failed write shuts the connection, so a frame half sent never has another after it.
     *
     * # Errors
     * When there's no connection, or the write fails.
     */
    pub(crate) fn write(&self, parts: &[&[u8]]) -> io::Result<()> {
        let writer = self.writer()?;
        if let Err(error) = writer.write(parts) {
            self.shut();
            return Err(error);
        }
        *lock(&self.last_sent) = Instant::now();
        Ok(())
    }

    /**
     * Sends `bytes` without waiting on a write under way: the reader's.
     *
     * # Errors
     * When there's no connection, or the socket fails.
     */
    pub(crate) fn send_now(&self, bytes: &[u8]) -> io::Result<()> {
        let writer = self.writer()?;
        if let Err(error) = writer.send_now(bytes) {
            self.shut();
            return Err(error);
        }
        *lock(&self.last_sent) = Instant::now();
        Ok(())
    }

    /// How long since it last sent.
    pub(crate) fn quiet(&self) -> Duration {
        lock(&self.last_sent).elapsed()
    }

    /// Writes through `writer` from now: a connection made again.
    pub(crate) fn connect(&self, writer: Arc<Writer>) {
        *lock(&self.writer) = Some(writer);
        *lock(&self.last_sent) = Instant::now();
    }

    /// Ends the connection; writes are refused until [`Self::connect`].
    pub(crate) fn shut(&self) {
        if let Some(writer) = lock(&self.writer).take() {
            writer.shut();
        }
    }
}

/// Whether a link's connection is up.
#[derive(Debug, Clone)]
pub(crate) enum State {
    Up,
    /// Dropped for this reason; connecting again.
    Reconnecting(String),
    /// Dropped for good, for this reason: the other end refused us, or its SSH tunnel went too.
    Gone(String),
}

impl State {
    /**
     * [`Error::Query`] while the connection is made again (by `reconnecting`), [`Error::Lost`] once gone for good.
     *
     * # Errors
     * As said.
     */
    pub(crate) fn check(&self, reconnecting: fn(&str) -> Error) -> Result<()> {
        match self {
            Self::Up => Ok(()),
            Self::Reconnecting(why) => Err(reconnecting(why)),
            Self::Gone(why) => Err(Error::lost(why)),
        }
    }

    /**
     * [`Error::Lost`] once gone for good; while it is made again, what arrived still reads.
     *
     * # Errors
     * As said.
     */
    pub(crate) fn alive(&self) -> Result<()> {
        match self {
            Self::Gone(why) => Err(Error::lost(why)),
            Self::Up | Self::Reconnecting(_) => Ok(()),
        }
    }
}

/// Waits `wait`: `false` once `closed` is set.
pub(crate) fn idle(closed: &AtomicBool, wait: Duration) -> bool {
    let until = Instant::now() + wait;
    while Instant::now() < until {
        if closed.load(Ordering::SeqCst) {
            return false;
        }
        std::thread::sleep(WAIT_STEP);
    }
    !closed.load(Ordering::SeqCst)
}

/**
 * What `received` brings within `within`; on none, `check` says whether the connection is down, else `gone` or `silent`.
 *
 * # Errors
 * As said, or [`Error::Cancelled`].
 */
pub(crate) fn wait<T>(
    received: &Receiver<T>,
    within: Duration,
    cancelled: &dyn Fn() -> bool,
    check: &dyn Fn() -> Result<()>,
    gone: &dyn Fn() -> Error,
    silent: &dyn Fn() -> Error,
) -> Result<T> {
    let deadline = Instant::now() + within;
    loop {
        match received.recv_timeout(WAIT_STEP.min(within)) {
            Ok(value) => return Ok(value),
            Err(RecvTimeoutError::Disconnected) => {
                check()?;
                return Err(gone());
            }
            Err(RecvTimeoutError::Timeout) if cancelled() => return Err(Error::Cancelled),
            Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                check()?;
                return Err(silent());
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// Whether a read gave up for its timeout (each platform says so its way).
pub(crate) fn timed_out(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    #[cfg(feature = "kafka")]
    #[test]
    fn socks_names_the_host_to_the_proxy_and_hands_back_the_line() {
        let proxy = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = proxy.local_addr().unwrap();
        let fake = std::thread::spawn(move || {
            let (mut peer, _) = proxy.accept().unwrap();
            let mut greeting = [0; 3];
            peer.read_exact(&mut greeting).unwrap();
            assert_eq!(greeting, [5, 1, 0]);
            peer.write_all(&[5, 0]).unwrap();
            let mut head = [0; 5];
            peer.read_exact(&mut head).unwrap();
            assert_eq!(head, [5, 1, 0, 3, 8], "CONNECT to a name of 8 bytes");
            let mut rest = [0; 10];
            peer.read_exact(&mut rest).unwrap();
            assert_eq!(&rest[..8], b"broker-2");
            assert_eq!(u16::from_be_bytes([rest[8], rest[9]]), 9092);
            peer.write_all(&[5, 0, 0, 1, 10, 0, 0, 2, 0x23, 0x84])
                .unwrap();
            peer.write_all(b"through").unwrap();
        });
        let mut line = connect_socks(address, "broker-2", 9092).unwrap();
        let mut got = [0; 7];
        line.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"through");
        fake.join().unwrap();
    }

    #[cfg(feature = "kafka")]
    #[test]
    fn an_ipv6_broker_goes_to_the_proxy_as_an_address() {
        let proxy = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = proxy.local_addr().unwrap();
        let fake = std::thread::spawn(move || {
            let (mut peer, _) = proxy.accept().unwrap();
            let mut greeting = [0; 3];
            peer.read_exact(&mut greeting).unwrap();
            peer.write_all(&[5, 0]).unwrap();
            let mut request = [0; 4 + 16 + 2];
            peer.read_exact(&mut request).unwrap();
            assert_eq!(request[3], 4, "an IPv6 address");
            assert_eq!(request[19], 5, "::5's last byte");
            peer.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
        });
        connect_socks(address, "[2001:db8::5]", 9092).unwrap();
        fake.join().unwrap();
    }

    #[cfg(feature = "kafka")]
    #[test]
    fn a_proxy_that_cant_reach_the_host_says_so() {
        let proxy = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = proxy.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut peer, _) = proxy.accept().unwrap();
            let mut skip = [0; 3 + 5 + 4 + 2];
            peer.read_exact(&mut skip[..3]).unwrap();
            peer.write_all(&[5, 0]).unwrap();
            peer.read_exact(&mut skip[3..]).unwrap();
            peer.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
        });
        assert!(matches!(
            connect_socks(address, "gone", 9092),
            Err(Error::Connection(m)) if m.contains("couldn't connect")
        ));
    }

    #[test]
    fn a_plain_socket_reads_on_one_side_while_another_writes() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let echo = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let mut got = [0; 10];
            peer.read_exact(&mut got).unwrap();
            peer.write_all(&got).unwrap();
        });
        let (writer, mut reader) = Stream::Plain(TcpStream::connect(address).unwrap())
            .split()
            .unwrap();
        let mut input = Vec::new();
        let line = Line::new(writer);
        line.write(&[b"hel", b"lo"]).unwrap();
        line.send_now(b"world").unwrap();
        echo.join().unwrap();
        while input.len() < 10 {
            reader.read(&mut input).unwrap();
        }
        assert_eq!(input, b"helloworld");
        assert_eq!(reader.read(&mut input).unwrap(), Got::Closed);
    }

    #[test]
    fn the_reader_never_waits_on_a_write_stuck_on_the_other_end() {
        const FLOOD: usize = 4 << 20;
        const SENT: usize = 8 << 20;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        // It sends all it has before reading any: both ends' buffers fill.
        let peer = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            peer.write_all(&vec![7; FLOOD]).unwrap();
            let mut got = Vec::new();
            peer.read_to_end(&mut got).unwrap();
            got.len()
        });
        let (writer, mut reader) = Stream::Plain(TcpStream::connect(address).unwrap())
            .split()
            .unwrap();
        let line = Arc::new(Line::new(writer));
        let sending = {
            let line = line.clone();
            std::thread::spawn(move || line.write(&[&vec![1; SENT]]))
        };
        let mut input = Vec::new();
        let started = Instant::now();
        while input.len() < FLOOD {
            assert!(started.elapsed() < Duration::from_secs(5), "stuck");
            reader.read(&mut input).unwrap();
            // What the reader sends of its own never waits on that write.
            line.send_now(b"!").unwrap();
        }
        sending.join().unwrap().unwrap();
        line.shut();
        assert!(peer.join().unwrap() >= SENT, "the write went through whole");
    }

    #[test]
    fn a_shut_line_refuses_writes() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let (writer, _reader) = Stream::Plain(TcpStream::connect(address).unwrap())
            .split()
            .unwrap();
        let line = Line::new(writer);
        line.shut();
        assert!(line.write(&[b"x"]).is_err(), "no connection, no write");
        assert!(line.send_now(b"x").is_err());
    }

    #[test]
    fn states_say_what_a_command_gets() {
        let reconnecting = |why: &str| Error::Query(format!("again: {why}"));
        assert!(State::Up.check(reconnecting).is_ok());
        assert_eq!(
            State::Reconnecting("x".into()).check(reconnecting),
            Err(Error::Query("again: x".into()))
        );
        assert!(State::Reconnecting("x".into()).alive().is_ok());
        assert!(matches!(
            State::Gone("y".into()).alive(),
            Err(Error::Lost(_))
        ));
    }
}
