//! What exported columns hold, so JSON and SQL exports keep their types.

use crate::{Column, Value};

/// What a column holds, as an export writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    /// A string, even when it reads as a number (`"007"`, a zip code).
    Text,
    /// A number: integers, floats and exact decimals.
    Number,
    /// `true` / `false`.
    Boolean,
    /// A JSON document, embedded as JSON.
    Json,
}

/**
 * The kind of each of `columns`: by its type name where that decides, else
 * by its first value that isn't NULL. A column of only NULLs is text.
 */
#[must_use]
pub fn column_kinds(columns: &[Column], rows: &[Vec<Value>]) -> Vec<ExportKind> {
    columns
        .iter()
        .enumerate()
        .map(|(ix, column)| {
            let type_name = column
                .data_type
                .as_deref()
                .unwrap_or_default()
                .to_lowercase();
            if type_name.contains("json") {
                return ExportKind::Json;
            }
            if ["numeric", "decimal"].iter().any(|t| type_name.contains(t)) {
                return ExportKind::Number;
            }
            let first = rows
                .iter()
                .filter_map(|row| row.get(ix))
                .find(|value| !matches!(value, Value::Null));
            match first {
                Some(Value::Int(_) | Value::Float(_)) => ExportKind::Number,
                Some(Value::Bool(_)) => ExportKind::Boolean,
                _ => ExportKind::Text,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, data_type: Option<&str>) -> Column {
        Column {
            name: name.into(),
            data_type: data_type.map(Into::into),
        }
    }

    #[test]
    fn type_names_decide_then_the_first_value() {
        let columns = [
            column("doc", Some("JSONB")),
            column("price", Some("numeric(10,2)")),
            column("n", None),
            column("ok", Some("bool")),
            column("zip", Some("text")),
            column("empty", None),
        ];
        let rows = vec![
            vec![
                Value::Text("{}".into()),
                Value::Text("1.50".into()),
                Value::Null,
                Value::Bool(true),
                Value::Text("00501".into()),
                Value::Null,
            ],
            vec![
                Value::Null,
                Value::Null,
                Value::Float(2.5),
                Value::Null,
                Value::Null,
                Value::Null,
            ],
        ];
        assert_eq!(
            column_kinds(&columns, &rows),
            [
                ExportKind::Json,
                ExportKind::Number,
                ExportKind::Number,
                ExportKind::Boolean,
                ExportKind::Text,
                ExportKind::Text,
            ]
        );
    }

    #[test]
    fn exported_bytes_are_never_cut() {
        let long = Value::Bytes(vec![0xab; 40]);
        let full = long.export_text().unwrap();
        assert_eq!(full.len(), 2 + 80);
        assert!(long.cell_text().unwrap().ends_with('\u{2026}'));
    }
}
