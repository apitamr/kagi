/*!
 * Turning rows into CSV, JSON, SQL `INSERT`, `GeoJSON`, Markdown, SVG or an Excel worksheet's
 * text, a piece at a time so the app can write it wherever it likes. No GPUI, no files.
 */

mod svg;
mod xlsx;

use std::sync::Arc;

use gpui::SharedString;

use crate::components::{NULL_CELL, Quoting, json_string};
pub use svg::{SVG_MAX_ROWS, SvgLook};
#[cfg(test)]
use xlsx::XLSX_MAX_CELL;
pub use xlsx::{XLSX_MAX_COLUMNS, XLSX_MAX_ROWS};

/// The file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// Delimited text.
    Csv,
    /// A JSON array of objects, or one object per line.
    Json,
    /// `INSERT` statements.
    SqlInserts,
    /**
     * A `GeoJSON` `FeatureCollection`: a feature per row, its [`CellKind::Geometry`] column as
     * the geometry and the rest as properties.
     */
    GeoJson,
    /// A Markdown table, for pasting into notes and pull requests.
    Markdown,
    /// A picture of the rows as a grid (up to [`SVG_MAX_ROWS`]).
    Svg,
    /**
     * An Excel workbook: the encoder writes its worksheet (up to [`XLSX_MAX_ROWS`]), which the
     * app packs as a zip with the workbook's other parts.
     */
    Excel,
}

impl ExportFormat {
    /// Every format, in the order the panel offers them.
    pub const ALL: [Self; 7] = [
        Self::Csv,
        Self::Excel,
        Self::Json,
        Self::SqlInserts,
        Self::GeoJson,
        Self::Markdown,
        Self::Svg,
    ];

    /// The name shown for it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::SqlInserts => "SQL inserts",
            Self::GeoJson => "GeoJSON",
            Self::Markdown => "Markdown",
            Self::Svg => "SVG image",
            Self::Excel => "Excel",
        }
    }

    /// A stable name, for select values.
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
            Self::SqlInserts => "sql",
            Self::GeoJson => "geojson",
            Self::Markdown => "md",
            Self::Svg => "svg",
            Self::Excel => "xlsx",
        }
    }

    pub(super) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.key() == key)
    }

    /// The usual file extension, which is also its key.
    #[must_use]
    pub fn extension(self) -> &'static str {
        self.key()
    }
}

/// How JSON is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonLayout {
    /// `[ {..}, {..} ]`.
    Array,
    /// One object per line (JSON Lines).
    Lines,
}

/// How identifiers are quoted in SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentQuote {
    /// `"name"`, as standard SQL and PostgreSQL.
    Double,
    /// `` `name` ``, as MySQL.
    Backtick,
}

/// What to write and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOptions {
    /// The format.
    pub format: ExportFormat,
    /// CSV: the field separator.
    pub delimiter: char,
    /// CSV: a first line with the column names.
    pub header: bool,
    /// CSV: quote every value that is not NULL.
    pub quote_all: bool,
    /// CSV: lines end in CRLF instead of LF.
    pub crlf: bool,
    /// CSV: what a NULL is written as (default empty).
    pub null_text: String,
    /// JSON: the layout.
    pub json: JsonLayout,
    /// SQL: the table name, `schema.table` allowed.
    pub table: String,
    /// SQL: how identifiers are quoted.
    pub ident_quote: IdentQuote,
    /// SQL: rows per `INSERT` (at least 1).
    pub rows_per_insert: usize,
    /// SVG: its colours and font (shared: options are copied around).
    pub svg: Arc<SvgLook>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Csv,
            delimiter: ',',
            header: true,
            quote_all: false,
            crlf: false,
            null_text: String::new(),
            json: JsonLayout::Array,
            table: "table_name".into(),
            ident_quote: IdentQuote::Double,
            rows_per_insert: 1,
            svg: Arc::default(),
        }
    }
}

/// What a column holds, so JSON and SQL write its values as that type, not guessed from text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CellKind {
    /// Unknown: text that reads as a number is written as one.
    #[default]
    Auto,
    /// Always a string, even `42`.
    Text,
    /// A number when the text is one (`NaN` and the like stay strings).
    Number,
    /// `true` / `false` written bare; anything else as a string.
    Boolean,
    /// JSON text, embedded as-is in JSON output (a string in SQL).
    Json,
    /// A `GeoJSON` geometry object's text, embedded as-is; the first such column is the feature's.
    Geometry,
}

/**
 * Encodes rows one at a time: [`Self::begin`], a [`Self::row`] per row,
 * then [`Self::finish`]; write each returned piece in order.
 */
#[derive(Debug)]
pub struct RowEncoder {
    options: ExportOptions,
    names: Vec<SharedString>,
    indexes: Vec<usize>,
    kinds: Vec<CellKind>,
    rows: usize,
    batch: Vec<String>,
    /// SVG: the rows kept to measure the columns by, up to [`SVG_MAX_ROWS`].
    kept: Vec<Vec<Option<String>>>,
}

impl RowEncoder {
    /**
     * An encoder for the columns `selected` (indexes into `columns`, in the
     * order to write them; indexes past the end are ignored).
     */
    #[must_use]
    pub fn new(options: ExportOptions, columns: &[SharedString], selected: &[usize]) -> Self {
        let indexes: Vec<usize> = selected
            .iter()
            .copied()
            .filter(|ix| *ix < columns.len())
            .collect();
        Self {
            names: indexes.iter().map(|ix| columns[*ix].clone()).collect(),
            kinds: vec![CellKind::Auto; indexes.len()],
            indexes,
            options,
            rows: 0,
            batch: Vec::new(),
            kept: Vec::new(),
        }
    }

    /**
     * What each column holds, by index into the full row; columns past
     * the end of `kinds` stay [`CellKind::Auto`].
     */
    #[must_use]
    pub fn kinds(mut self, kinds: &[CellKind]) -> Self {
        self.kinds = self
            .indexes
            .iter()
            .map(|ix| kinds.get(*ix).copied().unwrap_or_default())
            .collect();
        self
    }

    /**
     * Whether the format holds no more rows: an Excel sheet with its last
     * row written. What follows would be left out, so the app stops.
     */
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.options.format == ExportFormat::Excel && self.rows + 1 >= XLSX_MAX_ROWS
    }

    /// How many rows were given to [`Self::row`].
    #[must_use]
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The text before the first row.
    pub fn begin(&mut self) -> String {
        match self.options.format {
            ExportFormat::Csv if self.options.header => {
                let cells: Vec<&str> = self.names.iter().map(AsRef::as_ref).collect();
                let mut line = self.csv_line(cells.into_iter().map(Some));
                line.push_str(self.eol());
                line
            }
            ExportFormat::Json if self.options.json == JsonLayout::Array => "[".into(),
            ExportFormat::GeoJson => r#"{"type":"FeatureCollection","features":["#.into(),
            ExportFormat::Markdown => {
                let names: Vec<String> = self.names.iter().map(|n| markdown_cell(n)).collect();
                // Numbers right-aligned, as spreadsheets show them.
                let rule: Vec<&str> = self
                    .kinds
                    .iter()
                    .map(|kind| {
                        if *kind == CellKind::Number {
                            "---:"
                        } else {
                            "---"
                        }
                    })
                    .collect();
                format!("| {} |\n| {} |\n", names.join(" | "), rule.join(" | "))
            }
            ExportFormat::Excel => {
                let names: Vec<&str> = self.names.iter().map(AsRef::as_ref).collect();
                xlsx::begin(&names)
            }
            _ => String::new(),
        }
    }

    /**
     * The text for a full row of cells (`NULL_CELL` is NULL). May be empty:
     * SQL batches rows until `rows_per_insert` are in.
     */
    pub fn row(&mut self, cells: &[SharedString]) -> String {
        let chosen: Vec<Option<&str>> = self
            .indexes
            .iter()
            .map(|ix| {
                cells
                    .get(*ix)
                    .map(AsRef::as_ref)
                    .filter(|c| *c != NULL_CELL)
            })
            .collect();
        let first = self.rows == 0;
        self.rows += 1;
        match self.options.format {
            ExportFormat::Csv => {
                let mut line = self.csv_line(chosen.into_iter());
                line.push_str(self.eol());
                line
            }
            ExportFormat::Json => {
                let object = self.json_object(&chosen);
                match self.options.json {
                    JsonLayout::Array => format!("{}\n  {object}", if first { "" } else { "," }),
                    JsonLayout::Lines => format!("{object}\n"),
                }
            }
            ExportFormat::GeoJson => {
                format!(
                    "{}\n  {}",
                    if first { "" } else { "," },
                    self.feature(&chosen)
                )
            }
            ExportFormat::Markdown => {
                let cells: Vec<String> = chosen
                    .iter()
                    .map(|cell| cell.map_or_default(markdown_cell))
                    .collect();
                format!("| {} |\n", cells.join(" | "))
            }
            // The names' row is the first of the sheet's.
            ExportFormat::Excel if self.rows < XLSX_MAX_ROWS => xlsx::row(&chosen, &self.kinds),
            ExportFormat::Excel => String::new(),
            ExportFormat::Svg => {
                if self.kept.len() < SVG_MAX_ROWS {
                    // Cut now: only the cut text is drawn.
                    self.kept
                        .push(chosen.iter().map(|cell| cell.map(svg::shown)).collect());
                }
                String::new()
            }
            ExportFormat::SqlInserts => {
                let values: Vec<String> = chosen
                    .iter()
                    .zip(&self.kinds)
                    .map(|(cell, kind)| sql_value(*cell, *kind))
                    .collect();
                self.batch.push(format!("({})", values.join(", ")));
                if self.batch.len() >= self.options.rows_per_insert.max(1) {
                    self.flush_batch()
                } else {
                    String::new()
                }
            }
        }
    }

    /// The text after the last row.
    pub fn finish(&mut self) -> String {
        match self.options.format {
            ExportFormat::Json if self.options.json == JsonLayout::Array => "\n]\n".into(),
            ExportFormat::GeoJson => "\n]}\n".into(),
            ExportFormat::SqlInserts => self.flush_batch(),
            ExportFormat::Excel => xlsx::finish().into(),
            ExportFormat::Svg => {
                let names: Vec<&str> = self.names.iter().map(AsRef::as_ref).collect();
                let left_out = self.rows.saturating_sub(self.kept.len());
                svg::picture(&self.options.svg, &names, &self.kinds, &self.kept, left_out)
            }
            _ => String::new(),
        }
    }

    fn eol(&self) -> &'static str {
        if self.options.crlf { "\r\n" } else { "\n" }
    }

    fn csv_line<'a>(&self, cells: impl Iterator<Item = Option<&'a str>>) -> String {
        let delimiter = self.options.delimiter;
        let mut line = String::new();
        for (n, cell) in cells.enumerate() {
            if n > 0 {
                line.push(delimiter);
            }
            match cell {
                None => line.push_str(&self.options.null_text),
                Some(text) => {
                    let needs =
                        self.options.quote_all || text.contains([delimiter, '"', '\n', '\r']);
                    if needs {
                        line.push('"');
                        line.push_str(&text.replace('"', "\"\""));
                        line.push('"');
                    } else {
                        line.push_str(text);
                    }
                }
            }
        }
        line
    }

    fn json_object(&self, cells: &[Option<&str>]) -> String {
        let fields: Vec<String> = self
            .names
            .iter()
            .zip(cells.iter().zip(&self.kinds))
            .map(|(name, (cell, kind))| {
                format!("{}: {}", json_string(name), json_value(*cell, *kind))
            })
            .collect();
        format!("{{{}}}", fields.join(", "))
    }

    fn feature(&self, cells: &[Option<&str>]) -> String {
        let geometry = self.kinds.iter().position(|k| *k == CellKind::Geometry);
        let properties: Vec<String> = self
            .names
            .iter()
            .zip(cells.iter().zip(&self.kinds))
            .enumerate()
            .filter(|(ix, _)| Some(*ix) != geometry)
            .map(|(_, (name, (cell, kind)))| {
                format!("{}: {}", json_string(name), json_value(*cell, *kind))
            })
            .collect();
        let geometry = geometry
            .and_then(|ix| cells.get(ix).copied().flatten())
            .unwrap_or("null");
        format!(
            r#"{{"type": "Feature", "geometry": {geometry}, "properties": {{{}}}}}"#,
            properties.join(", ")
        )
    }

    fn flush_batch(&mut self) -> String {
        if self.batch.is_empty() {
            return String::new();
        }
        let columns: Vec<String> = self
            .names
            .iter()
            .map(|n| quote_ident(n, self.options.ident_quote))
            .collect();
        let table: Vec<String> = self
            .options
            .table
            .split('.')
            .map(|part| quote_ident(part, self.options.ident_quote))
            .collect();
        let text = format!(
            "INSERT INTO {} ({}) VALUES\n  {};\n",
            table.join("."),
            columns.join(", "),
            self.batch.join(",\n  ")
        );
        self.batch.clear();
        text
    }
}

/// Whether `text` is a JSON number (and so a plain SQL number too).
#[must_use]
pub fn is_number(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    if bytes.first() == Some(&b'-') {
        i += 1;
    }
    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let int = digits(i);
    if int == 0 || (bytes[i] == b'0' && int > 1) {
        return false;
    }
    i += int;
    if bytes.get(i) == Some(&b'.') {
        let frac = digits(i + 1);
        if frac == 0 {
            return false;
        }
        i += 1 + frac;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let exp = digits(i);
        if exp == 0 {
            return false;
        }
        i += exp;
    }
    i == bytes.len()
}

fn json_value(cell: Option<&str>, kind: CellKind) -> String {
    let Some(text) = cell else {
        return "null".into();
    };
    match kind {
        CellKind::Auto | CellKind::Number if is_number(text) => text.into(),
        CellKind::Boolean if matches!(text, "true" | "false") => text.into(),
        CellKind::Json if is_json(text) => text.into(),
        CellKind::Geometry => text.into(),
        _ => json_string(text),
    }
}

/// Whether `text` is one JSON value, so plain text in a JSON column doesn't break the file.
fn is_json(text: &str) -> bool {
    let text = text.trim();
    /*
     * `pretty_json` takes only containers. An array alone would take `1, 2`
     * and an object alone `1, "k": 2`; no list of more than one passes both.
     */
    let pretty = crate::components::pretty_json;
    pretty(&format!("[{text}]")).is_some() && pretty(&format!("{{\"v\":{text}}}")).is_some()
}

fn markdown_cell(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "<br>")
        .replace(['\n', '\r'], "<br>")
}

fn sql_value(cell: Option<&str>, kind: CellKind) -> String {
    let Some(text) = cell else {
        return "NULL".into();
    };
    match kind {
        CellKind::Auto | CellKind::Number if is_number(text) => text.into(),
        CellKind::Boolean if matches!(text, "true" | "false") => text.to_uppercase(),
        _ => format!("'{}'", text.replace('\'', "''")),
    }
}

fn quote_ident(name: &str, quote: IdentQuote) -> String {
    let quoting = match quote {
        IdentQuote::Double => Quoting::Double,
        IdentQuote::Backtick => Quoting::Backtick,
    };
    quoting.identifier(name)
}

/// How an [`export_rows`] run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportStatus {
    /// Every row was written, with the footer.
    Done,
    /// `progress` asked to stop; the footer was not written.
    Cancelled,
}

/**
 * Writes `rows` through `write`, a piece at a time. After each row `progress` gets the number
 * written so far and says whether to go on. Returns how it ended and how many rows went out.
 *
 * # Errors
 * The first error `write` returns.
 */
pub fn export_rows<E>(
    options: ExportOptions,
    columns: &[SharedString],
    selected: &[usize],
    rows: impl IntoIterator<Item = Vec<SharedString>>,
    mut write: impl FnMut(&str) -> Result<(), E>,
    mut progress: impl FnMut(usize) -> bool,
) -> Result<(ExportStatus, usize), E> {
    let mut encoder = RowEncoder::new(options, columns, selected);
    let head = encoder.begin();
    if !head.is_empty() {
        write(&head)?;
    }
    for row in rows {
        if encoder.is_full() {
            break;
        }
        let piece = encoder.row(&row);
        if !piece.is_empty() {
            write(&piece)?;
        }
        if !progress(encoder.rows()) {
            return Ok((ExportStatus::Cancelled, encoder.rows()));
        }
    }
    let tail = encoder.finish();
    if !tail.is_empty() {
        write(&tail)?;
    }
    Ok((ExportStatus::Done, encoder.rows()))
}

#[cfg(test)]
mod tests;
