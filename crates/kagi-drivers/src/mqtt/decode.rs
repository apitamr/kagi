//! Binary payloads (CBOR, MessagePack, schemaless Protobuf) read as JSON.

use kagi_core::Value;
use serde_json::{Map, Number, Value as Json};

const DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Cbor,
    MessagePack,
    /// Without its schema: an object of field numbers.
    Protobuf,
}

/**
 * `payload` as JSON text, by its `content_type` or, naming none, as it reads.
 *
 * With `protobuf`, a binary payload naming no content type is read as
 * Protobuf (which can't be told by its bytes).
 */
pub(super) fn decoded(
    payload: &[u8],
    content_type: Option<&str>,
    is_text: bool,
    protobuf: bool,
) -> Option<String> {
    let named = content_type.and_then(|kind| {
        let kind = kind.to_ascii_lowercase();
        if kind.contains("cbor") {
            Some(Format::Cbor)
        } else if kind.contains("msgpack") || kind.contains("messagepack") {
            Some(Format::MessagePack)
        } else if kind.contains("protobuf") || kind.contains("x-proto") {
            Some(Format::Protobuf)
        } else {
            None
        }
    });
    let json = match named {
        Some(format) => whole(payload, format),
        // Text is shown as it is, and another format named is not guessed.
        None if is_text || payload.is_empty() || content_type.is_some() => None,
        None if protobuf => whole(payload, Format::Protobuf),
        None => [Format::Cbor, Format::MessagePack]
            .into_iter()
            .find_map(|format| whole(payload, format).filter(|j| j.is_object() || j.is_array())),
    }?;
    Some(json.to_string())
}

/// `payload` read as `format`, only when that takes every byte.
fn whole(payload: &[u8], format: Format) -> Option<Json> {
    let mut reader = Reader {
        bytes: payload,
        at: 0,
    };
    let value = match format {
        Format::Cbor => reader.cbor(0)?,
        Format::MessagePack => reader.msgpack(0)?,
        Format::Protobuf => protobuf(payload, 0)?,
    };
    if format == Format::Protobuf {
        return Some(value);
    }
    (reader.at == payload.len()).then_some(value)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let bytes = self.bytes.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(bytes)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(*self.take(1)?.first()?)
    }

    /// Big-endian.
    fn uint(&mut self, n: usize) -> Option<u64> {
        Some(
            self.take(n)?
                .iter()
                .fold(0u64, |value, &b| value << 8 | u64::from(b)),
        )
    }

    fn length(&mut self, n: usize) -> Option<usize> {
        usize::try_from(self.uint(n)?).ok()
    }

    fn text(&mut self, n: usize) -> Option<Json> {
        Some(Json::String(
            std::str::from_utf8(self.take(n)?).ok()?.to_owned(),
        ))
    }

    fn bytes(&mut self, n: usize) -> Option<Json> {
        Some(Json::String(hex(self.take(n)?)))
    }

    fn cbor(&mut self, depth: usize) -> Option<Json> {
        if depth > DEPTH {
            return None;
        }
        let first = self.byte()?;
        let (major, info) = (first >> 5, first & 0x1F);
        // Indefinite lengths, ended by a break (0xFF).
        if info == 31 {
            return match major {
                // Definite chunks of the same kind, joined.
                2 | 3 => {
                    let mut joined = Vec::new();
                    while self.peek()? != 0xFF {
                        let chunk = self.byte()?;
                        if chunk >> 5 != major {
                            return None;
                        }
                        let length = match chunk & 0x1F {
                            n @ 0..=23 => usize::from(n),
                            24 => self.length(1)?,
                            25 => self.length(2)?,
                            26 => self.length(4)?,
                            27 => self.length(8)?,
                            _ => return None,
                        };
                        joined.extend_from_slice(self.take(length)?);
                    }
                    self.at += 1;
                    Some(Json::String(if major == 2 {
                        hex(&joined)
                    } else {
                        String::from_utf8(joined).ok()?
                    }))
                }
                4 => {
                    let mut items = Vec::new();
                    while self.peek()? != 0xFF {
                        items.push(self.cbor(depth + 1)?);
                    }
                    self.at += 1;
                    Some(Json::Array(items))
                }
                5 => {
                    let mut map = Map::new();
                    while self.peek()? != 0xFF {
                        let key = key(self.cbor(depth + 1)?);
                        map.insert(key, self.cbor(depth + 1)?);
                    }
                    self.at += 1;
                    Some(Json::Object(map))
                }
                _ => None,
            };
        }
        if major == 7 {
            return match info {
                20 => Some(Json::Bool(false)),
                21 => Some(Json::Bool(true)),
                22 | 23 => Some(Json::Null),
                25 => Some(float(half(u16::try_from(self.uint(2)?).ok()?))),
                26 => Some(float(f64::from(f32::from_bits(
                    u32::try_from(self.uint(4)?).ok()?,
                )))),
                27 => Some(float(f64::from_bits(self.uint(8)?))),
                _ => None,
            };
        }
        let argument = match info {
            0..=23 => u64::from(info),
            24 => self.uint(1)?,
            25 => self.uint(2)?,
            26 => self.uint(4)?,
            27 => self.uint(8)?,
            _ => return None,
        };
        let length = || usize::try_from(argument).ok();
        match major {
            0 => Some(Json::Number(argument.into())),
            1 => Some(Json::Number(
                i64::try_from(argument).ok().map(|n| -1 - n)?.into(),
            )),
            2 => self.bytes(length()?),
            3 => self.text(length()?),
            4 => (0..length()?)
                .map(|_| self.cbor(depth + 1))
                .collect::<Option<Vec<_>>>()
                .map(Json::Array),
            5 => {
                let mut map = Map::new();
                for _ in 0..length()? {
                    let key = key(self.cbor(depth + 1)?);
                    map.insert(key, self.cbor(depth + 1)?);
                }
                Some(Json::Object(map))
            }
            // A tag: the value it tags.
            6 => self.cbor(depth + 1),
            _ => None,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn msgpack(&mut self, depth: usize) -> Option<Json> {
        if depth > DEPTH {
            return None;
        }
        let first = self.byte()?;
        match first {
            0x00..=0x7F => Some(Json::Number(first.into())),
            0x80..=0x8F => self.msgpack_map(usize::from(first & 0x0F), depth),
            0x90..=0x9F => self.msgpack_array(usize::from(first & 0x0F), depth),
            0xA0..=0xBF => self.text(usize::from(first & 0x1F)),
            0xC0 => Some(Json::Null),
            0xC2 => Some(Json::Bool(false)),
            0xC3 => Some(Json::Bool(true)),
            0xC4..=0xC6 => {
                let n = self.length(1 << (first - 0xC4))?;
                self.bytes(n)
            }
            // An extension: its type byte, then its data, shown as bytes.
            0xC7..=0xC9 => {
                let n = self.length(1 << (first - 0xC7))?;
                self.take(1)?;
                self.bytes(n)
            }
            0xCA => Some(float(f64::from(f32::from_bits(
                u32::try_from(self.uint(4)?).ok()?,
            )))),
            0xCB => Some(float(f64::from_bits(self.uint(8)?))),
            0xCC..=0xCF => Some(Json::Number(self.uint(1 << (first - 0xCC))?.into())),
            0xD0..=0xD3 => {
                let n = 1usize << (first - 0xD0);
                let raw = self.uint(n)?;
                // Sign-extend from `n` bytes.
                let shift = 64 - 8 * n;
                let signed = (raw.cast_signed() << shift) >> shift;
                Some(Json::Number(signed.into()))
            }
            0xD4..=0xD8 => {
                self.take(1)?;
                self.bytes(1 << (first - 0xD4))
            }
            0xD9..=0xDB => {
                let n = self.length(1 << (first - 0xD9))?;
                self.text(n)
            }
            0xDC | 0xDD => {
                let n = self.length(if first == 0xDC { 2 } else { 4 })?;
                self.msgpack_array(n, depth)
            }
            0xDE | 0xDF => {
                let n = self.length(if first == 0xDE { 2 } else { 4 })?;
                self.msgpack_map(n, depth)
            }
            0xE0..=0xFF => Some(Json::Number(i64::from(first.cast_signed()).into())),
            0xC1 => None,
        }
    }

    fn msgpack_array(&mut self, n: usize, depth: usize) -> Option<Json> {
        (0..n)
            .map(|_| self.msgpack(depth + 1))
            .collect::<Option<Vec<_>>>()
            .map(Json::Array)
    }

    fn msgpack_map(&mut self, n: usize, depth: usize) -> Option<Json> {
        let mut map = Map::new();
        for _ in 0..n {
            let key = key(self.msgpack(depth + 1)?);
            map.insert(key, self.msgpack(depth + 1)?);
        }
        Some(Json::Object(map))
    }
}

/**
 * A Protobuf message without its schema: numbers as unsigned (signs are the
 * schema's to say), a length-delimited field as a message, else text, else bytes.
 */
fn protobuf(bytes: &[u8], depth: usize) -> Option<Json> {
    if depth > DEPTH || bytes.is_empty() {
        return None;
    }
    let mut fields: Map<String, Json> = Map::new();
    let mut at = 0;
    while at < bytes.len() {
        let (key, used) = protobuf_varint(&bytes[at..])?;
        at += used;
        let (number, wire) = (key >> 3, key & 0x07);
        if number == 0 {
            return None;
        }
        let value = match wire {
            0 => {
                let (n, used) = protobuf_varint(&bytes[at..])?;
                at += used;
                Json::Number(n.into())
            }
            1 => {
                let raw = bytes.get(at..at + 8)?;
                at += 8;
                Json::Number(u64::from_le_bytes(raw.try_into().ok()?).into())
            }
            2 => {
                let (len, used) = protobuf_varint(&bytes[at..])?;
                at += used;
                let len = usize::try_from(len).ok()?;
                let inner = bytes.get(at..at.checked_add(len)?)?;
                at += len;
                protobuf(inner, depth + 1)
                    .or_else(|| {
                        std::str::from_utf8(inner)
                            .ok()
                            .filter(|text| !text.chars().any(char::is_control))
                            .map(|text| Json::String(text.to_owned()))
                    })
                    .unwrap_or_else(|| Json::String(hex(inner)))
            }
            5 => {
                let raw = bytes.get(at..at + 4)?;
                at += 4;
                Json::Number(u32::from_le_bytes(raw.try_into().ok()?).into())
            }
            // Groups (3, 4) are long gone from Protobuf; 6 and 7 never were.
            _ => return None,
        };
        let key = number.to_string();
        match fields.get_mut(&key) {
            Some(Json::Array(items)) => items.push(value),
            Some(first) => {
                let first = first.take();
                fields.insert(key, Json::Array(vec![first, value]));
            }
            None => {
                fields.insert(key, value);
            }
        }
    }
    Some(Json::Object(fields))
}

/// The varint starting `bytes`, and how many bytes it took.
fn protobuf_varint(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    for (i, &byte) in bytes.iter().take(10).enumerate() {
        value |= u64::from(byte & 0x7F) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((value, i + 1));
        }
    }
    None
}

fn key(value: Json) -> String {
    match value {
        Json::String(text) => text,
        other => other.to_string(),
    }
}

/// NaN and the infinities, which JSON can't hold, are null.
fn float(value: f64) -> Json {
    Number::from_f64(value).map_or(Json::Null, Json::Number)
}

/// An IEEE half-precision float.
fn half(bits: u16) -> f64 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from((bits >> 10) & 0x1F);
    let fraction = f64::from(bits & 0x3FF);
    sign * match exponent {
        0 => fraction * 2f64.powi(-24),
        31 if fraction == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        _ => (1.0 + fraction / 1024.0) * 2f64.powi(exponent - 15),
    }
}

fn hex(bytes: &[u8]) -> String {
    // Written as every cell's bytes are, in full.
    Value::Bytes(bytes.to_vec())
        .export_text()
        .map_or_default(std::borrow::Cow::into_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cbor_reads_maps_arrays_and_scalars() {
        // {"t": 21.5, "ok": true, "n": -2, "raw": h'01ff', "tags": [1, "a"]}
        let payload = [
            0xA5, 0x61, b't', 0xF9, 0x4D, 0x60, 0x62, b'o', b'k', 0xF5, 0x61, b'n', 0x21, 0x63,
            b'r', b'a', b'w', 0x42, 0x01, 0xFF, 0x64, b't', b'a', b'g', b's', 0x82, 0x01, 0x61,
            b'a',
        ];
        assert_eq!(
            decoded(&payload, None, false, false).as_deref(),
            Some(r#"{"t":21.5,"ok":true,"n":-2,"raw":"0x01ff","tags":[1,"a"]}"#)
        );
        assert_eq!(
            decoded(
                &[0xA1, 0x61, b'b', 0x5F, 0x41, 0x01, 0x41, 0x02, 0xFF],
                Some("application/cbor"),
                false,
                false
            )
            .as_deref(),
            Some(r#"{"b":"0x0102"}"#)
        );
        assert_eq!(
            decoded(
                &[0x7F, 0x61, b'h', 0x61, b'i', 0xFF],
                Some("application/cbor"),
                false,
                false
            )
            .as_deref(),
            Some(r#""hi""#)
        );
        assert_eq!(
            decoded(
                &[0x9F, 0xC1, 0x1A, 0, 0, 0, 1, 0xFF],
                Some("application/cbor"),
                false,
                false
            )
            .as_deref(),
            Some("[1]")
        );
    }

    #[test]
    fn messagepack_reads_its_kinds() {
        // {"t": 1.5, "id": 300, "neg": -3, "s": "hi", "x": nil}
        let mut payload = vec![0x85, 0xA1, b't', 0xCB];
        payload.extend_from_slice(&1.5f64.to_be_bytes());
        payload.extend_from_slice(&[0xA2, b'i', b'd', 0xCD, 0x01, 0x2C]);
        payload.extend_from_slice(&[0xA3, b'n', b'e', b'g', 0xFD]);
        payload.extend_from_slice(&[0xA1, b's', 0xA2, b'h', b'i', 0xA1, b'x', 0xC0]);
        assert_eq!(
            decoded(&payload, None, false, false).as_deref(),
            Some(r#"{"t":1.5,"id":300,"neg":-3,"s":"hi","x":null}"#)
        );
        assert_eq!(
            decoded(
                &[0xD1, 0xFF, 0x38],
                Some("application/x-msgpack"),
                false,
                false
            )
            .as_deref(),
            Some("-200")
        );
    }

    #[test]
    fn protobuf_reads_by_field_number_without_its_schema() {
        // 1: 150, 2: "testing", 3: {1: 7}, 4: [1, 2] (repeated), 5: fixed32 1.
        let message = [
            0x08, 0x96, 0x01, 0x12, 0x07, b't', b'e', b's', b't', b'i', b'n', b'g', 0x1A, 0x02,
            0x08, 0x07, 0x20, 0x01, 0x20, 0x02, 0x2D, 1, 0, 0, 0,
        ];
        assert_eq!(
            decoded(&message, None, false, true).as_deref(),
            Some(r#"{"1":150,"2":"testing","3":{"1":7},"4":[1,2],"5":1}"#)
        );
        assert_eq!(
            decoded(&message, Some("application/x-protobuf"), false, false).as_deref(),
            decoded(&message, None, false, true).as_deref(),
            "its content type names it"
        );
        assert_eq!(decoded(&[0x08], None, false, true), None, "cut short");
        assert_eq!(decoded(&[0x0B, 0x01], None, false, true), None, "a group");
    }

    #[test]
    fn text_scalars_stray_bytes_and_deep_nesting_are_left_alone() {
        assert_eq!(
            decoded(b"{\"t\":1}", None, true, false),
            None,
            "text shows as text"
        );
        assert_eq!(
            decoded(&[0x01], None, false, false),
            None,
            "a lone number isn't proof"
        );
        assert_eq!(
            decoded(&[0xFF, 0xD8, 0xFF, 0xE0], None, false, false),
            None,
            "a JPEG"
        );
        assert_eq!(
            decoded(&[0x82, 0x01], None, false, false),
            None,
            "cut short"
        );
        assert_eq!(decoded(&[0x91; 200], None, false, false), None, "too deep");
        assert_eq!(
            decoded(&[0x81, 0x01], Some("application/json"), false, false),
            None
        );
    }
}
