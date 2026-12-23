/*!
 * New MongoDB `ObjectId`s, as its drivers make them: seconds, five per-process bytes, a counter.
 * A new document gets its `_id` before saving, so typing kept after a failed save still names it.
 */

use std::fmt::Write as _;
use std::hash::{BuildHasher, RandomState};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// A new `ObjectId` as relaxed Extended JSON: `{"$oid": "…"}`.
#[must_use]
pub fn new_object_id() -> String {
    static SEED: OnceLock<u64> = OnceLock::new();
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let seed = *SEED.get_or_init(|| RandomState::new().hash_one(0u8));
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let mut random = [0; 5];
    random.copy_from_slice(&seed.to_be_bytes()[3..]);
    // The counter starts at a random point, as the drivers' does.
    let count = COUNTER
        .fetch_add(1, Ordering::Relaxed)
        .wrapping_add(u32::try_from(seed >> 40).unwrap_or_default());
    object_id(u32::try_from(seconds).unwrap_or(u32::MAX), random, count)
}

fn object_id(seconds: u32, random: [u8; 5], count: u32) -> String {
    let mut bytes = Vec::with_capacity(12);
    bytes.extend(seconds.to_be_bytes());
    bytes.extend(random);
    bytes.extend(&count.to_be_bytes()[1..]);
    let hex = bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    format!(r#"{{"$oid": "{hex}"}}"#)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_object_id_is_time_random_bytes_and_counter() {
        assert_eq!(
            object_id(0x6543_2100, [1, 2, 3, 4, 5], 0x0aab_bccd),
            r#"{"$oid": "654321000102030405abbccd"}"#
        );
    }

    #[test]
    fn each_new_one_differs() {
        let one = new_object_id();
        let two = new_object_id();
        assert_ne!(one, two);
        assert_eq!(one.len(), r#"{"$oid": ""}"#.len() + 24);
    }
}
