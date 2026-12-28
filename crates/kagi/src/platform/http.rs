//! The one way the app builds an HTTP client, so every request names Kagi and has timeouts.

use std::{
    fmt,
    io::{self, Write},
    sync::Arc,
    time::Duration,
};

use sha2::{Digest as _, Sha256};
use ureq::{
    Agent,
    config::Config,
    unversioned::{
        resolver::DefaultResolver,
        transport::{
            Buffers, ConnectProxyConnector, ConnectionDetails, Connector, NextTimeout,
            RustlsConnector, SocksConnector, TcpConnector, Transport, time,
        },
    },
};

/// How long a request may take, step by step.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// Reaching the server.
    pub connect: Duration,
    /// Until its answer starts.
    pub answer: Duration,
    /// For the whole body, so a stalled one ends in an error.
    pub body: Duration,
}

/// A client naming Kagi, within `timeouts`.
pub fn agent(timeouts: Timeouts) -> Agent {
    config(timeouts).into()
}

fn config(timeouts: Timeouts) -> Config {
    Agent::config_builder()
        .timeout_connect(Some(timeouts.connect))
        .timeout_recv_response(Some(timeouts.answer))
        .timeout_recv_body(Some(timeouts.body))
        .user_agent(kagi_core::USER_AGENT)
        .build()
}

/// [`agent`], whose requests end within [`LOOK_EVERY`] of `stopped` turning true, however silent the server.
pub fn stoppable_agent(
    timeouts: Timeouts,
    stopped: impl Fn() -> bool + Send + Sync + 'static,
) -> Agent {
    // ureq's own connectors, in its order, with the look between the socket and TLS.
    let connector =
        ().chain(SocksConnector::default())
            .chain(ConnectProxyConnector::default())
            .chain(TcpConnector::default())
            .chain(StopConnector(Arc::new(stopped)))
            .chain(RustlsConnector::default());
    Agent::with_parts(config(timeouts), connector, DefaultResolver::default())
}

/// How often a request waiting for its server looks whether it was stopped.
const LOOK_EVERY: Duration = Duration::from_millis(200);

type Stopped = Arc<dyn Fn() -> bool + Send + Sync>;

struct StopConnector(Stopped);

impl fmt::Debug for StopConnector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StopConnector")
    }
}

impl<In: Transport> Connector<In> for StopConnector {
    type Out = StoppableTransport<In>;

    fn connect(
        &self,
        _: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        Ok(chained.map(|inner| StoppableTransport {
            inner,
            stopped: self.0.clone(),
        }))
    }
}

struct StoppableTransport<T> {
    inner: T,
    stopped: Stopped,
}

impl<T: Transport> fmt::Debug for StoppableTransport<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(f)
    }
}

impl<T: Transport> Transport for StoppableTransport<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let mut left = match timeout.after {
            time::Duration::Exact(left) => Some(left),
            time::Duration::NotHappening => None,
        };
        loop {
            if (self.stopped)() {
                return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "stopped").into());
            }
            let wait = left.map_or(LOOK_EVERY, |left| left.min(LOOK_EVERY));
            let waited = self.inner.await_input(NextTimeout {
                after: time::Duration::Exact(wait),
                reason: timeout.reason,
            });
            match waited {
                Err(ureq::Error::Timeout(_)) if left.is_none_or(|left| left > wait) => {
                    left = left.map(|left| left.saturating_sub(wait));
                }
                waited => return waited,
            }
        }
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }

    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}

/// A writer that hashes what goes through it with SHA-256, to check a download as it is written.
pub struct Hashing<W> {
    out: W,
    hasher: Sha256,
}

impl<W: Write> Hashing<W> {
    /// Hashes what is written to `out`.
    pub fn new(out: W) -> Self {
        Self {
            out,
            hasher: Sha256::new(),
        }
    }

    /// The writer back, and whether what went through matches `sha256` (hex, either case).
    pub fn finish(self, sha256: &str) -> (W, bool) {
        let matches = format!("{:x}", self.hasher.finalize()).eq_ignore_ascii_case(sha256);
        (self.out, matches)
    }
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.out.write(bytes)?;
        self.hasher.update(bytes.get(..written).unwrap_or_default());
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_through_is_checked_against_its_checksum() {
        let mut hashing = Hashing::new(Vec::new());
        hashing.write_all(b"kagi").unwrap();
        let sum = format!("{:x}", Sha256::digest(b"kagi"));
        let (out, matches) = hashing.finish(&sum.to_uppercase());
        assert!(matches, "either case");
        assert_eq!(out, b"kagi");
        let mut other = Hashing::new(Vec::new());
        other.write_all(b"kagi!").unwrap();
        assert!(!other.finish(&sum).1);
    }
}
