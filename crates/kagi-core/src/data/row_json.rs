/*!
 * A row as one JSON object, for the row view's JSON mode.
 * Written by hand, not through `serde_json::Value`, so numbers and nested JSON keep their exact text.
 */

use serde::de::IgnoredAny;

use crate::{Column, ExportKind, ResultSet, Value};

/// The key each of `columns` takes in a row's object: its name, a repeated one numbered (`id`, `id_2`).
#[must_use]
pub fn json_keys(columns: &[Column]) -> Vec<String> {
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    columns
        .iter()
        .map(|column| {
            let mut key = column.name.clone();
            let mut n = 1;
            // A numbered name a column already has is skipped too.
            while !taken.insert(key.clone()) {
                n += 1;
                key = format!("{}_{n}", column.name);
            }
            key
        })
        .collect()
}

/**
 * Row `cells` of `columns` (each `None` for NULL, else the value as text) as a JSON object under [`json_keys`].
 * A number, boolean or JSON column's value goes bare when its text is one; an untyped column's object or array too.
 */
#[must_use]
pub fn row_json(columns: &[Column], kinds: &[ExportKind], cells: &[Option<&str>]) -> String {
    let keys = json_keys(columns);
    let entries: Vec<String> = columns
        .iter()
        .zip(&keys)
        .enumerate()
        .map(|(ix, (column, key))| {
            let kind = kinds.get(ix).copied().unwrap_or(ExportKind::Text);
            let untyped = column.data_type.is_none();
            let cell = cells.get(ix).copied().flatten();
            format!("{}:{}", string(key), value(kind, untyped, cell))
        })
        .collect();
    format!("{{{}}}", entries.join(","))
}

/// `rows` of `columns` as a JSON array of [`row_json`] objects.
#[must_use]
pub fn texts_json(columns: &[Column], kinds: &[ExportKind], rows: &[Vec<Option<&str>>]) -> String {
    let objects: Vec<String> = rows
        .iter()
        .map(|cells| row_json(columns, kinds, cells))
        .collect();
    format!("[{}]", objects.join(","))
}

/// `result`'s rows as a JSON array: its documents as stored where it has them, else [`texts_json`] of its whole values.
#[must_use]
pub fn rows_json(result: &ResultSet) -> String {
    if let Some(documents) = &result.documents {
        return format!("[{}]", documents.join(","));
    }
    let kinds = crate::column_kinds(&result.columns, &result.rows);
    let texts: Vec<Vec<Option<std::borrow::Cow<'_, str>>>> = result
        .rows
        .iter()
        .map(|row| row.iter().map(Value::export_text).collect())
        .collect();
    let rows: Vec<Vec<Option<&str>>> = texts
        .iter()
        .map(|row| row.iter().map(Option::as_deref).collect())
        .collect();
    texts_json(&result.columns, &kinds, &rows)
}

fn value(kind: ExportKind, untyped: bool, cell: Option<&str>) -> String {
    let Some(text) = cell else {
        return "null".into();
    };
    let bare = match kind {
        ExportKind::Number => is_number(text),
        ExportKind::Boolean => text == "true" || text == "false",
        ExportKind::Json => is_json(text),
        ExportKind::Text => {
            untyped
                && matches!(text.trim_start().as_bytes().first(), Some(b'{' | b'['))
                && is_json(text)
        }
    };
    if bare {
        text.trim().to_owned()
    } else {
        string(text)
    }
}

fn string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
}

fn is_json(text: &str) -> bool {
    serde_json::from_str::<IgnoredAny>(text).is_ok()
}

/// A number as JSON writes one: `-12.5e3`, not `+1`, `.5`, `007` or `NaN`.
fn is_number(text: &str) -> bool {
    let rest = text.strip_prefix('-').unwrap_or(text);
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let whole = digits(rest);
    if whole == 0 || (whole > 1 && rest.starts_with('0')) {
        return false;
    }
    let mut rest = &rest[whole..];
    if let Some(fraction) = rest.strip_prefix('.') {
        let n = digits(fraction);
        if n == 0 {
            return false;
        }
        rest = &fraction[n..];
    }
    if let Some(exponent) = rest.strip_prefix(['e', 'E']) {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        let n = digits(exponent);
        if n == 0 {
            return false;
        }
        rest = &exponent[n..];
    }
    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(names: &[(&str, Option<&str>)]) -> Vec<Column> {
        names
            .iter()
            .map(|(name, data_type)| Column {
                name: (*name).into(),
                data_type: data_type.map(Into::into),
            })
            .collect()
    }

    #[test]
    fn a_document_keeps_its_order_types_and_nested_json() {
        use ExportKind::{Boolean, Number, Text};
        let cols = columns(&[
            ("_id", None),
            ("zip", None),
            ("count", None),
            ("paid", None),
            ("tags", None),
            ("address", None),
            ("note", None),
        ]);
        let kinds = [Text, Text, Number, Boolean, Text, Text, Text];
        let cells = [
            Some("6828256d"),
            Some("007"),
            Some("41"),
            Some("true"),
            Some(r#"["a","b"]"#),
            Some(r#"{"city":"Lima"}"#),
            None,
        ];
        assert_eq!(
            row_json(&cols, &kinds, &cells),
            r#"{"_id":"6828256d","zip":"007","count":41,"paid":true,"tags":["a","b"],"address":{"city":"Lima"},"note":null}"#
        );
    }

    #[test]
    fn exact_numbers_keep_their_digits_and_typed_text_stays_a_string() {
        let cols = columns(&[
            ("amount", Some("numeric")),
            ("note", Some("text")),
            ("doc", Some("jsonb")),
        ]);
        let kinds = [ExportKind::Number, ExportKind::Text, ExportKind::Json];
        let cells = [
            Some("12345678901234567890.1234"),
            Some("[1,2]"),
            Some(r#"{"n": 1.10}"#),
        ];
        assert_eq!(
            row_json(&cols, &kinds, &cells),
            r#"{"amount":12345678901234567890.1234,"note":"[1,2]","doc":{"n": 1.10}}"#
        );
    }

    #[test]
    fn repeated_names_are_numbered_and_odd_values_are_strings() {
        let cols = columns(&[("id", None), ("id", None), ("n", None), ("j", Some("json"))]);
        let kinds = [
            ExportKind::Number,
            ExportKind::Number,
            ExportKind::Number,
            ExportKind::Json,
        ];
        let cells = [Some("1"), Some("2"), Some("NaN"), Some("{broken")];
        assert_eq!(
            row_json(&cols, &kinds, &cells),
            r#"{"id":1,"id_2":2,"n":"NaN","j":"{broken"}"#
        );
        assert_eq!(row_json(&[], &[], &[]), "{}");
        let taken = columns(&[("id", None), ("id", None), ("id_2", None)]);
        assert_eq!(
            json_keys(&taken),
            ["id", "id_2", "id_2_2"].map(String::from)
        );
    }

    #[test]
    fn a_page_is_an_array_of_its_rows() {
        let cols = columns(&[("_id", None), ("n", None), ("doc", None)]);
        let rows = vec![
            vec![
                Value::Text("a".into()),
                Value::Int(1),
                Value::Text(r#"{"x":[1]}"#.into()),
            ],
            vec![Value::Text("b".into()), Value::Null, Value::Null],
        ];
        let mut result = ResultSet {
            columns: cols,
            rows,
            ..ResultSet::default()
        };
        assert_eq!(
            rows_json(&result),
            r#"[{"_id":"a","n":1,"doc":{"x":[1]}},{"_id":"b","n":null,"doc":null}]"#
        );
        result.documents = Some(vec![r#"{"_id":{"$oid":"aa"}}"#.into(), "{}".into()]);
        assert_eq!(rows_json(&result), r#"[{"_id":{"$oid":"aa"}},{}]"#);
        result.documents = None;
        result.rows.clear();
        assert_eq!(rows_json(&result), "[]");
    }

    #[test]
    fn numbers_are_told_as_json_writes_them() {
        for good in ["0", "-1", "12.5", "1e9", "-0.5E-3"] {
            assert!(is_number(good), "{good}");
        }
        for bad in ["", "-", "+1", ".5", "007", "1.", "1e", "NaN", "1 ", "١"] {
            assert!(!is_number(bad), "{bad}");
        }
    }
}
