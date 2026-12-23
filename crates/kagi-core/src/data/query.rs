use std::{borrow::Cow, fmt::Write as _, time::Duration};

/// A statement (or Redis/Mongo command) to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryRequest {
    /// The text exactly as the user wrote it.
    pub text: String,
    /// Stop after this many rows; `None` for no limit.
    pub row_limit: Option<usize>,
}

impl QueryRequest {
    /// `text` as a statement whose rows don't matter (`BEGIN`, a setting).
    #[must_use]
    pub fn quiet(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            row_limit: Some(0),
        }
    }
}

/// One cell of a result.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// NULL / nil.
    Null,
    /// A boolean.
    Bool(bool),
    /// A 64-bit integer.
    Int(i64),
    /// A double.
    Float(f64),
    /// Text.
    Text(String),
    /// Raw bytes.
    Bytes(Vec<u8>),
}

const BYTES_SHOWN: usize = 32;

impl Value {
    /// The value as text for a grid cell; `None` for NULL, so it shows apart from the text "NULL".
    #[must_use]
    pub fn cell_text(&self) -> Option<Cow<'_, str>> {
        self.text(Some(BYTES_SHOWN))
    }

    /// The value as text in full, for exporting: bytes are never cut.
    #[must_use]
    pub fn export_text(&self) -> Option<Cow<'_, str>> {
        self.text(None)
    }

    fn text(&self, bytes_shown: Option<usize>) -> Option<Cow<'_, str>> {
        Some(match self {
            Self::Null => return None,
            Self::Bool(b) => Cow::Borrowed(if *b { "true" } else { "false" }),
            Self::Int(i) => Cow::Owned(i.to_string()),
            // SQL spells the special floats out (`inf` is Rust's spelling).
            Self::Float(f) if f.is_infinite() => Cow::Borrowed(if f.is_sign_positive() {
                "Infinity"
            } else {
                "-Infinity"
            }),
            Self::Float(f) => Cow::Owned(f.to_string()),
            Self::Text(t) => Cow::Borrowed(t.as_str()),
            // Text an app stored as bytes reads as the text.
            Self::Bytes(_) if self.bytes_as_text().is_some() => {
                Cow::Borrowed(self.bytes_as_text().unwrap_or_default())
            }
            Self::Bytes(bytes) => {
                let shown = bytes_shown.unwrap_or(bytes.len()).min(bytes.len());
                let mut hex = String::with_capacity(2 + 2 * shown + 3);
                hex.push_str("0x");
                for byte in &bytes[..shown] {
                    // Writing to a String cannot fail.
                    let _ = write!(hex, "{byte:02x}");
                }
                if bytes.len() > shown {
                    hex.push('\u{2026}');
                }
                Cow::Owned(hex)
            }
        })
    }
}

impl Value {
    /// Bytes that are really text: UTF-8 with no control characters but tabs and line breaks, and not empty.
    #[must_use]
    pub fn bytes_as_text(&self) -> Option<&str> {
        let Self::Bytes(bytes) = self else {
            return None;
        };
        let text = std::str::from_utf8(bytes).ok()?;
        let readable = !text.is_empty()
            && text
                .chars()
                .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'));
        readable.then_some(text)
    }
}

/// A result column header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// Column label.
    pub name: String,
    /// The engine's type name, when known.
    pub data_type: Option<String>,
}

/// Rows returned by a query.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResultSet {
    /// Column headers.
    pub columns: Vec<Column>,
    /// Row-major cells; every row has `columns.len()` values.
    pub rows: Vec<Vec<Value>>,
    /// Whether `row_limit` cut the result short.
    pub truncated: bool,
    /// Rows changed by a statement that returns none, when the engine reports it.
    pub rows_affected: Option<u64>,
    /// The most items an engine scanned before stopping with more left, so a filter may find rows not shown.
    pub scan_cap: Option<u64>,
    /// Each row's record as relaxed Extended JSON, where rows are documents (MongoDB's).
    pub documents: Option<Vec<String>>,
    /// Hits the rows leave out, where a search's aggregations are what shows.
    pub hits_left_out: Option<u64>,
}

impl ResultSet {
    /// The first column that holds PostGIS shapes, by its type.
    #[must_use]
    pub fn spatial_column(&self) -> Option<usize> {
        crate::first_spatial(self.columns.iter().map(|c| c.data_type.as_deref()))
    }

    /// What it holds, in a few words: "3 rows", "2 rows affected".
    #[must_use]
    pub fn outcome(&self) -> String {
        match self.rows_affected {
            Some(n) if self.columns.is_empty() => format!("{} affected", count(n as usize, "row")),
            _ if self.truncated => format!("{} (limit reached)", count(self.rows.len(), "row")),
            _ => count(self.rows.len(), "row"),
        }
    }

    /// A one-line summary for a status bar: the outcome, a scan's cap and how long it took.
    #[must_use]
    pub fn summary(&self, elapsed: Duration) -> String {
        let what = match self.hits_left_out {
            Some(hits) => format!(
                "{} \u{b7} {} left out for the aggregations; \"size\": 0 skips them",
                self.outcome(),
                count(hits as usize, "hit")
            ),
            None => self.outcome(),
        };
        let timing = duration_text(elapsed);
        match self.scan_cap {
            Some(cap) => format!(
                "{what} \u{b7} only the first {} scanned; filter to narrow \u{b7} {timing}",
                grouped(cap)
            ),
            None => format!("{what} \u{b7} {timing}"),
        }
    }
}

fn count(n: usize, noun: &str) -> String {
    let plural = if n == 1 { "" } else { "s" };
    format!("{} {noun}{plural}", grouped(n as u64))
}

/// `n` for reading: thousands separated, at most `decimals` decimals, exponent form past a quadrillion.
pub(crate) fn readable(n: f64, decimals: usize) -> String {
    if !n.is_finite() || n.abs() >= 1e15 {
        return format!("{n:e}");
    }
    let text = format!("{:.*}", decimals, n.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let fraction = fraction.trim_end_matches('0');
    let whole = grouped(whole.parse().unwrap_or_default());
    let sign = if n < 0.0 && !text.trim_matches(['0', '.']).is_empty() {
        "-"
    } else {
        ""
    };
    if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}

/// `n` with thousands separated: "12,345".
#[must_use]
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, ch) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    grouped
}

/// "4 ms", "1.25 s": how long something took, as the app says it.
#[must_use]
pub fn duration_text(elapsed: Duration) -> String {
    let ms = elapsed.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", elapsed.as_secs_f64())
    }
}

/// `"name"` with embedded quotes doubled: a standard SQL quoted identifier.
#[must_use]
pub fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `SELECT * FROM "namespace"."table";`, the namespace left out when `None`.
#[must_use]
pub fn select_all(namespace: Option<&str>, table: &str) -> String {
    match namespace {
        Some(ns) => format!(
            "SELECT * FROM {}.{};",
            quote_identifier(ns),
            quote_identifier(table)
        ),
        None => format!("SELECT * FROM {};", quote_identifier(table)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_text_keeps_null_distinct() {
        assert_eq!(Value::Null.cell_text(), None);
        assert_eq!(
            Value::Text("NULL".into()).cell_text().as_deref(),
            Some("NULL")
        );
        assert_eq!(Value::Int(-7).cell_text().as_deref(), Some("-7"));
        assert_eq!(Value::Float(1.5).cell_text().as_deref(), Some("1.5"));
        assert_eq!(Value::Bool(true).cell_text().as_deref(), Some("true"));
        assert_eq!(
            Value::Float(f64::NEG_INFINITY).cell_text().as_deref(),
            Some("-Infinity")
        );
        assert_eq!(Value::Float(f64::NAN).cell_text().as_deref(), Some("NaN"));
    }

    #[test]
    fn bytes_show_as_hex_and_long_ones_are_cut() {
        assert_eq!(Value::Bytes(vec![]).cell_text().as_deref(), Some("0x"));
        assert_eq!(
            Value::Bytes(vec![0, 255]).cell_text().as_deref(),
            Some("0x00ff")
        );
        assert_eq!(
            Value::Bytes(b"ab\x01".to_vec()).cell_text().as_deref(),
            Some("0x616201")
        );
        let long = Value::Bytes(vec![0xab; 40])
            .cell_text()
            .unwrap()
            .into_owned();
        assert_eq!(long, format!("0x{}\u{2026}", "ab".repeat(32)));
    }

    #[test]
    fn bytes_holding_text_show_as_the_text() {
        let path = Value::Bytes(b"/Users/me/.config/app.toml".to_vec());
        assert_eq!(path.bytes_as_text(), Some("/Users/me/.config/app.toml"));
        assert_eq!(
            path.cell_text().as_deref(),
            Some("/Users/me/.config/app.toml")
        );
        let lines = Value::Bytes("caf\u{e9}\tb\nc".as_bytes().to_vec());
        assert_eq!(lines.bytes_as_text(), Some("caf\u{e9}\tb\nc"));
        assert_eq!(
            Value::Bytes(vec![0xff, 0xfe]).bytes_as_text(),
            None,
            "not UTF-8"
        );
        assert_eq!(Value::Bytes(vec![]).bytes_as_text(), None);
        assert_eq!(Value::Text("t".into()).bytes_as_text(), None);
    }

    #[test]
    fn summary_describes_rows_writes_and_limits() {
        let ms = Duration::from_millis(4);
        let rows = |n| vec![vec![Value::Null]; n];
        let select = ResultSet {
            columns: vec![Column {
                name: "x".into(),
                data_type: None,
            }],
            rows: rows(1),
            ..ResultSet::default()
        };
        assert_eq!(select.summary(ms), "1 row \u{b7} 4 ms");
        let limited = ResultSet {
            rows: rows(1234),
            truncated: true,
            ..select.clone()
        };
        assert_eq!(
            limited.summary(Duration::from_millis(1250)),
            "1,234 rows (limit reached) \u{b7} 1.25 s"
        );
        let write = ResultSet {
            rows_affected: Some(2),
            ..ResultSet::default()
        };
        assert_eq!(write.summary(ms), "2 rows affected \u{b7} 4 ms");
        assert_eq!(ResultSet::default().summary(ms), "0 rows \u{b7} 4 ms");
        let capped = ResultSet {
            scan_cap: Some(100_000),
            ..select
        };
        assert_eq!(
            capped.summary(ms),
            "1 row \u{b7} only the first 100,000 scanned; filter to narrow \u{b7} 4 ms"
        );
    }

    #[test]
    fn select_all_quotes_identifiers() {
        assert_eq!(select_all(None, "users"), "SELECT * FROM \"users\";");
        assert_eq!(
            select_all(Some("pub lic"), "we\"ird"),
            "SELECT * FROM \"pub lic\".\"we\"\"ird\";"
        );
    }
}
