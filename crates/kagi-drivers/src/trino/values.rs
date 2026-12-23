//! Trino's values as the protocol sends them (JSON), decoded by the column's type.

use base64::Engine as _;
use kagi_core::Value;
use serde_json::Value as Json;

/// `ty`'s name without its arguments: `varchar(100)` is `varchar`.
pub(super) fn base_type(ty: &str) -> &str {
    ty.split('(').next().unwrap_or(ty).trim()
}

/// `cell`, a value of a column of type `ty`.
pub(super) fn decode(ty: &str, cell: Json) -> Value {
    match (base_type(ty), cell) {
        (_, Json::Null) => Value::Null,
        (_, Json::Bool(flag)) => Value::Bool(flag),
        ("real" | "double", Json::Number(n)) => n.as_f64().map_or(Value::Null, Value::Float),
        ("real" | "double", Json::String(text)) => {
            text.parse::<f64>().map_or(Value::Text(text), Value::Float)
        }
        (_, Json::Number(n)) => match n.as_i64() {
            Some(int) => Value::Int(int),
            None => n
                .as_f64()
                .map_or_else(|| Value::Text(n.to_string()), Value::Float),
        },
        ("varbinary", Json::String(text)) => base64::engine::general_purpose::STANDARD
            .decode(&text)
            .map_or(Value::Text(text), Value::Bytes),
        // Presto sends these as indented JSON text: written alike.
        ("array" | "map" | "row", Json::String(text)) => serde_json::from_str::<Json>(&text)
            .map_or(Value::Text(text), |nested| Value::Text(nested.to_string())),
        (_, Json::String(text)) => Value::Text(text),
        (_, nested) => Value::Text(nested.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(text: &str) -> Json {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn each_type_reads_as_its_value() {
        assert_eq!(decode("boolean", json("true")), Value::Bool(true));
        assert_eq!(
            decode("bigint", json("9007199254740993")),
            Value::Int(9_007_199_254_740_993),
            "no digit lost"
        );
        assert_eq!(decode("double", json("2.25")), Value::Float(2.25));
        assert!(matches!(decode("real", json(r#""NaN""#)), Value::Float(n) if n.is_nan()));
        assert_eq!(
            decode("decimal(22, 2)", json(r#""12345678901234567890.12""#)),
            Value::Text("12345678901234567890.12".into())
        );
        assert_eq!(
            decode("varbinary", json(r#""AP8=""#)),
            Value::Bytes(vec![0, 255])
        );
        assert_eq!(
            decode("map(varchar(1), integer)", json(r#"{"a":1}"#)),
            Value::Text(r#"{"a":1}"#.into())
        );
        assert_eq!(
            decode("array(integer)", json(r#""[ 1, 2 ]""#)),
            Value::Text("[1,2]".into()),
            "Presto's text, as Trino's"
        );
        assert_eq!(decode("varchar", json("null")), Value::Null);
        assert_eq!(base_type("timestamp(3) with time zone"), "timestamp");
    }
}
