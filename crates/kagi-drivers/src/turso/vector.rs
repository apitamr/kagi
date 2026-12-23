/*!
 * libSQL's vector columns: little-endian floats, a 64-bit one with a type byte after them, read as `[1,2.5,-3]`
 * and written back through `vector32(?)` or `vector64(?)`. The smaller kinds (16-bit, 8-bit, 1-bit) stay bytes.
 */

use kagi_core::{ResultSet, Value};

/// The type byte after a 64-bit vector's floats.
const F64_MARK: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    F32,
    F64,
}

impl Kind {
    fn of(data_type: &str) -> Option<Self> {
        let name = data_type
            .split('(')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        match name.as_str() {
            "F32_BLOB" | "FLOAT32" => Some(Self::F32),
            "F64_BLOB" | "FLOAT64" => Some(Self::F64),
            _ => None,
        }
    }
}

/// Where a value for a column declared as `data_type` goes: through its vector function for a vector column.
pub(super) fn placeholder(data_type: &str) -> &'static str {
    match Kind::of(data_type) {
        Some(Kind::F32) => "vector32(?)",
        Some(Kind::F64) => "vector64(?)",
        None => "?",
    }
}

/// Shows `set`'s vector cells as their floats.
pub(super) fn show(set: &mut ResultSet) {
    let kinds: Vec<Option<Kind>> = set
        .columns
        .iter()
        .map(|column| column.data_type.as_deref().and_then(Kind::of))
        .collect();
    if kinds.iter().all(Option::is_none) {
        return;
    }
    for row in &mut set.rows {
        for (cell, kind) in row.iter_mut().zip(&kinds) {
            if let (Some(kind), Value::Bytes(bytes)) = (kind, &*cell)
                && let Some(text) = floats(*kind, bytes)
            {
                *cell = Value::Text(text);
            }
        }
    }
}

/// A vector's bytes as `[1,2.5,-3]`; `None` when they aren't one of `kind`.
fn floats(kind: Kind, bytes: &[u8]) -> Option<String> {
    let numbers: Vec<String> = match kind {
        Kind::F32 if bytes.len().is_multiple_of(4) => bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk).to_string())
            .collect(),
        Kind::F64 if bytes.len() % 8 == 1 && bytes.last() == Some(&F64_MARK) => bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|chunk| f64::from_le_bytes(*chunk).to_string())
            .collect(),
        _ => return None,
    };
    Some(format!("[{}]", numbers.join(",")))
}

#[cfg(test)]
mod tests {
    use kagi_core::Column;

    use super::*;

    #[test]
    fn vectors_read_as_their_floats() {
        // As the server stores vector32('[1,2.5,-3]') and vector64('[1,2]').
        let f32s = [0, 0, 128, 63, 0, 0, 32, 64, 0, 0, 64, 192];
        let mut f64s = Vec::new();
        f64s.extend(1.0f64.to_le_bytes());
        f64s.extend(2.0f64.to_le_bytes());
        f64s.push(F64_MARK);
        assert_eq!(floats(Kind::F32, &f32s).as_deref(), Some("[1,2.5,-3]"));
        assert_eq!(floats(Kind::F64, &f64s).as_deref(), Some("[1,2]"));
        assert_eq!(floats(Kind::F32, &[1, 2, 3]), None);
        assert_eq!(floats(Kind::F64, &f32s), None);

        let mut set = ResultSet {
            columns: vec![
                Column {
                    name: "e".into(),
                    data_type: Some("F32_BLOB(3)".into()),
                },
                Column {
                    name: "raw".into(),
                    data_type: Some("BLOB".into()),
                },
            ],
            rows: vec![vec![Value::Bytes(f32s.to_vec()), Value::Bytes(vec![1])]],
            ..ResultSet::default()
        };
        show(&mut set);
        assert_eq!(set.rows[0][0], Value::Text("[1,2.5,-3]".into()));
        assert_eq!(set.rows[0][1], Value::Bytes(vec![1]));
    }

    #[test]
    fn vector_columns_are_written_through_their_function() {
        assert_eq!(placeholder("F32_BLOB(768)"), "vector32(?)");
        assert_eq!(placeholder("float64"), "vector64(?)");
        assert_eq!(placeholder("F16_BLOB(3)"), "?");
        assert_eq!(placeholder("TEXT"), "?");
    }
}
