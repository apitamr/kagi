//! Rows as an SVG picture of the grid, in the colours and font the caller gives.

use std::fmt::Write as _;

use super::{CellKind, is_number};
use crate::components::svg::escape;

/// The most rows a picture holds; past it, a last line says how many more.
pub const SVG_MAX_ROWS: usize = 1000;
const MAX_CHARS: usize = 40;
/// A monospace character's width, as a share of the font size.
const CHAR_WIDTH: f32 = 0.6;
/// A row's height, as a multiple of the font size.
const ROW_HEIGHT: f32 = 1.8;
/// Room on each side of a cell's text, as a multiple of the font size.
const PAD: f32 = 0.7;

/// The colours (CSS, as `#rrggbb`) and font an SVG export draws in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvgLook {
    /// Behind the rows.
    pub background: String,
    /// Behind the column names.
    pub header: String,
    /// The values.
    pub text: String,
    /// NULLs and the line saying how many rows were left out.
    pub muted: String,
    /// The lines between rows and columns.
    pub border: String,
    /// The font family, monospace (characters are measured as equal).
    pub font: String,
    /// The font size, in pixels.
    pub font_size: u16,
}

/// `text` on one line, cut with an ellipsis past [`MAX_CHARS`] characters.
pub(super) fn shown(text: &str) -> String {
    let line: String = text
        .chars()
        .map(|c| if c == '\n' { ' ' } else { c })
        .collect();
    if line.chars().count() > MAX_CHARS {
        let cut: String = line.chars().take(MAX_CHARS - 1).collect();
        format!("{cut}\u{2026}")
    } else {
        line
    }
}

/**
 * The picture of `rows` (each cell `None` for NULL) under `names`, with
 * `left_out` more rows not drawn.
 */
#[allow(clippy::cast_precision_loss)] // Counts of characters and rows.
pub(super) fn picture(
    look: &SvgLook,
    names: &[&str],
    kinds: &[CellKind],
    rows: &[Vec<Option<String>>],
    left_out: usize,
) -> String {
    let size = f32::from(look.font_size.max(1));
    let (char_width, row_height, pad) = (size * CHAR_WIDTH, size * ROW_HEIGHT, size * PAD);
    let shown_rows: Vec<Vec<Option<String>>> = rows
        .iter()
        .map(|row| row.iter().map(|cell| cell.as_deref().map(shown)).collect())
        .collect();
    let widths: Vec<f32> = names
        .iter()
        .enumerate()
        .map(|(ix, name)| {
            let widest = shown_rows
                .iter()
                .filter_map(|row| row.get(ix))
                .map(|cell| cell.as_deref().map_or(4, |text| text.chars().count()))
                .chain([shown(name).chars().count()])
                .max()
                .unwrap_or(0);
            widest as f32 * char_width + 2. * pad
        })
        .collect();
    let width: f32 = widths.iter().sum::<f32>().max(1.);
    let lines = shown_rows.len() + 1 + usize::from(left_out > 0);
    let height = lines as f32 * row_height;
    let baseline = f32::midpoint(row_height, size * 0.7);
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" font-family="{font}, monospace" font-size="{size}">
<rect width="{width}" height="{height}" fill="{background}"/>
<rect width="{width}" height="{row_height}" fill="{header}"/>
"#,
        font = escape(&look.font),
        background = escape(&look.background),
        header = escape(&look.header),
    );
    let cell = |svg: &mut String, x: f32, w: f32, y: f32, text: &str, color: &str, right: bool| {
        let (x, anchor) = if right {
            (x + w - pad, "end")
        } else {
            (x + pad, "start")
        };
        let _ = writeln!(
            svg,
            r#"<text x="{x}" y="{y}" fill="{}" text-anchor="{anchor}">{}</text>"#,
            escape(color),
            escape(text)
        );
    };
    let mut x = 0.;
    for (name, w) in names.iter().zip(&widths) {
        let _ = writeln!(
            svg,
            r#"<text x="{}" y="{baseline}" fill="{}" font-weight="bold">{}</text>"#,
            x + pad,
            escape(&look.text),
            escape(&shown(name))
        );
        x += w;
    }
    for (n, row) in shown_rows.iter().enumerate() {
        let y = (n + 1) as f32 * row_height;
        let mut x = 0.;
        for ((value, w), kind) in row.iter().zip(&widths).zip(kinds) {
            match value {
                Some(text) => {
                    let right =
                        matches!(kind, CellKind::Auto | CellKind::Number) && is_number(text);
                    cell(&mut svg, x, *w, y + baseline, text, &look.text, right);
                }
                None => cell(&mut svg, x, *w, y + baseline, "NULL", &look.muted, false),
            }
            x += w;
        }
    }
    if left_out > 0 {
        let y = (shown_rows.len() + 1) as f32 * row_height + baseline;
        let more = if left_out == 1 { "row" } else { "rows" };
        cell(
            &mut svg,
            0.,
            width,
            y,
            &format!("\u{2026} {left_out} more {more}"),
            &look.muted,
            false,
        );
    }
    grid_lines(
        &mut svg,
        &look.border,
        &widths,
        lines,
        shown_rows.len() + 1,
        row_height,
    );
    svg.push_str("</svg>\n");
    svg
}

#[allow(clippy::cast_precision_loss)] // Counts of rows.
fn grid_lines(
    svg: &mut String,
    color: &str,
    widths: &[f32],
    lines: usize,
    ruled: usize,
    row_height: f32,
) {
    let width: f32 = widths.iter().sum();
    let color = escape(color);
    for n in 1..lines {
        let y = n as f32 * row_height;
        let _ = writeln!(
            svg,
            r#"<line x1="0" y1="{y}" x2="{width}" y2="{y}" stroke="{color}"/>"#
        );
    }
    let bottom = ruled as f32 * row_height;
    let mut x = 0.;
    for w in widths.iter().take(widths.len().saturating_sub(1)) {
        x += w;
        let _ = writeln!(
            svg,
            r#"<line x1="{x}" y1="0" x2="{x}" y2="{bottom}" stroke="{color}"/>"#
        );
    }
}
