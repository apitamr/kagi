//! A result set as a grid, read-only or editable.

use crate::state::app_settings;
use crate::views::workspace::io::copy_as::CopySource;
use std::{cell::Cell, rc::Rc};

use gpui::{App, Context, Entity, Focusable, SharedString, WeakEntity, Window, px};
use kagi_core::{CellInput, EditTarget, GridDensity, ResultSet, SelectionSummary, Value};
use ui::{
    Column as GridColumn, Command, CommandPalette, CommandPaletteEvent, NULL_CELL, prelude::*,
};

const COLUMN_WIDTH: f32 = 160.;

/// An extra item for a cell's menu, given what was right-clicked; `None` adds nothing.
pub type CellMenu = Rc<dyn Fn(&TableMenuTarget, &App) -> Option<MenuItem>>;

/// Binary data shows as a cut hex preview that must not be edited and written back.
fn binary_column(result: &ResultSet, ix: usize) -> bool {
    result.rows.iter().any(|row| {
        row.get(ix)
            .is_some_and(|v| matches!(v, Value::Bytes(_)) && v.bytes_as_text().is_none())
    })
}

/// Whether column `ix`'s cells can't be edited: binary data, or a document's `_id`.
pub fn fixed_column(result: &ResultSet, ix: usize) -> bool {
    binary_column(result, ix)
        || (result.documents.is_some()
            && result
                .columns
                .get(ix)
                .is_some_and(|column| column.name == "_id"))
}

/// A compact data grid of `rows` under `result`'s columns; with `editable`, cells take edits.
pub fn results_table(
    result: &ResultSet,
    rows: Vec<Vec<SharedString>>,
    editable: Option<&EditTarget>,
    cell_menu: Option<CellMenu>,
    copy: CopySource,
    cx: &mut Context<Table>,
) -> Table {
    looking(Look::Rows, result, rows, editable, cell_menu, copy, cx)
}

/// How a grid draws its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// As a database's rows: every column, its text as it is.
    Rows,
    /// As a file browser lists files (see [`super::files_look`]).
    Files,
}

/// [`results_table`] drawn as `look` says.
pub fn looking(
    look: Look,
    result: &ResultSet,
    rows: Vec<Vec<SharedString>>,
    editable: Option<&EditTarget>,
    cell_menu: Option<CellMenu>,
    copy: CopySource,
    cx: &mut Context<Table>,
) -> Table {
    let columns = result
        .columns
        .iter()
        .enumerate()
        .map(|(ix, column)| {
            let grid = GridColumn::new(column.name.clone())
                .width(px(COLUMN_WIDTH))
                .sortable();
            let grid = match look {
                Look::Rows => grid,
                Look::Files => super::files_look::column(&column.name, grid),
            };
            match editable.and_then(|target| target.columns.get(ix)) {
                _ if fixed_column(result, ix) => grid,
                Some(def) if def.nullable => grid.editable().nullable(),
                Some(_) => grid.editable(),
                None => grid,
            }
        })
        .collect();
    let menu = column_menu(cx.weak_entity(), cell_menu, copy);
    Table::new(columns, cx)
        .with_size(look.size(cx))
        .borderless(true)
        .focus_ring(false)
        .resizable_columns(true)
        .multi_select(true)
        .cell_ranges(true)
        // A file list: a click takes the file, not one of its cells.
        .whole_rows(look == Look::Files)
        .row_numbers(look == Look::Rows)
        .mark_empty(true)
        // A file list: rows that end where they end, no grid lines.
        .striped(look == Look::Rows)
        .fill_rows(look == Look::Rows)
        .column_lines(look == Look::Rows)
        .empty_text(match look {
            Look::Rows => "No results.",
            Look::Files => "This folder is empty.",
        })
        .hidden_columns(match look {
            Look::Rows => Vec::new(),
            Look::Files => super::files_look::hidden(result),
        })
        .context_menu(menu)
        .rows(rows)
}

impl Look {
    /// The grid's row size: a file list's always compact, rows follow the preference.
    pub fn size(self, cx: &App) -> Size {
        match self {
            Look::Rows => grid_size(cx),
            Look::Files => Size::XSmall,
        }
    }
}

/// The grids' row size for the density preference.
pub fn grid_size(cx: &App) -> Size {
    match app_settings::grid_density(cx) {
        GridDensity::Compact => Size::XSmall,
        GridDensity::Regular => Size::Small,
    }
}

fn column_menu(
    table: WeakEntity<Table>,
    cell_menu: Option<CellMenu>,
    copy: CopySource,
) -> impl Fn(ContextMenu, &TableMenuTarget, &mut Window, &mut App) -> ContextMenu + 'static {
    /*
     * The builder runs while the table draws, so it can't read the table;
     * the items keep the count here instead.
     */
    let frozen = Rc::new(Cell::new(0));
    move |menu, target, _, cx| {
        let column = target.column;
        let menu = match cell_menu.as_ref().and_then(|extra| extra(target, cx)) {
            Some(item) => menu.item(item).separator(),
            None => menu,
        };
        let menu = menu.label("Copy as").items(copy.items(&table)).separator();
        let act = |f: fn(&mut Table, usize, &mut Window, &mut Context<Table>)| {
            let table = table.clone();
            move |window: &mut Window, cx: &mut App| {
                table
                    .update(cx, |table, cx| f(table, column, window, cx))
                    .ok();
            }
        };
        let freeze = {
            let (table, frozen) = (table.clone(), frozen.clone());
            move |count: usize| {
                let (table, frozen) = (table.clone(), frozen.clone());
                move |_: &mut Window, cx: &mut App| {
                    frozen.set(count);
                    table
                        .update(cx, |table, cx| table.set_frozen_columns(count, cx))
                        .ok();
                }
            }
        };
        let menu = menu.item(
            MenuItem::new("Freeze up to this column")
                .icon(IconName::Pin)
                .on_select(freeze(column + 1)),
        );
        let menu = if frozen.get() > 0 {
            menu.item(
                MenuItem::new("Unfreeze columns")
                    .icon(IconName::PinOff)
                    .on_select(freeze(0)),
            )
        } else {
            menu
        };
        menu.separator()
            .item(
                MenuItem::new("Fit column width")
                    .icon(IconName::Columns)
                    .on_select(act(Table::fit_column)),
            )
            .separator()
            .item(
                MenuItem::new("Sort ascending")
                    .icon(IconName::ArrowUp)
                    .on_select(act(|t, col, _, cx| {
                        t.sort_by(col, SortDirection::Ascending, cx);
                    })),
            )
            .item(
                MenuItem::new("Sort descending")
                    .icon(IconName::ArrowDown)
                    .on_select(act(|t, col, _, cx| {
                        t.sort_by(col, SortDirection::Descending, cx);
                    })),
            )
    }
}

/// What the grid's selected cells add up to; `None` for one cell or none.
pub fn selection_label(grid: &Table) -> Option<SharedString> {
    let range = grid.selected_range()?;
    let cells = range.rows.iter().flat_map(|row| {
        let shown = grid.row(*row);
        range.columns.iter().map(move |column| {
            shown
                .and_then(|cells| cells.get(*column))
                .filter(|text| text.as_ref() != NULL_CELL)
                .map(SharedString::as_ref)
        })
    });
    SelectionSummary::of(cells).label().map(Into::into)
}

/// The grid text of a loaded value.
pub fn value_cell(value: &Value) -> SharedString {
    value
        .cell_text()
        .map_or(NULL_CELL.into(), |text| text.into_owned().into())
}

/// Cell `row`, `column`'s loaded value while the grid still shows it as `shown`.
pub fn loaded_value<'a>(
    row: usize,
    column: usize,
    shown: &str,
    result: &'a ResultSet,
) -> Option<&'a Value> {
    result
        .rows
        .get(row)
        .and_then(|row| row.get(column))
        .filter(|value| value_cell(value) == shown)
}

/// The grid text of an edited value.
pub fn input_cell(input: &CellInput) -> SharedString {
    input
        .as_deref()
        .map_or(NULL_CELL.into(), |text| text.to_owned().into())
}

/// An edited grid text as a value: the NULL marker is NULL.
pub fn cell_input(text: &str) -> CellInput {
    (text != NULL_CELL).then(|| text.to_owned())
}

/// The grid rows of a result as loaded.
pub fn loaded_rows(result: &ResultSet) -> Vec<Vec<SharedString>> {
    result
        .rows
        .iter()
        .map(|row| row.iter().map(value_cell).collect())
        .collect()
}

/// Opens a palette of `grid`'s shown columns; the one picked gets the cell cursor.
pub fn go_to_column(grid: &Entity<Table>, window: &mut Window, cx: &mut App) {
    if grid.read(cx).row_count() == 0 {
        window.push_toast(cx, Toast::new("No rows to go to a column in"));
        return;
    }
    let commands: Vec<Command> = grid
        .read(cx)
        .column_titles()
        .into_iter()
        .enumerate()
        .filter(|(_, (_, shown))| *shown)
        .map(|(ix, (title, _))| Command::new(ix.to_string(), title))
        .collect();
    if commands.is_empty() {
        return;
    }
    let palette = cx.new(|cx| {
        CommandPalette::new(window, cx)
            .commands(commands)
            .placeholder("Go to column…")
            .empty_text("No column matches.")
            .fit_list(true)
    });
    let grid = grid.downgrade();
    window
        .subscribe(
            &palette,
            cx,
            move |_, event: &CommandPaletteEvent, window, cx| {
                let CommandPaletteEvent::Run(id) = event else {
                    return;
                };
                let (Ok(column), Some(grid)) = (id.parse(), grid.upgrade()) else {
                    return;
                };
                grid.update(cx, |grid, cx| grid.go_to_column(column, cx));
                window.focus(&grid.focus_handle(cx), cx);
            },
        )
        .detach();
    CommandPalette::open(&palette, window, cx);
}

#[cfg(test)]
mod tests {
    use kagi_core::Column;

    use super::*;

    fn result(documents: bool) -> ResultSet {
        ResultSet {
            columns: ["_id", "name", "logo"]
                .map(|name| Column {
                    name: name.into(),
                    data_type: None,
                })
                .to_vec(),
            rows: vec![vec![
                Value::Text("aa".into()),
                Value::Text("ana".into()),
                Value::Bytes(vec![0, 159]),
            ]],
            documents: documents.then(|| vec![r#"{"_id":"aa"}"#.to_owned()]),
            ..ResultSet::default()
        }
    }

    #[test]
    fn a_document_s_id_and_binary_data_stay_as_they_are() {
        let documents = result(true);
        assert!(fixed_column(&documents, 0), "MongoDB's _id never changes");
        assert!(!fixed_column(&documents, 1));
        assert!(fixed_column(&documents, 2), "bytes shown cut");
        assert!(!fixed_column(&result(false), 0), "a table's key can change");
    }
}
