/*!
 * BSON as the app's values: documents become rows over the union of their top-level fields, and
 * commands are typed as extended JSON.
 */

use bson::{Bson, Document};
use kagi_core::{Column, ResultSet, Value};

/// `bson` as a cell: nested documents and arrays as relaxed extended JSON.
pub fn value(bson: &Bson) -> Value {
    match bson {
        Bson::Null | Bson::Undefined => Value::Null,
        Bson::Boolean(b) => Value::Bool(*b),
        Bson::Int32(i) => Value::Int(i64::from(*i)),
        Bson::Int64(i) => Value::Int(*i),
        Bson::Double(f) => Value::Float(*f),
        Bson::String(s) | Bson::Symbol(s) => Value::Text(s.clone()),
        Bson::ObjectId(id) => Value::Text(id.to_hex()),
        Bson::DateTime(at) => Value::Text(
            at.try_to_rfc3339_string()
                .unwrap_or_else(|_| at.to_string()),
        ),
        Bson::Decimal128(d) => Value::Text(d.to_string()),
        Bson::Binary(binary) => Value::Bytes(binary.bytes.clone()),
        Bson::Document(_) | Bson::Array(_) => {
            Value::Text(bson.clone().into_relaxed_extjson().to_string())
        }
        other => Value::Text(other.to_string()),
    }
}

/**
 * `documents` as rows: `_id`, then the `known` fields, which keep the columns steady from page to
 * page, then any other field seen. Never no columns, which would read as a write.
 */
pub fn result(documents: &[Document], truncated: bool, known: &[String]) -> ResultSet {
    // `_id` leads when there is one, and stands alone with no documents.
    let keyed = documents.is_empty()
        || known.iter().any(|name| name == "_id")
        || documents.iter().any(|doc| doc.contains_key("_id"));
    let mut names: Vec<String> = Vec::new();
    if keyed {
        names.push("_id".into());
    }
    for name in known {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    for doc in documents {
        for key in doc.keys() {
            if !names.iter().any(|name| name == key) {
                names.push(key.clone());
            }
        }
    }
    // Each document as stored, its types written out, for the JSON views.
    let whole: Vec<String> = documents
        .iter()
        .map(|doc| {
            Bson::Document(doc.clone())
                .into_relaxed_extjson()
                .to_string()
        })
        .collect();
    let rows = documents
        .iter()
        .map(|doc| {
            names
                .iter()
                .map(|name| doc.get(name).map_or(Value::Null, value))
                .collect()
        })
        .collect();
    ResultSet {
        hits_left_out: None,
        columns: names
            .into_iter()
            .map(|name| Column {
                name,
                data_type: None,
            })
            .collect(),
        rows,
        truncated,
        rows_affected: None,
        scan_cap: None,
        documents: Some(whole),
    }
}

/**
 * Text typed into a cell as BSON, keeping the type `existing` held; a field that held nothing
 * gets the type the text reads as.
 *
 * # Errors
 * The text can't be the field's type ("abc" for a number).
 */
pub fn typed_like(text: &str, existing: Option<&Bson>) -> Result<Bson, String> {
    let wrong = |kind: &str| format!("\u{201c}{text}\u{201d} isn't {kind}");
    Ok(match existing {
        Some(Bson::Int32(_)) => text
            .parse::<i32>()
            .map(Bson::Int32)
            .or_else(|_| text.parse::<i64>().map(Bson::Int64))
            .map_err(|_| wrong("a whole number"))?,
        Some(Bson::Int64(_)) => Bson::Int64(text.parse().map_err(|_| wrong("a whole number"))?),
        Some(Bson::Double(_)) => Bson::Double(text.parse().map_err(|_| wrong("a number"))?),
        Some(Bson::Boolean(_)) => match text {
            "true" => Bson::Boolean(true),
            "false" => Bson::Boolean(false),
            _ => return Err(wrong("true or false")),
        },
        Some(Bson::ObjectId(_)) => {
            Bson::ObjectId(bson::oid::ObjectId::parse_str(text).map_err(|_| wrong("an ObjectId"))?)
        }
        Some(Bson::DateTime(_)) => Bson::DateTime(
            bson::DateTime::parse_rfc3339_str(text).map_err(|_| wrong("a date (RFC 3339)"))?,
        ),
        Some(Bson::Decimal128(_)) => {
            Bson::Decimal128(text.parse().map_err(|_| wrong("a decimal"))?)
        }
        Some(Bson::Document(_) | Bson::Array(_)) => json(text)?,
        Some(Bson::String(_)) => Bson::String(text.to_owned()),
        _ => inferred(text),
    })
}

/// What new text reads as; a whole number with a leading zero stays text (`007`).
pub fn inferred(text: &str) -> Bson {
    let trimmed = text.trim();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(bson) = json(trimmed)
    {
        return bson;
    }
    let leading_zero = trimmed.len() > 1 && trimmed.starts_with('0');
    if !leading_zero && let Ok(int) = trimmed.parse::<i64>() {
        return Bson::Int64(int);
    }
    match trimmed {
        "true" => Bson::Boolean(true),
        "false" => Bson::Boolean(false),
        _ => Bson::String(text.to_owned()),
    }
}

fn json(text: &str) -> Result<Bson, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("Not JSON: {error}"))?;
    Bson::try_from(value).map_err(|error| format!("Not BSON: {error}"))
}

/**
 * A command typed as a JSON object (extended JSON allowed).
 *
 * # Errors
 * What is wrong with the text, worded for the user.
 */
pub fn command(text: &str) -> Result<Document, String> {
    let json: serde_json::Value = serde_json::from_str(text.trim())
        .map_err(|error| format!("Not a JSON command: {error}"))?;
    if !json.is_object() {
        return Err("Type a command as a JSON object, e.g. {\"find\": \"users\"}".into());
    }
    match Bson::try_from(json) {
        Ok(Bson::Document(document)) if !document.is_empty() => Ok(document),
        Ok(_) => Err("The command is empty".into()),
        Err(error) => Err(format!("Not a command: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use bson::{doc, oid::ObjectId, spec::BinarySubtype};

    use super::*;

    #[test]
    fn every_bson_type_becomes_a_value() {
        let id = ObjectId::parse_str("65f000000000000000000001").unwrap();
        let document = doc! {
            "_id": id,
            "n": 3_i32,
            "big": 9_000_000_000_i64,
            "price": 1.5,
            "ok": true,
            "none": Bson::Null,
            "name": "ana",
            "tags": ["a", 1],
            "nested": { "x": 1 },
            "blob": bson::Binary { subtype: BinarySubtype::Generic, bytes: vec![0, 255] },
        };
        let result = result(&[document], false, &[]);
        let names: Vec<_> = result.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "_id", "n", "big", "price", "ok", "none", "name", "tags", "nested", "blob"
            ]
        );
        assert_eq!(
            result.rows[0],
            [
                Value::Text("65f000000000000000000001".into()),
                Value::Int(3),
                Value::Int(9_000_000_000),
                Value::Float(1.5),
                Value::Bool(true),
                Value::Null,
                Value::Text("ana".into()),
                Value::Text(r#"["a",1]"#.into()),
                Value::Text(r#"{"x":1}"#.into()),
                Value::Bytes(vec![0, 255]),
            ]
        );
    }

    #[test]
    fn rows_cover_every_field_seen_and_missing_ones_are_null() {
        let known = ["b".to_owned(), "z".to_owned()];
        let result = result(&[doc! { "a": 1 }, doc! { "b": 2, "_id": 7 }], true, &known);
        let names: Vec<_> = result.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            ["_id", "b", "z", "a"],
            "_id, the known fields, then the rest"
        );
        assert_eq!(
            result.rows[0],
            [Value::Null, Value::Null, Value::Null, Value::Int(1)]
        );
        assert_eq!(
            result.rows[1],
            [Value::Int(7), Value::Int(2), Value::Null, Value::Null]
        );
        assert!(result.truncated);
        assert_eq!(
            result.documents,
            Some(vec![
                r#"{"a":1}"#.to_owned(),
                r#"{"b":2,"_id":7}"#.to_owned()
            ]),
            "each document as stored, in its order"
        );

        let empty = super::result(&[], false, &[]);
        assert_eq!(
            empty.columns.len(),
            1,
            "never no columns: that reads as a write"
        );
    }

    #[test]
    fn edited_text_keeps_the_fields_type() {
        assert_eq!(
            typed_like("32", Some(&Bson::Int32(31))),
            Ok(Bson::Int32(32))
        );
        assert_eq!(
            typed_like("1.5", Some(&Bson::Double(2.0))),
            Ok(Bson::Double(1.5))
        );
        assert_eq!(
            typed_like("007", Some(&Bson::String("1".into()))),
            Ok(Bson::String("007".into()))
        );
        assert_eq!(
            typed_like(r#"{"x": [1]}"#, Some(&Bson::Document(doc! {}))),
            Ok(Bson::Document(doc! { "x": [1_i32] }))
        );
        assert!(
            typed_like("abc", Some(&Bson::Int64(1)))
                .unwrap_err()
                .contains("whole number")
        );
        assert!(typed_like("yes", Some(&Bson::Boolean(true))).is_err());
        assert_eq!(inferred("42"), Bson::Int64(42));
        assert_eq!(
            inferred("007"),
            Bson::String("007".into()),
            "a leading zero is text"
        );
        assert_eq!(
            inferred("[1, 2]"),
            Bson::Array(vec![Bson::Int32(1), Bson::Int32(2)])
        );
        assert_eq!(inferred("hello"), Bson::String("hello".into()));
    }

    #[test]
    fn commands_are_json_objects_with_extended_json() {
        let parsed = command(
            r#" {"find": "users", "filter": {"_id": {"$oid": "65f000000000000000000001"}}} "#,
        )
        .unwrap();
        assert_eq!(parsed.keys().next().map(String::as_str), Some("find"));
        let filter = parsed.get_document("filter").unwrap();
        assert!(matches!(filter.get("_id"), Some(Bson::ObjectId(_))));

        let ordered = command(r#"{"insert": "t", "documents": []}"#).unwrap();
        assert_eq!(
            ordered.keys().next().map(String::as_str),
            Some("insert"),
            "the command's name stays first"
        );

        assert!(
            command("db.users.find()")
                .unwrap_err()
                .starts_with("Not a JSON")
        );
        assert!(command("[1]").unwrap_err().contains("JSON object"));
        assert_eq!(command("{}").unwrap_err(), "The command is empty");
    }
}
