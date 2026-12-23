//! SQL Server's values as [`Value`]s: decimals, dates, GUIDs and XML as text, money as a double.

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime};
use kagi_core::Value;
use tiberius::{ColumnData, ColumnType, FromSql};

/// The cell `data`.
pub(super) fn decode(data: &ColumnData<'static>) -> Value {
    match data {
        ColumnData::U8(n) => n.map_or(Value::Null, |n| Value::Int(n.into())),
        ColumnData::I16(n) => n.map_or(Value::Null, |n| Value::Int(n.into())),
        ColumnData::I32(n) => n.map_or(Value::Null, |n| Value::Int(n.into())),
        ColumnData::I64(n) => n.map_or(Value::Null, Value::Int),
        ColumnData::F32(n) => n.map_or(Value::Null, |n| Value::Float(n.into())),
        ColumnData::F64(n) => n.map_or(Value::Null, Value::Float),
        ColumnData::Bit(on) => on.map_or(Value::Null, Value::Bool),
        ColumnData::String(text) => text
            .as_ref()
            .map_or(Value::Null, |text| Value::Text(text.to_string())),
        ColumnData::Guid(id) => id.map_or(Value::Null, |id| {
            // As SQL Server writes them: upper case.
            Value::Text(id.to_string().to_uppercase())
        }),
        ColumnData::Binary(bytes) => bytes
            .as_ref()
            .map_or(Value::Null, |bytes| Value::Bytes(bytes.to_vec())),
        ColumnData::Numeric(n) => n.map_or(Value::Null, |n| Value::Text(n.to_string())),
        ColumnData::Xml(xml) => xml
            .as_ref()
            .map_or(Value::Null, |xml| Value::Text(xml.to_string())),
        ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => {
            text_of::<NaiveDateTime>(data, |at| at.format("%Y-%m-%d %H:%M:%S%.f").to_string())
        }
        ColumnData::Date(_) => text_of::<NaiveDate>(data, |day| day.to_string()),
        ColumnData::Time(_) => {
            text_of::<NaiveTime>(data, |time| time.format("%H:%M:%S%.f").to_string())
        }
        ColumnData::DateTimeOffset(_) => text_of::<DateTime<FixedOffset>>(data, |at| {
            at.format("%Y-%m-%d %H:%M:%S%.f %:z").to_string()
        }),
    }
}

/// NULL when it holds none; its debug text when it doesn't read (a date out of chrono's range).
fn text_of<'a, T: FromSql<'a>>(
    data: &'a ColumnData<'static>,
    write: impl Fn(T) -> String,
) -> Value {
    match T::from_sql(data) {
        Ok(Some(value)) => Value::Text(write(value)),
        Ok(None) => Value::Null,
        Err(_) => Value::Text(format!("{data:?}")),
    }
}

/// A column type's name as SQL Server spells it, for the grid's header.
pub(super) fn type_name(ty: ColumnType) -> &'static str {
    match ty {
        ColumnType::Null => "null",
        ColumnType::Bit | ColumnType::Bitn => "bit",
        ColumnType::Int1 => "tinyint",
        ColumnType::Int2 => "smallint",
        ColumnType::Int4 | ColumnType::Intn => "int",
        ColumnType::Int8 => "bigint",
        ColumnType::Float4 => "real",
        ColumnType::Float8 | ColumnType::Floatn => "float",
        ColumnType::Money | ColumnType::Money4 => "money",
        ColumnType::Decimaln | ColumnType::Numericn => "decimal",
        ColumnType::Datetime | ColumnType::Datetimen => "datetime",
        ColumnType::Datetime4 => "smalldatetime",
        ColumnType::Datetime2 => "datetime2",
        ColumnType::Daten => "date",
        ColumnType::Timen => "time",
        ColumnType::DatetimeOffsetn => "datetimeoffset",
        ColumnType::Guid => "uniqueidentifier",
        ColumnType::BigVarBin | ColumnType::BigBinary | ColumnType::Image => "varbinary",
        ColumnType::BigVarChar | ColumnType::BigChar | ColumnType::Text => "varchar",
        ColumnType::NVarchar | ColumnType::NChar | ColumnType::NText => "nvarchar",
        ColumnType::Xml => "xml",
        ColumnType::Udt => "udt",
        ColumnType::SSVariant => "sql_variant",
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    #[test]
    fn each_kind_reads_as_its_value() {
        assert_eq!(decode(&ColumnData::U8(Some(7))), Value::Int(7));
        assert_eq!(decode(&ColumnData::I64(Some(-9))), Value::Int(-9));
        assert_eq!(decode(&ColumnData::F32(Some(1.5))), Value::Float(1.5));
        assert_eq!(decode(&ColumnData::Bit(Some(true))), Value::Bool(true));
        assert_eq!(decode(&ColumnData::I32(None)), Value::Null);
        assert_eq!(
            decode(&ColumnData::String(Some(Cow::Borrowed("añb")))),
            Value::Text("añb".into())
        );
        assert_eq!(
            decode(&ColumnData::Binary(Some(Cow::Borrowed(&[0, 255])))),
            Value::Bytes(vec![0, 255])
        );
        assert_eq!(decode(&ColumnData::String(None)), Value::Null);
    }
}
