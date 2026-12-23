/*!
 * "Copy as": a grid's selected cells to the clipboard as text formats or a
 * picture. Values are copied whole as loaded (bytes uncut), or as edited.
 */

use std::{borrow::Cow, rc::Rc, sync::Arc};

use gpui::{App, ClipboardItem, Entity, Image, ImageFormat, SharedString, WeakEntity, Window};
use kagi_core::{CopyFormat, Dialect, ExportKind, ResultSet, column_kinds, in_list};
use ui::{
    CellKind, DEFAULT_CELL, ExportFormat, ExportOptions, IdentQuote, NULL_CELL, RowEncoder,
    SvgLook, prelude::*, svg_look, svg_to_png,
};

use super::save_as::PICTURE_SCALE;
use crate::views::workspace::panes::results::loaded_value;

/// Reads the result a grid shows now.
pub type ShownResult = Rc<dyn Fn(&App) -> Option<Arc<ResultSet>>>;

/**
 * What a grid's cells are copied from; the result is read when an item is
 * picked, since a table tab's grid outlives its pages.
 */
#[derive(Clone)]
pub struct CopySource {
    /// The result the grid shows.
    pub result: ShownResult,
    /// The session's SQL, if it speaks SQL.
    pub dialect: Option<Dialect>,
    /// The table `INSERT`s go into, `schema.table` or a bare name.
    pub table: SharedString,
}

impl CopySource {
    /// A result that never changes, e.g. a script statement's.
    pub fn fixed(result: Arc<ResultSet>, dialect: Option<Dialect>, table: SharedString) -> Self {
        Self {
            result: Rc::new(move |_| Some(result.clone())),
            dialect,
            table,
        }
    }

    /// The menu's "Copy as" items for `grid`: one per text format, then a picture.
    pub fn items(&self, grid: &WeakEntity<Table>) -> Vec<MenuItem> {
        let text = CopyFormat::ALL
            .into_iter()
            .filter(|format| self.dialect.is_some() || !format.is_sql())
            .map(|format| {
                let (grid, source) = (grid.clone(), self.clone());
                MenuItem::new(format.label()).on_select(move |window, cx| {
                    let text = grid
                        .upgrade()
                        .and_then(|grid| source.text(&grid, format, cx));
                    let toast = match text {
                        Some(text) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            Toast::new(format!("Copied as {}", format.label()))
                                .variant(ToastVariant::Success)
                        }
                        None => nothing_selected(),
                    };
                    window.push_toast(cx, toast);
                })
            });
        let image = {
            let (grid, source) = (grid.clone(), self.clone());
            MenuItem::new("Image").on_select(move |window, cx| match grid.upgrade() {
                Some(grid) => source.copy_image(&grid, window, cx),
                None => {
                    window.push_toast(cx, nothing_selected());
                }
            })
        };
        text.chain([image]).collect()
    }

    /// `grid`'s selected cells (or the cell in front) as `format`.
    pub fn text(&self, grid: &Entity<Table>, format: CopyFormat, cx: &App) -> Option<String> {
        let result = (self.result)(cx)?;
        let picked = picked(grid.read(cx), &result)?;
        let encoded = |format| picked.encode(format, self, Arc::default());
        match format {
            CopyFormat::Csv => Some(encoded(ExportFormat::Csv)),
            CopyFormat::Json => Some(encoded(ExportFormat::Json)),
            CopyFormat::Inserts => Some(encoded(ExportFormat::SqlInserts)),
            CopyFormat::Markdown => Some(encoded(ExportFormat::Markdown)),
            CopyFormat::InList => {
                in_list(self.dialect?, &picked.names, &picked.kinds, &picked.cells)
            }
        }
    }

    /// `grid`'s selected cells (or the cell in front) as an SVG in this theme's look.
    pub fn picture(&self, grid: &Entity<Table>, cx: &App) -> Option<String> {
        let result = (self.result)(cx)?;
        let picked = picked(grid.read(cx), &result)?;
        Some(picked.encode(ExportFormat::Svg, self, Arc::new(svg_look(cx))))
    }

    /// Puts a PNG of `grid`'s selected cells (or the cell in front) on the clipboard.
    pub fn copy_image(&self, grid: &Entity<Table>, window: &mut Window, cx: &mut App) {
        let Some(svg) = self.picture(grid, cx) else {
            window.push_toast(cx, nothing_selected());
            return;
        };
        let png = cx
            .background_executor()
            .spawn(async move { svg_to_png(&svg, PICTURE_SCALE) });
        window
            .spawn(cx, async move |cx| {
                let toast = match png.await {
                    Ok(bytes) => {
                        let image = Image::from_bytes(ImageFormat::Png, bytes);
                        cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_image(&image)))
                            .ok();
                        Toast::new("Copied as an image").variant(ToastVariant::Success)
                    }
                    Err(error) => Toast::new("Couldn't draw the picture")
                        .description(error.to_string())
                        .variant(ToastVariant::Destructive),
                };
                cx.update(|window, cx| window.push_toast(cx, toast)).ok();
            })
            .detach();
    }
}

fn nothing_selected() -> Toast {
    Toast::new("Select cells to copy")
}

/// The cells a copy takes; a `None` value is NULL.
struct Picked<'a> {
    names: Vec<&'a str>,
    kinds: Vec<ExportKind>,
    cells: Vec<Vec<Option<String>>>,
}

fn picked<'a>(grid: &Table, result: &'a ResultSet) -> Option<Picked<'a>> {
    let (rows, columns) = if let Some(range) = grid.selected_range() {
        (range.rows, range.columns)
    } else {
        let (row, column) = grid.cursor_cell()?;
        (vec![row], vec![column])
    };
    /*
     * A cell or column the grid doesn't have refuses the copy: written as
     * NULL it could make an IN list match other rows.
     */
    let cells: Vec<Vec<Option<String>>> = rows
        .iter()
        .map(|&row| {
            let shown = grid.row(row)?;
            columns
                .iter()
                .map(|&column| Some(cell_text(row, column, shown.get(column)?, result)))
                .collect()
        })
        .collect::<Option<_>>()?;
    let names: Vec<&str> = columns
        .iter()
        .map(|&ix| result.columns.get(ix).map(|c| c.name.as_str()))
        .collect::<Option<_>>()?;
    let all_kinds = column_kinds(&result.columns, &result.rows);
    let kinds: Vec<ExportKind> = columns
        .iter()
        .map(|&ix| all_kinds.get(ix).copied().unwrap_or(ExportKind::Text))
        .collect();
    Some(Picked {
        names,
        kinds,
        cells,
    })
}

impl Picked<'_> {
    fn encode(&self, format: ExportFormat, source: &CopySource, svg: Arc<SvgLook>) -> String {
        let names: Vec<SharedString> = self.names.iter().map(|&n| n.to_owned().into()).collect();
        let options = ExportOptions {
            format,
            table: source.table.to_string(),
            ident_quote: match source.dialect {
                Some(Dialect::Mysql) => IdentQuote::Backtick,
                _ => IdentQuote::Double,
            },
            svg,
            ..ExportOptions::default()
        };
        let kinds: Vec<CellKind> = self.kinds.iter().map(|&kind| cell_kind(kind)).collect();
        let all: Vec<usize> = (0..names.len()).collect();
        let mut encoder = RowEncoder::new(options, &names, &all).kinds(&kinds);
        let mut text = encoder.begin();
        for row in &self.cells {
            let row: Vec<SharedString> = row
                .iter()
                .map(|cell| {
                    cell.as_deref()
                        .map_or(NULL_CELL.into(), |c| c.to_owned().into())
                })
                .collect();
            text.push_str(&encoder.row(&row));
        }
        text.push_str(&encoder.finish());
        text
    }
}

/// The export encoder's kind for a column kind.
pub(in crate::views::workspace) fn cell_kind(kind: ExportKind) -> CellKind {
    match kind {
        ExportKind::Text => CellKind::Text,
        ExportKind::Number => CellKind::Number,
        ExportKind::Boolean => CellKind::Boolean,
        ExportKind::Json => CellKind::Json,
    }
}

/// `None` for NULL (and a new row's DEFAULT, which has no value yet).
fn cell_text(
    row: usize,
    column: usize,
    shown: &SharedString,
    result: &ResultSet,
) -> Option<String> {
    if let Some(value) = loaded_value(row, column, shown, result) {
        return value.export_text().map(Cow::into_owned);
    }
    (*shown != NULL_CELL && *shown != DEFAULT_CELL).then(|| shown.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::workspace::panes::results::value_cell;
    use kagi_core::{Column, Value};

    fn result() -> ResultSet {
        ResultSet {
            columns: vec![
                Column {
                    name: "id".into(),
                    data_type: None,
                },
                Column {
                    name: "data".into(),
                    data_type: None,
                },
            ],
            rows: vec![vec![Value::Int(1), Value::Bytes(vec![0xab; 40])]],
            ..ResultSet::default()
        }
    }

    #[test]
    fn cells_copy_whole_or_as_edited() {
        let result = result();
        let bytes = &result.rows[0][1];
        assert_eq!(
            cell_text(0, 1, &value_cell(bytes), &result),
            Some(format!("0x{}", "ab".repeat(40))),
            "bytes the grid cuts copy whole"
        );
        assert_eq!(cell_text(0, 0, &"2".into(), &result).as_deref(), Some("2"));
        assert_eq!(cell_text(0, 0, &NULL_CELL.into(), &result), None);
        assert_eq!(cell_text(3, 0, &DEFAULT_CELL.into(), &result), None);
        assert_eq!(
            cell_text(3, 0, &"new".into(), &result).as_deref(),
            Some("new")
        );
    }

    fn one_row() -> Picked<'static> {
        Picked {
            names: vec!["id", "data"],
            kinds: vec![ExportKind::Number, ExportKind::Text],
            cells: vec![vec![Some("1".to_owned()), None]],
        }
    }

    #[test]
    fn a_picture_draws_the_cells_in_the_given_look() {
        let source = CopySource::fixed(Arc::new(result()), None, "t".into());
        let look = Arc::new(SvgLook {
            text: "#123456".into(),
            ..SvgLook::default()
        });
        let svg = one_row().encode(ExportFormat::Svg, &source, look);
        assert!(svg.starts_with("<svg") && svg.contains("#123456"), "{svg}");
        assert!(svg.contains(">NULL<"));
        assert!(svg_to_png(&svg, PICTURE_SCALE).is_ok());
    }

    #[test]
    fn rows_encode_with_their_kinds() {
        let source = CopySource::fixed(Arc::new(result()), Some(Dialect::Mysql), "t".into());
        let encoded = |format| one_row().encode(format, &source, Arc::default());
        assert_eq!(
            encoded(ExportFormat::SqlInserts),
            "INSERT INTO `t` (`id`, `data`) VALUES\n  (1, NULL);\n"
        );
        assert_eq!(encoded(ExportFormat::Csv), "id,data\n1,\n");
    }
}
