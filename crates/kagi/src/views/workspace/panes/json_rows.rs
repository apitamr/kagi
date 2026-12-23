/*!
 * An editable result's rows as JSON, and edited JSON turned back into the grid's
 * pending changes (`kagi_core::json_edits`).
 */

use std::collections::HashSet;

use gpui::{App, Entity, SharedString};
use kagi_core::{ExportKind, Value, column_kinds, json_edits, texts_json};
use ui::{CellEdit, DEFAULT_CELL, NULL_CELL, Table};

use crate::views::workspace::editing::Editing;

/// Rows of cells as text, `None` for NULL.
type TextRows = Vec<Vec<Option<String>>>;

/// What applying edited JSON did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// The edits became pending changes.
    Changed,
    /// The JSON matches the rows.
    Nothing,
    /// The JSON was refused; [`Editing::error`] says why.
    Refused,
}

impl Editing {
    /// The rows as JSON, edits included; rows marked for deletion are left out.
    pub fn rows_as_json(&self) -> Option<String> {
        let (kinds, rows) = self.json_cells()?;
        let kept = self.kept_rows(rows.len());
        let cells: Vec<Vec<Option<&str>>> = kept
            .iter()
            .filter_map(|&row| rows.get(row))
            .map(|row| row.iter().map(Option::as_deref).collect())
            .collect();
        Some(texts_json(&self.base.columns, &kinds, &cells))
    }

    /// `text`, the rows edited as JSON, as pending changes shown in `grid`.
    pub fn apply_json(&mut self, grid: &Entity<Table>, text: &str, cx: &mut App) -> Applied {
        let Some((kinds, rows)) = self.json_cells() else {
            self.error = Some("These rows can't be edited as JSON".into());
            return Applied::Refused;
        };
        let key: Vec<usize> = self
            .target
            .columns
            .iter()
            .enumerate()
            .filter(|(_, column)| column.primary_key)
            .map(|(ix, _)| ix)
            .collect();
        /*
         * The rows the JSON shows, in its order, so an object's place in
         * the array is its row's.
         */
        let kept = self.kept_rows(rows.len());
        let cells: Vec<Vec<Option<&str>>> = kept
            .iter()
            .filter_map(|&row| rows.get(row))
            .map(|row| row.iter().map(Option::as_deref).collect())
            .collect();
        let mut edits = match json_edits(&self.base.columns, &kinds, &key, &cells, text) {
            Ok(edits) => edits,
            Err(error) => {
                self.error = Some(error.to_string().into());
                return Applied::Refused;
            }
        };
        if edits.is_empty() {
            return Applied::Nothing;
        }
        let grid_row = |shown: usize| kept.get(shown).copied().unwrap_or(shown);
        for (row, ..) in &mut edits.cells {
            *row = grid_row(*row);
        }
        for row in &mut edits.removed {
            *row = grid_row(*row);
        }
        let as_cell = |value: Option<String>| -> SharedString {
            value.map_or_else(|| NULL_CELL.into(), Into::into)
        };
        // Rows gone first (none of them already marked).
        self.changes.toggle_deleted(&edits.removed);
        let mut cell_edits: Vec<CellEdit> = edits
            .cells
            .into_iter()
            .map(|(row, column, value)| CellEdit {
                row,
                column,
                value: as_cell(value),
            })
            .collect();
        let added = edits.added.len();
        for (at, values) in edits.added.into_iter().enumerate() {
            let Some(row) = self.changes.add_row() else {
                self.error = Some(
                    format!(
                        "{} new objects weren't added: these rows take none",
                        added - at
                    )
                    .into(),
                );
                break;
            };
            cell_edits.extend(values.into_iter().map(|(column, value)| CellEdit {
                row,
                column,
                value: as_cell(value),
            }));
        }
        self.show(grid, cx);
        self.edit_cells(grid, &cell_edits, cx);
        Applied::Changed
    }

    fn kept_rows(&self, count: usize) -> Vec<usize> {
        let deleted: HashSet<usize> = self.changes.deleted_rows().collect();
        (0..count).filter(|row| !deleted.contains(row)).collect()
    }

    /**
     * A binary cell's stored bytes whole, as the grid shows only their start; `None` when
     * the cells can't be edited.
     */
    fn json_cells(&self) -> Option<(Vec<ExportKind>, TextRows)> {
        if !self.changes.edits_cells() {
            return None;
        }
        let base = &self.base;
        let kinds = column_kinds(&base.columns, &base.rows);
        let rows = self
            .grid_rows()
            .iter()
            .enumerate()
            .map(|(row, texts)| {
                texts
                    .iter()
                    .enumerate()
                    .map(|(column, text)| {
                        match base.rows.get(row).and_then(|values| values.get(column)) {
                            Some(bytes @ Value::Bytes(_))
                                if self.changes.updated_value(row, column).is_none() =>
                            {
                                bytes.export_text().map(Into::into)
                            }
                            _ if *text == NULL_CELL || *text == DEFAULT_CELL => None,
                            _ => Some(text.to_string()),
                        }
                    })
                    .collect()
            })
            .collect();
        Some((kinds, rows))
    }
}
