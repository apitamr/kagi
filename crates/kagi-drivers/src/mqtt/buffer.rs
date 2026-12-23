/*!
 * What the subscriptions brought: the last [`MESSAGE_CAP`] messages within [`BYTES_CAP`] of
 * payloads, and every topic seen, which outlives the messages dropped.
 */

use std::collections::{BTreeMap, VecDeque};

use jiff::Timestamp;

use super::packet::Incoming;

/// Most messages kept.
pub(super) const MESSAGE_CAP: usize = 10_000;
/// Most payload bytes kept between the messages; the newest is always kept.
pub(super) const BYTES_CAP: usize = 64 << 20;
/// Most topics kept: past it, a new topic's messages are kept but the topic isn't listed.
pub(super) const TOPIC_CAP: usize = 100_000;

/// A message as received.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Message {
    /// Its place in arrival order, from 1.
    pub(super) seq: u64,
    pub(super) received: Timestamp,
    pub(super) topic: String,
    /// Empty when the message was too large to keep.
    pub(super) payload: Vec<u8>,
    /// Its payload's size in bytes, kept or not.
    pub(super) size: usize,
    pub(super) qos: u8,
    /// Whether the broker sent it as its retained message (on subscribing).
    pub(super) retain: bool,
    pub(super) content_type: Option<String>,
    pub(super) user_properties: Vec<(String, String)>,
    /// The filters subscribed to that it came for.
    pub(super) matched: Vec<String>,
}

/// A topic's messages so far.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Topic {
    /// Messages received on it, dropped ones too.
    pub(super) messages: u64,
    /// When the last arrived.
    pub(super) last: Timestamp,
    /// The last one's size in bytes.
    pub(super) last_size: usize,
    /// Whether the broker holds a retained message on it, as far as seen.
    pub(super) retained: bool,
}

/// The messages and topics of one session.
#[derive(Debug, Default)]
pub(super) struct Buffer {
    messages: VecDeque<Message>,
    topics: BTreeMap<String, Topic>,
    next_seq: u64,
    bytes: usize,
    dropped: u64,
    /// Whether binary payloads naming no content type read as Protobuf (`MqttBinary`).
    pub(super) protobuf: bool,
}

impl Buffer {
    /// Keeps `incoming`, received at `now`, dropping the oldest past the cap.
    pub(super) fn push(&mut self, incoming: Incoming, now: Timestamp) {
        let size = incoming.payload.len();
        self.push_sized(incoming, size, now);
    }

    /// Keeps `incoming`, its payload `size` bytes though it may have been left out (too large).
    pub(super) fn push_sized(&mut self, incoming: Incoming, size: usize, now: Timestamp) {
        self.next_seq += 1;
        // The topic's name copied only the first time it is seen.
        if !self.topics.contains_key(&incoming.topic) && self.topics.len() < TOPIC_CAP {
            self.topics.insert(
                incoming.topic.clone(),
                Topic {
                    messages: 0,
                    last: now,
                    last_size: 0,
                    retained: false,
                },
            );
        }
        if let Some(topic) = self.topics.get_mut(&incoming.topic) {
            topic.messages += 1;
            topic.last = now;
            topic.last_size = size;
            /*
             * A live message (not sent as retained) says nothing of the
             * broker's retained one, but for an empty one that clears it; a
             * retained one with no payload clears it too.
             */
            if incoming.retain || size == 0 {
                topic.retained = incoming.retain && size > 0;
            }
        }
        self.bytes += incoming.payload.len();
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
            topic: incoming.topic,
            payload: incoming.payload,
            size,
            qos: incoming.qos,
            retain: incoming.retain,
            content_type: incoming.content_type,
            user_properties: incoming.user_properties,
            matched: incoming.matched,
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

    /// The topics seen, by name.
    pub(super) const fn topics(&self) -> &BTreeMap<String, Topic> {
        &self.topics
    }

    /// How many messages were dropped to keep the cap.
    pub(super) const fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Forgets every message and topic (`CLEAR`); numbering goes on.
    pub(super) fn clear(&mut self) {
        self.messages.clear();
        self.topics.clear();
        self.bytes = 0;
        self.dropped = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(topic: &str, payload: &[u8], retain: bool) -> Incoming {
        Incoming {
            topic: topic.into(),
            payload: payload.to_vec(),
            retain,
            ..Incoming::default()
        }
    }

    #[test]
    fn the_oldest_go_first_and_topics_keep_counting() {
        let mut buffer = Buffer::default();
        let now = Timestamp::UNIX_EPOCH;
        for _ in 0..MESSAGE_CAP + 5 {
            buffer.push(message("a/b", b"1", false), now);
        }
        assert_eq!(buffer.messages().count(), MESSAGE_CAP);
        assert_eq!(buffer.messages().next().map(|m| m.seq), Some(6));
        assert_eq!(buffer.dropped(), 5);
        assert_eq!(buffer.topics()["a/b"].messages, (MESSAGE_CAP + 5) as u64);
        buffer.clear();
        assert_eq!(buffer.messages().count(), 0);
        buffer.push(message("x", b"", false), now);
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
            buffer.push(message("img", &big, false), Timestamp::UNIX_EPOCH);
        }
        assert_eq!(buffer.messages().count(), 3);
        assert_eq!(buffer.dropped(), 2);
        let huge = vec![0; BYTES_CAP + 1];
        buffer.push(message("img", &huge, false), Timestamp::UNIX_EPOCH);
        assert_eq!(buffer.messages().count(), 1, "the newest stays");
    }

    #[test]
    fn retained_follows_what_the_broker_says() {
        let mut buffer = Buffer::default();
        let now = Timestamp::UNIX_EPOCH;
        buffer.push(message("s", b"on", true), now);
        assert!(buffer.topics()["s"].retained);
        buffer.push(message("s", b"off", false), now);
        assert!(buffer.topics()["s"].retained, "a live message keeps it");
        buffer.push(message("s", b"", false), now);
        assert!(!buffer.topics()["s"].retained, "an empty one clears it");
        buffer.push(message("t", b"", true), now);
        assert!(!buffer.topics()["t"].retained);
    }
}
