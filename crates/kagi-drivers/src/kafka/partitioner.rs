/*!
 * Which partition a message goes to, as Kafka's own clients pick it: a keyed one by its key's
 * murmur2 hash, one without a key to the next in turn.
 */

/// The partition of `count` a message with `key` goes to, the `turn`th sent without one.
pub(super) fn pick(count: usize, key: Option<&[u8]>, turn: u32) -> i32 {
    let count = u32::try_from(count.max(1)).unwrap_or(u32::MAX);
    let at = match key {
        Some(key) => (murmur2(key) & 0x7fff_ffff) % count,
        None => turn % count,
    };
    i32::try_from(at).unwrap_or(0)
}

/// Kafka's murmur2 hash of a key, as its clients pick a key's partition.
fn murmur2(data: &[u8]) -> u32 {
    const SEED: u32 = 0x9747_b28c;
    const M: u32 = 0x5bd1_e995;
    const R: u32 = 24;
    let length = u32::try_from(data.len()).unwrap_or(u32::MAX);
    let mut h = SEED ^ length;
    let (chunks, rest) = data.as_chunks::<4>();
    for &chunk in chunks {
        let mut k = u32::from_le_bytes(chunk);
        k = k.wrapping_mul(M);
        k ^= k >> R;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M);
        h ^= k;
    }
    if rest.len() >= 3 {
        h ^= u32::from(rest[2]) << 16;
    }
    if rest.len() >= 2 {
        h ^= u32::from(rest[1]) << 8;
    }
    if let Some(&first) = rest.first() {
        h ^= u32::from(first);
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_always_lands_on_one_partition() {
        assert_eq!(pick(3, Some(b"ord_9"), 0), pick(3, Some(b"ord_9"), 7));
        assert_eq!([0, 1, 2, 0], [0, 1, 2, 3].map(|turn| pick(3, None, turn)));
        assert_eq!(pick(0, None, 5), 0, "a topic said to have none");
    }

    #[test]
    fn murmur2_matches_kafkas() {
        // Values Kafka's own Utils.murmur2 gives.
        assert_eq!(murmur2(b"21").cast_signed(), -973_932_308);
        assert_eq!(murmur2(b"foobar").cast_signed(), -790_332_482);
        assert_eq!(
            murmur2(b"a-little-bit-long-string").cast_signed(),
            -985_981_536
        );
        assert_eq!(
            murmur2(b"a-little-bit-longer-string").cast_signed(),
            -1_486_304_829
        );
        assert_eq!(
            murmur2(b"lkjh234lh9fiuh90y23oiuhsafujhadof229phr9h19h89h8").cast_signed(),
            -58_897_971
        );
        assert_eq!(murmur2(b"abc").cast_signed(), 479_470_107);
    }
}
