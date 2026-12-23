//! DuckDB values to [`Value`]s: integers past `i64` become their digits, nested values text in DuckDB's notation.

use std::fmt::Write as _;

use duckdb::types::{TimeUnit, Value as DuckValue, ValueRef};
use kagi_core::Value;

/// `value` as a [`Value`].
pub(super) fn decode(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Boolean(b) => Value::Bool(b),
        ValueRef::TinyInt(n) => Value::Int(n.into()),
        ValueRef::SmallInt(n) => Value::Int(n.into()),
        ValueRef::Int(n) => Value::Int(n.into()),
        ValueRef::BigInt(n) => Value::Int(n),
        ValueRef::UTinyInt(n) => Value::Int(n.into()),
        ValueRef::USmallInt(n) => Value::Int(n.into()),
        ValueRef::UInt(n) => Value::Int(n.into()),
        ValueRef::UBigInt(n) => wide(n.into()),
        ValueRef::HugeInt(n) => wide(n),
        ValueRef::UHugeInt(n) => {
            i128::try_from(n).map_or_else(|_| Value::Text(n.to_string()), wide)
        }
        ValueRef::Float(n) => Value::Float(n.into()),
        ValueRef::Double(n) => Value::Float(n),
        ValueRef::Text(bytes) => Value::Text(String::from_utf8_lossy(bytes).into_owned()),
        ValueRef::Blob(bytes) | ValueRef::Geometry(bytes) => Value::Bytes(bytes.to_vec()),
        other => Value::Text(text(&other.to_owned())),
    }
}

fn wide(n: i128) -> Value {
    i64::try_from(n).map_or_else(|_| Value::Text(n.to_string()), Value::Int)
}

fn text(value: &DuckValue) -> String {
    match value {
        DuckValue::Null => "NULL".into(),
        DuckValue::Boolean(b) => b.to_string(),
        DuckValue::TinyInt(n) => n.to_string(),
        DuckValue::SmallInt(n) => n.to_string(),
        DuckValue::Int(n) => n.to_string(),
        DuckValue::BigInt(n) => n.to_string(),
        DuckValue::HugeInt(n) => n.to_string(),
        DuckValue::UHugeInt(n) => n.to_string(),
        DuckValue::UTinyInt(n) => n.to_string(),
        DuckValue::USmallInt(n) => n.to_string(),
        DuckValue::UInt(n) => n.to_string(),
        DuckValue::UBigInt(n) => n.to_string(),
        DuckValue::Float(n) => n.to_string(),
        DuckValue::Double(n) => n.to_string(),
        DuckValue::Decimal(n) => n.to_string(),
        DuckValue::Timestamp(unit, n) => timestamp(micros(*unit, *n)),
        DuckValue::Text(text) | DuckValue::Enum(text) => text.clone(),
        DuckValue::Blob(bytes) | DuckValue::Geometry(bytes) => {
            let mut hex = String::from("\\x");
            for byte in bytes {
                let _ = write!(hex, "{byte:02X}");
            }
            hex
        }
        DuckValue::Date32(days) => date(i64::from(*days)),
        DuckValue::Time64(unit, n) => time(micros(*unit, *n)),
        DuckValue::Interval {
            months,
            days,
            nanos,
        } => interval(*months, *days, *nanos),
        DuckValue::List(items) | DuckValue::Array(items) => {
            let items: Vec<String> = items.iter().map(text).collect();
            format!("[{}]", items.join(", "))
        }
        DuckValue::Struct(fields) => {
            let fields: Vec<String> = fields
                .iter()
                .map(|(name, value)| format!("'{name}': {}", text(value)))
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        DuckValue::Map(entries) => {
            let entries: Vec<String> = entries
                .iter()
                .map(|(key, value)| format!("{}={}", text(key), text(value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
        DuckValue::Union(inner) => text(inner),
        // A kind added to DuckDB after this was written.
        other => format!("{other:?}"),
    }
}

fn micros(unit: TimeUnit, n: i64) -> i64 {
    match unit {
        TimeUnit::Second => n.saturating_mul(1_000_000),
        TimeUnit::Millisecond => n.saturating_mul(1_000),
        TimeUnit::Microsecond => n,
        TimeUnit::Nanosecond => n / 1_000,
    }
}

/// Microseconds per day.
const DAY: i64 = 86_400_000_000;

fn timestamp(micros: i64) -> String {
    format!(
        "{} {}",
        date(micros.div_euclid(DAY)),
        time(micros.rem_euclid(DAY))
    )
}

/// The date `days` after 1970-01-01, by Howard Hinnant's `civil_from_days`.
fn date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn time(micros: i64) -> String {
    let seconds = micros / 1_000_000;
    let mut text = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    let fraction = micros % 1_000_000;
    if fraction != 0 {
        let digits = format!("{fraction:06}");
        text.push('.');
        text.push_str(digits.trim_end_matches('0'));
    }
    text
}

/// As DuckDB writes it: `1 year 2 months 3 days 04:05:06`, zero parts left out.
fn interval(months: i32, days: i32, nanos: i64) -> String {
    let plural = |n: i32, unit: &str| {
        if n == 1 || n == -1 {
            format!("{n} {unit}")
        } else {
            format!("{n} {unit}s")
        }
    };
    let mut parts = Vec::new();
    if months / 12 != 0 {
        parts.push(plural(months / 12, "year"));
    }
    if months % 12 != 0 {
        parts.push(plural(months % 12, "month"));
    }
    if days != 0 {
        parts.push(plural(days, "day"));
    }
    if nanos != 0 || parts.is_empty() {
        let sign = if nanos < 0 { "-" } else { "" };
        parts.push(format!("{sign}{}", time((nanos / 1_000).abs())));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_times_read_as_duckdb_writes_them() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(20_733), "2026-10-07");
        assert_eq!(date(-1), "1969-12-31");
        assert_eq!(date(11_016), "2000-02-29", "a leap day");
        assert_eq!(time(32_703_120_000), "09:05:03.12");
        assert_eq!(time(0), "00:00:00");
        let micros = 20_733 * DAY + 32_703_000_000;
        assert_eq!(timestamp(micros), "2026-10-07 09:05:03");
        assert_eq!(timestamp(-1), "1969-12-31 23:59:59.999999");
    }

    #[test]
    fn intervals_leave_out_zero_parts() {
        assert_eq!(
            interval(14, 3, 14_706_000_000_000),
            "1 year 2 months 3 days 04:05:06"
        );
        assert_eq!(interval(0, 1, 0), "1 day");
        assert_eq!(interval(0, 0, 0), "00:00:00");
        assert_eq!(interval(0, 0, -1_000_000_000), "-00:00:01");
    }

    #[test]
    fn huge_integers_keep_their_digits() {
        assert_eq!(decode(ValueRef::HugeInt(7)), Value::Int(7));
        assert_eq!(
            decode(ValueRef::HugeInt(i128::MAX)),
            Value::Text(i128::MAX.to_string())
        );
        assert_eq!(
            decode(ValueRef::UBigInt(u64::MAX)),
            Value::Text(u64::MAX.to_string())
        );
    }

    #[test]
    fn nested_values_read_in_duckdb_notation() {
        let list = DuckValue::List(vec![DuckValue::Int(1), DuckValue::Text("a".into())]);
        assert_eq!(text(&list), "[1, a]");
        assert_eq!(text(&DuckValue::Blob(vec![0, 255])), "\\x00FF");
    }
}
