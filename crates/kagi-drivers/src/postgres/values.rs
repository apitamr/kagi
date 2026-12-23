/*!
 * Decoding PostgreSQL's binary wire format into [`Value`]s.
 *
 * Every cell is read as raw bytes ([`Raw`] accepts any type) and decoded here, so a
 * type nobody planned for still shows something instead of failing the whole result.
 */

use std::fmt::Write as _;

use kagi_core::Value;
use postgres::types::{FromSql, Kind, Type};

/// A cell's raw bytes, `None` for NULL. Accepts every type.
pub struct Raw<'a>(pub Option<&'a [u8]>);

impl<'a> FromSql<'a> for Raw<'a> {
    fn from_sql(_: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Self(Some(raw)))
    }

    fn from_sql_null(_: &Type) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Self(None))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

/// The value of a cell of type `ty` with wire bytes `raw` (`None` = NULL).
pub fn decode(ty: &Type, raw: Option<&[u8]>) -> Value {
    let Some(raw) = raw else {
        return Value::Null;
    };
    decode_bytes(ty, raw).unwrap_or_else(|| fallback(raw))
}

/// `None` when the bytes do not fit the type.
fn decode_bytes(ty: &Type, raw: &[u8]) -> Option<Value> {
    fn get<'a, T: FromSql<'a>>(ty: &Type, raw: &'a [u8]) -> Option<T> {
        T::from_sql(ty, raw).ok()
    }
    Some(match *ty {
        Type::BOOL => Value::Bool(get(ty, raw)?),
        Type::INT2 => Value::Int(get::<i16>(ty, raw)?.into()),
        Type::INT4 => Value::Int(get::<i32>(ty, raw)?.into()),
        Type::INT8 => Value::Int(get(ty, raw)?),
        Type::OID => Value::Int(get::<u32>(ty, raw)?.into()),
        /*
         * Through the `f32`'s own shortest text, so `1.1::real` stays 1.1
         * instead of showing the widening noise of `f64::from`.
         */
        Type::FLOAT4 => Value::Float(get::<f32>(ty, raw)?.to_string().parse().ok()?),
        Type::FLOAT8 => Value::Float(get(ty, raw)?),
        Type::NUMERIC => Value::Text(numeric(raw)?),
        Type::BYTEA => Value::Bytes(raw.to_vec()),
        Type::UUID => Value::Text(uuid(raw)?),
        Type::JSON => Value::Text(utf8(raw)?),
        // JSONB is a version byte (1) followed by the JSON text.
        Type::JSONB => Value::Text(utf8(raw.strip_prefix(&[1])?)?),
        Type::TIMESTAMP | Type::TIMESTAMPTZ if raw == i64::MAX.to_be_bytes() => {
            Value::Text("infinity".into())
        }
        Type::TIMESTAMP | Type::TIMESTAMPTZ if raw == i64::MIN.to_be_bytes() => {
            Value::Text("-infinity".into())
        }
        Type::DATE if raw == i32::MAX.to_be_bytes() => Value::Text("infinity".into()),
        Type::DATE if raw == i32::MIN.to_be_bytes() => Value::Text("-infinity".into()),
        Type::TIMESTAMP => {
            let ts: chrono::NaiveDateTime = get(ty, raw)?;
            Value::Text(ts.format("%Y-%m-%d %H:%M:%S%.f").to_string())
        }
        Type::TIMESTAMPTZ => {
            let ts: chrono::DateTime<chrono::Utc> = get(ty, raw)?;
            Value::Text(ts.format("%Y-%m-%d %H:%M:%S%.f+00").to_string())
        }
        Type::DATE => Value::Text(get::<chrono::NaiveDate>(ty, raw)?.to_string()),
        Type::POINT => {
            let (x, y) = point(raw)?;
            Value::Text(format!("({x},{y})"))
        }
        Type::TIME => Value::Text(get::<chrono::NaiveTime>(ty, raw)?.to_string()),
        // PostGIS's types, whose OIDs vary by database: EWKB on the wire.
        _ if kagi_core::is_spatial(ty.name()) => Value::Text(kagi_core::ewkt(raw)?),
        _ => match ty.kind() {
            Kind::Array(element) => Value::Text(array(element, raw)?),
            Kind::Domain(base) => return decode_bytes(base, raw),
            _ if <String as FromSql>::accepts(ty) => Value::Text(utf8(raw)?),
            _ => return None,
        },
    })
}

/**
 * Text when it reads as text (enums, `citext` and most extension types send
 * theirs), bytes otherwise.
 */
fn fallback(raw: &[u8]) -> Value {
    match std::str::from_utf8(raw) {
        Ok(text)
            if !text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r')) =>
        {
            Value::Text(text.to_owned())
        }
        _ => Value::Bytes(raw.to_vec()),
    }
}

/**
 * A `point` as `CrateDB` reads it back: the WKT its `geo_point` casts
 * from (`POINT (106.8 -6.2)`), where PostgreSQL's own text is `(x,y)`.
 */
pub fn wkt_point(raw: Option<&[u8]>) -> Value {
    let Some(raw) = raw else {
        return Value::Null;
    };
    point(raw).map_or_else(
        || fallback(raw),
        |(x, y)| Value::Text(format!("POINT ({x} {y})")),
    )
}

/// A `point`'s two coordinates, each a big-endian `float8`.
fn point(raw: &[u8]) -> Option<(f64, f64)> {
    let (x, y) = raw.split_at_checked(8)?;
    Some((
        f64::from_be_bytes(x.try_into().ok()?),
        f64::from_be_bytes(y.try_into().ok()?),
    ))
}

fn utf8(raw: &[u8]) -> Option<String> {
    std::str::from_utf8(raw).ok().map(str::to_owned)
}

/**
 * `NUMERIC` in full precision: base-10000 digit groups with a weight (the
 * power of the first group), a sign and a display scale. Unlike decimal
 * crates this never overflows.
 */
fn numeric(raw: &[u8]) -> Option<String> {
    let word = |ix: usize| -> Option<u16> {
        let bytes = raw.get(ix * 2..ix * 2 + 2)?;
        Some(u16::from_be_bytes([bytes[0], bytes[1]]))
    };
    let groups = usize::from(word(0)?);
    // The weight is a signed 16-bit field.
    let weight = i32::from(word(1)?.cast_signed());
    let sign = word(2)?;
    let scale = usize::from(word(3)?);
    match sign {
        0x0000 | 0x4000 => {}
        0xC000 => return Some("NaN".into()),
        0xD000 => return Some("Infinity".into()),
        0xF000 => return Some("-Infinity".into()),
        _ => return None,
    }
    let digits: Vec<u16> = (0..groups).map(|ix| word(4 + ix)).collect::<Option<_>>()?;
    if digits.iter().any(|d| *d > 9999) {
        return None;
    }
    let group = |power: i32| -> u16 {
        usize::try_from(weight - power)
            .ok()
            .and_then(|ix| digits.get(ix).copied())
            .unwrap_or(0)
    };

    let mut text = String::new();
    if sign == 0x4000 {
        text.push('-');
    }
    // Integer part: groups from `weight` down to 0, the first unpadded.
    if weight < 0 {
        text.push('0');
    } else {
        let _ = write!(text, "{}", group(weight));
        for power in (0..weight).rev() {
            let _ = write!(text, "{:04}", group(power));
        }
    }
    // Fraction: `scale` digits taken from the groups after the point.
    if scale > 0 {
        text.push('.');
        let mut fraction = String::with_capacity(scale + 4);
        let mut power = -1;
        while fraction.len() < scale {
            let _ = write!(fraction, "{:04}", group(power));
            power -= 1;
        }
        fraction.truncate(scale);
        text.push_str(&fraction);
    }
    Some(text)
}

fn uuid(raw: &[u8]) -> Option<String> {
    if raw.len() != 16 {
        return None;
    }
    let mut text = String::with_capacity(36);
    for (ix, byte) in raw.iter().enumerate() {
        if matches!(ix, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        let _ = write!(text, "{byte:02x}");
    }
    Some(text)
}

/// PostgreSQL's text form: `{1,2,NULL}`, nested for several dimensions.
fn array(element: &Type, raw: &[u8]) -> Option<String> {
    use postgres::fallible_iterator::FallibleIterator as _;
    use postgres_protocol::types::array_from_sql;

    let array = array_from_sql(raw).ok()?;
    let lengths: Vec<usize> = array
        .dimensions()
        .map(|d| Ok(usize::try_from(d.len).unwrap_or(0)))
        .collect()
        .ok()?;
    let items: Vec<String> = array
        .values()
        .map(|cell| Ok(element_text(element, cell)))
        .collect()
        .ok()?;
    if lengths.is_empty() {
        return Some("{}".into());
    }
    let mut items = items.into_iter();
    let mut text = String::new();
    nest(&lengths, &mut items, &mut text);
    Some(text)
}

fn nest(lengths: &[usize], items: &mut impl Iterator<Item = String>, out: &mut String) {
    out.push('{');
    let Some((&len, rest)) = lengths.split_first() else {
        out.push('}');
        return;
    };
    for ix in 0..len {
        if ix > 0 {
            out.push(',');
        }
        if rest.is_empty() {
            out.push_str(&items.next().unwrap_or_default());
        } else {
            nest(rest, items, out);
        }
    }
    out.push('}');
}

fn element_text(element: &Type, raw: Option<&[u8]>) -> String {
    let value = decode(element, raw);
    let Some(text) = value.cell_text() else {
        return "NULL".into();
    };
    let needs_quotes = text.is_empty()
        || text.eq_ignore_ascii_case("null")
        || text
            .chars()
            .any(|c| matches!(c, ',' | '{' | '}' | '"' | '\\') || c.is_whitespace());
    if needs_quotes {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        text.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use postgres_protocol::{IsNull, types as wire};

    use super::*;

    fn numeric_bytes(weight: i16, sign: u16, scale: u16, digits: &[u16]) -> Vec<u8> {
        let mut out = Vec::new();
        for word in [digits.len() as u16, weight as u16, sign, scale] {
            out.extend(word.to_be_bytes());
        }
        for digit in digits {
            out.extend(digit.to_be_bytes());
        }
        out
    }

    fn text(value: &Value) -> String {
        value.cell_text().unwrap().into_owned()
    }

    #[test]
    fn null_is_null_for_every_type() {
        assert_eq!(decode(&Type::INT4, None), Value::Null);
        assert_eq!(decode(&Type::TEXT, None), Value::Null);
    }

    #[test]
    fn scalars() {
        assert_eq!(decode(&Type::BOOL, Some(&[1])), Value::Bool(true));
        assert_eq!(
            decode(&Type::INT2, Some(&(-5i16).to_be_bytes())),
            Value::Int(-5)
        );
        assert_eq!(
            decode(&Type::INT8, Some(&(1i64 << 40).to_be_bytes())),
            Value::Int(1 << 40)
        );
        assert_eq!(
            decode(&Type::OID, Some(&u32::MAX.to_be_bytes())),
            Value::Int(u32::MAX.into())
        );
        assert_eq!(
            decode(&Type::FLOAT8, Some(&1.5f64.to_be_bytes())),
            Value::Float(1.5)
        );
        assert_eq!(
            decode(&Type::TEXT, Some(b"h\xc3\xa9")),
            Value::Text("hé".into())
        );
        assert_eq!(
            decode(&Type::BYTEA, Some(&[0, 255])),
            Value::Bytes(vec![0, 255])
        );
    }

    #[test]
    fn numeric_keeps_every_digit() {
        let cases: &[(Vec<u8>, &str)] = &[
            (numeric_bytes(0, 0, 0, &[]), "0"),
            (numeric_bytes(0, 0, 2, &[12, 3400]), "12.34"),
            (numeric_bytes(0, 0x4000, 1, &[1, 5000]), "-1.5"),
            (numeric_bytes(-1, 0, 4, &[5]), "0.0005"),
            (numeric_bytes(1, 0, 0, &[1, 0]), "10000"),
            (numeric_bytes(0, 0, 3, &[7]), "7.000"),
            // 40 digits: beyond any 128-bit decimal.
            (numeric_bytes(9, 0, 0, &[1234; 10]), &"1234".repeat(10)),
        ];
        for (bytes, expected) in cases {
            assert_eq!(text(&decode(&Type::NUMERIC, Some(bytes))), *expected);
        }
        assert_eq!(
            text(&decode(
                &Type::NUMERIC,
                Some(&numeric_bytes(0, 0xC000, 0, &[]))
            )),
            "NaN"
        );
        let bad = numeric_bytes(0, 0, 0, &[10000]);
        assert_eq!(
            decode(&Type::NUMERIC, Some(&bad)),
            Value::Bytes(bad.clone())
        );
    }

    #[test]
    fn uuid_json_and_jsonb() {
        let id: Vec<u8> = (0u8..16).collect();
        assert_eq!(
            text(&decode(&Type::UUID, Some(&id))),
            "00010203-0405-0607-0809-0a0b0c0d0e0f"
        );
        assert_eq!(
            text(&decode(&Type::JSON, Some(br#"{"a":1}"#))),
            r#"{"a":1}"#
        );
        assert_eq!(text(&decode(&Type::JSONB, Some(b"\x01[1,2]"))), "[1,2]");
    }

    #[test]
    fn dates_and_times() {
        // 2000-01-01 is day 0 and the epoch for timestamps (microseconds).
        assert_eq!(
            text(&decode(&Type::DATE, Some(&31i32.to_be_bytes()))),
            "2000-02-01"
        );
        let noon = 12 * 3_600_000_000i64;
        assert_eq!(
            text(&decode(&Type::TIMESTAMP, Some(&noon.to_be_bytes()))),
            "2000-01-01 12:00:00"
        );
        assert_eq!(
            text(&decode(
                &Type::TIMESTAMPTZ,
                Some(&(noon + 500).to_be_bytes())
            )),
            "2000-01-01 12:00:00.000500+00"
        );
    }

    #[test]
    fn real_and_infinite_values_read_like_postgres() {
        assert_eq!(
            decode(&Type::FLOAT4, Some(&1.1f32.to_be_bytes())),
            Value::Float(1.1)
        );
        assert_eq!(
            text(&decode(&Type::FLOAT8, Some(&f64::INFINITY.to_be_bytes()))),
            "Infinity"
        );
        for ty in [Type::TIMESTAMP, Type::TIMESTAMPTZ] {
            assert_eq!(
                text(&decode(&ty, Some(&i64::MAX.to_be_bytes()))),
                "infinity"
            );
            assert_eq!(
                text(&decode(&ty, Some(&i64::MIN.to_be_bytes()))),
                "-infinity"
            );
        }
        assert_eq!(
            text(&decode(&Type::DATE, Some(&i32::MAX.to_be_bytes()))),
            "infinity"
        );
        assert_eq!(
            text(&decode(&Type::DATE, Some(&i32::MIN.to_be_bytes()))),
            "-infinity"
        );
    }

    #[test]
    fn arrays_render_like_postgres() {
        let mut buf = postgres::types::private::BytesMut::new();
        let items: [Option<&str>; 4] = [Some("a"), None, Some("b c"), Some("")];
        wire::array_to_sql(
            [wire::ArrayDimension {
                len: 4,
                lower_bound: 1,
            }],
            Type::TEXT.oid(),
            items,
            |item, buf| match item {
                Some(text) => {
                    wire::text_to_sql(text, buf);
                    Ok(IsNull::No)
                }
                None => Ok(IsNull::Yes),
            },
            &mut buf,
        )
        .unwrap();
        assert_eq!(
            text(&decode(&Type::TEXT_ARRAY, Some(&buf))),
            r#"{a,NULL,"b c",""}"#
        );

        let mut buf = postgres::types::private::BytesMut::new();
        wire::array_to_sql(
            [
                wire::ArrayDimension {
                    len: 2,
                    lower_bound: 1,
                },
                wire::ArrayDimension {
                    len: 2,
                    lower_bound: 1,
                },
            ],
            Type::INT4.oid(),
            [1, 2, 3, 4],
            |n, buf| {
                wire::int4_to_sql(n, buf);
                Ok(IsNull::No)
            },
            &mut buf,
        )
        .unwrap();
        assert_eq!(
            text(&decode(&Type::INT4_ARRAY, Some(&buf))),
            "{{1,2},{3,4}}"
        );
    }

    #[test]
    fn postgis_shapes_read_as_ewkt() {
        let geometry = Type::new("geometry".into(), 18_000, Kind::Simple, "public".into());
        let geography = Type::new("geography".into(), 18_001, Kind::Simple, "public".into());
        // SELECT ST_AsEWKB('SRID=4326;POINT(1 2)')
        let point = [
            1, 1, 0, 0, 32, 230, 16, 0, 0, 0, 0, 0, 0, 0, 0, 240, 63, 0, 0, 0, 0, 0, 0, 0, 64,
        ];
        for ty in [&geometry, &geography] {
            assert_eq!(
                decode(ty, Some(&point)),
                Value::Text("SRID=4326;POINT(1 2)".into())
            );
        }
        assert_eq!(
            decode(&geometry, Some(&[0xff, 0x00])),
            Value::Bytes(vec![0xff, 0x00])
        );
    }

    #[test]
    fn unknown_types_fall_back_to_text_or_bytes() {
        let other = Type::new("mood".into(), 99_999, Kind::Enum(vec![]), "public".into());
        assert_eq!(decode(&other, Some(b"happy")), Value::Text("happy".into()));
        assert_eq!(
            decode(&other, Some(&[0xff, 0x00])),
            Value::Bytes(vec![0xff, 0x00])
        );
        assert_eq!(decode(&Type::INT4, Some(&[1])), Value::Bytes(vec![1]));
    }

    #[test]
    fn a_point_reads_as_postgres_text_or_crate_s_wkt() {
        let mut raw = 106.8f64.to_be_bytes().to_vec();
        raw.extend_from_slice(&(-6.0f64).to_be_bytes());
        assert_eq!(text(&decode(&Type::POINT, Some(&raw))), "(106.8,-6)");
        assert_eq!(text(&wkt_point(Some(&raw))), "POINT (106.8 -6)");
        assert_eq!(wkt_point(None), Value::Null);
        assert_eq!(
            wkt_point(Some(&[1, 2])),
            Value::Bytes(vec![1, 2]),
            "too short"
        );
    }
}
