/*!
 * Stopping a transfer that is blocked on its connection: its client opens its
 * sockets through [`Watched`], and [`watching`] closes them on Cancel or when
 * no byte has moved for [`STALL`], failing a blocked read or write at once. On
 * Windows a shutdown wakes no read already waiting, so sockets there are
 * non-blocking and look at their own flag ([`read_watched`]).
 */

use std::{
    collections::HashMap,
    io,
    net::{Shutdown, TcpStream},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use kagi_core::{Error, Result};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, Either, LazyBuffers, NextTimeout, Transport,
};

/// How long a transfer may move no byte before it is given up as stalled.
pub(super) const STALL: Duration = Duration::from_secs(120);
const LOOK_EVERY: Duration = Duration::from_millis(100);

/**
 * The sockets a client has open; each is dropped from here when its connection
 * is, so none is held open past ureq's use of it.
 */
#[derive(Debug, Default, Clone)]
pub(super) struct Sockets(Arc<Mutex<Open>>);

#[derive(Debug, Default)]
struct Open {
    next: u64,
    /// No clone when it can't be cloned: its flag alone stops it.
    streams: HashMap<u64, (Option<TcpStream>, Arc<AtomicBool>)>,
}

/// A socket kept in [`Sockets`]: its number, and the flag closing it sets.
#[derive(Debug, Clone)]
pub(super) struct Kept {
    id: u64,
    closed: Arc<AtomicBool>,
}

impl Sockets {
    fn keep(&self, stream: &TcpStream) -> Kept {
        let clone = stream.try_clone().ok();
        let closed = Arc::new(AtomicBool::new(false));
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        open.next += 1;
        let id = open.next;
        open.streams.insert(id, (clone, closed.clone()));
        Kept { id, closed }
    }

    fn forget(&self, id: u64) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .streams
            .remove(&id);
    }

    /// Shuts them all down, failing whatever is blocked in them.
    pub(super) fn close(&self) {
        let open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for (stream, closed) in open.streams.values() {
            closed.store(true, Ordering::Relaxed);
            if let Some(stream) = stream {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

/**
 * Opens TCP connections as ureq's own connector does, keeping each in
 * [`Sockets`].
 */
#[derive(Debug)]
pub(super) struct Watched(pub Sockets);

impl<In: Transport> Connector<In> for Watched {
    type Out = Either<In, Tcp>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<In>,
    ) -> std::result::Result<Option<Self::Out>, ureq::Error> {
        if chained.is_some() {
            return Ok(chained.map(Either::A));
        }
        let timeout = details.timeout.not_zero().map(|t| *t);
        let mut last = None;
        for address in &details.addrs {
            let connected = match timeout {
                Some(timeout) => TcpStream::connect_timeout(address, timeout),
                None => TcpStream::connect(address),
            };
            match connected {
                Ok(stream) => {
                    let _ = stream.set_nodelay(true);
                    prepare(&stream)?;
                    let kept = (self.0.clone(), self.0.keep(&stream));
                    let config = details.config;
                    let buffers =
                        LazyBuffers::new(config.input_buffer_size(), config.output_buffer_size());
                    return Ok(Some(Either::B(Tcp {
                        stream,
                        buffers,
                        timeouts: (None, None),
                        kept,
                    })));
                }
                Err(error) => last = Some(error),
            }
        }
        Err(last.map_or(ureq::Error::ConnectionFailed, ureq::Error::Io))
    }
}

/**
 * A TCP connection as ureq's own transport drives one (ureq 3.4 keeps its
 * `TcpTransport` to itself; check it on an upgrade).
 */
#[derive(Debug)]
pub(super) struct Tcp {
    stream: TcpStream,
    buffers: LazyBuffers,
    /// The timeouts set last, so each is set only when it changes.
    timeouts: (Option<Duration>, Option<Duration>),
    kept: (Sockets, Kept),
}

impl Drop for Tcp {
    fn drop(&mut self) {
        let (sockets, kept) = &self.kept;
        sockets.forget(kept.id);
    }
}

/// Non-blocking on Windows, for [`read_watched`] and [`write_watched`].
fn prepare(stream: &TcpStream) -> io::Result<()> {
    stream.set_nonblocking(cfg!(windows))
}

#[cfg(any(windows, test))]
fn aborted() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "the connection was closed",
    )
}

/// The shutdown of [`Sockets::close`] wakes it.
#[cfg(not(windows))]
fn read_watched(
    stream: &mut TcpStream,
    buf: &mut [u8],
    _closed: &AtomicBool,
    timeout: Option<Duration>,
    set: &mut Option<Duration>,
) -> io::Result<usize> {
    if timeout != *set {
        stream.set_read_timeout(timeout)?;
        *set = timeout;
    }
    io::Read::read(stream, buf)
}

#[cfg(not(windows))]
fn write_watched(
    stream: &mut TcpStream,
    buf: &[u8],
    _closed: &AtomicBool,
    timeout: Option<Duration>,
    set: &mut Option<Duration>,
) -> io::Result<()> {
    if timeout != *set {
        stream.set_write_timeout(timeout)?;
        *set = timeout;
    }
    io::Write::write_all(stream, buf)
}

#[cfg(windows)]
fn read_watched(
    stream: &mut TcpStream,
    buf: &mut [u8],
    closed: &AtomicBool,
    timeout: Option<Duration>,
    _set: &mut Option<Duration>,
) -> io::Result<usize> {
    poll_read(stream, buf, closed, timeout)
}

#[cfg(windows)]
fn write_watched(
    stream: &mut TcpStream,
    buf: &[u8],
    closed: &AtomicBool,
    timeout: Option<Duration>,
    _set: &mut Option<Duration>,
) -> io::Result<()> {
    poll_write(stream, buf, closed, timeout)
}

/**
 * Reads from the non-blocking `stream` as a blocking read with `timeout`
 * would, until `closed` is set. Windows' way, tested everywhere.
 */
#[cfg(any(windows, test))]
fn poll_read(
    stream: &mut TcpStream,
    buf: &mut [u8],
    closed: &AtomicBool,
    timeout: Option<Duration>,
) -> io::Result<usize> {
    let mut waiting = Waiting::new(timeout);
    loop {
        // Closed is closed, whatever is waiting to be read.
        if closed.load(Ordering::Relaxed) {
            return Err(aborted());
        }
        match io::Read::read(stream, buf) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => waiting.wait(closed)?,
            done => return done,
        }
    }
}

#[cfg(any(windows, test))]
fn poll_write(
    stream: &mut TcpStream,
    mut buf: &[u8],
    closed: &AtomicBool,
    timeout: Option<Duration>,
) -> io::Result<()> {
    let mut waiting = Waiting::new(timeout);
    while !buf.is_empty() {
        // Closed is closed, however much the socket would still take.
        if closed.load(Ordering::Relaxed) {
            return Err(aborted());
        }
        match io::Write::write(stream, buf) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(sent) => {
                buf = buf.get(sent..).unwrap_or_default();
                waiting = Waiting::new(timeout);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => waiting.wait(closed)?,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(any(windows, test))]
const WAIT_AT_MOST: Duration = Duration::from_millis(16);

#[cfg(any(windows, test))]
struct Waiting {
    deadline: Option<Instant>,
    next: Duration,
}

#[cfg(any(windows, test))]
impl Waiting {
    fn new(timeout: Option<Duration>) -> Self {
        Self {
            // One too far off to reckon is none.
            deadline: timeout.and_then(|timeout| Instant::now().checked_add(timeout)),
            next: Duration::from_micros(500),
        }
    }

    fn wait(&mut self, closed: &AtomicBool) -> io::Result<()> {
        if closed.load(Ordering::Relaxed) {
            return Err(aborted());
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(self.next);
        self.next = (self.next * 2).min(WAIT_AT_MOST);
        Ok(())
    }
}

/// A timed out read or write as ureq names it (macOS says it would block).
fn timed_out(error: std::io::Error, timeout: NextTimeout) -> ureq::Error {
    match error.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
            ureq::Error::Timeout(timeout.reason)
        }
        _ => ureq::Error::Io(error),
    }
}

impl Transport for Tcp {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(
        &mut self,
        amount: usize,
        timeout: NextTimeout,
    ) -> std::result::Result<(), ureq::Error> {
        let wanted = timeout.not_zero().map(|t| *t);
        let closed = &self.kept.1.closed;
        let output = self.buffers.output().get(..amount).unwrap_or_default();
        write_watched(
            &mut self.stream,
            output,
            closed,
            wanted,
            &mut self.timeouts.1,
        )
        .map_err(|e| timed_out(e, timeout))
    }

    fn await_input(&mut self, timeout: NextTimeout) -> std::result::Result<bool, ureq::Error> {
        let wanted = timeout.not_zero().map(|t| *t);
        let closed = &self.kept.1.closed;
        let input = self.buffers.input_append_buf();
        let read = read_watched(
            &mut self.stream,
            input,
            closed,
            wanted,
            &mut self.timeouts.0,
        )
        .map_err(|e| timed_out(e, timeout))?;
        self.buffers.input_appended(read);
        Ok(read > 0)
    }

    fn is_open(&mut self) -> bool {
        /*
         * Whether a reused connection is still up: a read that would block
         * means nothing waits and nothing closed it. (Non-blocking already
         * on Windows.)
         */
        if !cfg!(windows) && self.stream.set_nonblocking(true).is_err() {
            return false;
        }
        let mut byte = [0];
        let open = matches!(
            std::io::Read::read(&mut self.stream, &mut byte),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
        );
        let ready = cfg!(windows) || self.stream.set_nonblocking(false).is_ok();
        ready && open && !self.kept.1.closed.load(Ordering::Relaxed)
    }
}

/// When something on its way last moved, for a stall to be told.
#[derive(Debug)]
pub(super) struct Moved {
    started: Instant,
    /**
     * Milliseconds since `started` it last moved; [`Moved::IDLE`] while
     * nothing is on its way.
     */
    last: AtomicU64,
}

impl Moved {
    const IDLE: u64 = u64::MAX;

    /// On its way, as of now.
    pub fn now() -> Self {
        Self {
            started: Instant::now(),
            last: AtomicU64::new(0),
        }
    }

    /// Nothing on its way yet.
    pub fn idle() -> Self {
        Self {
            started: Instant::now(),
            last: AtomicU64::new(Self::IDLE),
        }
    }

    fn elapsed(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(Self::IDLE - 1)
    }

    /// Something moved just now (or set off).
    pub fn touch(&self) {
        self.last.store(self.elapsed(), Ordering::Relaxed);
    }

    /// Nothing on its way any more.
    pub fn rest(&self) {
        self.last.store(Self::IDLE, Ordering::Relaxed);
    }

    /// Whether something is on its way.
    pub fn busy(&self) -> bool {
        self.last.load(Ordering::Relaxed) != Self::IDLE
    }

    /**
     * Whether what is on its way has moved nothing for `limit`: then it
     * rests, so it is told once, unless it moved or rested meanwhile.
     */
    pub fn stalled_for(&self, limit: Duration) -> bool {
        let last = self.last.load(Ordering::Relaxed);
        let limit = u64::try_from(limit.as_millis()).unwrap_or(Self::IDLE);
        last != Self::IDLE
            && self.elapsed().saturating_sub(last) >= limit
            && self
                .last
                .compare_exchange(last, Self::IDLE, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
    }
}

/**
 * Runs `transfer` while watching it: Cancel closes `sockets` and any it opens
 * after; a stall of [`STALL`] closes them once, for the request to go again.
 *
 * # Errors
 * [`Error::Cancelled`] when stopped; [`Error::Connection`] when it stalled;
 * else `transfer`'s own.
 */
pub(super) fn watching<T>(
    sockets: &Sockets,
    cancel: &AtomicBool,
    moved: &Moved,
    transfer: impl FnOnce() -> Result<T>,
) -> Result<T> {
    watching_for(sockets, cancel, moved, STALL, transfer)
}

fn watching_for<T>(
    sockets: &Sockets,
    cancel: &AtomicBool,
    moved: &Moved,
    stall: Duration,
    transfer: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let done = AtomicBool::new(false);
    let stalled = AtomicBool::new(false);
    let outcome = thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                /*
                 * A stall closes what is open once: the request goes again
                 * (touching `moved`) or fails. Cancel closes whatever opens
                 * until it gives up.
                 */
                if moved.stalled_for(stall) {
                    stalled.store(true, Ordering::Relaxed);
                    sockets.close();
                } else if moved.busy() {
                    /*
                     * Going again, or on: a stall got over isn't the
                     * reason for a failure that follows.
                     */
                    stalled.store(false, Ordering::Relaxed);
                }
                if cancel.load(Ordering::Relaxed) {
                    sockets.close();
                }
                // Woken early when the transfer ends.
                thread::park_timeout(LOOK_EVERY);
            }
        });
        // Done however it ends, a panic too, so the watcher never outlives it.
        let _ended = Ended(&done, watcher.thread());
        transfer()
    });
    outcome.map_err(|error| {
        if cancel.load(Ordering::Relaxed) {
            Error::Cancelled
        } else if stalled.load(Ordering::Relaxed) {
            Error::Connection(format!(
                "Nothing moved for {} seconds: the connection stalled ({error})",
                stall.as_secs()
            ))
        } else {
            error
        }
    })
}

struct Ended<'a>(&'a AtomicBool, &'a thread::Thread);

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        self.1.unpark();
    }
}

#[cfg(test)]
mod tests {
    use std::{io::Read as _, net::TcpListener};

    use super::*;

    fn silent() -> (Sockets, (TcpStream, Kept), TcpListener) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let sockets = Sockets::default();
        let stream = connected(&sockets, &listener);
        (sockets, stream, listener)
    }

    fn connected(sockets: &Sockets, listener: &TcpListener) -> (TcpStream, Kept) {
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        prepare(&stream).unwrap();
        let kept = sockets.keep(&stream);
        (stream, kept)
    }

    fn blocked_read((mut stream, kept): (TcpStream, Kept)) -> Result<()> {
        let mut byte = [0];
        match read_watched(&mut stream, &mut byte, &kept.closed, None, &mut None) {
            Ok(0) => Err(Error::Query("the far end hung up".into())),
            Ok(_) => Err(Error::Query("the far end answered".into())),
            Err(error) => Err(Error::Connection(error.to_string())),
        }
    }

    #[test]
    fn cancel_unblocks_a_read_the_network_would_hold() {
        let (sockets, stream, _far) = silent();
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let outcome = thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(200));
                cancel.store(true, Ordering::Relaxed);
            });
            watching(&sockets, &cancel, &Moved::now(), || blocked_read(stream))
        });
        assert!(matches!(outcome, Err(Error::Cancelled)), "{outcome:?}");
        assert!(started.elapsed() < Duration::from_secs(5), "at once");
    }

    #[test]
    fn a_stall_is_given_up_and_says_so() {
        let (sockets, stream, _far) = silent();
        let outcome = watching_for(
            &sockets,
            &AtomicBool::new(false),
            &Moved::now(),
            Duration::from_millis(300),
            || blocked_read(stream),
        );
        assert!(
            matches!(&outcome, Err(Error::Connection(m)) if m.contains("stalled")),
            "{outcome:?}"
        );
    }

    #[test]
    fn a_transfer_that_moves_is_left_alone() {
        let moved = Moved::now();
        let outcome = watching_for(
            &Sockets::default(),
            &AtomicBool::new(false),
            &moved,
            Duration::from_millis(300),
            || {
                for _ in 1..=8 {
                    thread::sleep(Duration::from_millis(100));
                    moved.touch();
                }
                Ok(8)
            },
        );
        assert_eq!(outcome.unwrap(), 8);
    }

    fn open((stream, kept): &(TcpStream, Kept)) -> bool {
        stream.set_nonblocking(true).unwrap();
        let mut byte = [0];
        let open = matches!(
            (&*stream).read(&mut byte),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
        );
        prepare(stream).unwrap();
        open && !kept.closed.load(Ordering::Relaxed)
    }

    #[test]
    fn a_stall_closes_once_and_watches_again_when_it_goes_again() {
        let (sockets, stream, _far) = silent();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let moved = Moved::now();
        let outcome = watching_for(
            &sockets,
            &AtomicBool::new(false),
            &moved,
            Duration::from_millis(200),
            || {
                assert!(blocked_read(stream).is_err(), "closed for the stall");
                // A connection opened since, not gone again yet: left alone.
                let next = connected(&sockets, &listener);
                thread::sleep(Duration::from_millis(600));
                assert!(open(&next), "closed once, not at every look");
                // Gone again and stalled again: closed again.
                moved.touch();
                assert!(blocked_read(next).is_err(), "watched again");
                Ok(())
            },
        );
        assert!(outcome.is_ok(), "{outcome:?}");
    }

    #[test]
    fn a_resting_clock_never_stalls() {
        let moved = Moved::now();
        moved.rest();
        thread::sleep(Duration::from_millis(30));
        assert!(
            !moved.stalled_for(Duration::from_millis(10)),
            "waiting on the user"
        );
        moved.touch();
        thread::sleep(Duration::from_millis(30));
        assert!(
            moved.stalled_for(Duration::from_millis(10)),
            "on its way again"
        );
        assert!(!moved.stalled_for(Duration::from_millis(10)), "told once");
    }

    #[test]
    fn a_non_blocking_wait_ends_when_closed_or_past_its_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        stream.set_nonblocking(true).unwrap();
        let (mut far, _) = listener.accept().unwrap();
        let closed = AtomicBool::new(false);
        let mut buf = [0; 4];

        io::Write::write_all(&mut far, b"hi").unwrap();
        assert_eq!(poll_read(&mut stream, &mut buf, &closed, None).unwrap(), 2);

        let started = Instant::now();
        let late = poll_read(
            &mut stream,
            &mut buf,
            &closed,
            Some(Duration::from_millis(100)),
        );
        assert_eq!(late.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(2));

        let started = Instant::now();
        let stopped = thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(100));
                closed.store(true, Ordering::Relaxed);
            });
            poll_read(&mut stream, &mut buf, &closed, None)
        });
        assert_eq!(
            stopped.unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
        assert!(started.elapsed() < Duration::from_secs(2));

        closed.store(false, Ordering::Relaxed);
        poll_write(&mut stream, b"ok", &closed, None).unwrap();
        let mut got = [0; 2];
        io::Read::read_exact(&mut far, &mut got).unwrap();
        assert_eq!(&got, b"ok");
        closed.store(true, Ordering::Relaxed);
        let refused = poll_write(&mut stream, b"more", &closed, None);
        assert_eq!(
            refused.unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
        io::Write::write_all(&mut far, b"late").unwrap();
        let unread = poll_read(&mut stream, &mut buf, &closed, None);
        assert_eq!(unread.unwrap_err().kind(), io::ErrorKind::ConnectionAborted);
    }
}
