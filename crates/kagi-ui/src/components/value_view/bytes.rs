/*!
 * Binary values for the value viewer: reading hex text and laying bytes
 * out as a hex dump. No GPUI.
 */

use std::fmt::Write;

/// Bytes shown on one row of the dump.
pub const ROW_BYTES: usize = 16;

/// An image format a viewer can draw, told by its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Tiff,
    Ico,
    Svg,
}

/**
 * How far into text an SVG's `<svg` tag is looked for, past an XML
 * declaration and comments.
 */
const SVG_HEAD: usize = 1024;

/// The image `bytes` are, by their signature; `None` for other bytes.
#[must_use]
pub fn image_kind(bytes: &[u8]) -> Option<ImageKind> {
    let starts = |signature: &[u8]| bytes.starts_with(signature);
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some(ImageKind::Png)
    } else if starts(&[0xff, 0xd8, 0xff]) {
        Some(ImageKind::Jpeg)
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some(ImageKind::Gif)
    } else if bytes.len() >= 12 && starts(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some(ImageKind::Webp)
    } else if bytes.len() >= 26 && starts(b"BM") {
        Some(ImageKind::Bmp)
    } else if starts(b"II*\0") || starts(b"MM\0*") {
        Some(ImageKind::Tiff)
    } else if starts(&[0, 0, 1, 0]) && bytes.len() >= 22 {
        Some(ImageKind::Ico)
    } else if is_svg(bytes) {
        Some(ImageKind::Svg)
    } else {
        None
    }
}

/**
 * Whether `bytes` are an SVG document: text whose first tag past an
 * XML declaration, a doctype or comments is `<svg`.
 */
fn is_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(SVG_HEAD)];
    let Ok(text) = std::str::from_utf8(head).or_else(|error| {
        // Cut inside a character: the whole ones before it.
        std::str::from_utf8(&head[..error.valid_up_to()])
    }) else {
        return false;
    };
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    loop {
        if rest.starts_with("<svg") {
            return true;
        }
        let skipped = ["<?", "<!--", "<!"]
            .iter()
            .find(|open| rest.starts_with(**open))
            .and_then(|open| {
                let close = if *open == "<!--" { "-->" } else { ">" };
                rest.find(close).map(|end| end + close.len())
            });
        match skipped {
            Some(end) => rest = rest[end..].trim_start(),
            None => return false,
        }
    }
}

/// `bytes` as a `\x` hex literal, what [`parse_hex`] reads back.
#[must_use]
pub fn hex_literal(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(2 + bytes.len() * 2);
    out.push_str("\\x");
    for byte in bytes {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/**
 * The bytes of a hex literal as databases write them: `\x` (PostgreSQL)
 * or `0x` (MySQL) followed by hex digit pairs. `None` otherwise.
 */
#[must_use]
pub fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text
        .strip_prefix("\\x")
        .or_else(|| text.strip_prefix("0x"))
        .or_else(|| text.strip_prefix("0X"))?;
    if digits.is_empty() || digits.len() % 2 != 0 || !digits.is_ascii() {
        return None;
    }
    digits
        .as_bytes()
        .chunks(2)
        .map(|pair| {
            let high = char::from(pair[0]).to_digit(16)?;
            let low = char::from(pair[1]).to_digit(16)?;
            u8::try_from(high * 16 + low).ok()
        })
        .collect()
}

/// Number of dump rows for `len` bytes.
#[must_use]
pub fn row_count(len: usize) -> usize {
    len.div_ceil(ROW_BYTES)
}

/// The bytes of dump row `row`.
#[must_use]
pub fn row(bytes: &[u8], row: usize) -> &[u8] {
    let start = row.saturating_mul(ROW_BYTES).min(bytes.len());
    &bytes[start..(start + ROW_BYTES).min(bytes.len())]
}

/// The offset column of dump row `row`: hex, at least eight digits.
#[must_use]
pub fn offset_text(row: usize) -> String {
    format!("{:08x}", row.saturating_mul(ROW_BYTES))
}

/**
 * The bytes as hex pairs, in two groups of eight, padded to the width of a
 * full row so the next column lines up.
 */
#[must_use]
pub fn hex_text(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(ROW_BYTES * 3 + 1);
    for ix in 0..ROW_BYTES {
        if ix == ROW_BYTES / 2 {
            out.push(' ');
        }
        match bytes.get(ix) {
            Some(byte) => {
                let _ = write!(out, "{byte:02x}");
            }
            None => out.push_str("  "),
        }
        if ix + 1 < ROW_BYTES {
            out.push(' ');
        }
    }
    out
}

/// The bytes as characters, `.` for anything not printable ASCII.
#[must_use]
pub fn ascii_text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&byte| {
            if (0x20..0x7f).contains(&byte) {
                char::from(byte)
            } else {
                '.'
            }
        })
        .collect()
}

/// A size for people: `512 B`, `1.5 KB`, `3.2 MB`.
#[must_use]
pub fn human_size(len: usize) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut size = len as f64;
    let mut unit = 0;
    while size >= 1024. && unit + 1 < UNITS.len() {
        size /= 1024.;
        unit += 1;
    }
    if unit == 0 {
        format!("{len} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_hex_literal_reads_back() {
        let bytes = vec![0, 0xab, 0xff];
        assert_eq!(hex_literal(&bytes), "\\x00abff");
        assert_eq!(parse_hex(&hex_literal(&bytes)), Some(bytes));
    }

    #[test]
    fn images_are_told_by_their_signature() {
        assert_eq!(image_kind(b"\x89PNG\r\n\x1a\n...."), Some(ImageKind::Png));
        assert_eq!(image_kind(&[0xff, 0xd8, 0xff, 0xe0]), Some(ImageKind::Jpeg));
        assert_eq!(image_kind(b"GIF89a.."), Some(ImageKind::Gif));
        assert_eq!(image_kind(b"RIFF\0\0\0\0WEBPVP8 "), Some(ImageKind::Webp));
        assert_eq!(image_kind(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(image_kind(b"\x89PN"), None, "cut short");
        assert_eq!(image_kind(b""), None);
        let bmp = [b"BM".as_slice(), &[0; 24]].concat();
        assert_eq!(image_kind(&bmp), Some(ImageKind::Bmp));
        assert_eq!(image_kind(b"BM"), None, "too short for its header");
        assert_eq!(image_kind(b"II*\0...."), Some(ImageKind::Tiff));
        assert_eq!(image_kind(b"MM\0*...."), Some(ImageKind::Tiff));
        assert_eq!(
            image_kind(&[
                0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
            ]),
            Some(ImageKind::Ico)
        );
        assert_eq!(image_kind(b"<svg xmlns='x'/>"), Some(ImageKind::Svg));
        let declared = "\u{feff}<?xml version=\"1.0\"?>\n<!-- made by hand -->\n\
                        <!DOCTYPE svg>\n<svg viewBox='0 0 1 1'/>";
        assert_eq!(image_kind(declared.as_bytes()), Some(ImageKind::Svg));
        assert_eq!(image_kind(b"<?xml version='1.0'?><html/>"), None);
        assert_eq!(image_kind(b"<!-- never closed <svg"), None);
        assert_eq!(image_kind("<svg é".as_bytes()), Some(ImageKind::Svg));
    }

    use super::*;

    #[test]
    fn database_hex_literals_are_read() {
        assert_eq!(parse_hex("\\x89504e47"), Some(vec![0x89, 0x50, 0x4e, 0x47]));
        assert_eq!(parse_hex("0xDEADbeef"), Some(vec![0xde, 0xad, 0xbe, 0xef]));
        for text in ["", "\\x", "\\x1", "\\xzz", "89504e47", "0x12g4", "\\xé1"] {
            assert_eq!(parse_hex(text), None, "{text:?}");
        }
    }

    #[test]
    fn rows_cover_the_bytes() {
        let bytes: Vec<u8> = (0..40).collect();
        assert_eq!(row_count(0), 0);
        assert_eq!(row_count(16), 1);
        assert_eq!(row_count(17), 2);
        assert_eq!(row(&bytes, 0).len(), 16);
        assert_eq!(row(&bytes, 2), &bytes[32..40]);
        assert!(row(&bytes, 3).is_empty(), "past the end");
        assert!(row(&bytes, usize::MAX).is_empty(), "no overflow");
        assert_eq!(offset_text(2), "00000020");
    }

    #[test]
    fn a_short_row_pads_to_the_width_of_a_full_one() {
        let full = hex_text(&[0xab; 16]);
        let short = hex_text(&[0xab, 0xcd]);
        assert_eq!(full.len(), short.len());
        assert!(full.starts_with("ab ab ab ab ab ab ab ab  ab"));
        assert!(short.starts_with("ab cd  "));
        assert_eq!(hex_text(&[]).trim(), "");
    }

    #[test]
    fn unprintable_bytes_are_dots() {
        assert_eq!(ascii_text(&[0x41, 0x00, 0x7f, 0x80, 0x7e]), "A...~");
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(3 * 1024 * 1024 + 200_000), "3.2 MB");
    }
}
