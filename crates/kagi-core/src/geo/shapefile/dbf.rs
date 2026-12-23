//! A `.dbf` file's records; deleted ones are kept as rows of NULLs, lining up with their shapes.

use super::bytes::Bytes;

const FIELDS_AT: usize = 32;
const FIELD_LEN: usize = 32;
const FIELDS_END: u8 = 0x0D;

/// A `.dbf` file read.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Table {
    /// The fields' names, in order.
    pub(super) names: Vec<String>,
    /// Each record's values, a value per field.
    pub(super) rows: Vec<Vec<Option<String>>>,
}

struct Field {
    kind: u8,
    len: usize,
}

/// Reads `bytes`: UTF-8 when `utf8`, else UTF-8 where valid and Latin-1 where not.
pub(super) fn read_table(bytes: &[u8], utf8: bool) -> Result<Table, String> {
    let file = Bytes::new(bytes, ".dbf");
    let cut = || file.cut();
    let count = file.le_u32(4)?;
    let (header_len, record_len) = (file.le_u16(8)?, file.le_u16(10)?);

    let mut names = Vec::new();
    let mut fields = Vec::new();
    let mut at = FIELDS_AT;
    while at < header_len && bytes.get(at) != Some(&FIELDS_END) {
        let descriptor = bytes.get(at..at + FIELD_LEN).ok_or_else(cut)?;
        let name_bytes = &descriptor[..11];
        let name_len = name_bytes.iter().position(|b| *b == 0).unwrap_or(11);
        names.push(decode(&name_bytes[..name_len], utf8).trim().to_owned());
        fields.push(Field {
            kind: descriptor[11],
            len: usize::from(descriptor[16]),
        });
        at += FIELD_LEN;
    }

    let mut rows = Vec::with_capacity(count.min(1 << 20));
    for n in 0..count {
        let start = n
            .checked_mul(record_len)
            .and_then(|offset| header_len.checked_add(offset))
            .ok_or_else(cut)?;
        let Some(record) = bytes.get(start..start + record_len) else {
            break;
        };
        // The first byte marks a deleted record.
        if record.first() == Some(&b'*') {
            rows.push(vec![None; fields.len()]);
            continue;
        }
        let mut offset = 1;
        let mut row = Vec::with_capacity(fields.len());
        for field in &fields {
            let raw = record.get(offset..offset + field.len).ok_or_else(cut)?;
            row.push(value(field.kind, &decode(raw, utf8)));
            offset += field.len;
        }
        rows.push(row);
    }
    Ok(Table { names, rows })
}

fn value(kind: u8, text: &str) -> Option<String> {
    let text = text.trim_matches([' ', '\0']);
    match kind {
        b'N' | b'F' => (!text.is_empty() && !text.starts_with('*')).then(|| text.to_owned()),
        b'L' => match text {
            "T" | "t" | "Y" | "y" => Some("true".into()),
            "F" | "f" | "N" | "n" => Some("false".into()),
            _ => None,
        },
        b'D' => {
            // Writers leave an empty date as spaces or zeros.
            let digits =
                text.len() == 8 && text.bytes().all(|b| b.is_ascii_digit()) && text != "00000000";
            digits.then(|| format!("{}-{}-{}", &text[..4], &text[4..6], &text[6..]))
        }
        _ => Some(text.to_owned()),
    }
}

fn decode(bytes: &[u8], utf8: bool) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) if utf8 => String::from_utf8_lossy(bytes).into_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}
