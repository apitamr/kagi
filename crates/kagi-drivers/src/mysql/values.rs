/*!
 * MySQL values to [`Value`]s: the text protocol sends every value as text and
 * the binary one typed values, so both are read against the column's type.
 */

use kagi_core::Value;
use mysql::{Value as MyValue, consts::ColumnType};

/// The `binary` character set: bytes, or a number or date sent as text.
const BINARY_CHARSET: u16 = 63;

/// What decoding needs to know about a column.
#[derive(Debug, Clone, Copy)]
pub(super) struct Kind {
    pub ty: ColumnType,
    /// Its character set (63 for bytes).
    pub charset: u16,
    /// The digits of a time's fraction it declares (`DATETIME(3)`: 3).
    pub decimals: u8,
}

impl Kind {
    /// The kind of `column`.
    pub fn of(column: &mysql::Column) -> Self {
        Self {
            ty: column.column_type(),
            charset: column.character_set(),
            decimals: column.decimals(),
        }
    }
}

/// `value`, read as a value of `kind`.
pub(super) fn decode(value: MyValue, kind: Kind) -> Value {
    match value {
        MyValue::NULL => Value::Null,
        MyValue::Int(n) => Value::Int(n),
        MyValue::UInt(n) => unsigned(n),
        MyValue::Float(n) => Value::Float(f64::from(n)),
        MyValue::Double(n) => Value::Float(n),
        MyValue::Date(year, month, day, hour, minute, second, micros) => {
            Value::Text(if is_date_only(kind.ty) {
                format!("{year:04}-{month:02}-{day:02}")
            } else {
                format!(
                    "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}{}",
                    fraction(micros, kind.decimals)
                )
            })
        }
        MyValue::Time(negative, days, hours, minutes, seconds, micros) => Value::Text(format!(
            "{}{:02}:{minutes:02}:{seconds:02}{}",
            if negative { "-" } else { "" },
            u64::from(days) * 24 + u64::from(hours),
            fraction(micros, kind.decimals)
        )),
        MyValue::Bytes(bytes) => from_bytes(bytes, kind),
    }
}

fn from_bytes(bytes: Vec<u8>, kind: Kind) -> Value {
    use ColumnType::{
        MYSQL_TYPE_BIT, MYSQL_TYPE_DOUBLE, MYSQL_TYPE_FLOAT, MYSQL_TYPE_INT24, MYSQL_TYPE_LONG,
        MYSQL_TYPE_LONGLONG, MYSQL_TYPE_SHORT, MYSQL_TYPE_TINY, MYSQL_TYPE_YEAR,
    };
    match kind.ty {
        MYSQL_TYPE_BIT if bytes.len() <= 8 => {
            let n = bytes
                .iter()
                .fold(0_u64, |n, byte| n << 8 | u64::from(*byte));
            unsigned(n)
        }
        MYSQL_TYPE_TINY | MYSQL_TYPE_SHORT | MYSQL_TYPE_INT24 | MYSQL_TYPE_LONG
        | MYSQL_TYPE_LONGLONG | MYSQL_TYPE_YEAR => {
            let text = String::from_utf8_lossy(&bytes);
            if let Ok(n) = text.parse::<i64>() {
                Value::Int(n)
            } else if let Ok(n) = text.parse::<u64>() {
                unsigned(n)
            } else {
                Value::Text(text.into_owned())
            }
        }
        MYSQL_TYPE_FLOAT | MYSQL_TYPE_DOUBLE => {
            let text = String::from_utf8_lossy(&bytes);
            text.parse::<f64>()
                .map_or_else(|_| Value::Text(text.into_owned()), Value::Float)
        }
        _ if kind.charset == BINARY_CHARSET && is_string(kind.ty) => Value::Bytes(bytes),
        _ => Value::Text(
            String::from_utf8(bytes)
                .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
        ),
    }
}

/// An unsigned integer: a number while it fits, else its digits.
fn unsigned(n: u64) -> Value {
    i64::try_from(n).map_or_else(|_| Value::Text(n.to_string()), Value::Int)
}

/// For a value of no declared precision (an expression), all six digits when there are any.
fn fraction(micros: u32, decimals: u8) -> String {
    let all = format!(".{micros:06}");
    match usize::from(decimals) {
        digits @ 1..=6 => all[..=digits].to_owned(),
        _ if micros == 0 => String::new(),
        _ => all,
    }
}

fn is_date_only(ty: ColumnType) -> bool {
    matches!(
        ty,
        ColumnType::MYSQL_TYPE_DATE | ColumnType::MYSQL_TYPE_NEWDATE
    )
}

/// Numbers and dates also arrive in the binary character set when sent as text.
fn is_string(ty: ColumnType) -> bool {
    use ColumnType::{
        MYSQL_TYPE_BLOB, MYSQL_TYPE_GEOMETRY, MYSQL_TYPE_LONG_BLOB, MYSQL_TYPE_MEDIUM_BLOB,
        MYSQL_TYPE_STRING, MYSQL_TYPE_TINY_BLOB, MYSQL_TYPE_VAR_STRING, MYSQL_TYPE_VARCHAR,
    };
    matches!(
        ty,
        MYSQL_TYPE_STRING
            | MYSQL_TYPE_VAR_STRING
            | MYSQL_TYPE_VARCHAR
            | MYSQL_TYPE_TINY_BLOB
            | MYSQL_TYPE_MEDIUM_BLOB
            | MYSQL_TYPE_LONG_BLOB
            | MYSQL_TYPE_BLOB
            | MYSQL_TYPE_GEOMETRY
    )
}

/// The type a result column header shows: MySQL's own name for it.
pub(super) fn type_name(kind: Kind) -> &'static str {
    use ColumnType as T;
    let binary = kind.charset == BINARY_CHARSET;
    match kind.ty {
        T::MYSQL_TYPE_TINY => "tinyint",
        T::MYSQL_TYPE_SHORT => "smallint",
        T::MYSQL_TYPE_INT24 => "mediumint",
        T::MYSQL_TYPE_LONG => "int",
        T::MYSQL_TYPE_LONGLONG => "bigint",
        T::MYSQL_TYPE_FLOAT => "float",
        T::MYSQL_TYPE_DOUBLE => "double",
        T::MYSQL_TYPE_DECIMAL | T::MYSQL_TYPE_NEWDECIMAL => "decimal",
        T::MYSQL_TYPE_DATE | T::MYSQL_TYPE_NEWDATE => "date",
        T::MYSQL_TYPE_TIME | T::MYSQL_TYPE_TIME2 => "time",
        T::MYSQL_TYPE_DATETIME | T::MYSQL_TYPE_DATETIME2 => "datetime",
        T::MYSQL_TYPE_TIMESTAMP | T::MYSQL_TYPE_TIMESTAMP2 => "timestamp",
        T::MYSQL_TYPE_YEAR => "year",
        T::MYSQL_TYPE_BIT => "bit",
        T::MYSQL_TYPE_JSON => "json",
        T::MYSQL_TYPE_ENUM => "enum",
        T::MYSQL_TYPE_SET => "set",
        T::MYSQL_TYPE_GEOMETRY => "geometry",
        T::MYSQL_TYPE_STRING if binary => "binary",
        T::MYSQL_TYPE_STRING => "char",
        T::MYSQL_TYPE_VAR_STRING | T::MYSQL_TYPE_VARCHAR if binary => "varbinary",
        T::MYSQL_TYPE_VAR_STRING | T::MYSQL_TYPE_VARCHAR => "varchar",
        T::MYSQL_TYPE_TINY_BLOB
        | T::MYSQL_TYPE_MEDIUM_BLOB
        | T::MYSQL_TYPE_LONG_BLOB
        | T::MYSQL_TYPE_BLOB
            if binary =>
        {
            "blob"
        }
        T::MYSQL_TYPE_TINY_BLOB
        | T::MYSQL_TYPE_MEDIUM_BLOB
        | T::MYSQL_TYPE_LONG_BLOB
        | T::MYSQL_TYPE_BLOB => "text",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(ty: ColumnType, charset: u16) -> Kind {
        Kind {
            ty,
            charset,
            decimals: 0,
        }
    }

    const UTF8: u16 = 255;

    #[test]
    fn text_protocol_numbers_are_parsed_by_their_column() {
        let int = kind(ColumnType::MYSQL_TYPE_LONG, BINARY_CHARSET);
        assert_eq!(
            decode(MyValue::Bytes(b"-42".to_vec()), int),
            Value::Int(-42)
        );
        let big = kind(ColumnType::MYSQL_TYPE_LONGLONG, BINARY_CHARSET);
        assert_eq!(
            decode(MyValue::Bytes(b"18446744073709551615".to_vec()), big),
            Value::Text("18446744073709551615".into()),
            "an unsigned bigint past i64 keeps its digits"
        );
        let double = kind(ColumnType::MYSQL_TYPE_DOUBLE, BINARY_CHARSET);
        assert_eq!(
            decode(MyValue::Bytes(b"1.5".to_vec()), double),
            Value::Float(1.5)
        );
        let decimal = kind(ColumnType::MYSQL_TYPE_NEWDECIMAL, BINARY_CHARSET);
        assert_eq!(
            decode(MyValue::Bytes(b"12345678901234567890.01".to_vec()), decimal),
            Value::Text("12345678901234567890.01".into()),
            "decimals stay exact"
        );
    }

    #[test]
    fn binary_strings_are_bytes_and_text_is_text() {
        let blob = kind(ColumnType::MYSQL_TYPE_BLOB, BINARY_CHARSET);
        assert_eq!(
            decode(MyValue::Bytes(vec![0, 255]), blob),
            Value::Bytes(vec![0, 255])
        );
        let text = kind(ColumnType::MYSQL_TYPE_VAR_STRING, UTF8);
        assert_eq!(
            decode(MyValue::Bytes("Zürich 🐕".as_bytes().to_vec()), text),
            Value::Text("Zürich 🐕".into())
        );
        let date = kind(ColumnType::MYSQL_TYPE_DATE, BINARY_CHARSET);
        assert_eq!(
            decode(MyValue::Bytes(b"2026-10-07".to_vec()), date),
            Value::Text("2026-10-07".into())
        );
    }

    #[test]
    fn binary_protocol_values_read_as_their_type() {
        let datetime = kind(ColumnType::MYSQL_TYPE_DATETIME, BINARY_CHARSET);
        assert_eq!(
            decode(MyValue::Date(2026, 10, 7, 9, 5, 3, 120), datetime),
            Value::Text("2026-10-07 09:05:03.000120".into())
        );
        let millis = Kind {
            decimals: 3,
            ..datetime
        };
        assert_eq!(
            decode(MyValue::Date(2026, 10, 7, 9, 5, 3, 120_000), millis),
            Value::Text("2026-10-07 09:05:03.120".into()),
            "as many digits as the column declares"
        );
        let date = kind(ColumnType::MYSQL_TYPE_DATE, BINARY_CHARSET);
        assert_eq!(
            decode(MyValue::Date(2026, 1, 2, 0, 0, 0, 0), date),
            Value::Text("2026-01-02".into())
        );
        let time = kind(ColumnType::MYSQL_TYPE_TIME, BINARY_CHARSET);
        assert_eq!(
            decode(MyValue::Time(true, 1, 2, 3, 4, 0), time),
            Value::Text("-26:03:04".into()),
            "days count as hours, as MySQL writes a TIME"
        );
        assert_eq!(decode(MyValue::UInt(7), time), Value::Int(7));
        assert_eq!(decode(MyValue::NULL, time), Value::Null);
    }

    #[test]
    fn bits_are_numbers() {
        let bit = kind(ColumnType::MYSQL_TYPE_BIT, BINARY_CHARSET);
        assert_eq!(decode(MyValue::Bytes(vec![1]), bit), Value::Int(1));
        assert_eq!(decode(MyValue::Bytes(vec![1, 0]), bit), Value::Int(256));
    }

    #[test]
    fn headers_name_the_type_as_mysql_does() {
        assert_eq!(
            type_name(kind(ColumnType::MYSQL_TYPE_VAR_STRING, UTF8)),
            "varchar"
        );
        assert_eq!(
            type_name(kind(ColumnType::MYSQL_TYPE_VAR_STRING, BINARY_CHARSET)),
            "varbinary"
        );
        assert_eq!(type_name(kind(ColumnType::MYSQL_TYPE_BLOB, UTF8)), "text");
        assert_eq!(
            type_name(kind(ColumnType::MYSQL_TYPE_BLOB, BINARY_CHARSET)),
            "blob"
        );
        assert_eq!(
            type_name(kind(ColumnType::MYSQL_TYPE_NEWDECIMAL, 63)),
            "decimal"
        );
    }
}
