/*!
 * ClickHouse's `JSONCompact` cells as [`Value`]s, by their column's type.
 * 64-bit integers and decimals come quoted, so no digit is lost; numbers past `i64` stay text.
 */

use kagi_core::Value;
use serde_json::Value as Json;

/// `ty` without `Nullable(…)` and `LowCardinality(…)`, which don't change how a value reads.
pub(super) fn base_type(ty: &str) -> &str {
    let mut ty = ty.trim();
    loop {
        let inner = ["Nullable(", "LowCardinality("]
            .iter()
            .find_map(|wrapper| ty.strip_prefix(wrapper)?.strip_suffix(')'));
        match inner {
            Some(inner) => ty = inner.trim(),
            None => return ty,
        }
    }
}

/// Whether a column of `ty` takes NULL.
pub(super) fn is_nullable(ty: &str) -> bool {
    let ty = ty.trim();
    ty.starts_with("Nullable(")
        || ty
            .strip_prefix("LowCardinality(")
            .is_some_and(|inner| inner.starts_with("Nullable("))
}

/// The cell `cell` of a column of type `ty`.
pub(super) fn decode(ty: &str, cell: Json) -> Value {
    let ty = base_type(ty);
    match cell {
        Json::Null => Value::Null,
        Json::Bool(on) => Value::Bool(on),
        Json::Number(n) if is_integer(ty) => n
            .as_i64()
            .map_or_else(|| Value::Text(n.to_string()), Value::Int),
        Json::Number(n) => n.as_f64().map_or(Value::Null, Value::Float),
        Json::String(text) if is_integer(ty) => match text.parse() {
            Ok(n) => Value::Int(n),
            Err(_) => Value::Text(text),
        },
        Json::String(text) if ty == "Bool" => match text.as_str() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::Text(text),
        },
        Json::String(text) if ty.starts_with("Float") => match text.parse() {
            Ok(n) => Value::Float(n),
            Err(_) => Value::Text(text),
        },
        Json::String(text) => Value::Text(text),
        // Arrays, maps, tuples and JSON columns, written as JSON.
        other => Value::Text(other.to_string()),
    }
}

fn is_integer(ty: &str) -> bool {
    ty.starts_with("Int") || ty.starts_with("UInt")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn wrappers_come_off_and_say_whether_null_is_taken() {
        assert_eq!(base_type("LowCardinality(Nullable(String))"), "String");
        assert_eq!(base_type(" Nullable(Decimal(18, 4)) "), "Decimal(18, 4)");
        assert_eq!(base_type("Array(Nullable(Int8))"), "Array(Nullable(Int8))");
        assert!(is_nullable("Nullable(UInt8)"));
        assert!(is_nullable("LowCardinality(Nullable(String))"));
        assert!(!is_nullable("Array(Nullable(Int8))"));
    }

    #[test]
    fn each_type_reads_as_its_value() {
        assert_eq!(decode("UInt8", json!(7)), Value::Int(7));
        assert_eq!(
            decode("Int64", json!("-9007199254740993")),
            Value::Int(-9_007_199_254_740_993)
        );
        assert_eq!(
            decode("UInt64", json!("18446744073709551615")),
            Value::Text("18446744073709551615".into()),
            "past i64 stays text"
        );
        assert_eq!(decode("Nullable(Float64)", json!(1.5)), Value::Float(1.5));
        assert_eq!(decode("Float32", json!("inf")), Value::Float(f64::INFINITY));
        assert_eq!(
            decode("Decimal(38, 10)", json!("1.0000000001")),
            Value::Text("1.0000000001".into())
        );
        assert_eq!(decode("Bool", json!(true)), Value::Bool(true));
        assert_eq!(decode("Nullable(String)", json!(null)), Value::Null);
        assert_eq!(
            decode("DateTime64(3)", json!("2026-10-09 12:00:00.000")),
            Value::Text("2026-10-09 12:00:00.000".into())
        );
        assert_eq!(
            decode("Array(UInt8)", json!([1, 2])),
            Value::Text("[1,2]".into())
        );
        assert_eq!(
            decode("Map(String, UInt8)", json!({"a": 1})),
            Value::Text("{\"a\":1}".into())
        );
    }
}
