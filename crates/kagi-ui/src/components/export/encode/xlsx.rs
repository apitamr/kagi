/*!
 * An Excel workbook's one worksheet, as the XML the app writes into the `.xlsx` package.
 * No shared strings table, so rows stream out one at a time.
 */

use super::{CellKind, is_number};

/// The most rows a worksheet holds, the column names' row included.
pub const XLSX_MAX_ROWS: usize = 1_048_576;
/// The most columns a worksheet holds; those after are left out.
pub const XLSX_MAX_COLUMNS: usize = 16_384;
/// The most characters a cell holds, counted in UTF-16 as Excel does; longer text is cut.
pub const XLSX_MAX_CELL: usize = 32_767;

/// The worksheet up to its rows: the column names, frozen above them.
pub(super) fn begin(names: &[&str]) -> String {
    let mut sheet = String::from(concat!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
        r#"<sheetViews><sheetView workbookViewId="0">"#,
        r#"<pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/>"#,
        "</sheetView></sheetViews><sheetData><row>"
    ));
    for name in names.iter().take(XLSX_MAX_COLUMNS) {
        sheet.push_str(r#"<c t="inlineStr" s="1">"#);
        push_text(&mut sheet, name);
        sheet.push_str("</c>");
    }
    sheet.push_str("</row>");
    sheet
}

/// One row: each cell as its kind says, NULL an empty cell.
pub(super) fn row(cells: &[Option<&str>], kinds: &[CellKind]) -> String {
    let mut row = String::from("<row>");
    for (cell, kind) in cells.iter().zip(kinds).take(XLSX_MAX_COLUMNS) {
        match (*cell, kind) {
            (None, _) => row.push_str("<c/>"),
            (Some(text), CellKind::Auto | CellKind::Number) if is_exact_number(text) => {
                row.push_str("<c><v>");
                row.push_str(text);
                row.push_str("</v></c>");
            }
            (Some(text @ ("true" | "false")), CellKind::Boolean) => {
                row.push_str(r#"<c t="b"><v>"#);
                row.push(if text == "true" { '1' } else { '0' });
                row.push_str("</v></c>");
            }
            (Some(text), _) => {
                row.push_str(r#"<c t="inlineStr">"#);
                push_text(&mut row, text);
                row.push_str("</c>");
            }
        }
    }
    row.push_str("</row>");
    row
}

/// The worksheet after its rows.
pub(super) fn finish() -> &'static str {
    "</sheetData></worksheet>"
}

/**
 * A number Excel holds without losing a digit: its doubles keep 15, so
 * a longer one (an id, a bank number) stays text.
 */
fn is_exact_number(text: &str) -> bool {
    if !is_number(text) {
        return false;
    }
    let digits = text
        .split(['e', 'E'])
        .next()
        .unwrap_or_default()
        .trim_start_matches(['-', '0', '.'])
        .chars()
        .filter(char::is_ascii_digit)
        .count();
    digits <= 15 && text.parse::<f64>().is_ok_and(f64::is_finite)
}

fn push_text(out: &mut String, text: &str) {
    out.push_str(r#"<is><t xml:space="preserve">"#);
    let mut length = 0;
    for c in text.chars() {
        length += c.len_utf16();
        if length > XLSX_MAX_CELL {
            break;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' | '\n' | '\r' => out.push(c),
            // Not characters XML 1.0 holds.
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out.push_str("</t></is>");
}
