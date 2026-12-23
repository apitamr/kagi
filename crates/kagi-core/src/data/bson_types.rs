/*!
 * Retyping a document's field as MongoDB's own client lets one: its value written again in canonical
 * Extended JSON (`{"$numberLong": "12"}`), so the save keeps the type picked, not the field's old one.
 */

use std::ops::Range;

use serde_json::Value;

use crate::Error;

/// A BSON type a field can be given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BsonType {
    /// Text.
    String,
    /// A 32-bit integer.
    Int32,
    /// A 64-bit integer.
    Int64,
    /// A binary floating-point number.
    Double,
    /// An exact decimal.
    Decimal128,
    /// True or false.
    Boolean,
    /// A point in time.
    Date,
    /// A 12-byte id, as 24 hex digits.
    ObjectId,
    /// No value.
    Null,
    /// A list.
    Array,
    /// A nested document.
    Object,
}

impl BsonType {
    /// Every type, in the order a picker lists them.
    pub const ALL: [Self; 11] = [
        Self::String,
        Self::Int32,
        Self::Int64,
        Self::Double,
        Self::Decimal128,
        Self::Boolean,
        Self::Date,
        Self::ObjectId,
        Self::Null,
        Self::Array,
        Self::Object,
    ];

    /// Its name, as MongoDB's tools write it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::String => "String",
            Self::Int32 => "Int32",
            Self::Int64 => "Int64",
            Self::Double => "Double",
            Self::Decimal128 => "Decimal128",
            Self::Boolean => "Boolean",
            Self::Date => "Date",
            Self::ObjectId => "ObjectId",
            Self::Null => "Null",
            Self::Array => "Array",
            Self::Object => "Object",
        }
    }

    /// The type of `value`, a value in Extended JSON (relaxed or canonical).
    #[must_use]
    pub fn of(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(_) => Self::Boolean,
            Value::String(_) => Self::String,
            Value::Array(_) => Self::Array,
            Value::Number(n) => match n.as_i64() {
                Some(n) if i32::try_from(n).is_ok() => Self::Int32,
                Some(_) => Self::Int64,
                None if n.is_u64() => Self::Int64,
                None => Self::Double,
            },
            Value::Object(_) => match wrapper(value) {
                Some(("$oid", _)) => Self::ObjectId,
                Some(("$date", _)) => Self::Date,
                Some(("$numberInt", _)) => Self::Int32,
                Some(("$numberLong", _)) => Self::Int64,
                Some(("$numberDouble", _)) => Self::Double,
                Some(("$numberDecimal", _)) => Self::Decimal128,
                _ => Self::Object,
            },
        }
    }
}

/// The field a line of an indented document names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldAt {
    /// Its name.
    pub name: String,
    /// Where its value is in the document, in bytes.
    pub value: Range<usize>,
    /// Its value's type; for a bare number (`31`) the narrowest it can be, as relaxed JSON writes an Int64 bare too.
    pub kind: BsonType,
    /// Whether the value is a bare number, whose stored type the text doesn't say.
    pub bare_number: bool,
}

/// The field whose name starts line `row` (from 0) of indented `document`; `None` on a line naming none.
#[must_use]
pub fn field_at_row(document: &str, row: usize) -> Option<FieldAt> {
    let start: usize = document.split_inclusive('\n').take(row).map(str::len).sum();
    let line = document.get(start..)?.lines().next()?;
    let indent = line.len() - line.trim_start().len();
    let at = start + indent;
    let name_end = string_end(document, at)?;
    let name: String = serde_json::from_str(document.get(at..name_end)?).ok()?;
    let after = &document[name_end..];
    let colon = after.len() - after.trim_start().len();
    let rest = after.get(colon..)?.strip_prefix(':')?;
    let value_start = document.len() - rest.trim_start().len();
    let value_end = value_end(document, value_start)?;
    let value: Value = serde_json::from_str(document.get(value_start..value_end)?).ok()?;
    Some(FieldAt {
        name,
        value: value_start..value_end,
        kind: BsonType::of(&value),
        bare_number: value.is_number(),
    })
}

/**
 * Where the value of the field on line `row` of `document` is, and that value as type `to`.
 *
 * # Errors
 * [`Error::Invalid`] when the line names no field, or its value can't be that type.
 */
pub fn retype_field(
    document: &str,
    row: usize,
    to: BsonType,
) -> Result<(Range<usize>, String), Error> {
    let field = field_at_row(document, row).ok_or_else(|| {
        Error::Invalid("Put the cursor on a field's line to change its type".into())
    })?;
    let text = &document[field.value.clone()];
    let value =
        retyped(text, to).map_err(|why| Error::Invalid(format!("{}: {why}", field.name)))?;
    Ok((field.value, value))
}

fn retyped(text: &str, to: BsonType) -> Result<String, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
    // A bare number's stored type is unknown, so the type picked is written out anyway.
    if BsonType::of(&value) == to && !value.is_number() {
        return Ok(text.trim().to_owned());
    }
    let scalar = scalar(&value);
    let shown = scalar.clone().unwrap_or_else(|| value.to_string());
    let quoted = |text: &str| Value::String(text.to_owned()).to_string();
    let wrapped = |key: &str, text: &str| format!("{{\"{key}\": {}}}", quoted(text));
    let whole = |text: &str| -> Option<i64> {
        text.trim().parse::<i64>().ok().or_else(|| {
            let float = text.trim().parse::<f64>().ok()?;
            // Whole and within i64: the cast is exact.
            #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
            (float.fract() == 0.0 && float.abs() < 9.0e18).then_some(float as i64)
        })
    };
    Ok(match to {
        BsonType::Null => "null".into(),
        BsonType::String => quoted(scalar.as_deref().unwrap_or(match value {
            Value::Null => "",
            _ => &shown,
        })),
        BsonType::Int32 => {
            let n = scalar
                .as_deref()
                .and_then(whole)
                .filter(|n| i32::try_from(*n).is_ok())
                .ok_or_else(|| format!("{shown} isn't a whole number in Int32's range"))?;
            wrapped("$numberInt", &n.to_string())
        }
        BsonType::Int64 => {
            let n = scalar
                .as_deref()
                .and_then(whole)
                .ok_or_else(|| format!("{shown} isn't a whole number"))?;
            wrapped("$numberLong", &n.to_string())
        }
        BsonType::Double => {
            let n = scalar
                .as_deref()
                .and_then(|text| text.trim().parse::<f64>().ok())
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("{shown} isn't a number"))?;
            wrapped("$numberDouble", &format!("{n:?}"))
        }
        BsonType::Decimal128 => {
            let text = scalar
                .as_deref()
                .map(str::trim)
                .filter(|text| text.parse::<f64>().is_ok_and(f64::is_finite))
                .ok_or_else(|| format!("{shown} isn't a number"))?;
            wrapped("$numberDecimal", text)
        }
        BsonType::Boolean => match scalar.as_deref().map(str::trim) {
            Some("true" | "1") => "true".into(),
            Some("false" | "0") => "false".into(),
            _ => return Err(format!("{shown} isn't true or false (or 1 or 0)")),
        },
        BsonType::Date => date(&value, scalar.as_deref())
            .ok_or_else(|| format!("{shown} isn't a date (2026-11-02, or with a time)"))?,
        BsonType::ObjectId => {
            let hex = scalar
                .as_deref()
                .map(str::trim)
                .filter(|hex| hex.len() == 24 && hex.chars().all(|c| c.is_ascii_hexdigit()))
                .ok_or_else(|| format!("{shown} isn't an ObjectId's 24 hex digits"))?;
            wrapped("$oid", &hex.to_ascii_lowercase())
        }
        BsonType::Array => match value {
            Value::Null => "[]".into(),
            _ => format!("[{}]", text.trim()),
        },
        BsonType::Object => match value {
            Value::Null => "{}".into(),
            _ => {
                return Err(format!(
                    "{shown} can't become an object: write the object in its place"
                ));
            }
        },
    })
}

/// A date's canonical form, from milliseconds since 1970 or an ISO 8601 date (UTC where no zone).
fn date(value: &Value, scalar: Option<&str>) -> Option<String> {
    if let Value::Number(_) | Value::Object(_) = value
        && BsonType::of(value) != BsonType::Date
        && let Some(ms) = scalar.and_then(|text| text.trim().parse::<i64>().ok())
    {
        return Some(format!("{{\"$date\": {{\"$numberLong\": \"{ms}\"}}}}"));
    }
    let text = scalar?.trim();
    let (day, rest) = (text.get(..10)?, text.get(10..)?);
    let is_day = day.bytes().enumerate().all(|(at, b)| match at {
        4 | 7 => b == b'-',
        _ => b.is_ascii_digit(),
    });
    if !is_day {
        return None;
    }
    let iso = if rest.is_empty() {
        format!("{day}T00:00:00Z")
    } else {
        let time = rest.strip_prefix(['T', ' '])?;
        let clock = time.get(..5)?;
        let well_formed = clock.as_bytes().get(2) == Some(&b':')
            && time
                .chars()
                .all(|c| c.is_ascii_digit() || ":.Z+-".contains(c));
        if !well_formed {
            return None;
        }
        let zoned = time.ends_with('Z') || time.get(5..).is_some_and(|t| t.contains(['+', '-']));
        format!("{day}T{time}{}", if zoned { "" } else { "Z" })
    };
    Some(format!("{{\"$date\": {}}}", Value::String(iso)))
}

/// `value` as one piece of text where it is one, a type wrapper's content included.
fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Object(_) => match wrapper(value)?.1 {
            Value::String(text) => Some(text.clone()),
            inner @ Value::Object(_) => scalar(inner),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        },
        Value::Null | Value::Array(_) => None,
    }
}

/// A type wrapper's key and content: an object of one field whose name starts with `$`.
fn wrapper(value: &Value) -> Option<(&str, &Value)> {
    match value {
        Value::Object(fields) if fields.len() == 1 => fields
            .iter()
            .next()
            .filter(|(key, _)| key.starts_with('$'))
            .map(|(key, inner)| (key.as_str(), inner)),
        _ => None,
    }
}

fn string_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut at = start + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'"' => return Some(at + 1),
            _ => at += 1,
        }
    }
    None
}

fn value_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    match bytes.get(start)? {
        b'"' => string_end(text, start),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut at = start;
            while at < bytes.len() {
                match bytes[at] {
                    b'"' => {
                        at = string_end(text, at)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(at + 1);
                        }
                    }
                    _ => {}
                }
                at += 1;
            }
            None
        }
        _ => {
            let rest = &text[start..];
            let len = rest.find([',', '}', ']', '\n']).unwrap_or(rest.len());
            Some(start + rest[..len].trim_end().len())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCUMENT: &str = "{\n  \"_id\": {\n    \"$oid\": \"6650a1f3c2b4e8d91f0c0001\"\n  },\n  \"name\": \"ana\",\n  \"age\": 31,\n  \"big\": {\n    \"$numberLong\": \"12\"\n  },\n  \"tags\": [\n    \"a\"\n  ],\n  \"at\": \"2026-11-02\",\n  \"ok\": null\n}";

    fn row_of(name: &str) -> usize {
        DOCUMENT
            .lines()
            .position(|line| line.trim_start().starts_with(&format!("\"{name}\"")))
            .expect("a field's line")
    }

    fn retype(name: &str, to: BsonType) -> Result<String, String> {
        retype_field(DOCUMENT, row_of(name), to)
            .map(|(range, value)| {
                let mut text = DOCUMENT.to_owned();
                text.replace_range(range, &value);
                text
            })
            .map_err(|e| e.to_string())
    }

    #[test]
    fn finds_the_field_and_its_type_on_a_line() {
        let field = |name: &str| field_at_row(DOCUMENT, row_of(name)).expect("a field");
        assert_eq!(field("_id").kind, BsonType::ObjectId);
        assert_eq!(field("name").kind, BsonType::String);
        assert_eq!(field("age").kind, BsonType::Int32);
        assert_eq!(field("big").kind, BsonType::Int64);
        assert_eq!(field("tags").kind, BsonType::Array);
        assert_eq!(field("ok").kind, BsonType::Null);
        assert_eq!(&DOCUMENT[field("age").value], "31");
        assert!(field_at_row(DOCUMENT, 0).is_none(), "a brace");
        assert!(
            field_at_row(DOCUMENT, row_of("tags") + 1).is_none(),
            "an item"
        );
        assert!(field_at_row(DOCUMENT, 999).is_none());
    }

    #[test]
    fn numbers_take_the_type_picked_written_out() {
        let text = retype("age", BsonType::Int64).unwrap();
        assert!(text.contains(r#""age": {"$numberLong": "31"},"#), "{text}");
        let text = retype("age", BsonType::Double).unwrap();
        assert!(text.contains(r#"{"$numberDouble": "31.0"}"#), "{text}");
        let text = retype("big", BsonType::Int32).unwrap();
        assert!(text.contains(r#""big": {"$numberInt": "12"},"#), "{text}");
        let text = retype("age", BsonType::Decimal128).unwrap();
        assert!(text.contains(r#"{"$numberDecimal": "31"}"#), "{text}");
        let text = retype("age", BsonType::String).unwrap();
        assert!(text.contains(r#""age": "31","#), "{text}");
    }

    #[test]
    fn dates_ids_and_the_rest() {
        let text = retype("at", BsonType::Date).unwrap();
        assert!(
            text.contains(r#"{"$date": "2026-11-02T00:00:00Z"}"#),
            "{text}"
        );
        let text = retype("_id", BsonType::String).unwrap();
        assert!(
            text.contains(r#""_id": "6650a1f3c2b4e8d91f0c0001","#),
            "{text}"
        );
        assert!(
            retype("name", BsonType::Null)
                .unwrap()
                .contains(r#""name": null,"#)
        );
        assert!(
            retype("ok", BsonType::Array)
                .unwrap()
                .contains(r#""ok": []"#)
        );
        assert!(
            retype("name", BsonType::Array)
                .unwrap()
                .contains(r#""name": ["ana"],"#)
        );
        assert!(
            retype("age", BsonType::Boolean).is_err(),
            "31 isn't a boolean"
        );
        assert_eq!(
            retyped("1", BsonType::Boolean).unwrap(),
            "true",
            "1 and 0 are"
        );
        assert_eq!(
            retyped("1700000000000", BsonType::Date).unwrap(),
            r#"{"$date": {"$numberLong": "1700000000000"}}"#
        );
    }

    #[test]
    fn what_can_t_be_the_type_says_why() {
        let why = retype("name", BsonType::Int32).unwrap_err();
        assert!(why.starts_with("name: ana isn't a whole number"), "{why}");
        assert!(
            retype("name", BsonType::ObjectId)
                .unwrap_err()
                .contains("24 hex")
        );
        assert!(retype("name", BsonType::Date).unwrap_err().contains("date"));
        assert!(
            retyped("3000000000", BsonType::Int32).is_err(),
            "past Int32"
        );
        assert!(retyped("1.5", BsonType::Int64).is_err());
        let why = retype_field(DOCUMENT, 0, BsonType::Int32)
            .unwrap_err()
            .to_string();
        assert!(why.contains("field's line"), "{why}");
    }

    #[test]
    fn the_same_type_changes_nothing_but_a_bare_number_is_written_out() {
        assert_eq!(retype("name", BsonType::String).unwrap(), DOCUMENT);
        assert_eq!(retype("big", BsonType::Int64).unwrap(), DOCUMENT);
        let text = retype("age", BsonType::Int32).unwrap();
        assert!(text.contains(r#""age": {"$numberInt": "31"},"#), "{text}");
        assert!(field_at_row(DOCUMENT, row_of("age")).unwrap().bare_number);
    }
}
