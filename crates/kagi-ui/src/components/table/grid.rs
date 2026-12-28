/*!
 * Spreadsheet behavior for [`Table`], which a table opts into: cell ranges
 * (Shift with the arrows, Shift-click or a drag), fill down and right, copy,
 * paste and clear, and frozen columns that stay put while the rest scroll
 * sideways. As with cell editing, the table never changes its own rows: a
 * fill, paste or clear emits [`TableEvent::CellsEdited`] and the caller
 * applies it with [`Table::set_cells`].
 */

use std::ops::Range;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Hsla, KeyBinding, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, SharedString, Window, actions, div, prelude::*, px,
};

use super::range::{Fill, Rect, fill_sources, join_rows, parse_block, paste_rect, reveal_column};
use super::{KEY_CONTEXT, NULL_CELL, Table, TableEvent, column_line, null_text};
use crate::edit::{Copy, Paste};
use crate::theme::ActiveTheme;

actions!(
    table,
    [
        ExtendCellLeft,
        ExtendCellRight,
        FillDown,
        FillRight,
        ClearRange,
    ]
);

pub(super) fn bind_keys(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("shift-left", ExtendCellLeft, ctx),
        KeyBinding::new("shift-right", ExtendCellRight, ctx),
        KeyBinding::new(secondary!("d"), FillDown, ctx),
        KeyBinding::new(secondary!("r"), FillRight, ctx),
        KeyBinding::new(secondary!("c"), Copy, ctx),
        KeyBinding::new(secondary!("v"), Paste, ctx),
        KeyBinding::new("delete", ClearRange, ctx),
        KeyBinding::new("backspace", ClearRange, ctx),
    ]);
}

/// One cell's new text, as a fill, paste or clear writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellEdit {
    /// Row index in the original `rows` order.
    pub row: usize,
    /// Column index.
    pub column: usize,
    /// The new text.
    pub value: SharedString,
}

/// The cells of a range selection; see [`Table::selected_range`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRange {
    /// The selected rows as indices into the original rows, in display order.
    pub rows: Vec<usize>,
    /// The selected columns, in the order they are shown.
    pub columns: Vec<usize>,
}

/// Which sides of a range's outline a cell draws.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // One per side.
pub(super) struct RangeEdges {
    top: bool,
    bottom: bool,
    left: bool,
    right: bool,
}

impl Table {
    /**
     * Turns the table into a grid of cells: the cell cursor works in any
     * column, Shift with the arrows, Shift-click or a drag selects a
     * rectangle of cells, and Cmd/Ctrl+C copies it, +D and +R fill it down
     * and right, +V pastes, Delete clears. The row highlight gives way to
     * the cell cursor. Edits are emitted as [`TableEvent::CellsEdited`]
     * for the editable columns only.
     */
    #[must_use]
    pub fn cell_ranges(mut self, cell_ranges: bool) -> Self {
        self.cell_ranges = cell_ranges;
        self
    }

    /**
     * Keeps the first `count` columns in place while the others scroll
     * sideways. Give them fixed widths: a flexible frozen column stays at
     * its minimum width. The columns get the theme's background so the
     * scrolled ones disappear under them.
     */
    #[must_use]
    pub fn frozen_columns(mut self, count: usize) -> Self {
        self.frozen = count;
        self
    }

    /**
     * Changes how many leading columns stay in place (see
     * [`Self::frozen_columns`]), e.g. from a "Freeze up to this column"
     * menu item; 0 unfreezes them.
     */
    pub fn set_frozen_columns(&mut self, count: usize, cx: &mut Context<Self>) {
        let count = count.min(self.columns.len());
        if self.frozen != count {
            self.frozen = count;
            cx.notify();
        }
    }

    /// How many leading columns stay in place.
    #[must_use]
    pub fn frozen_column_count(&self) -> usize {
        self.frozen
    }

    /**
     * The selected cells: the range, or just the cell cursor. `None` when
     * the table isn't a grid ([`Self::cell_ranges`]) or has no cursor yet.
     */
    #[must_use]
    pub fn selected_range(&self) -> Option<TableRange> {
        let rect = self.range_rect()?;
        Some(TableRange {
            rows: rect.rows().filter_map(|ix| self.order.get(ix)).collect(),
            columns: self.visibility.within(rect.left, rect.right).collect(),
        })
    }

    /**
     * Sets several cells at once, e.g. to apply a
     * [`TableEvent::CellsEdited`]: one re-sort and one redraw for all.
     */
    pub fn set_cells(&mut self, edits: impl IntoIterator<Item = CellEdit>, cx: &mut Context<Self>) {
        let mut changed = false;
        for edit in edits {
            changed |= self.write_cell(edit.row, edit.column, edit.value);
        }
        if changed {
            self.finish_write();
            cx.notify();
        }
    }

    /// The selected rectangle in display coordinates.
    pub(super) fn range_rect(&self) -> Option<Rect> {
        if !self.cell_ranges {
            return None;
        }
        let column = self.cursor_column()?;
        let focus = self.active_display()?;
        let (row, anchor_column) = match self.range_anchor {
            Some((row, column)) => (self.display_ix(row)?, column),
            None => (focus, column),
        };
        // In places of the display order, so a range follows moved columns.
        let place = |column: usize| self.visibility.position(column);
        if self.whole_rows {
            let last = self.visibility.shown().len().checked_sub(1)?;
            return Some(Rect::spanning((row, 0), (focus, last)));
        }
        Some(Rect::spanning(
            (row, place(anchor_column)?),
            (focus, place(column)?),
        ))
    }

    fn range_start(&self) -> Option<(usize, usize)> {
        self.range_anchor
            .or_else(|| self.active.zip(self.cursor_column()))
    }

    fn range_or_propagate(&self, cx: &mut Context<Self>) -> Option<Rect> {
        let rect = self.range_rect();
        if rect.is_none() {
            cx.propagate();
        }
        rect
    }

    fn extend_by(&mut self, d_row: isize, d_column: isize, cx: &mut Context<Self>) {
        let Some(column) = self.cursor_column().filter(|_| self.cell_ranges) else {
            cx.propagate();
            return;
        };
        if self.order.is_empty() {
            return;
        }
        let anchor = self.range_start();
        let row = self
            .active_display()
            .map_or(0, |ix| ix.saturating_add_signed(d_row))
            .min(self.order.len() - 1);
        let column = self.visibility.step(column, d_column);
        self.move_range_end(row, column, anchor, cx);
    }

    fn move_range_end(
        &mut self,
        display_ix: usize,
        column: usize,
        anchor: Option<(usize, usize)>,
        cx: &mut Context<Self>,
    ) {
        self.select_display(display_ix, false, false, cx);
        self.active_column = Some(column);
        self.range_anchor = anchor.or(self.order.get(display_ix).map(|row| (row, column)));
        self.reveal_column(column);
        cx.emit(TableEvent::RangeChange);
        cx.notify();
    }

    pub(super) fn extend_cell_left(
        &mut self,
        _: &ExtendCellLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.extend_by(0, -1, cx);
    }

    pub(super) fn extend_cell_right(
        &mut self,
        _: &ExtendCellRight,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.extend_by(0, 1, cx);
    }

    /// Shift+Up/Down: a range grows by a row.
    pub(super) fn extend_rows(&mut self, d_row: isize, cx: &mut Context<Self>) -> bool {
        if !self.cell_ranges {
            return false;
        }
        self.extend_by(d_row, 0, cx);
        true
    }

    /// Cmd/Ctrl+A: every cell.
    pub(super) fn select_all_cells(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.cell_ranges {
            return false;
        }
        let (Some(first), Some(last)) = (self.order.first(), self.order.len().checked_sub(1))
        else {
            return true;
        };
        self.move_range_end(
            last,
            self.visibility.last(),
            Some((first, self.visibility.first())),
            cx,
        );
        true
    }

    /// Escape: a range shrinks back to the cursor cell; `false` when there is none.
    pub(super) fn collapse_range(&mut self, cx: &mut Context<Self>) -> bool {
        // Whole rows span every column: one row is no range.
        let single = |rect: Rect| {
            if self.whole_rows {
                rect.top == rect.bottom
            } else {
                rect.is_cell()
            }
        };
        if self.range_rect().is_none_or(single) {
            return false;
        }
        self.range_anchor = None;
        cx.emit(TableEvent::RangeChange);
        cx.notify();
        true
    }

    /// Mouse-down on a cell: moves the cursor there (Shift keeps the range's start).
    pub(super) fn press_cell(
        &mut self,
        data_ix: usize,
        column: usize,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(display_ix) = self.display_ix(data_ix) else {
            return;
        };
        self.finish_edit(window, cx);
        window.focus(&self.focus_handle, cx);
        let anchor = modifiers.shift.then(|| self.range_start()).flatten();
        self.range_drag = true;
        self.move_range_end(display_ix, column, anchor, cx);
    }

    /// The pointer moved over a cell during a drag: the range grows to it.
    pub(super) fn drag_over_cell(
        &mut self,
        data_ix: usize,
        column: usize,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if !self.range_drag || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if self.active == Some(data_ix) && self.cursor_column() == Some(column) {
            return;
        }
        let Some(display_ix) = self.display_ix(data_ix) else {
            return;
        };
        self.move_range_end(display_ix, column, self.range_start(), cx);
    }

    fn display_value(&self, display_ix: usize, column: usize) -> SharedString {
        self.order
            .get(display_ix)
            .map_or_default(|row| self.cell_value(row, column))
    }

    fn emit_edits(
        &mut self,
        writes: impl IntoIterator<Item = (usize, usize, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        let edits: Vec<CellEdit> = writes
            .into_iter()
            .filter(|(_, column, _)| {
                self.columns
                    .get(*column)
                    .is_some_and(|c| c.editor.is_some())
            })
            .filter_map(|(display_ix, column, value)| {
                let row = self.order.get(display_ix)?;
                (self.cell_value(row, column) != value).then_some(CellEdit { row, column, value })
            })
            .collect();
        if !edits.is_empty() {
            cx.emit(TableEvent::CellsEdited { edits });
        }
    }

    fn fill(&mut self, fill: Fill, cx: &mut Context<Self>) {
        let Some(rect) = self.range_or_propagate(cx) else {
            return;
        };
        /*
         * Worked out among the visible columns, so a fill right skips the
         * hidden ones.
         */
        let Some(ranked) = self.rank_rect(rect) else {
            return;
        };
        let writes: Vec<_> = fill_sources(ranked, fill)
            .into_iter()
            .filter_map(|(row, column, from_row, from_column)| {
                let (column, from_column) = (self.unrank(column)?, self.unrank(from_column)?);
                Some((row, column, self.display_value(from_row, from_column)))
            })
            .collect();
        self.emit_edits(writes, cx);
    }

    pub(super) fn fill_down(&mut self, _: &FillDown, _: &mut Window, cx: &mut Context<Self>) {
        self.fill(Fill::Down, cx);
    }

    pub(super) fn fill_right(&mut self, _: &FillRight, _: &mut Window, cx: &mut Context<Self>) {
        self.fill(Fill::Right, cx);
    }

    /// Copies the cell range, or without one the selected rows.
    pub(super) fn copy_range(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let Some(rect) = self.range_rect() else {
            if !self.copy_selected_rows(false, cx) {
                cx.propagate();
            }
            return;
        };
        let columns: Vec<usize> = self.visibility.within(rect.left, rect.right).collect();
        let text = join_rows(rect.rows().map(|row| {
            columns
                .iter()
                .map(|&column| {
                    SharedString::from(null_text(&self.display_value(row, column)).to_owned())
                })
                .collect::<Vec<_>>()
        }));
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /**
     * The selected rows that show, in display order, as tab-separated
     * text (values holding tabs, newlines or quotes are quoted, as
     * spreadsheets do), after a line of column titles when `with_header`.
     * Empty when no row is selected.
     */
    #[must_use]
    pub fn selected_text(&self, with_header: bool) -> String {
        let rows = self.selected_rows();
        if rows.is_empty() {
            return String::new();
        }
        let header = with_header.then(|| {
            self.visibility
                .shown()
                .iter()
                .map(|&column| self.columns[column].title.clone())
                .collect::<Vec<_>>()
        });
        let body = rows.into_iter().map(|row| {
            self.visibility
                .shown()
                .iter()
                .map(|&column| {
                    SharedString::from(null_text(&self.cell_value(row, column)).to_owned())
                })
                .collect::<Vec<_>>()
        });
        join_rows(header.into_iter().chain(body))
    }

    /**
     * Puts [`Self::selected_text`] on the clipboard (also what Cmd/Ctrl+C
     * does without a cell range); `false`, copying nothing, when no row is
     * selected.
     */
    pub fn copy_selected_rows(&self, with_header: bool, cx: &mut App) -> bool {
        let text = self.selected_text(with_header);
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    /**
     * Writes the clipboard's cells from the range's top left; a single
     * value fills the whole range.
     */
    pub(super) fn paste_range(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(rect) = self.range_or_propagate(cx) else {
            return;
        };
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let block = parse_block(&text);
        let width = block.iter().map(Vec::len).max().unwrap_or(0);
        let Some(ranked) = self.rank_rect(rect) else {
            return;
        };
        let Some(target) = paste_rect(
            ranked,
            block.len(),
            width,
            self.order.len(),
            self.visibility.shown().len(),
        ) else {
            return;
        };
        let single = block.len() == 1 && width == 1;
        let writes: Vec<_> = target
            .rows()
            .flat_map(|row| target.columns().map(move |column| (row, column)))
            .filter_map(|(row, column)| {
                let value = if single {
                    block.first()?.first()?
                } else {
                    block.get(row - target.top)?.get(column - target.left)?
                };
                Some((row, self.unrank(column)?, SharedString::from(value.clone())))
            })
            .collect();
        self.emit_edits(writes, cx);
    }

    pub(super) fn clear_range(&mut self, _: &ClearRange, _: &mut Window, cx: &mut Context<Self>) {
        let Some(rect) = self.range_or_propagate(cx) else {
            return;
        };
        let blanks: Vec<(usize, &str)> = self
            .visibility
            .within(rect.left, rect.right)
            .map(|column| {
                let blank = if self.columns[column].nullable {
                    NULL_CELL
                } else {
                    ""
                };
                (column, blank)
            })
            .collect();
        let writes: Vec<_> = rect
            .rows()
            .flat_map(|row| {
                blanks
                    .iter()
                    .map(move |&(column, blank)| (row, column, SharedString::from(blank)))
            })
            .collect();
        self.emit_edits(writes, cx);
    }

    /**
     * The sides of the range's outline a cell draws; `None` outside it, or for a
     * single cell (the cursor's outline is enough).
     */
    pub(super) fn range_edges(&self, display_ix: usize, column: usize) -> Option<RangeEdges> {
        if self.whole_rows {
            return None;
        }
        let rect = self.painted_range.filter(|rect| !rect.is_cell())?;
        let first = self.visibility.within(rect.left, rect.right).next()?;
        let last = self
            .visibility
            .within(rect.left, rect.right)
            .last()
            .unwrap_or(first);
        let place = self.visibility.position(column)?;
        rect.contains(display_ix, place).then_some(RangeEdges {
            top: display_ix == rect.top,
            bottom: display_ix == rect.bottom,
            left: column == first,
            right: column == last,
        })
    }

    /// Scrolls sideways just enough to show `column`'s whole width.
    pub(super) fn reveal_column(&self, column: usize) {
        if column < self.frozen {
            return;
        }
        let viewport = self.x_scroll.bounds().size.width;
        if viewport <= Pixels::ZERO {
            return;
        }
        let gutter = self.gutter.unwrap_or_default();
        let left: Pixels = self
            .visibility
            .before(column)
            .map(|ix| self.layout_width(ix))
            .sum::<Pixels>()
            + gutter;
        let mut offset = self.x_scroll.offset();
        offset.x = reveal_column(
            offset.x,
            viewport,
            gutter + self.frozen_width(),
            left,
            self.layout_width(column),
        );
        self.x_scroll.set_offset(offset);
    }

    /**
     * A column's width in the layout: its own, or (flexible) the minimum
     * for a frozen column, whose pinned block can't share the spare room.
     */
    pub(super) fn layout_width(&self, column: usize) -> Pixels {
        self.cell_width(column)
            .or_else(|| self.measured.get(column).copied())
            .unwrap_or_default()
    }

    /**
     * The width a cell is laid out at: fixed, or `None` for a flexible
     * column that isn't frozen.
     */
    pub(super) fn cell_width(&self, column: usize) -> Option<Pixels> {
        self.widths[column]
            .or_else(|| (column < self.frozen).then_some(self.columns[column].min_width))
    }

    /// Visible columns among the first `frozen`.
    pub(super) fn frozen_count(&self) -> usize {
        self.visibility
            .shown()
            .iter()
            .take_while(|&&column| column < self.frozen)
            .count()
    }

    pub(super) fn frozen_width(&self) -> Pixels {
        self.visibility
            .shown()
            .iter()
            .take_while(|&&column| column < self.frozen)
            .map(|&ix| self.layout_width(ix))
            .sum()
    }

    /**
     * How far the pinned columns sit right of their place in the
     * scrolled content, which is how far the content has scrolled.
     */
    pub(super) fn pin_offset(&self) -> Pixels {
        if self.frozen_count() == 0 && self.gutter.is_none() {
            return px(0.);
        }
        self.scrolled()
    }

    /**
     * Clamped like the scroll container clamps it, so the pinned block
     * never sits where the content isn't.
     */
    fn scrolled(&self) -> Pixels {
        -self
            .x_scroll
            .offset()
            .x
            .clamp(-self.x_scroll.max_offset().x, px(0.))
    }

    /**
     * The shown column under the window's `x` in a body row; `None` over the row
     * numbers or past the last column. Cells have no listeners, so their row asks.
     */
    pub(super) fn column_at(&self, x: Pixels) -> Option<usize> {
        let local = x - self.x_scroll.bounds().left();
        let gutter = self.gutter.unwrap_or_default();
        let pinned = gutter + self.frozen_width();
        // The pinned block sits put; past it, the columns have scrolled.
        let at = if local < pinned {
            local
        } else {
            local + self.scrolled()
        };
        if at < gutter {
            return None;
        }
        let mut start = gutter;
        for &column in self.visibility.shown() {
            start += self.layout_width(column);
            if at < start {
                return Some(column);
            }
        }
        None
    }

    /// A body row's cell clicks; the row listens once for all its cells.
    pub(super) fn row_mouse(
        &self,
        row: gpui::Stateful<gpui::Div>,
        data_ix: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        // The open editor takes its own clicks.
        let hit = move |this: &Self, x: Pixels| {
            this.column_at(x).filter(|&column| {
                !this
                    .editing
                    .as_ref()
                    .is_some_and(|edit| edit.row == data_ix && edit.column == column)
            })
        };
        row.when(self.cell_ranges, |row| {
            row.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(column) = hit(this, event.position.x) {
                        this.press_cell(data_ix, column, event.modifiers, window, cx);
                    }
                }),
            )
            // Only during a range drag does the pointer matter.
            .when(self.range_drag, |row| {
                row.on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                    if let Some(column) = hit(this, event.position.x) {
                        this.drag_over_cell(data_ix, column, event, cx);
                    }
                }))
            })
        })
        .when(self.menu_build.is_some(), |row| {
            row.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(column) = hit(this, event.position.x) {
                        this.open_menu(Some(data_ix), column, event.position, window, cx);
                    }
                }),
            )
        })
    }

    /**
     * The scrolling columns the viewport reaches, so a row of a wide
     * table builds only those; `None` while every column fits, or before
     * the first frame has measured them.
     */
    pub(super) fn column_window(&self) -> Option<ColumnWindow> {
        let viewport = self.x_scroll.bounds().size.width;
        if viewport <= Pixels::ZERO {
            return None;
        }
        let shown = self.visibility.shown();
        let frozen = self.frozen_count();
        let widths: Vec<Pixels> = shown[frozen..]
            .iter()
            .map(|&column| self.layout_width(column))
            .collect();
        if widths.iter().any(|width| *width <= Pixels::ZERO) {
            return None;
        }
        let pinned = self.gutter.unwrap_or_default() + self.frozen_width();
        let total: Pixels = widths.iter().copied().sum();
        if pinned + total <= viewport {
            return None;
        }
        /*
         * In the scrolling columns' own coordinates: what isn't under the
         * pinned block.
         */
        let from = self.scrolled();
        let to = from + viewport - pinned;
        let mut start = Pixels::ZERO;
        let mut first = widths.len();
        let mut end = widths.len();
        for (ix, &width) in widths.iter().enumerate() {
            if first == widths.len() && start + width > from {
                first = ix;
            }
            if start >= to {
                end = ix;
                break;
            }
            start += width;
        }
        let mut first = first.saturating_sub(OVERSCAN_COLUMNS);
        let mut end = (end + OVERSCAN_COLUMNS).min(widths.len()).max(first);
        // An open editor stays built, or its input would lose the typing.
        if let Some(editing) = self
            .editing
            .as_ref()
            .and_then(|edit| shown[frozen..].iter().position(|&c| c == edit.column))
        {
            first = first.min(editing);
            end = end.max(editing + 1);
        }
        Some(ColumnWindow {
            range: frozen + first..frozen + end,
            before: widths[..first].iter().copied().sum(),
            after: widths[end..].iter().copied().sum(),
        })
    }

    /**
     * `cell` of each shown column a row draws: all of them, or the frozen
     * ones and `window`'s, with blank space the width of those left out.
     */
    pub(super) fn drawn_cells(
        &self,
        window: Option<&ColumnWindow>,
        mut cell: impl FnMut(usize) -> AnyElement,
    ) -> Vec<AnyElement> {
        let shown = self.visibility.shown();
        let Some(window) = window else {
            return shown.iter().map(|&column| cell(column)).collect();
        };
        let space = |width: Pixels| {
            (width > Pixels::ZERO).then(|| div().flex_none().w(width).into_any_element())
        };
        let frozen = self.frozen_count();
        let mut cells = Vec::with_capacity(frozen + window.range.len() + 2);
        cells.extend(shown[..frozen].iter().map(|&column| cell(column)));
        cells.extend(space(window.before));
        cells.extend(
            shown[window.range.clone()]
                .iter()
                .map(|&column| cell(column)),
        );
        cells.extend(space(window.after));
        cells
    }

    /**
     * Puts `cells` in `row`, after the row numbers' `gutter` cell. The
     * gutter and frozen columns go in a block pinned over the left edge of
     * the view (painted after the rest, on `background`, so they cover
     * what scrolls beneath) and a spacer keeps their place in the flow.
     * `hover` is the row group whose hover tints the block; `bottom` leaves
     * room for the row's divider.
     */
    #[allow(clippy::too_many_arguments)] // Each row kind sets them apart.
    pub(super) fn with_frozen<E: ParentElement>(
        &self,
        row: E,
        gutter: Option<AnyElement>,
        mut cells: Vec<AnyElement>,
        background: Hsla,
        hover: Option<&'static str>,
        bottom: Pixels,
        cx: &App,
    ) -> E {
        let frozen = self.frozen_count().min(cells.len());
        if frozen == 0 && gutter.is_none() {
            return row.children(cells);
        }
        let hover_bg = cx.theme().colors.element_hover;
        let width = self.gutter.unwrap_or_default() + self.frozen_width();
        let pinned: Vec<AnyElement> = gutter.into_iter().chain(cells.drain(..frozen)).collect();
        // The gutter draws its own divider.
        let edge = (frozen > 0
            && self
                .column_divider(self.visibility.shown()[frozen - 1], cx)
                .is_none())
        .then_some(cx.theme().colors.border);
        row.child(div().flex_none().w(width)).children(cells).child(
            div()
                .absolute()
                .top_0()
                .bottom(bottom)
                .left(self.pin_offset())
                .w(width)
                .flex()
                .flex_none()
                .bg(background)
                .when_some(hover, |this, group| {
                    this.group_hover(group, |style| style.bg(hover_bg))
                })
                .children(pinned)
                .children(edge.map(column_line)),
        )
    }
}

/**
 * The range's tint and outline drawn over a cell. A plain div, so clicks
 * reach the cell beneath.
 */
pub(super) fn range_overlay(edges: RangeEdges, cx: &App) -> gpui::Div {
    let c = cx.theme().colors;
    div()
        .absolute()
        .inset_0()
        .bg(c.primary.opacity(0.1))
        .border_color(c.primary)
        .when(edges.top, gpui::Styled::border_t_1)
        .when(edges.bottom, gpui::Styled::border_b_1)
        .when(edges.left, gpui::Styled::border_l_1)
        .when(edges.right, gpui::Styled::border_r_1)
}

const OVERSCAN_COLUMNS: usize = 1;

/// Which shown columns a row of a wide table draws; see [`Table::column_window`].
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ColumnWindow {
    /// Positions in the shown columns, past the frozen ones.
    pub(super) range: Range<usize>,
    before: Pixels,
    after: Pixels,
}
