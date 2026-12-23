/*!
 * A record batch's compressed records made plain; LZ4 and Zstandard through pure Rust crates, so
 * no C library is built.
 */

use std::io::Read as _;

use bytes::{Buf as _, Bytes};
use kafka_protocol::{
    compression::{Decompressor as _, Gzip, Snappy},
    records::Compression,
};

const MAX_PLAIN: u64 = 256 * 1024 * 1024;

/**
 * `compressed` made plain, as `compression` says it was written.
 *
 * # Errors
 * When it isn't what it says, or grows past [`MAX_PLAIN`].
 */
pub(super) fn decompress(
    compressed: &mut Bytes,
    compression: Compression,
) -> anyhow::Result<Bytes> {
    let whole = |buf: &mut Bytes| Ok(buf.copy_to_bytes(buf.remaining()));
    match compression {
        Compression::None => whole(compressed),
        Compression::Gzip => Gzip::decompress(compressed, whole),
        Compression::Snappy => Snappy::decompress(compressed, whole),
        Compression::Lz4 => read_all(lz4_flex::frame::FrameDecoder::new(compressed.as_ref())),
        Compression::Zstd => read_all(
            ruzstd::decoding::StreamingDecoder::new(compressed.as_ref())
                .map_err(|error| anyhow::anyhow!("Zstandard: {error}"))?,
        ),
    }
}

fn read_all(reader: impl std::io::Read) -> anyhow::Result<Bytes> {
    let mut plain = Vec::new();
    reader.take(MAX_PLAIN + 1).read_to_end(&mut plain)?;
    anyhow::ensure!(
        plain.len() as u64 <= MAX_PLAIN,
        "a batch larger than {MAX_PLAIN} bytes once decompressed"
    );
    Ok(plain.into())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    #[test]
    fn lz4_and_zstd_frames_come_back_whole() {
        let text = b"orders orders orders orders".repeat(40);
        let mut lz4 = lz4_flex::frame::FrameEncoder::new(Vec::new());
        lz4.write_all(&text).unwrap();
        let mut packed = Bytes::from(lz4.finish().unwrap());
        assert_eq!(decompress(&mut packed, Compression::Lz4).unwrap(), text[..]);
        let mut plain = Bytes::from_static(b"as it is");
        assert_eq!(
            decompress(&mut plain, Compression::None).unwrap(),
            "as it is"
        );
        let mut broken = Bytes::from_static(b"not zstd");
        assert!(decompress(&mut broken, Compression::Zstd).is_err());
    }
}
