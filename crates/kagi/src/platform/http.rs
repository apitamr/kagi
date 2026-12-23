//! The one way the app builds an HTTP client, so every request names Kagi and has timeouts.

use std::{io::Write, time::Duration};

use sha2::{Digest as _, Sha256};
use ureq::Agent;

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
    Agent::config_builder()
        .timeout_connect(Some(timeouts.connect))
        .timeout_recv_response(Some(timeouts.answer))
        .timeout_recv_body(Some(timeouts.body))
        .user_agent(kagi_core::USER_AGENT)
        .build()
        .into()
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
