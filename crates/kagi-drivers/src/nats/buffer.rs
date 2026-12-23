//! What the subscriptions brought: the newest messages within the caps, and every subject seen.

use std::collections::{BTreeMap, VecDeque};

use jiff::Timestamp;

use super::proto::Msg;

/// Most messages kept.
pub(super) const MESSAGE_CAP: usize = 10_000;
/// Most payload bytes kept; the newest message always stays.
pub(super) const BYTES_CAP: usize = 64 << 20;
/// Most subjects listed; a new subject's messages are still kept.
pub(super) const SUBJECT_CAP: usize = 100_000;

/// A message as received.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Message {
    /// Its place in arrival order, from 1.
    pub(super) seq: u64,
    pub(super) received: Timestamp,
    pub(super) subject: String,
    pub(super) reply: Option<String>,
    pub(super) headers: Vec<(String, String)>,
    pub(super) payload: Vec<u8>,
    /// The subscription it came for.
    pub(super) matched: String,
}

/// A subject's messages so far.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Subject {
    /// Messages received on it, dropped ones too.
    pub(super) messages: u64,
    pub(super) last: Timestamp,
    pub(super) last_size: usize,
}

/// The messages and subjects of one session.
#[derive(Debug, Default)]
pub(super) struct Buffer {
    messages: VecDeque<Message>,
    subjects: BTreeMap<String, Subject>,
    next_seq: u64,
    bytes: usize,
    dropped: u64,
}

impl Buffer {
    /// Keeps `msg`, dropping the oldest past the caps.
    pub(super) fn push(&mut self, msg: Msg, matched: String, now: Timestamp) {
        self.next_seq += 1;
        let size = msg.payload.len();
        if !self.subjects.contains_key(&msg.subject) && self.subjects.len() < SUBJECT_CAP {
            self.subjects.insert(
                msg.subject.clone(),
                Subject {
                    messages: 0,
                    last: now,
                    last_size: 0,
                },
            );
        }
        if let Some(subject) = self.subjects.get_mut(&msg.subject) {
            subject.messages += 1;
            subject.last = now;
            subject.last_size = size;
        }
        self.bytes += size;
        while self.messages.len() >= MESSAGE_CAP
            || self.bytes > BYTES_CAP && !self.messages.is_empty()
        {
            let Some(oldest) = self.messages.pop_front() else {
                break;
            };
            self.bytes -= oldest.payload.len();
            self.dropped += 1;
        }
        self.messages.push_back(Message {
            seq: self.next_seq,
            received: now,
            subject: msg.subject,
            reply: msg.reply,
            headers: msg.headers.map_or_default(|h| h.fields),
            payload: msg.payload,
            matched,
        });
    }

    /// The messages kept, oldest first.
    pub(super) fn messages(&self) -> impl DoubleEndedIterator<Item = &Message> {
        self.messages.iter()
    }

    /// How many messages are kept.
    pub(super) fn len(&self) -> usize {
        self.messages.len()
    }

    /// The subjects seen, by name.
    pub(super) const fn subjects(&self) -> &BTreeMap<String, Subject> {
        &self.subjects
    }

    /// How many messages were dropped to keep the caps.
    pub(super) const fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Forgets every message and subject (`CLEAR`); numbering goes on.
    pub(super) fn clear(&mut self) {
        self.messages.clear();
        self.subjects.clear();
        self.bytes = 0;
        self.dropped = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(subject: &str, payload: &[u8]) -> Msg {
        Msg {
            subject: subject.into(),
            payload: payload.to_vec(),
            ..Msg::default()
        }
    }

    #[test]
    fn the_oldest_go_first_and_subjects_keep_counting() {
        let mut buffer = Buffer::default();
        let now = Timestamp::UNIX_EPOCH;
        for _ in 0..MESSAGE_CAP + 5 {
            buffer.push(msg("a.b", b"1"), String::new(), now);
        }
        assert_eq!(buffer.len(), MESSAGE_CAP);
        assert_eq!(buffer.messages().next().map(|m| m.seq), Some(6));
        assert_eq!(buffer.dropped(), 5);
        assert_eq!(buffer.subjects()["a.b"].messages, (MESSAGE_CAP + 5) as u64);
        buffer.clear();
        assert_eq!(buffer.len(), 0);
        buffer.push(msg("x", b""), String::new(), now);
        assert_eq!(
            buffer.messages().next().map(|m| m.seq),
            Some(MESSAGE_CAP as u64 + 6)
        );
    }

    #[test]
    fn payload_bytes_are_capped_too() {
        let mut buffer = Buffer::default();
        let big = vec![0; BYTES_CAP / 4 + 1];
        for _ in 0..5 {
            buffer.push(msg("img", &big), String::new(), Timestamp::UNIX_EPOCH);
        }
        assert_eq!(buffer.len(), 3);
        let huge = vec![0; BYTES_CAP + 1];
        buffer.push(msg("img", &huge), String::new(), Timestamp::UNIX_EPOCH);
        assert_eq!(buffer.len(), 1, "the newest stays");
    }
}
