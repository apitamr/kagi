//! Reading rows out of text: CSV and JSON. Pure.

use gpui::SharedString;

use super::json::{self, Json};
use crate::components::NULL_CELL;

/// What the text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportFormat {
    /// Delimited text.
    Csv,
    /// A JSON array of objects (or one object).
    Json,
    /// One JSON object per line.
    JsonLines,
}

impl ImportFormat {
    /// The name shown for it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::JsonLines => "JSON Lines",
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
            Self::JsonLines => "jsonl",
        }
    }

    pub(super) fn from_key(key: &str) -> Option<Self> {
        [Self::Csv, Self::Json, Self::JsonLines]
            .into_iter()
            .find(|f| f.key() == key)
    }
}

/// How to read the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOptions {
    /// The format.
    pub format: ImportFormat,
    /// CSV: the field separator.
    pub delimiter: char,
    /// CSV: the first line names the columns.
    pub header: bool,
    /// CSV: a cell with this exact text is NULL (when set).
    pub null_text: Option<String>,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            format: ImportFormat::Csv,
            delimiter: ',',
            header: true,
            null_text: None,
        }
    }
}

/**
 * Rows read from text: the column names and every row padded or cut to
 * that many cells (`NULL_CELL` is NULL).
 */
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportData {
    /// The column names.
    pub columns: Vec<SharedString>,
    /// The rows.
    pub rows: Vec<Vec<SharedString>>,
    /// CSV rows that had fewer or more cells than the header.
    pub ragged: usize,
}

/// Why the text could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError {
    /// What was wrong.
    pub message: String,
    /// The 1-based line, when known.
    pub line: Option<usize>,
}

/**
 * The format the text looks like: `[` or a single `{..}` is JSON, several
 * lines each starting with `{` is JSON Lines, anything else CSV.
 */
#[must_use]
pub fn detect_format(text: &str) -> ImportFormat {
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with('[') {
        return ImportFormat::Json;
    }
    if trimmed.starts_with('{') {
        let lines = trimmed.lines().filter(|l| !l.trim().is_empty()).count();
        return if lines > 1 && json::parse(trimmed).is_err() {
            ImportFormat::JsonLines
        } else {
            ImportFormat::Json
        };
    }
    ImportFormat::Csv
}

/**
 * The delimiter among `, ; tab |` that splits the first lines into the
 * same number (more than one) of fields most consistently; `,` if none.
 */
#[must_use]
pub fn detect_delimiter(text: &str) -> char {
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(8)
        .collect();
    let mut best = (',', 0usize, 0usize);
    for delimiter in [',', ';', '\t', '|'] {
        let counts: Vec<usize> = lines
            .iter()
            .map(|l| fields(l, delimiter).len().saturating_sub(1))
            .collect();
        let first = counts.first().copied().unwrap_or(0);
        if first == 0 {
            continue;
        }
        let same = counts.iter().filter(|c| **c == first).count();
        if (same, first) > (best.1, best.2) {
            best = (delimiter, same, first);
        }
    }
    best.0
}

/**
 * Reads `text` as `options` say.
 *
 * # Errors
 * [`ImportError`] for malformed JSON or an unterminated CSV quote.
 */
pub fn read(text: &str, options: &ImportOptions) -> Result<ImportData, ImportError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match options.format {
        ImportFormat::Csv => read_csv(text, options),
        ImportFormat::Json => read_json(text),
        ImportFormat::JsonLines => read_json_lines(text),
    }
}

fn fields(line: &str, delimiter: char) -> Vec<String> {
    records(line, delimiter)
        .ok()
        .and_then(|mut r| r.drain(..).next())
        .unwrap_or_default()
}

/**
 * Splits CSV text into records of fields: quotes group, `""` is a quote,
 * line breaks inside quotes stay, CRLF/LF/CR end a record. Blank lines
 * are skipped.
 */
fn records(text: &str, delimiter: char) -> Result<Vec<Vec<String>>, ImportError> {
    let mut out = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut was_quoted = false;
    let mut line = 1;
    let mut chars = text.chars().peekable();
    let finish = |record: &mut Vec<String>,
                  field: &mut String,
                  out: &mut Vec<Vec<String>>,
                  was_quoted: bool| {
        record.push(std::mem::take(field));
        // A line with nothing on it is not a record.
        if record.len() == 1 && record[0].is_empty() && !was_quoted {
            record.clear();
        } else {
            out.push(std::mem::take(record));
        }
    };
    while let Some(ch) = chars.next() {
        if quoted {
            match ch {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = false,
                '\n' => {
                    line += 1;
                    field.push('\n');
                }
                c => field.push(c),
            }
            continue;
        }
        match ch {
            '"' if field.is_empty() => {
                quoted = true;
                was_quoted = true;
            }
            c if c == delimiter => {
                record.push(std::mem::take(&mut field));
                was_quoted = false;
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                finish(&mut record, &mut field, &mut out, was_quoted);
                was_quoted = false;
                line += 1;
            }
            '\n' => {
                finish(&mut record, &mut field, &mut out, was_quoted);
                was_quoted = false;
                line += 1;
            }
            c => field.push(c),
        }
    }
    if quoted {
        return Err(ImportError {
            message: "a quoted value is never closed".into(),
            line: Some(line),
        });
    }
    if !field.is_empty() || !record.is_empty() || was_quoted {
        finish(&mut record, &mut field, &mut out, was_quoted);
    }
    Ok(out)
}

fn read_csv(text: &str, options: &ImportOptions) -> Result<ImportData, ImportError> {
    let mut records = records(text, options.delimiter)?;
    if records.is_empty() {
        return Ok(ImportData::default());
    }
    let width = records[0].len();
    let columns: Vec<SharedString> = if options.header {
        records
            .remove(0)
            .into_iter()
            .enumerate()
            .map(|(n, name)| {
                if name.trim().is_empty() {
                    format!("column{}", n + 1).into()
                } else {
                    name.into()
                }
            })
            .collect()
    } else {
        (1..=width).map(|n| format!("column{n}").into()).collect()
    };
    let mut ragged = 0;
    let rows = records
        .into_iter()
        .map(|record| {
            if record.len() != columns.len() {
                ragged += 1;
            }
            let mut row: Vec<SharedString> = record
                .into_iter()
                .take(columns.len())
                .map(|cell| {
                    if options.null_text.as_deref() == Some(cell.as_str()) {
                        NULL_CELL.into()
                    } else {
                        cell.into()
                    }
                })
                .collect();
            row.resize(columns.len(), NULL_CELL.into());
            row
        })
        .collect();
    Ok(ImportData {
        columns,
        rows,
        ragged,
    })
}

/// Columns are the keys in order of first appearance.
fn from_objects(objects: &[Vec<(String, Json)>]) -> ImportData {
    let mut columns: Vec<SharedString> = Vec::new();
    for object in objects {
        for (key, _) in object {
            if !columns.iter().any(|c| c.as_ref() == key) {
                columns.push(key.clone().into());
            }
        }
    }
    let rows = objects
        .iter()
        .map(|object| {
            columns
                .iter()
                .map(|column| {
                    object
                        .iter()
                        .find(|(k, _)| k == column.as_ref())
                        .and_then(|(_, v)| v.cell())
                        .map_or_else(|| NULL_CELL.into(), SharedString::from)
                })
                .collect()
        })
        .collect();
    ImportData {
        columns,
        rows,
        ragged: 0,
    }
}

fn json_error(error: &json::JsonError, text: &str) -> ImportError {
    let line = text[..error.at.min(text.len())].matches('\n').count() + 1;
    ImportError {
        message: error.message.to_owned(),
        line: Some(line),
    }
}

fn read_json(text: &str) -> Result<ImportData, ImportError> {
    let value = json::parse(text).map_err(|e| json_error(&e, text))?;
    let items = match value {
        Json::Array(items) => items,
        object @ Json::Object(_) => vec![object],
        _ => {
            return Err(ImportError {
                message: "expected an array of objects".into(),
                line: None,
            });
        }
    };
    let mut objects = Vec::with_capacity(items.len());
    for (n, item) in items.into_iter().enumerate() {
        match item {
            Json::Object(fields) => objects.push(fields),
            _ => {
                return Err(ImportError {
                    message: format!("item {} is not an object", n + 1),
                    line: None,
                });
            }
        }
    }
    Ok(from_objects(&objects))
}

fn read_json_lines(text: &str) -> Result<ImportData, ImportError> {
    let mut objects = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match json::parse(line) {
            Ok(Json::Object(fields)) => objects.push(fields),
            Ok(_) => {
                return Err(ImportError {
                    message: "not an object".into(),
                    line: Some(n + 1),
                });
            }
            Err(e) => {
                return Err(ImportError {
                    message: e.message.to_owned(),
                    line: Some(n + 1),
                });
            }
        }
    }
    Ok(from_objects(&objects))
}

#[cfg(test)]
mod tests;
