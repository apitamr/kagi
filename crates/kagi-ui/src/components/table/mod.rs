/*!
 * Table: a virtualized data table with a sticky header, sortable and
 * resizable columns, custom cells, single- or multi-row selection, and
 * cells edited in place (see `edit.rs`).
 */

mod columns;
mod edit;
mod filter;
mod fit;
mod grid;
mod hide;
mod link;
mod menu;
mod order;
mod query;
mod range;
mod remote;
mod reorder;
mod source;

use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::{BTreeSet, HashSet},
    fmt,
    rc::Rc,
};

use gpui::{
    AnyElement, App, Axis, ClickEvent, Context, CursorStyle, DispatchPhase, DragMoveEvent, Entity,
    EntityId, EventEmitter, FocusHandle, Focusable, Font, FontWeight, IntoElement, KeyBinding,
    Modifiers, MouseButton, MouseDownEvent, Pixels, Render, ScrollHandle, SharedString,
    Subscription, TextRun, Window, actions, anchored, canvas, deferred, div, font, point,
    prelude::*, px,
};

use columns::ColumnVisibility;
pub use edit::CellEditor;
use edit::{ColumnEditor, EDITOR_CONTEXT, Editing};
pub use grid::{CellEdit, TableRange};
use grid::{ColumnWindow, RangeEdges, range_overlay};
use menu::MenuBuilder;
pub use menu::TableMenuTarget;
use order::Order;
pub use query::NullsOrder;
use query::{RowFilter, SortKeys};
use range::Rect;
use remote::PageCache;
use source::RowState;

use self::reorder::ColumnDrag;
use crate::components::{
    DEFAULT_CELL, NULL_CELL, TableSkeleton,
    dnd::{DragSourceExt, DropPlace, DropZoneExt, NoGhost, halves},
    value_view::{cell_text, cell_text_found, muted_word, shown_line},
};
use crate::overlay::PopupState;
use crate::styled::{Sizable, StyledExt, SwipeAxis, contain_axis};
use crate::{
    components::{TextInput, VirtualList, VirtualListScrollHandle},
    icon::{Icon, IconName},
    theme::{ActiveTheme, Radius, Size},
};

actions!(
    table,
    [
        SelectNextRow,
        SelectPrevRow,
        SelectFirstRow,
        SelectLastRow,
        ExtendSelectionNext,
        ExtendSelectionPrev,
        SelectAllRows,
        ClearSelection,
    ]
);

const KEY_CONTEXT: &str = "Table";
const MIN_COLUMN_WIDTH: Pixels = px(48.);
const RESIZE_HANDLE_WIDTH: Pixels = px(8.);
const SORT_ICON_SIZE: Pixels = px(12.);

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNextRow, ctx),
        KeyBinding::new("up", SelectPrevRow, ctx),
        KeyBinding::new("home", SelectFirstRow, ctx),
        KeyBinding::new("end", SelectLastRow, ctx),
        KeyBinding::new("shift-down", ExtendSelectionNext, ctx),
        KeyBinding::new("shift-up", ExtendSelectionPrev, ctx),
        KeyBinding::new("secondary-a", SelectAllRows, ctx),
        KeyBinding::new("escape", ClearSelection, ctx),
    ]);
    edit::bind_keys(cx);
    grid::bind_keys(cx);
    link::bind_keys(cx);
}

/// Horizontal alignment of a column's cells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ColumnAlign {
    /// Left aligned.
    #[default]
    Start,
    /// Right aligned (numbers).
    End,
}

/// What a custom cell renderer gets; see [`Column::render`].
#[derive(Debug, Clone)]
pub struct CellContext {
    /// Row index in the original `rows` order.
    pub row: usize,
    /// Column index.
    pub column: usize,
    /// The cell's text (what sorting uses).
    pub value: SharedString,
    /// Whether the row is selected.
    pub selected: bool,
}

impl CellContext {
    /// Whether the cell is SQL `NULL` (its `value` is [`NULL_CELL`]).
    #[must_use]
    pub fn is_null(&self) -> bool {
        self.value == NULL_CELL
    }
}

type CellRenderer = Rc<dyn Fn(&CellContext, &mut Window, &mut App) -> AnyElement>;

/// A table column definition.
#[derive(Clone)]
pub struct Column {
    title: SharedString,
    width: Option<Pixels>,
    min_width: Pixels,
    align: ColumnAlign,
    sortable: bool,
    resizable: bool,
    render: Option<CellRenderer>,
    editor: Option<ColumnEditor>,
    nullable: bool,
}

impl fmt::Debug for Column {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Column")
            .field("title", &self.title)
            .field("width", &self.width)
            .field("align", &self.align)
            .field("sortable", &self.sortable)
            .field("resizable", &self.resizable)
            .field("custom_render", &self.render.is_some())
            .field("editable", &self.editor.is_some())
            .finish_non_exhaustive()
    }
}

impl Column {
    /// A flexible-width, left-aligned, unsortable column.
    #[must_use]
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            width: None,
            min_width: MIN_COLUMN_WIDTH,
            align: ColumnAlign::Start,
            sortable: false,
            resizable: false,
            render: None,
            editor: None,
            nullable: false,
        }
    }

    /**
     * Marks the column as holding a SQL `NULL` where it has no value: in a
     * table with [`Table::cell_ranges`], Delete and Backspace set its cells
     * to NULL instead of the empty string.
     */
    #[must_use]
    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    /// Fixes the column width. Columns without a width share the rest.
    #[must_use]
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// Right-aligns the cells.
    #[must_use]
    pub fn align_end(mut self) -> Self {
        self.align = ColumnAlign::End;
        self
    }

    /// Lets the user sort by clicking the header.
    #[must_use]
    pub fn sortable(mut self) -> Self {
        self.sortable = true;
        self
    }

    /**
     * Lets the user drag the header's right edge to change the width.
     * A flexible column becomes fixed-width once resized. To make every
     * column resizable, use [`Table::resizable_columns`].
     */
    #[must_use]
    pub fn resizable(mut self) -> Self {
        self.resizable = true;
        self
    }

    /// Narrowest width a resize can reach (default 48px).
    #[must_use]
    pub fn min_width(mut self, width: Pixels) -> Self {
        self.min_width = width;
        self
    }

    /**
     * Renders cells with `render` instead of plain text. Sorting still
     * uses the cell's text, so keep it meaningful (e.g. the status name
     * behind a badge).
     *
     * ```ignore
     * Column::new("Status").render(|cell, _, _| Badge::new(cell.value.clone()).into_any_element())
     * ```
     */
    #[must_use]
    pub fn render(
        mut self,
        render: impl Fn(&CellContext, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.render = Some(Rc::new(render));
        self
    }

    /**
     * Lets the user edit the cells in place with a text input: double-click
     * a cell, press Enter or F2 on the cell cursor, or start typing. Enter
     * commits and moves down, Tab and Shift-Tab commit and open the next or
     * previous editable cell, Escape cancels. The table emits
     * [`TableEvent::CellEdited`]; apply it with [`Table::set_cell`].
     */
    #[must_use]
    pub fn editable(mut self) -> Self {
        self.editor = Some(ColumnEditor::Text);
        self
    }

    /**
     * Edits the cells with a custom editor (a `Select`, `DatePicker`, ...)
     * instead of a text input. `render` draws it in the cell; it ends the
     * edit with [`CellEditor::commit`] or [`CellEditor::cancel`].
     *
     * ```ignore
     * Column::new("Role").editor(|cell, _, _| {
     *     let cell = cell.clone();
     *     Select::new("role")
     *         .items(ROLES.map(|role| SelectItem::new(role, role)))
     *         .value(Some(cell.value.clone()))
     *         .on_change(move |value, window, cx| cell.commit(value.clone(), window, cx))
     *         .into_any_element()
     * })
     * ```
     */
    #[must_use]
    pub fn editor(
        mut self,
        render: impl Fn(&CellEditor, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.editor = Some(ColumnEditor::Custom(Rc::new(render)));
        self
    }
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    /// Smallest first.
    Ascending,
    /// Largest first.
    Descending,
}

/// Emitted by [`Table`].
#[derive(Debug, Clone, PartialEq)]
pub enum TableEvent {
    /**
     * A row became the active row (click or arrow keys); the index refers
     * to the original `rows` order.
     */
    Select(usize),
    /**
     * The set of selected rows changed; read it with
     * [`Table::selected_rows`].
     */
    SelectionChange,
    /**
     * A header click sorted `column` in this direction (with Shift the
     * column joined the sort keys). Read all keys with [`Table::sorts`].
     */
    Sort(usize, SortDirection),
    /**
     * The sort keys changed, by a click or by code; read them with
     * [`Table::sorts`].
     */
    SortChange,
    /**
     * The filters changed; read them with [`Table::filter`] and
     * [`Table::column_filter`].
     */
    FilterChange,
    /**
     * Columns were shown or hidden; read them with
     * [`Table::column_visible`].
     */
    ColumnsChange,
    /**
     * A table with remote rows needs these rows (a range of whole pages
     * no more than the table's last row): fetch them and answer with
     * [`Table::provide_rows`], passing back `epoch`.
     */
    NeedRows {
        /// The rows to fetch, in the current result's order.
        rows: std::ops::Range<usize>,
        /// Identifies the result the question is about.
        epoch: u64,
    },
    /// A column was resized by dragging (column index, new width).
    ColumnResize(usize, Pixels),
    /**
     * An edited cell was committed with a new value. The table doesn't
     * change its rows: apply it with [`Table::set_cell`], or turn it down
     * with [`Table::reject_edit`].
     */
    CellEdited {
        /// Row index in the original `rows` order.
        row: usize,
        /// Column index.
        column: usize,
        /// The new text.
        value: SharedString,
    },
    /**
     * The cell range, or the cell in front ([`Table::cursor_cell`]),
     * changed; read it with [`Table::selected_range`].
     */
    RangeChange,
    /**
     * A fill, paste or clear of a cell range ([`Table::cell_ranges`]):
     * only cells in editable columns whose text would change are listed.
     * Apply them with [`Table::set_cells`].
     */
    CellsEdited {
        /// The cells and their new text.
        edits: Vec<CellEdit>,
    },
    /**
     * A link was followed ([`Table::link_columns`]): its arrow clicked, or
     * Cmd/Ctrl+Enter on its cell.
     */
    FollowLink {
        /// Row index in the original `rows` order.
        row: usize,
        /// Column index.
        column: usize,
    },
    /**
     * A blank row past a data grid's last row was double-clicked in
     * `column`: where a new row would go. To start one, add it and open its
     * editor with [`Table::edit_cell`]. A single click only focuses the
     * grid, so clicking past the rows to leave a cell adds nothing.
     */
    BlankRowClick {
        /// Column index.
        column: usize,
    },
    /**
     * A cell no editor opens for (a read-only grid or column) was
     * double-clicked: open what its row stands for (a folder, a record).
     */
    CellActivated {
        /// Row index in the original `rows` order.
        row: usize,
        /// Column index.
        column: usize,
    },
}

#[derive(Clone, Copy)]
struct ResizeColumn {
    table: EntityId,
    column: usize,
}

/**
 * A data table. Stateful: create with `cx.new` and place it in a container
 * with a bounded height; the body scrolls under a fixed header.
 *
 * ```ignore
 * let table = cx.new(|cx| {
 *     Table::new(vec![Column::new("Name").sortable().resizable(), Column::new("Amount").align_end()], cx)
 *         .multi_select(true)
 *         .rows(vec![vec!["Ada".into(), "$250".into()]])
 * });
 * ```
 *
 * With [`Self::multi_select`], Cmd/Ctrl-click toggles a row, Shift-click
 * and Shift+arrows extend a range, and Cmd/Ctrl+A selects everything.
 */
#[allow(clippy::struct_excessive_bools)] // Independent display options.
pub struct Table {
    focus_handle: FocusHandle,
    columns: Vec<Column>,
    rows: Vec<Vec<SharedString>>,
    visibility: ColumnVisibility,
    order: Order,
    /// Rows fetched in pages in remote mode; `rows` stays empty then.
    remote: Option<PageCache>,
    /// The app sorts and filters the rows it gives (see `source.rs`).
    server_order: bool,
    sorts: SortKeys,
    filter: RowFilter,
    filter_row: bool,
    /// One per column, made on first render.
    filter_inputs: Vec<Entity<TextInput>>,
    filter_subscriptions: Vec<Subscription>,
    multi_select: bool,
    /// Selected rows (data indices).
    selected: BTreeSet<usize>,
    /// The row the keyboard moves from (data index).
    active: Option<usize>,
    /// Where Shift-selection ranges start (data index).
    anchor: Option<usize>,
    striped: bool,
    mark_empty: bool,
    expand_editor: bool,
    row_numbers: bool,
    fill_rows: bool,
    column_lines: bool,
    whole_rows: bool,
    /// Width of the row numbers' column this frame, while they show.
    gutter: Option<Pixels>,
    borderless: bool,
    focus_ring: bool,
    loading: bool,
    resizable_columns: bool,
    size: Size,
    empty_text: SharedString,
    /// Current widths; `None` = flexible.
    widths: Vec<Option<Pixels>>,
    /// Header cell widths from the last paint, for resizing flexible columns.
    measured: Vec<Pixels>,
    /**
     * Widest custom-rendered content of each column in the last frame
     * (visible rows only), for [`Table::fit_column`].
     */
    rendered_widths: Vec<Pixels>,
    /**
     * The column window this frame's rows are built with, read as it
     * renders: the last frame's viewport with this frame's scroll. Checked
     * once the frame is laid out (see [`Self::recheck_columns`]).
     */
    drawn_columns: Option<ColumnWindow>,
    /// Column being resized: (column, pointer x and width at drag start).
    resizing: Option<(usize, Pixels, Pixels)>,
    scroll_handle: VirtualListScrollHandle,
    /**
     * The rows' scroll offset before the wheel event under way, to undo
     * the vertical part of a sideways swipe (see `on_wheel`).
     */
    row_scroll_y: Pixels,
    swipe: SwipeAxis,
    x_scroll: ScrollHandle,
    /// Column of the cell cursor, when a column is editable.
    active_column: Option<usize>,
    editing: Option<Editing>,
    /// Focused around a custom editor until its own control takes focus.
    editor_focus: FocusHandle,
    /// A custom editor opened; its control takes focus after it is drawn.
    pending_editor_focus: bool,
    /// The last `CellEdited` (row, column, value), for `reject_edit`.
    last_commit: Option<(usize, usize, SharedString)>,
    menu_build: Option<MenuBuilder>,
    links: Vec<usize>,
    /// Link columns that are guesses, and their arrows' tooltip.
    guessed: (Vec<usize>, SharedString),
    menu_state: Entity<PopupState>,
    menu_target: TableMenuTarget,
    cell_ranges: bool,
    frozen: usize,
    /**
     * Where the cell range started (data row, column); it ends at the cell
     * cursor. `None`: just the cursor cell.
     */
    range_anchor: Option<(usize, usize)>,
    range_drag: bool,
    /**
     * The range as painted this frame (display rows), so rows needn't
     * look the anchor's position up again.
     */
    painted_range: Option<Rect>,
    /// Cells drawn as changed (data row, column).
    marked: HashSet<(usize, usize)>,
    /// Data rows drawn as deleted.
    deleted: HashSet<usize>,
    reorderable: bool,
    /// The header a dragged column is over, and the side it would land on.
    column_drop: Option<(usize, DropPlace)>,
}

impl Table {
    /// Creates an empty table with `columns`.
    #[must_use]
    pub fn new(columns: Vec<Column>, cx: &mut Context<Self>) -> Self {
        let widths = columns.iter().map(|column| column.width).collect();
        let measured = vec![Pixels::ZERO; columns.len()];
        let visibility = ColumnVisibility::new(columns.len());
        Self {
            visibility,
            focus_handle: cx.focus_handle().tab_stop(true),
            columns,
            rows: Vec::new(),
            order: Order::default(),
            remote: None,
            server_order: false,
            sorts: SortKeys::default(),
            filter: RowFilter::default(),
            filter_row: false,
            filter_inputs: Vec::new(),
            filter_subscriptions: Vec::new(),
            multi_select: false,
            selected: BTreeSet::new(),
            active: None,
            anchor: None,
            striped: false,
            mark_empty: false,
            expand_editor: false,
            row_numbers: false,
            fill_rows: true,
            column_lines: true,
            whole_rows: false,
            gutter: None,
            borderless: false,
            focus_ring: true,
            loading: false,
            resizable_columns: false,
            size: Size::default(),
            empty_text: "No results.".into(),
            widths,
            rendered_widths: measured.clone(),
            drawn_columns: None,
            measured,
            resizing: None,
            scroll_handle: VirtualListScrollHandle::new(),
            row_scroll_y: Pixels::ZERO,
            swipe: SwipeAxis::default(),
            x_scroll: ScrollHandle::new(),
            active_column: None,
            editing: None,
            editor_focus: cx.focus_handle(),
            pending_editor_focus: false,
            last_commit: None,
            menu_build: None,
            links: Vec::new(),
            guessed: (Vec::new(), SharedString::default()),
            menu_state: {
                let state = cx.new(PopupState::new);
                // The menu's open state and highlight live in that entity.
                cx.observe(&state, |_, _, cx| cx.notify()).detach();
                state
            },
            menu_target: TableMenuTarget::default(),
            cell_ranges: false,
            frozen: 0,
            range_anchor: None,
            range_drag: false,
            painted_range: None,
            marked: HashSet::new(),
            deleted: HashSet::new(),
            reorderable: false,
            column_drop: None,
        }
    }

    /**
     * Zebra striping: alternate rows get a subtle fill instead of row
     * dividers. Stripes follow the displayed order, so they stay regular
     * after sorting.
     */
    #[doc(alias = "zebra")]
    #[must_use]
    pub fn striped(mut self, striped: bool) -> Self {
        self.striped = striped;
        self
    }

    /**
     * Shows the empty string as a muted `EMPTY`, so it can't be taken for
     * a blank cell. For data, where the empty string is a value of its own.
     */
    #[must_use]
    pub fn mark_empty(mut self, mark_empty: bool) -> Self {
        self.mark_empty = mark_empty;
        self
    }

    /**
     * Edits every text cell in the larger multi-line box (Cmd/Ctrl+Enter
     * saves, Enter adds a line), not only values with line breaks. For
     * grids where editing in place feels cramped.
     */
    #[must_use]
    pub fn expand_editor(mut self, expand_editor: bool) -> Self {
        self.expand_editor = expand_editor;
        self
    }

    /**
     * Numbers the rows in a column pinned at the left edge (1 for the
     * first row shown), whose header corner holds a button fitting every
     * column ([`Self::fit_columns`]). Blank rows past the last one stay
     * unnumbered.
     */
    #[must_use]
    pub fn row_numbers(mut self, row_numbers: bool) -> Self {
        self.row_numbers = row_numbers;
        self
    }

    /**
     * Whether a data grid fills the space past its last row with blank
     * rows (on by default).
     * Off, the rows end where they end, as a file list does, and no rows
     * show the empty text.
     */
    #[must_use]
    pub fn fill_rows(mut self, fill: bool) -> Self {
        self.fill_rows = fill;
        self
    }

    /**
     * Whether lines part the columns (on by default). Off, a column still
     * resizes from its edge, whose line shows while it is grabbed or
     * hovered.
     */
    #[must_use]
    pub fn column_lines(mut self, lines: bool) -> Self {
        self.column_lines = lines;
        self
    }

    /**
     * Whether a data grid selects whole rows (off by default): a click,
     * Shift with the arrows or a drag takes every column of its rows, which
     * show the row highlight instead of the cell cursor and range outline,
     * as a file list does. The cursor's column is still kept, so
     * [`Self::cursor_cell`] names the cell clicked.
     */
    #[must_use]
    pub fn whole_rows(mut self, whole: bool) -> Self {
        self.whole_rows = whole;
        self
    }

    /// Makes every column resizable, as if each had [`Column::resizable`].
    #[must_use]
    pub fn resizable_columns(mut self, resizable: bool) -> Self {
        self.resizable_columns = resizable;
        self
    }

    /**
     * Outlines the table in the ring color while it has focus (on by
     * default). Off, focus shows only through the cell cursor and the selection, for a table that
     * fills a pane where an outline would box it in.
     */
    #[must_use]
    pub fn focus_ring(mut self, show: bool) -> Self {
        self.focus_ring = show;
        self
    }

    /**
     * Drops the outer border and rounded corners, for a table that fills
     * a container with its own edges (a resizable panel, a card). The
     * border only shows, in the ring color, while the table has focus.
     */
    #[must_use]
    pub fn borderless(mut self, borderless: bool) -> Self {
        self.borderless = borderless;
        self
    }

    /**
     * Dims the table under a spinner while a new result is on its way (a
     * query running). The overlay takes the mouse so old rows aren't picked;
     * clear it when the rows arrive.
     */
    #[must_use]
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// Turns the loading overlay on or off.
    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        if self.loading != loading {
            self.loading = loading;
            cx.notify();
        }
    }

    /// Whether the loading overlay is showing.
    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.loading
    }

    /**
     * Changes the size of the rows and their text, e.g. when a density
     * preference changes.
     */
    pub fn set_size(&mut self, size: Size, cx: &mut Context<Self>) {
        if self.size != size {
            self.size = size;
            cx.notify();
        }
    }

    pub(crate) fn row_height(&self) -> Pixels {
        row_height(self.size)
    }

    /**
     * Text shown when there are no rows (default "No results."). A data
     * grid with columns shows blank rows instead.
     */
    #[must_use]
    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    /// Allows selecting several rows (see the type docs for the gestures).
    #[must_use]
    pub fn multi_select(mut self, multi_select: bool) -> Self {
        self.multi_select = multi_select;
        self
    }

    /// Sets the initial rows (builder form of [`Self::set_rows`]).
    #[must_use]
    pub fn rows(mut self, rows: Vec<Vec<SharedString>>) -> Self {
        self.replace_rows(rows);
        self
    }

    /**
     * Replaces the data. Clears the selection and closes an open cell
     * editor, keeps the sort.
     */
    pub fn set_rows(&mut self, rows: Vec<Vec<SharedString>>, cx: &mut Context<Self>) {
        self.replace_rows(rows);
        cx.notify();
    }

    /// Scrolls back to the first row, e.g. after showing another page.
    pub fn scroll_to_top(&mut self, cx: &mut Context<Self>) {
        self.scroll_handle.scroll_to_item_top(0);
        cx.notify();
    }

    fn replace_rows(&mut self, rows: Vec<Vec<SharedString>>) {
        self.rows = rows;
        self.selected.clear();
        self.active = None;
        self.anchor = None;
        self.range_anchor = None;
        self.editing = None;
        self.last_commit = None;
        self.rearrange();
    }

    /**
     * Sets one cell (data row, column), e.g. to apply a
     * [`TableEvent::CellEdited`]. Keeps the selection; the row moves if
     * the table is sorted by that column.
     */
    pub fn set_cell(
        &mut self,
        row: usize,
        column: usize,
        value: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        if self.write_cell(row, column, value.into()) {
            self.finish_write();
            cx.notify();
        }
    }

    /**
     * Marks cells (data row, column) as changed: a warning-tinted
     * background, for edits waiting to be saved. Replaces the earlier
     * marks. They are by position, so clear or reset them when the rows
     * are replaced.
     */
    pub fn set_marked_cells(
        &mut self,
        cells: impl IntoIterator<Item = (usize, usize)>,
        cx: &mut Context<Self>,
    ) {
        let marked: HashSet<_> = cells.into_iter().collect();
        if marked != self.marked {
            self.marked = marked;
            cx.notify();
        }
    }

    /**
     * Marks data rows as deleted: struck through, dimmed and tinted, for
     * deletions waiting to be saved. Replaces the earlier set; by position,
     * like [`Self::set_marked_cells`]. The rows stay editable: refusing
     * edits to them is the app's call.
     */
    pub fn set_deleted_rows(
        &mut self,
        rows: impl IntoIterator<Item = usize>,
        cx: &mut Context<Self>,
    ) {
        let deleted: HashSet<_> = rows.into_iter().collect();
        if deleted != self.deleted {
            self.deleted = deleted;
            cx.notify();
        }
    }

    fn write_cell(&mut self, row: usize, column: usize, value: SharedString) -> bool {
        let cells = match &mut self.remote {
            Some(cache) => cache.row_mut(row),
            None => self.rows.get_mut(row),
        };
        let Some(cells) = cells else {
            return false;
        };
        if cells.len() <= column {
            cells.resize(column + 1, SharedString::default());
        }
        cells[column] = value;
        true
    }

    fn finish_write(&mut self) {
        self.rearrange();
        if let Some(display_ix) = self.active_display() {
            self.scroll_handle.scroll_to_item(display_ix);
        }
    }

    /// A row's cells, by index into the original rows.
    #[must_use]
    pub fn row(&self, row: usize) -> Option<&[SharedString]> {
        self.row_cells(row)
    }

    /// Number of rows.
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.total_rows()
    }

    /**
     * The active row (last clicked or reached with the keyboard), as an
     * index into the original rows. `None` when nothing is selected.
     */
    #[must_use]
    pub fn selected_row(&self) -> Option<usize> {
        self.active
            .filter(|row| self.selected.contains(row) && self.display_ix(*row).is_some())
    }

    /**
     * The cell the cell cursor is on, as (row, column) in the original
     * `rows` order, when the table has one (editable columns or
     * [`Self::cell_ranges`]) and a row is active. Follow it with
     * [`TableEvent::Select`] and [`TableEvent::RangeChange`].
     */
    #[must_use]
    pub fn cursor_cell(&self) -> Option<(usize, usize)> {
        let row = self.active?;
        Some((row, self.cursor_column()?))
    }

    /**
     * All selected rows that show, as indices into the original rows, in
     * display order. Rows a filter hides stay selected but are not listed
     * until they show again.
     */
    #[must_use]
    pub fn selected_rows(&self) -> Vec<usize> {
        if self.order.is_identity() {
            // In display order already, and cheaper than walking every row.
            return self
                .selected
                .iter()
                .copied()
                .filter(|&row| self.order.get(row).is_some())
                .collect();
        }
        self.order
            .iter()
            .filter(|row| self.selected.contains(row))
            .collect()
    }

    /**
     * Makes row `row` (an index into the original rows) the active one,
     * scrolled into view, as a click would: alone, or with `toggle` (a
     * multi-select table) flipped in or out of the selection. Returns
     * whether it could: not for a row missing or hidden by a filter.
     */
    pub fn select_row(&mut self, row: usize, toggle: bool, cx: &mut Context<Self>) -> bool {
        let Some(display_ix) = self.display_ix(row) else {
            return false;
        };
        self.select_display(display_ix, false, toggle, cx);
        true
    }

    /**
     * Clears the selection and the active row (so the cell cursor
     * disappears); the arrow keys start again from the top.
     */
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.active = None;
        self.anchor = None;
        if !self.selected.is_empty() {
            self.selected.clear();
            cx.emit(TableEvent::SelectionChange);
        }
        cx.notify();
    }

    /// Current sort.
    #[must_use]
    pub fn sort(&self) -> Option<(usize, SortDirection)> {
        self.sorts.primary()
    }

    /**
     * Current width of `column`: its fixed or resized width, otherwise the
     * width it was last painted at.
     */
    #[must_use]
    pub fn column_width(&self, column: usize) -> Option<Pixels> {
        self.widths
            .get(column)
            .copied()
            .flatten()
            .or_else(|| self.measured.get(column).copied())
    }

    /// Sets a column's width, as if the user had resized it.
    pub fn set_column_width(&mut self, column: usize, width: Pixels, cx: &mut Context<Self>) {
        if let Some(slot) = self.widths.get_mut(column) {
            *slot = Some(width.max(self.columns[column].min_width));
            cx.notify();
        }
    }

    /**
     * The width of the line a cell draws for `text` (line breaks show as `⏎`, see
     * `shown_line`); shaped only, never painted.
     */
    pub(super) fn text_width(
        &self,
        text: &str,
        weight: FontWeight,
        window: &Window,
        cx: &App,
    ) -> Pixels {
        let line = if self.mark_empty && text.is_empty() {
            Cow::Borrowed(EMPTY_WORD)
        } else {
            shown_line(text)
        };
        if line.is_empty() {
            return Pixels::ZERO;
        }
        let run = TextRun {
            len: line.len(),
            font: Font {
                weight,
                ..font(cx.theme().mono_font_family.clone())
            },
            color: cx.theme().colors.foreground,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(
                SharedString::from(line.into_owned()),
                self.size.text_size(),
                &[run],
                None,
            )
            .width()
    }

    /**
     * Sizes `column` to its widest content: the header (with its sort
     * icon) and every row's text. A column with a custom renderer is
     * measured from the rows currently on screen.
     */
    pub fn fit_column(&mut self, column: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.fit_to(column, None, window, cx);
    }

    /**
     * Where rows with a NULL sort in a sorted column: as the smallest value
     * (the default: first ascending, last descending), or always first or
     * last. Rows fetched from a database come sorted already; this is for
     * rows the table holds.
     */
    #[must_use]
    pub fn nulls(mut self, nulls: NullsOrder) -> Self {
        self.sorts.set_nulls(nulls);
        self.rearrange();
        self
    }

    /// Changes where NULLs sort (see [`Self::nulls`]) and re-sorts.
    pub fn set_nulls(&mut self, nulls: NullsOrder, cx: &mut Context<Self>) {
        self.sorts.set_nulls(nulls);
        self.sorted(cx);
    }

    /**
     * Sorts by `column` alone. Numbers (including `1,234` and `$5`) sort
     * numerically, everything else case-insensitively.
     */
    pub fn sort_by(&mut self, column: usize, direction: SortDirection, cx: &mut Context<Self>) {
        self.sorts.set(column, direction);
        self.sorted(cx);
        cx.emit(TableEvent::Sort(column, direction));
    }

    /**
     * Sorts by `column` after the current keys, or changes its direction
     * when it already is a key (what Shift-clicking a header does).
     */
    pub fn add_sort(&mut self, column: usize, direction: SortDirection, cx: &mut Context<Self>) {
        self.sorts.add(column, direction);
        self.sorted(cx);
        cx.emit(TableEvent::Sort(column, direction));
    }

    /// Replaces every sort key, most significant first, as one change.
    pub fn set_sorts(&mut self, keys: &[(usize, SortDirection)], cx: &mut Context<Self>) {
        self.sorts.clear();
        for &(column, direction) in keys {
            self.sorts.add(column, direction);
        }
        self.sorted(cx);
    }

    /// Removes the sort, showing rows in their original order.
    pub fn clear_sort(&mut self, cx: &mut Context<Self>) {
        self.sorts.clear();
        self.sorted(cx);
    }

    /// The sort keys, most significant first.
    #[must_use]
    pub fn sorts(&self) -> &[(usize, SortDirection)] {
        self.sorts.keys()
    }

    fn sorted(&mut self, cx: &mut Context<Self>) {
        self.range_anchor = None;
        self.rearrange();
        cx.emit(TableEvent::SortChange);
        cx.notify();
    }

    /// Rebuilds the display order from the filters and the sort keys.
    fn rearrange(&mut self) {
        self.order = if self.remote.is_some() {
            // The database sorted and filtered already.
            Order::Identity(self.total_rows())
        } else if self.server_order {
            /*
             * Sorted and filtered by the database, but a find
             * ([`Self::set_filter`]) looks in the page given.
             */
            if self.filter.any().is_empty() {
                Order::Identity(self.total_rows())
            } else {
                Order::Mapped(
                    (0..self.rows.len())
                        .filter(|&ix| self.filter.matches_any(&self.rows[ix]))
                        .collect(),
                )
            }
        } else {
            Order::Mapped(query::arrange(&self.rows, &self.filter, &self.sorts))
        };
    }

    fn toggle_sort(&mut self, column: usize, extend: bool, cx: &mut Context<Self>) {
        let direction = self.sorts.click(column, extend);
        self.sorted(cx);
        if let Some(direction) = direction {
            cx.emit(TableEvent::Sort(column, direction));
        }
    }

    fn display_ix(&self, data_ix: usize) -> Option<usize> {
        self.order.position(data_ix)
    }

    fn active_display(&self) -> Option<usize> {
        self.active.and_then(|row| self.display_ix(row))
    }

    /**
     * Makes `display_ix` the active row. `extend` selects the range from
     * the anchor to it; `toggle` flips it in or out of the selection;
     * neither selects it alone.
     */
    fn select_display(
        &mut self,
        display_ix: usize,
        extend: bool,
        toggle: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(data_ix) = self.order.get(display_ix) else {
            return;
        };
        self.range_anchor = None;
        let extend = extend && self.multi_select;
        let toggle = toggle && self.multi_select;
        let before = self.selected.clone();

        if extend && let Some(anchor) = self.anchor.and_then(|row| self.display_ix(row)) {
            let (from, to) = (anchor.min(display_ix), anchor.max(display_ix));
            self.selected = self.order.range(from..to + 1).collect();
        } else if toggle {
            if !self.selected.remove(&data_ix) {
                self.selected.insert(data_ix);
            }
            self.anchor = Some(data_ix);
        } else {
            self.selected = BTreeSet::from([data_ix]);
            self.anchor = Some(data_ix);
        }

        self.active = Some(data_ix);
        self.scroll_handle.scroll_to_item(display_ix);
        cx.emit(TableEvent::Select(data_ix));
        if self.selected != before {
            cx.emit(TableEvent::SelectionChange);
        }
        cx.notify();
    }

    fn on_row_click(&mut self, display_ix: usize, event: &ClickEvent, cx: &mut Context<Self>) {
        let modifiers: Modifiers = event.modifiers();
        self.select_display(display_ix, modifiers.shift, modifiers.secondary(), cx);
    }

    fn next_display(&self) -> usize {
        self.active_display()
            .map_or(0, |ix| (ix + 1).min(self.order.len().saturating_sub(1)))
    }

    fn prev_display(&self) -> usize {
        self.active_display().map_or(0, |ix| ix.saturating_sub(1))
    }

    fn select_next(&mut self, _: &SelectNextRow, _: &mut Window, cx: &mut Context<Self>) {
        self.select_display(self.next_display(), false, false, cx);
    }

    fn select_prev(&mut self, _: &SelectPrevRow, _: &mut Window, cx: &mut Context<Self>) {
        self.select_display(self.prev_display(), false, false, cx);
    }

    fn extend_next(&mut self, _: &ExtendSelectionNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.extend_rows(1, cx) {
            return;
        }
        self.select_display(self.next_display(), true, false, cx);
    }

    fn extend_prev(&mut self, _: &ExtendSelectionPrev, _: &mut Window, cx: &mut Context<Self>) {
        if self.extend_rows(-1, cx) {
            return;
        }
        self.select_display(self.prev_display(), true, false, cx);
    }

    fn select_first(&mut self, _: &SelectFirstRow, _: &mut Window, cx: &mut Context<Self>) {
        self.select_display(0, false, false, cx);
    }

    fn select_last(&mut self, _: &SelectLastRow, _: &mut Window, cx: &mut Context<Self>) {
        self.select_display(self.order.len().saturating_sub(1), false, false, cx);
    }

    /// Escape: undoes a resize under way, else clears the selection, or passes the key on.
    fn escape(&mut self, _: &ClearSelection, _: &mut Window, cx: &mut Context<Self>) {
        // Given up on midway: back to the width it had.
        if let Some((column, _, width)) = self.resizing.take() {
            self.set_column_width(column, width, cx);
            cx.emit(TableEvent::ColumnResize(column, width));
            return;
        }
        if self.collapse_range(cx) {
            return;
        }
        if self.selected.is_empty() && self.active.is_none() {
            cx.propagate();
            return;
        }
        self.clear_selection(cx);
    }

    fn select_all(&mut self, _: &SelectAllRows, _: &mut Window, cx: &mut Context<Self>) {
        if self.select_all_cells(cx) {
            return;
        }
        // A result of millions of rows is not selected whole.
        if !self.multi_select || self.remote.is_some() {
            cx.propagate();
            return;
        }
        if self.selected.len() != self.rows.len() {
            self.selected = (0..self.rows.len()).collect();
            cx.emit(TableEvent::SelectionChange);
            cx.notify();
        }
    }

    fn end_press(&mut self, cx: &mut Context<Self>) {
        let dragging = std::mem::take(&mut self.range_drag);
        if self.resizing.take().is_some() || dragging {
            cx.notify();
        }
    }

    /**
     * Moves the table along one axis a swipe (see [`SwipeAxis`]). The rows
     * (deeper) have already moved by this event, so a sideways swipe puts
     * them back where they were before it.
     */
    fn on_wheel(
        &mut self,
        event: &gpui::ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta = event.delta.pixel_delta(window.line_height());
        let axis = self.swipe.follow(delta, event.touch_phase);
        // With no vertical part, the rows took the sideways one for theirs.
        if axis == Axis::Horizontal || delta.y == Pixels::ZERO {
            self.scroll_handle.set_offset_y(self.row_scroll_y);
        }
        let room = point(
            self.x_scroll.max_offset().x,
            self.scroll_handle.max_offset().y,
        );
        if axis == Axis::Horizontal {
            let mut offset = self.x_scroll.offset();
            offset.x = (offset.x + delta.x).clamp(-room.x, Pixels::ZERO);
            self.x_scroll.set_offset(offset);
            cx.notify();
        }
        contain_axis(axis, room, cx);
    }

    fn start_resize(&mut self, column: usize, event: &MouseDownEvent) {
        if let Some(width) = self.column_width(column) {
            self.resizing = Some((column, event.position.x, width));
        }
    }

    fn resize(&mut self, event: &DragMoveEvent<ResizeColumn>, cx: &mut Context<Self>) {
        let drag = *event.drag(cx);
        let Some((column, start_x, start_width)) = self.resizing else {
            return;
        };
        if drag.table != cx.entity_id() || drag.column != column {
            return;
        }
        let min = self.columns[column].min_width;
        let width = (start_width + event.event.position.x - start_x).max(min);
        if self.widths[column] != Some(width) {
            self.widths[column] = Some(width);
            cx.emit(TableEvent::ColumnResize(column, width));
            cx.notify();
        }
    }
}

/**
 * What a cell's text is when shown or copied: `NULL` for [`NULL_CELL`],
 * nothing for [`DEFAULT_CELL`] (the value isn't known yet).
 */
fn null_text(value: &str) -> &str {
    match value {
        NULL_CELL => "NULL",
        DEFAULT_CELL => "",
        _ => value,
    }
}

/// What a grid with [`Table::mark_empty`] shows for the empty string.
const EMPTY_WORD: &str = "EMPTY";

fn parse_number(s: &str) -> Option<f64> {
    let cleaned: String = s
        .chars()
        .filter(|c| !matches!(c, ',' | '$' | '%' | ' '))
        .collect();
    cleaned.parse().ok()
}

fn compare_cells(a: &str, b: &str) -> Ordering {
    match (a == NULL_CELL, b == NULL_CELL) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        (false, false) => {}
    }
    match (parse_number(a), parse_number(b)) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

impl EventEmitter<TableEvent> for Table {}

/**
 * Row density: `.xsmall()` or `.small()` for compact, data-heavy tables
 * (lower rows, tighter padding), `.large()` for roomier ones.
 */
impl Sizable for Table {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl Focusable for Table {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/**
 * A row's height in a table of `size`, header included; the skeleton's
 * rows match it.
 */
pub(crate) fn row_height(size: Size) -> Pixels {
    size.control_height() + px(4.)
}

/**
 * `clip` clips the content to the cell; an outlined cell doesn't, so its
 * outline can cover the row dividers, and clips its content in an inner box.
 */
fn cell(column: &Column, width: Option<Pixels>, size: Size, clip: bool) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .h_full()
        .px(size.padding_x())
        .when(clip, gpui::Styled::overflow_hidden)
        .whitespace_nowrap()
        .map(|this| match width {
            Some(width) => this.flex_none().w(width),
            /*
             * Flexible columns share the spare width but never shrink below
             * their minimum; past that the table scrolls sideways.
             */
            None => this.flex_1().min_w(column.min_width),
        })
        .when(column.align == ColumnAlign::End, gpui::Styled::justify_end)
}

const MARK_OPACITY: f32 = 0.2;

struct CellState {
    selected: bool,
    /// The cell cursor is on it (and the table has focus).
    cursor: bool,
    range: Option<RangeEdges>,
}

impl Table {
    fn content_min_width(&self) -> Pixels {
        self.visibility
            .shown()
            .iter()
            .map(|&ix| self.cell_width(ix).unwrap_or(self.columns[ix].min_width))
            .sum::<Pixels>()
            + self.gutter.unwrap_or_default()
    }

    /**
     * The outlined cell, as (data row, column, outline color): the open
     * editor, else the cell cursor while the table itself has focus.
     */
    fn outlined_cell(&self, window: &Window, cx: &App) -> Option<(usize, usize, gpui::Hsla)> {
        let c = cx.theme().colors;
        if let Some(edit) = &self.editing {
            let color = if edit.error.is_some() {
                c.destructive
            } else {
                c.ring
            };
            return Some((edit.row, edit.column, color));
        }
        // Whole rows outline the row, not its cell.
        let row = self
            .active
            .filter(|_| !self.whole_rows && self.focus_handle.is_focused(window))?;
        Some((row, self.cursor_column()?, c.ring))
    }

    /**
     * Where an outlined cell in the first row meets the header, the
     * header draws the outline's top edge over its divider: the body
     * clips anything above its first row.
     */
    fn header_outline(&self, window: &Window, cx: &App) -> Option<gpui::Div> {
        let (row, column, color) = self.outlined_cell(window, cx)?;
        if self.order.first() != Some(row) || !self.scroll_handle.is_at_top() {
            return None;
        }
        let mut left: Pixels = self
            .visibility
            .before(column)
            .map(|ix| self.column_width(ix).unwrap_or_default())
            .sum::<Pixels>()
            + self.gutter.unwrap_or_default();
        if column < self.frozen {
            left += self.pin_offset();
        }
        Some(
            div()
                .debug_selector(|| "table-header-outline".into())
                .absolute()
                .left(left)
                .w(self.column_width(column)?)
                .bottom_0()
                .h(px(1.))
                .bg(color),
        )
    }

    fn render_header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = cx.theme().colors;
        let cells: Vec<AnyElement> = self
            .visibility
            .shown()
            .iter()
            .map(|&ix| self.header_cell(ix, cx).into_any_element())
            .collect();
        let header = div()
            .flex()
            .flex_none()
            .h(self.row_height())
            .relative()
            /*
             * A child rather than a border, like the rows' dividers, so the
             * outline segment below can paint over it.
             */
            .pb(px(1.))
            .child(row_divider(c.border_variant))
            .when(self.column_lines, |this| this.bg(c.panel))
            .text_color(c.muted_foreground)
            .font_weight(FontWeight::MEDIUM);
        let corner = (!cells.is_empty()).then(|| self.fit_corner(cx));
        let gutter = self.gutter_cell(corner, cx);
        self.with_frozen(header, gutter, cells, c.background, None, px(1.), cx)
            .children(self.header_outline(window, cx))
    }

    fn header_cell(&self, ix: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = cx.theme().colors;
        let column = &self.columns[ix];
        let key = self
            .sorts
            .rank(ix)
            .map(|rank| (rank, self.sorts.keys()[rank].1));
        let sort_icon = match key {
            Some((_, SortDirection::Ascending)) => Some(IconName::ChevronUp),
            Some((_, SortDirection::Descending)) => Some(IconName::ChevronDown),
            None if column.sortable => Some(IconName::ArrowUpDown),
            None => None,
        };
        // With several keys, each shows its place in the order.
        let rank = key
            .filter(|_| self.sorts.keys().len() > 1)
            .map(|(rank, _)| (rank + 1).to_string());
        let measure = cx.entity();
        let (table, view) = (cx.entity_id(), cx.entity());
        let drop_side = self
            .column_drop
            .filter(|(target, _)| *target == ix && cx.has_active_drag())
            .map(|(_, place)| place);
        cell(column, self.cell_width(ix), self.size, true)
            .id(ix)
            .debug_selector(move || format!("table-header-{ix}"))
            .relative()
            .gap_1()
            .when(self.reorderable, |this| {
                let (over_view, drop_view) = (view.clone(), view);
                this.drag_source(ColumnDrag { table, column: ix }, self.column_title(ix))
                    .drop_zone::<ColumnDrag>(
                        move |drag| drag.table == table,
                        move |drag, pointer, bounds, _, cx| {
                            let place = halves(
                                f32::from(pointer.x),
                                f32::from(bounds.left()),
                                f32::from(bounds.right()),
                            );
                            over_view.update(cx, |this, cx| {
                                let next = this
                                    .column_drop_target(drag.column, ix, place)
                                    .map(|_| (ix, place));
                                if this.column_drop != next {
                                    this.column_drop = next;
                                    cx.notify();
                                }
                            });
                        },
                        move |drag, _, cx| {
                            drop_view.update(cx, |this, cx| this.drop_column(drag.column, cx));
                        },
                    )
            })
            .children(drop_side.map(|place| {
                let line = div().absolute().top_0().bottom_0().w(px(2.)).bg(c.ring);
                if place == DropPlace::Before {
                    line.left_0()
                } else {
                    line.right_0()
                }
            }))
            .child(column.title.clone())
            .children(sort_icon.map(|icon| Icon::new(icon).size_px(SORT_ICON_SIZE)))
            .children(rank)
            .when(column.sortable, |this| {
                this.cursor_pointer()
                    .hover(|s| s.text_color(c.foreground))
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        /*
                         * A resize that ends over the header isn't a
                         * click, nor is a right click (the menu's).
                         */
                        if this.resizing.is_none() && event.standard_click() {
                            this.toggle_sort(ix, event.modifiers().shift, cx);
                        }
                    }))
            })
            .when(self.menu_build.is_some(), |this| {
                this.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_menu(None, ix, event.position, window, cx);
                    }),
                )
            })
            /*
             * Records the painted width, so a flexible column can be
             * resized from where it is.
             */
            .child(
                canvas(
                    move |bounds, _, cx| {
                        measure.update(cx, |this, _| {
                            if let Some(width) = this.measured.get_mut(ix) {
                                *width = bounds.size.width;
                            }
                        });
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .when(column.resizable || self.resizable_columns, |this| {
                this.child(self.resize_handle(ix, cx))
            })
    }
}

impl Table {
    /**
     * Color of the line on `column`'s right edge, through the header and
     * every row: resizable columns only, and not the last one of a
     * bordered table (it would double the table's own border). A
     * borderless table has no border there, so its last column needs the
     * line to show where it ends. The ring color while resizing.
     */
    fn column_divider(&self, column: usize, cx: &App) -> Option<gpui::Hsla> {
        let resizable = self.columns[column].resizable || self.resizable_columns;
        if !resizable || (column == self.visibility.last() && !self.borderless) {
            return None;
        }
        let c = cx.theme().colors;
        let resizing = matches!(self.resizing, Some((col, ..)) if col == column);
        if resizing {
            return Some(c.ring);
        }
        self.line_color(cx)
    }

    fn resize_handle(&self, ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let ring = cx.theme().colors.ring;
        let divider = self.column_divider(ix, cx);
        div()
            .id(("resize", ix))
            .debug_selector(move || format!("table-resize-{ix}"))
            .absolute()
            .top_0()
            .bottom_0()
            /*
             * Inside the cell: cells clip their overflow, which also clips
             * hit-testing.
             */
            .right_0()
            .w(RESIZE_HANDLE_WIDTH)
            .flex()
            .justify_end()
            .cursor(CursorStyle::ResizeColumn)
            .group("table-resize")
            // Only the line lights up on hover, not the whole grab area.
            .child(
                div()
                    .w(px(1.))
                    .h_full()
                    .when_some(divider, gpui::Styled::bg)
                    .group_hover("table-resize", |s| s.bg(ring)),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                /*
                 * Stopped either way, so the header under the handle
                 * doesn't sort, nor does the table see the release.
                 */
                cx.stop_propagation();
                this.end_press(cx);
                if event.click_count() == 2 {
                    this.fit_column(ix, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                /*
                 * Not stopped: the drag below starts from this same
                 * mouse-down.
                 */
                cx.listener(move |this, event, _, _| this.start_resize(ix, event)),
            )
            .on_drag(
                ResizeColumn {
                    table: cx.entity_id(),
                    column: ix,
                },
                |_, _, _, cx| cx.new(|_| NoGhost),
            )
    }

    fn render_row(
        &self,
        display_ix: usize,
        columns: Option<&ColumnWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = cx.theme().colors;
        let Some(data_ix) = self.order.get(display_ix) else {
            return div().into_any_element();
        };
        let selected = self.selected.contains(&data_ix);
        /*
         * A grid shows the cell cursor and range instead of a row highlight,
         * unless it takes whole rows: then its range's rows are highlighted.
         */
        let highlighted = if self.whole_rows {
            self.painted_range
                .is_some_and(|rect| rect.rows().contains(&display_ix))
        } else {
            selected && !self.cell_ranges
        };
        let active = highlighted && self.active == Some(data_ix);
        let stripe = self.has_stripes(cx) && display_ix % 2 == 1;
        let cursor = (!self.whole_rows
            && self.active == Some(data_ix)
            && self.focus_handle.is_focused(window))
        .then(|| self.cursor_column())
        .flatten();
        let cells = self.drawn_cells(columns, |col| {
            let state = CellState {
                selected,
                cursor: cursor == Some(col),
                range: self.range_edges(display_ix, col),
            };
            self.render_cell(data_ix, col, state, window, cx)
        });
        let row = self
            .row_frame(stripe, cx)
            .id(display_ix)
            .debug_selector(move || format!("table-row-{display_ix}"))
            .cursor_pointer()
            .group("table-row")
            .hover(|s| s.bg(c.element_hover))
            .when(highlighted && !self.whole_rows, |this| {
                this.bg(c.element_selected)
            });
        let pinned_bg = if highlighted {
            c.element_selected
        } else {
            row_bg(stripe, &c)
        };
        self.with_frozen(
            row,
            self.gutter_cell(Some((display_ix + 1).to_string().into_any_element()), cx),
            cells,
            pinned_bg,
            Some("table-row"),
            self.row_bottom(cx),
            cx,
        )
        /*
         * Whole rows: a tint outlined round the range's rows, as a file
         * list marks the files picked.
         */
        .when(highlighted, |this| {
            this.children(self.whole_rows_outline(display_ix, cx))
        })
        /*
         * Selection = fill + a left bar, so it stays obvious on striped
         * rows too. The active row's bar is solid. It follows the pinned
         * columns, which cover the row's own left edge.
         */
        .when(highlighted && !self.whole_rows, |this| {
            this.child(
                div()
                    .absolute()
                    .left(self.pin_offset())
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(if active {
                        c.primary
                    } else {
                        c.primary.opacity(0.4)
                    }),
            )
        })
        .map(|row| self.row_mouse(row, data_ix, cx))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            // The cell's column first: a double-click opens its editor.
            if this.has_cell_cursor()
                && let Some(col) = this.column_at(event.position().x)
            {
                this.set_active_column(col, cx);
            }
            // GPUI reports right clicks too; those open the menu.
            if !event.standard_click() {
                return;
            }
            // A grid's cells took the press already.
            if !this.cell_ranges {
                this.finish_edit(window, cx);
                window.focus(&this.focus_handle, cx);
                this.on_row_click(display_ix, event, cx);
            }
            if event.click_count() >= 2 && !event.modifiers().modified() {
                let column = this.column_at(event.position().x);
                if column
                    .is_some_and(|col| this.columns.get(col).is_some_and(|c| c.editor.is_some()))
                {
                    this.begin_edit(None, None, window, cx);
                } else if let Some(column) = column.filter(|_| event.click_count() == 2) {
                    // Once: a third click is no second double-click.
                    cx.emit(TableEvent::CellActivated {
                        row: data_ix,
                        column,
                    });
                }
            }
        }))
        .into_any_element()
    }

    /// [`cell_text`], with the empty string and what [`Table::set_filter`] finds marked.
    fn plain_value(&self, value: SharedString, cx: &App) -> AnyElement {
        if self.mark_empty && value.is_empty() {
            return muted_word(div().min_w_0().truncate(), EMPTY_WORD, cx);
        }
        match self.filter.any() {
            "" => cell_text(value, cx),
            found => cell_text_found(value, found, cx),
        }
    }

    /// The row numbers' cell of a row; `None` while row numbers are off.
    fn gutter_cell(&self, content: Option<AnyElement>, cx: &App) -> Option<AnyElement> {
        let c = cx.theme().colors;
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .w(self.gutter?)
                .h_full()
                .relative()
                .px(self.size.padding_x())
                .text_color(c.muted_foreground)
                .children(content)
                .children(self.line_color(cx).map(column_line))
                .into_any_element(),
        )
    }

    /// Sizes the row numbers' column to the widest number shown, at least two digits.
    fn measure_gutter(&mut self, window: &Window, cx: &App) {
        self.gutter = self.row_numbers.then(|| {
            let widest = "9".repeat((self.order.len() + 1).to_string().len().max(2));
            self.text_width(&widest, FontWeight::NORMAL, window, cx) + self.size.padding_x() * 2.
        });
    }

    /// Stripes and column lines both asked for: Console keeps to the lines, Raised draws both.
    fn has_stripes(&self, cx: &App) -> bool {
        self.striped && (!self.column_lines || cx.theme().style().is_raised())
    }

    /// The line between columns, a step stronger on stripes, which would swallow the faint one.
    fn line_color(&self, cx: &App) -> Option<gpui::Hsla> {
        let c = cx.theme().colors;
        self.column_lines.then_some(if self.has_stripes(cx) {
            c.border
        } else {
            c.border_variant
        })
    }

    fn row_frame(&self, stripe: bool, cx: &App) -> gpui::Div {
        let c = cx.theme().colors;
        div()
            .flex()
            .w_full()
            .h(self.row_height())
            .relative()
            /*
             * The divider is a child, not a border: GPUI paints borders
             * over children, which would hide the bottom of a cell outline
             * drawn on it.
             */
            .when(!self.has_stripes(cx), |this| {
                this.pb(px(1.)).child(row_divider(c.border_variant))
            })
            .when(stripe, |this| this.bg(row_bg(true, &c)))
    }

    /// A picked row's tint and its share of the range's outline, with [`Self::whole_rows`].
    fn whole_rows_outline(&self, display_ix: usize, cx: &App) -> Option<gpui::Div> {
        let rect = self.painted_range.filter(|_| self.whole_rows)?;
        let c = cx.theme().colors;
        Some(
            div()
                .absolute()
                .inset_0()
                .bg(c.primary.opacity(0.15))
                .border_color(c.primary)
                .border_l_1()
                .border_r_1()
                .when(display_ix == rect.top, gpui::Styled::border_t_1)
                .when(display_ix == rect.bottom, gpui::Styled::border_b_1),
        )
    }

    fn row_bottom(&self, cx: &App) -> Pixels {
        if self.has_stripes(cx) { px(0.) } else { px(1.) }
    }

    #[allow(clippy::too_many_lines)] // Content, outline, range, clicks and menu.
    fn render_cell(
        &self,
        data_ix: usize,
        col: usize,
        state: CellState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let CellState {
            selected,
            cursor: is_cursor,
            range,
        } = state;
        let c = cx.theme().colors;
        let column = &self.columns[col];
        let edit = self
            .editing
            .as_ref()
            .filter(|edit| edit.row == data_ix && edit.column == col);
        let outlined = edit.is_some() || is_cursor;
        /*
         * No id or listeners of its own: the row takes a cell's clicks (see
         * `Self::row_mouse`), so a cell costs only its box and its text.
         */
        let cell = cell(column, self.cell_width(col), self.size, !outlined)
            .debug_selector(move || format!("table-cell-{data_ix}-{col}"))
            .relative();
        if let Some(edit) = edit {
            return self.render_editor(cell.id(col), column, edit, window, cx);
        }
        let divider = self.column_divider(col, cx);
        let pending = self.row_state(data_ix);
        if pending != RowState::Ready {
            return pending_cell(cell, pending, divider.map(column_line), cx);
        }
        let value = self.cell_value(data_ix, col);
        let content = match &column.render {
            Some(render) => {
                let content = render(
                    &CellContext {
                        row: data_ix,
                        column: col,
                        value,
                        selected,
                    },
                    window,
                    cx,
                );
                /*
                 * Records the content's own width for `fit_column`: text is
                 * measured directly, custom content only once painted.
                 */
                let measure = cx.entity();
                div()
                    .flex_none()
                    .relative()
                    .child(content)
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                measure.update(cx, |this, _| {
                                    if let Some(width) = this.rendered_widths.get_mut(col) {
                                        *width = (*width).max(bounds.size.width);
                                    }
                                });
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .into_any_element()
            }
            None => self.plain_value(value, cx),
        };
        // Where other columns take edits, the ones that don't are greyed.
        let read_only = column.editor.is_none() && self.has_editors();
        cell.when(read_only, |this| this.text_color(c.muted_foreground))
            .when(
                !self.marked.is_empty() && self.marked.contains(&(data_ix, col)),
                |this| this.bg(cx.theme().syntax.warning.opacity(MARK_OPACITY)),
            )
            .when(
                !self.deleted.is_empty() && self.deleted.contains(&data_ix),
                |this| {
                    this.debug_selector(|| "deleted-cell".into())
                        .line_through()
                        .text_color(c.muted_foreground)
                        .bg(c.destructive.opacity(MARK_OPACITY))
                },
            )
            .map(|this| {
                /*
                 * The cursor's outline paints over the column's divider, so
                 * it can't be the border, which GPUI paints over children.
                 */
                if outlined {
                    this.child(clipped(column, content))
                        .children(divider.map(column_line))
                        .child(cell_outline(c.ring, self.has_stripes(cx)))
                } else {
                    this.child(content)
                        .when_some(divider, |this, color| this.border_r_1().border_color(color))
                }
            })
            .children(range.map(|edges| range_overlay(edges, cx)))
            .when_some(self.link_arrow(data_ix, col, cx), |this, arrow| {
                this.pr(self.link_inset()).child(arrow)
            })
            .into_any_element()
    }

    fn render_editor(
        &self,
        cell: gpui::Stateful<gpui::Div>,
        column: &Column,
        edit: &Editing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = cx.theme().colors;
        if edit.expanded
            && let Some(input) = &edit.input
        {
            return self.render_expanded_editor(cell, column, edit, input, cx);
        }
        let content = match (&edit.input, &column.editor) {
            /*
             * A plain input has no padding, but its transparent border would
             * still push the text 1px right of the other cells'.
             */
            (Some(input), _) => div()
                .flex_1()
                .ml(px(-1.))
                .child(input.clone())
                .into_any_element(),
            (None, Some(ColumnEditor::Custom(render))) => render(
                &CellEditor {
                    row: edit.row,
                    column: edit.column,
                    value: edit.value.clone(),
                    error: edit.error.clone(),
                    table: cx.weak_entity(),
                },
                window,
                cx,
            ),
            (None, _) => gpui::Empty.into_any_element(),
        };
        let outline = if edit.error.is_some() {
            c.destructive
        } else {
            c.ring
        };
        /*
         * A text editor keeps the cell's padding, so the text doesn't move
         * when editing starts; the field's own background sets it apart
         * from the selected row's fill.
         */
        cell.bg(c.background)
            .when(edit.input.is_none(), gpui::Styled::px_1)
            .child(
                div()
                    .key_context(EDITOR_CONTEXT)
                    .track_focus(&self.editor_focus)
                    .on_action(cx.listener(Self::commit_next))
                    .on_action(cx.listener(Self::commit_prev))
                    .on_action(cx.listener(Self::cancel))
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(content),
            )
            .child(cell_outline(outline, self.has_stripes(cx)))
            .children(edit.error.clone().map(|message| {
                div().absolute().left_0().top_full().child(deferred(
                    anchored().snap_to_window_with_margin(px(8.)).child(
                        div()
                            .mt_1()
                            .px_2()
                            .py_1()
                            .bg(c.popover)
                            .text_color(c.destructive)
                            .text_size(cx.theme().metrics.font_size_sm)
                            .border_1()
                            .border_color(c.destructive)
                            .radius(Radius::Md, cx)
                            .shadow_md()
                            .child(message),
                    ),
                ))
            }))
            // Clicks inside the editor stay there instead of reaching the row.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .into_any_element()
    }
}

impl Table {
    /**
     * The editor of a value that doesn't fit its cell: the cell keeps
     * showing the value, and a box at least as wide as the cell floats over
     * the grid with the whole value in a multi-line field. Cmd/Ctrl+Enter
     * saves (Enter adds a line), Escape cancels, clicking away saves; an
     * app rebinds `InputSubmit` and `InputNewLine` under
     * `TableCellEditor > TextInput`, and the hint under the field follows.
     */
    fn render_expanded_editor(
        &self,
        cell: gpui::Stateful<gpui::Div>,
        column: &Column,
        edit: &Editing,
        input: &Entity<TextInput>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = cx.theme().colors;
        let width = self
            .column_width(edit.column)
            .unwrap_or(EXPANDED_MIN_WIDTH)
            .max(EXPANDED_MIN_WIDTH);
        let small = cx.theme().metrics.font_size_sm;
        let panel = div()
            .debug_selector(|| "table-expanded-editor".into())
            .w(width)
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .bg(c.popover)
            .border_1()
            .border_color(if edit.error.is_some() {
                c.destructive
            } else {
                c.ring
            })
            /*
             * Square like the cells it opens from: part of the grid, not a
             * floating menu.
             */
            .shadow_lg()
            .child(input.clone())
            .children(edit.error.clone().map(|message| {
                div()
                    .text_size(small)
                    .text_color(c.destructive)
                    .child(message)
            }))
            .child(
                div()
                    .text_size(small)
                    .text_color(c.muted_foreground)
                    .child(edit::editor_hint(cx)),
            )
            // Clicks inside stay there instead of reaching the rows under it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        cell.bg(c.background)
            .child(clipped(column, self.plain_value(edit.value.clone(), cx)))
            .child(cell_outline(c.ring, self.has_stripes(cx)))
            .child(
                /*
                 * The field keeps the editor's key context, so Escape and
                 * Tab still reach the table's actions.
                 */
                div()
                    .key_context(EDITOR_CONTEXT)
                    .track_focus(&self.editor_focus)
                    .on_action(cx.listener(Self::commit_next))
                    .on_action(cx.listener(Self::commit_prev))
                    .on_action(cx.listener(Self::cancel))
                    .absolute()
                    .left_0()
                    .top_0()
                    .child(deferred(
                        anchored().snap_to_window_with_margin(px(8.)).child(panel),
                    )),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .into_any_element()
    }
}

const EXPANDED_MIN_WIDTH: Pixels = px(360.);

/// A cell whose row has not arrived: a bar while on its way, a mark once it failed.
fn pending_cell(
    cell: gpui::Div,
    state: RowState,
    divider: Option<gpui::Div>,
    cx: &App,
) -> AnyElement {
    let c = cx.theme().colors;
    let mark = match state {
        RowState::Failed => Icon::new(IconName::TriangleAlert)
            .size_px(SORT_ICON_SIZE)
            .color(c.destructive)
            .into_any_element(),
        _ => div()
            .h(px(6.))
            .w_1_2()
            .max_w(px(72.))
            .bg(c.muted)
            .into_any_element(),
    };
    cell.child(mark).children(divider).into_any_element()
}

/**
 * A row's own background: frozen cells must match it, or what scrolls
 * beneath shows as a seam.
 */
fn row_bg(stripe: bool, c: &crate::theme::ThemeColors) -> gpui::Hsla {
    if stripe { c.panel } else { c.background }
}

fn column_line(color: gpui::Hsla) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(1.))
        .bg(color)
}

fn row_divider(color: gpui::Hsla) -> gpui::Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(1.))
        .bg(color)
}

/**
 * An outlined cell's content, clipped in an inner box since the cell
 * itself doesn't clip (see [`cell`]).
 */
fn clipped(column: &Column, content: AnyElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .when(column.align == ColumnAlign::End, gpui::Styled::justify_end)
        .child(content)
}

/**
 * The cell cursor's (or an open editor's) outline, drawn over the cell so
 * it doesn't shift the content. It reaches 1px above the cell, over the
 * divider or the row before (in the first row the body clips that and the
 * header draws the edge instead), and between row dividers 1px below as
 * well; beside a divider it would read as a 2px edge. Striped rows have no
 * dividers, and the next row would paint over a pixel below, so there the
 * bottom stays inside. Square at any radius: it is part of the grid.
 */
fn cell_outline(color: gpui::Hsla, striped: bool) -> gpui::Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(px(-1.))
        .bottom(if striped { px(0.) } else { px(-1.) })
        .border_1()
        .border_color(color)
}

/**
 * Blank rows follow a data grid's last real one up to this many, enough to fill
 * a tall window; the body clips the rest.
 */
const FILL_ROWS: usize = 80;

impl Table {
    /**
     * A data grid fills the space past its last row with blank rows; any other
     * table with no rows says so in text.
     */
    fn render_body(&self, rows: VirtualList, cx: &mut Context<Self>) -> AnyElement {
        let fills = self.fill_rows && self.cell_ranges && !self.visibility.shown().is_empty();
        if fills && self.order.len() < FILL_ROWS {
            return div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(self.render_blank_rows(self.order.len(), cx))
                .child(rows)
                .into_any_element();
        }
        if !self.order.is_empty() {
            return rows.into_any_element();
        }
        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .py_6()
            .text_color(cx.theme().colors.muted_foreground)
            .child(self.empty_text.clone())
            .into_any_element()
    }

    /**
     * Empty rows drawn like real ones from display row `first` down, behind the rows.
     * No record is behind them: a double-click only says which column it hit.
     */
    fn render_blank_rows(&self, first: usize, cx: &mut Context<Self>) -> gpui::Div {
        let c = cx.theme().colors;
        let columns = self.drawn_columns.as_ref();
        let rows = (first..FILL_ROWS).map(|display_ix| {
            let stripe = self.has_stripes(cx) && display_ix % 2 == 1;
            let cells = self.drawn_cells(columns, |col| {
                cell(&self.columns[col], self.cell_width(col), self.size, true)
                    .children(self.column_divider(col, cx).map(column_line))
                    .relative()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            if event.click_count >= 2 {
                                cx.emit(TableEvent::BlankRowClick { column: col });
                            }
                        }),
                    )
                    .into_any_element()
            });
            let row = self.row_frame(stripe, cx).flex_none();
            let pinned_bg = row_bg(stripe, &c);
            let gutter = self.gutter_cell(None, cx);
            self.with_frozen(row, gutter, cells, pinned_bg, None, self.row_bottom(cx), cx)
        });
        #[allow(clippy::cast_precision_loss)] // Fewer than `FILL_ROWS`.
        let top = self.row_height() * first as f32;
        div()
            .debug_selector(|| "table-blank-rows".into())
            .absolute()
            .top(top)
            .left_0()
            .right_0()
            .bottom_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .children(rows)
    }
}

impl Render for Table {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let focused = self.focus_handle.contains_focused(window, cx);
        self.focus_editor_control(window, cx);
        self.ensure_filter_inputs(window, cx);
        self.painted_range = self.range_rect();
        self.measure_gutter(window, cx);
        // Refilled while this frame's custom cells paint.
        self.rendered_widths.fill(Pixels::ZERO);
        self.drawn_columns = self.column_window();

        let body = VirtualList::new(
            "table-rows",
            self.order.len(),
            cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                this.request_rows(range.clone(), cx);
                let columns = this.drawn_columns.clone();
                range
                    .map(|display_ix| this.render_row(display_ix, columns.as_ref(), window, cx))
                    .collect()
            }),
        )
        .track_scroll(&self.scroll_handle)
        .let_wheel_out();

        div()
            .id(("table", cx.entity_id()))
            .font_family(cx.theme().mono_font_family.clone())
            /*
             * Dropped while a cell editor is open, so row keys don't reach
             * past it (the editor has its own context).
             */
            .when(self.editing.is_none(), |this| this.key_context(KEY_CONTEXT))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::edit_action))
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::extend_cell_left))
            .on_action(cx.listener(Self::extend_cell_right))
            .on_action(cx.listener(Self::fill_down))
            .on_action(cx.listener(Self::fill_right))
            .on_action(cx.listener(Self::copy_range))
            .on_action(cx.listener(Self::paste_range))
            .on_action(cx.listener(Self::clear_range))
            .on_action(cx.listener(Self::follow_link))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_last))
            .on_action(cx.listener(Self::extend_next))
            .on_action(cx.listener(Self::extend_prev))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::escape))
            .children(self.render_menu(window, cx))
            .on_drag_move(cx.listener(|this, event, _, cx| this.resize(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_press(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_press(cx)),
            )
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_1()
            .when(!self.borderless, |this| this.radius(Radius::Lg, cx))
            .border_color(match (focused && self.focus_ring, self.borderless) {
                (true, _) => c.ring,
                (false, false) => c.border_variant,
                (false, true) => gpui::transparent_black(),
            })
            .text_color(c.foreground)
            .text_size(self.size.text_size())
            /*
             * Header and rows scroll sideways together once the columns
             * need more than the table's width; rows scroll down inside.
             */
            .child(
                div()
                    .id("table-x-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    // Not a scroll container to GPUI: `on_wheel` moves it.
                    .overflow_x_hidden()
                    .track_scroll(&self.x_scroll)
                    .child(
                        div()
                            .debug_selector(|| "table-content".into())
                            .on_scroll_wheel(cx.listener(Self::on_wheel))
                            .flex()
                            .flex_col()
                            .h_full()
                            .w_full()
                            .min_w(self.content_min_width())
                            .child(self.render_header(window, cx))
                            .when(self.filter_row, |this| {
                                this.child(self.render_filter_row(cx))
                            })
                            .child(self.render_body(body, cx)),
                    ),
            )
            .child(self.recheck_columns(cx))
            .children(self.render_loading(cx))
    }
}

impl Table {
    /**
     * Draws again when the column window the rows were built with differs
     * from the one this frame's layout gives (after a resize, or a column
     * measured anew), so no column stays blank until the next event. The
     * next frame renders with this frame's sizes, so it settles. Its canvas
     * also notes where the rows are before each wheel event, for `on_wheel`.
     */
    fn recheck_columns(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let table = cx.entity();
        canvas(
            |_, _, _| {},
            move |_, (), window, cx| {
                let stale = {
                    let table = table.read(cx);
                    table.drawn_columns != table.column_window()
                };
                if stale {
                    let table = table.clone();
                    window.on_next_frame(move |_, cx| table.update(cx, |_, cx| cx.notify()));
                }
                // Before the rows move: where `on_wheel` may put them back.
                window.on_mouse_event(move |_: &gpui::ScrollWheelEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        table.update(cx, |this, _| {
                            this.row_scroll_y = this.scroll_handle.offset_y();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /**
     * Placeholder rows under the header while [`Self::loading`] is set,
     * lined up with the columns. A layer over the whole table occludes it,
     * header too, so only the keys still reach the table.
     */
    fn render_loading(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let c = cx.theme().colors;
        self.loading.then(|| {
            let header = self.row_height() * if self.filter_row { 2. } else { 1. };
            let widths = self
                .visibility
                .shown()
                .iter()
                .map(|&ix| self.column_width(ix).unwrap_or(px(120.)).into())
                .collect();
            div()
                .debug_selector(|| "table-loading".into())
                .absolute()
                .inset_0()
                .occlude()
                .child(
                    div()
                        .absolute()
                        .top(header)
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .bg(c.background)
                        .child(
                            TableSkeleton::new("table-loading-rows")
                                .header(false)
                                .gutter(self.gutter)
                                .columns(widths)
                                .with_size(self.size),
                        ),
                )
        })
    }
}

#[cfg(test)]
mod filter_tests;
#[cfg(test)]
mod fit_tests;
#[cfg(test)]
mod grid_tests;
#[cfg(test)]
mod hide_tests;
#[cfg(test)]
mod keys_tests;
#[cfg(test)]
mod link_tests;
#[cfg(test)]
mod loading_tests;
#[cfg(test)]
mod mark_tests;
#[cfg(test)]
mod null_tests;
#[cfg(test)]
mod reorder_tests;

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, point};

    use super::*;

    fn table(cx: &mut TestAppContext) -> gpui::Entity<Table> {
        cx.new(|cx| {
            Table::new(
                vec![
                    Column::new("Name").sortable(),
                    Column::new("Amount").sortable(),
                ],
                cx,
            )
            .rows(vec![
                vec!["bob".into(), "$1,200".into()],
                vec!["Alice".into(), "$95".into()],
                vec!["carol".into(), "$300".into()],
            ])
        })
    }

    #[test]
    fn compares_numbers_numerically() {
        assert_eq!(compare_cells("$95", "$1,200"), Ordering::Less);
        assert_eq!(compare_cells("Alice", "bob"), Ordering::Less);
    }

    #[gpui::test]
    fn sorting_keeps_selection_on_the_same_record(cx: &mut TestAppContext) {
        let table = table(cx);
        table.update(cx, |t, cx| {
            t.sort_by(1, SortDirection::Ascending, cx);
            assert_eq!(t.order, vec![1, 2, 0]);
            t.select_display(0, false, false, cx);
            assert_eq!(t.selected_row(), Some(1));

            t.toggle_sort(0, false, cx);
            assert_eq!(t.order, vec![1, 0, 2]);
            t.toggle_sort(0, false, cx);
            assert_eq!(t.order, vec![2, 0, 1]);
            assert_eq!(t.selected_row(), Some(1), "selection follows the record");
        });
    }

    #[gpui::test]
    fn arrow_keys_move_selection(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (table, cx) = cx.add_window_view(|_, cx| {
            Table::new(vec![Column::new("N")], cx)
                .rows((0..5).map(|i| vec![i.to_string().into()]).collect())
        });
        cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));
        cx.simulate_keystrokes("down down down up end");
        table.read_with(cx, |t, _| assert_eq!(t.selected_row(), Some(4)));

        cx.simulate_keystrokes("shift-up secondary-a");
        table.read_with(cx, |t, _| assert_eq!(t.selected_rows(), vec![3]));
    }

    #[gpui::test]
    fn multi_select_with_keys_and_modifier_clicks(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (table, cx) = cx.add_window_view(|_, cx| {
            Table::new(vec![Column::new("N")], cx)
                .multi_select(true)
                .rows((0..8).map(|i| vec![i.to_string().into()]).collect())
        });
        cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));

        cx.simulate_keystrokes("down down shift-down shift-down");
        table.read_with(cx, |t, _| {
            assert_eq!(t.selected_rows(), vec![1, 2, 3]);
            assert_eq!(t.selected_row(), Some(3));
        });
        cx.simulate_keystrokes("shift-up");
        table.read_with(cx, |t, _| assert_eq!(t.selected_rows(), vec![1, 2]));

        // Rows are 36px under a 36px header, inside a 1px border.
        let row_y = |ix: f32| px(1. + 36. + 36. * ix + 18.);
        let secondary = Modifiers::secondary_key();
        cx.simulate_click(point(px(20.), row_y(6.)), secondary);
        table.read_with(cx, |t, _| assert_eq!(t.selected_rows(), vec![1, 2, 6]));
        cx.simulate_click(point(px(20.), row_y(1.)), secondary);
        table.read_with(cx, |t, _| assert_eq!(t.selected_rows(), vec![2, 6]));

        // Shift-click extends from the last toggled row (1).
        cx.simulate_click(
            point(px(20.), row_y(4.)),
            Modifiers {
                shift: true,
                ..Modifiers::default()
            },
        );
        table.read_with(cx, |t, _| assert_eq!(t.selected_rows(), vec![1, 2, 3, 4]));

        cx.simulate_click(point(px(20.), row_y(0.)), Modifiers::default());
        table.read_with(cx, |t, _| assert_eq!(t.selected_rows(), vec![0]));

        cx.simulate_keystrokes("secondary-a");
        table.read_with(cx, |t, _| assert_eq!(t.selected_rows().len(), 8));
    }

    #[gpui::test]
    fn custom_cells_and_resizing(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (table, cx) = cx.add_window_view(|_, cx| {
            Table::new(
                vec![
                    Column::new("Name").resizable().min_width(px(60.)),
                    Column::new("Status").render(|cell, _, _| {
                        div()
                            .debug_selector(|| "status-cell".into())
                            .child(format!("[{}]", cell.value))
                            .into_any_element()
                    }),
                ],
                cx,
            )
            .rows(vec![vec!["a".into(), "ok".into()]])
        });
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("status-cell").is_some(),
            "custom cell rendered"
        );

        table.read_with(cx, |t, _| {
            assert!(t.widths[0].is_none());
            assert!(
                t.column_width(0).unwrap() > px(100.),
                "measured while flexible"
            );
        });
        table.update(cx, |t, cx| t.set_column_width(0, px(10.), cx));
        table.read_with(cx, |t, _| assert_eq!(t.column_width(0), Some(px(60.))));
    }

    #[gpui::test]
    fn resizable_columns_gives_every_column_a_handle(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (table, cx) = cx.add_window_view(|_, cx| {
            Table::new(
                vec![Column::new("Name").width(px(120.)), Column::new("Rest")],
                cx,
            )
            .rows(vec![vec!["a".into(), "b".into()]])
        });
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("table-resize-0").is_none(),
            "off by default"
        );
        table.update(cx, |t, cx| {
            t.resizable_columns = true;
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("table-resize-1").is_some());
        let start = cx
            .debug_bounds("table-resize-0")
            .expect("resize handle")
            .center();
        let (button, none) = (MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_down(start, button, none);
        for dx in [10., 40.] {
            cx.simulate_mouse_move(start + point(px(dx), px(0.)), button, none);
        }
        cx.simulate_mouse_up(start + point(px(40.), px(0.)), button, none);
        table.read_with(cx, |t, _| assert_eq!(t.column_width(0), Some(px(160.))));
    }

    #[gpui::test]
    fn double_clicking_the_header_edge_fits_the_content(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (table, cx) = cx.add_window_view(|_, cx| {
            Table::new(
                vec![
                    Column::new("Name").width(px(60.)).sortable(),
                    Column::new("Rest"),
                ],
                cx,
            )
            .resizable_columns(true)
            .rows(vec![
                vec!["a much longer value than fits".into(), "b".into()],
                vec!["short".into(), "c".into()],
            ])
        });
        cx.run_until_parked();
        let at = cx
            .debug_bounds("table-resize-0")
            .expect("resize handle")
            .center();
        let double_click = |cx: &mut gpui::VisualTestContext| {
            for click_count in [1, 2] {
                cx.simulate_event(gpui::MouseDownEvent {
                    position: at,
                    button: MouseButton::Left,
                    modifiers: Modifiers::default(),
                    click_count,
                    first_mouse: false,
                });
                cx.simulate_event(gpui::MouseUpEvent {
                    position: at,
                    button: MouseButton::Left,
                    modifiers: Modifiers::default(),
                    click_count,
                });
            }
        };
        double_click(cx);
        let fitted = table
            .read_with(cx, |t, _| t.column_width(0))
            .expect("fixed");
        assert!(fitted > px(150.), "widened to the long value: {fitted:?}");
        table.read_with(cx, |t, _| {
            assert_eq!(t.sort(), None, "the header didn't sort");
        });

        table.update(cx, |t, cx| t.set_cell(0, 0, "x", cx));
        cx.run_until_parked();
        table.update_in(cx, |t, window, cx| t.fit_column(0, window, cx));
        let shrunk = table
            .read_with(cx, |t, _| t.column_width(0))
            .expect("fixed");
        assert!(
            shrunk < px(100.),
            "narrowed to \"short\" and the header: {shrunk:?}"
        );

        /*
         * A multi-line value is drawn on one line, its breaks as `⏎`, and
         * fits exactly that (it once fitted only its widest line, cutting
         * the rest off).
         */
        let fit = |text: &'static str, cx: &mut gpui::VisualTestContext| {
            table.update(cx, |t, cx| t.set_cell(0, 0, text, cx));
            cx.run_until_parked();
            table.update_in(cx, |t, window, cx| t.fit_column(0, window, cx));
            table
                .read_with(cx, |t, _| t.column_width(0))
                .expect("fixed")
        };
        let multi = fit("x\r\na much longer second line\n", cx);
        let joined = fit("x \u{23ce} a much longer second line \u{23ce} ", cx);
        assert!(multi > shrunk, "widened: {multi:?}");
        assert_eq!(multi, joined, "as wide as the line drawn");
    }

    #[gpui::test]
    fn dragging_the_header_edge_resizes(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (table, cx) = cx.add_window_view(|_, cx| {
            Table::new(
                vec![
                    Column::new("Name").width(px(120.)).sortable().resizable(),
                    Column::new("Rest"),
                ],
                cx,
            )
            .rows(vec![vec!["a".into(), "b".into()]])
        });
        cx.run_until_parked();
        let handle = cx.debug_bounds("table-resize-0").expect("resize handle");
        let start = handle.center();
        let button = MouseButton::Left;
        let none = Modifiers::default();

        cx.simulate_mouse_down(start, button, none);
        for dx in [10., 30., 50.] {
            cx.simulate_mouse_move(start + point(px(dx), px(0.)), button, none);
        }
        cx.simulate_mouse_up(start + point(px(50.), px(0.)), button, none);
        table.read_with(cx, |t, _| {
            assert_eq!(t.column_width(0), Some(px(170.)));
            assert_eq!(t.sort(), None, "grabbing the edge doesn't sort");
            assert!(t.resizing.is_none());
        });
    }

    #[gpui::test]
    fn a_resize_ends_with_a_plain_press_or_escape(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (table, cx) = cx.add_window_view(|_, cx| {
            Table::new(
                vec![
                    Column::new("Name").width(px(120.)).resizable(),
                    Column::new("Rest"),
                ],
                cx,
            )
            .rows(vec![vec!["a".into(), "b".into()]])
        });
        cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));
        cx.run_until_parked();
        let handle = cx.debug_bounds("table-resize-0").expect("resize handle");
        let (start, none) = (handle.center(), Modifiers::default());

        // Its line stays lit while the table takes it for resizing.
        cx.simulate_click(start, none);
        table.read_with(cx, |t, _| assert!(t.resizing.is_none()));

        cx.simulate_mouse_down(start, MouseButton::Left, none);
        for dx in [10., 30.] {
            cx.simulate_mouse_move(start + point(px(dx), px(0.)), MouseButton::Left, none);
        }
        table.read_with(cx, |t, _| assert_eq!(t.column_width(0), Some(px(150.))));
        cx.simulate_keystrokes("escape");
        cx.simulate_mouse_move(start + point(px(60.), px(0.)), MouseButton::Left, none);
        table.read_with(cx, |t, _| {
            assert!(t.resizing.is_none());
            assert_eq!(t.column_width(0), Some(px(120.)), "as it was");
        });
    }

    #[gpui::test]
    fn wide_columns_scroll_sideways(cx: &mut TestAppContext) {
        cx.update(crate::init);
        // Four 700px columns overflow the 1920px test window.
        let (_, cx) = cx.add_window_view(|_, cx| {
            Table::new(
                (0..4)
                    .map(|ix| Column::new(format!("C{ix}")).width(px(700.)))
                    .collect(),
                cx,
            )
            .rows(vec![vec!["a".into(); 4]])
        });
        cx.run_until_parked();
        let before = cx.debug_bounds("table-content").expect("content rendered");
        assert!(
            before.size.width >= px(2800.),
            "content keeps its columns' width"
        );

        cx.simulate_event(gpui::ScrollWheelEvent {
            position: point(px(400.), px(20.)),
            delta: gpui::ScrollDelta::Pixels(point(px(-300.), px(0.))),
            ..Default::default()
        });
        cx.run_until_parked();
        let after = cx.debug_bounds("table-content").expect("content rendered");
        assert_eq!(
            after.left(),
            before.left() - px(300.),
            "header and rows moved left"
        );

        cx.simulate_event(gpui::ScrollWheelEvent {
            position: point(px(400.), px(20.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-200.))),
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("table-content").map(|b| b.left()),
            Some(after.left()),
            "a vertical wheel leaves the sideways scroll alone"
        );
    }

    fn editable_table(
        cx: &mut TestAppContext,
    ) -> (
        gpui::Entity<Table>,
        &mut gpui::VisualTestContext,
        Rc<std::cell::RefCell<Vec<TableEvent>>>,
    ) {
        cx.update(crate::init);
        let (table, cx) = cx.add_window_view(|_, cx| {
            Table::new(
                vec![
                    Column::new("Name").editable(),
                    Column::new("Id"),
                    Column::new("Email").editable(),
                ],
                cx,
            )
            .rows(
                (0..3)
                    .map(|i| {
                        vec![
                            format!("n{i}").into(),
                            i.to_string().into(),
                            format!("e{i}").into(),
                        ]
                    })
                    .collect(),
            )
        });
        let events = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = events.clone();
        cx.update(|window, cx| {
            cx.subscribe(&table, move |_, event: &TableEvent, _| {
                if matches!(
                    event,
                    TableEvent::CellEdited { .. } | TableEvent::CellActivated { .. }
                ) {
                    sink.borrow_mut().push(event.clone());
                }
            })
            .detach();
            window.focus(&table.focus_handle(cx), cx);
        });
        cx.run_until_parked();
        (table, cx, events)
    }

    fn edited(row: usize, column: usize, value: &str) -> TableEvent {
        TableEvent::CellEdited {
            row,
            column,
            value: value.to_string().into(),
        }
    }

    fn editor_text(table: &gpui::Entity<Table>, cx: &mut gpui::VisualTestContext) -> String {
        table.read_with(cx, |t, cx| {
            let input = t.editing.as_ref().and_then(|e| e.input.clone());
            input.map_or_default(|i| i.read(cx).text().to_string())
        })
    }

    #[gpui::test]
    fn enter_edits_and_commits_moving_down(cx: &mut TestAppContext) {
        let (table, cx, events) = editable_table(cx);
        cx.simulate_keystrokes("down enter");
        table.read_with(cx, |t, _| assert_eq!(t.editing_cell(), Some((0, 0))));
        assert_eq!(editor_text(&table, cx), "n0", "opens with the cell's text");

        cx.simulate_input("x");
        cx.simulate_keystrokes("enter");
        assert_eq!(*events.borrow(), vec![edited(0, 0, "n0x")]);
        table.read_with(cx, |t, _| {
            assert_eq!(t.editing_cell(), None);
            assert_eq!(t.selected_row(), Some(1), "Enter moves down");
            assert_eq!(t.rows[0][0].as_ref(), "n0", "the caller applies it");
        });
        table.update(cx, |t, cx| t.set_cell(0, 0, "n0x", cx));
        table.read_with(cx, |t, _| assert_eq!(t.rows[0][0].as_ref(), "n0x"));

        cx.simulate_keystrokes("f2 enter");
        assert_eq!(events.borrow().len(), 1);
    }

    #[gpui::test]
    fn typing_replaces_and_escape_cancels(cx: &mut TestAppContext) {
        let (table, cx, events) = editable_table(cx);
        cx.simulate_keystrokes("down right right q");
        table.read_with(cx, |t, _| assert_eq!(t.editing_cell(), Some((0, 2))));
        assert_eq!(editor_text(&table, cx), "q", "typing starts over");

        cx.simulate_keystrokes("escape");
        table.read_with(cx, |t, _| assert_eq!(t.editing_cell(), None));
        let focused = cx.update(|window, cx| table.focus_handle(cx).is_focused(window));
        assert!(focused, "focus returns to the table");
        assert!(events.borrow().is_empty());

        cx.simulate_keystrokes("down");
        table.read_with(cx, |t, _| assert_eq!(t.selected_row(), Some(1)));

        cx.simulate_keystrokes("escape");
        table.read_with(cx, |t, _| {
            assert!(t.selected_rows().is_empty());
            assert_eq!(t.active, None);
        });
    }

    #[gpui::test]
    fn tab_commits_and_opens_the_next_editable_cell(cx: &mut TestAppContext) {
        let (table, cx, events) = editable_table(cx);
        cx.simulate_keystrokes("down enter");
        cx.simulate_input("1");
        cx.simulate_keystrokes("tab");
        table.read_with(cx, |t, _| {
            assert_eq!(t.editing_cell(), Some((0, 2)), "skips the read-only Id");
        });
        cx.simulate_keystrokes("tab");
        table.read_with(cx, |t, _| {
            assert_eq!(t.editing_cell(), Some((1, 0)), "wraps");
        });
        cx.simulate_keystrokes("shift-tab");
        table.read_with(cx, |t, _| assert_eq!(t.editing_cell(), Some((0, 2))));
        assert_eq!(*events.borrow(), vec![edited(0, 0, "n01")]);
    }

    #[gpui::test]
    fn reject_edit_reopens_with_the_message(cx: &mut TestAppContext) {
        let (table, cx, events) = editable_table(cx);
        cx.simulate_keystrokes("down right right");
        cx.simulate_input("z");
        cx.simulate_keystrokes("enter");
        assert_eq!(*events.borrow(), vec![edited(0, 2, "z")]);

        cx.update(|window, cx| {
            table.update(cx, |t, cx| t.reject_edit("Not an email", window, cx));
        });
        cx.run_until_parked();
        table.read_with(cx, |t, _| {
            assert_eq!(t.editing_cell(), Some((0, 2)));
            assert_eq!(t.selected_row(), Some(0), "back on the rejected row");
            let error = t.editing.as_ref().and_then(|e| e.error.clone());
            assert_eq!(error.as_deref(), Some("Not an email"));
        });
        assert_eq!(editor_text(&table, cx), "z", "keeps the rejected value");

        cx.simulate_input("@");
        table.read_with(cx, |t, _| {
            assert!(
                t.editing.as_ref().unwrap().error.is_none(),
                "typing clears it"
            );
        });
    }

    #[gpui::test]
    fn double_click_edits_the_clicked_cell(cx: &mut TestAppContext) {
        let (table, cx, events) = editable_table(cx);
        /*
         * Rows are 36px under a 36px header, inside a 1px border; the three
         * flexible columns split the 1920px test window.
         */
        let third = 1918. / 3.;
        let at =
            |col: f32, row: f32| point(px(1. + third * col + 20.), px(1. + 36. + 36. * row + 18.));
        let double_click = |cx: &mut gpui::VisualTestContext, position| {
            cx.simulate_click(position, Modifiers::default());
            for event in [true, false] {
                let (button, modifiers) = (MouseButton::Left, Modifiers::default());
                if event {
                    cx.simulate_event(gpui::MouseDownEvent {
                        position,
                        button,
                        modifiers,
                        click_count: 2,
                        first_mouse: false,
                    });
                } else {
                    cx.simulate_event(gpui::MouseUpEvent {
                        position,
                        button,
                        modifiers,
                        click_count: 2,
                    });
                }
            }
        };
        double_click(cx, at(2., 1.));
        table.read_with(cx, |t, _| assert_eq!(t.editing_cell(), Some((1, 2))));

        cx.simulate_click(at(2., 1.), Modifiers::default());
        table.read_with(cx, |t, _| assert_eq!(t.editing_cell(), Some((1, 2))));

        cx.simulate_keystrokes("end");
        cx.simulate_input("!");
        double_click(cx, at(1., 2.));
        table.read_with(cx, |t, _| {
            assert_eq!(t.editing_cell(), None);
            assert_eq!(t.selected_row(), Some(2));
        });
        assert_eq!(
            *events.borrow(),
            vec![
                edited(1, 2, "e1!"),
                TableEvent::CellActivated { row: 2, column: 1 }
            ]
        );
    }

    #[gpui::test]
    fn custom_editors_commit_through_the_cell_editor(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let opened: Rc<std::cell::RefCell<Option<CellEditor>>> = Rc::default();
        let sink = opened.clone();
        let (table, cx) = cx.add_window_view(|_, cx| {
            Table::new(
                vec![Column::new("Role").editor(move |cell, _, _| {
                    *sink.borrow_mut() = Some(cell.clone());
                    div().child(cell.value.clone()).into_any_element()
                })],
                cx,
            )
            .rows(vec![vec!["Owner".into()], vec!["Viewer".into()]])
        });
        let events = Rc::new(std::cell::RefCell::new(Vec::new()));
        let events_sink = events.clone();
        cx.update(|window, cx| {
            cx.subscribe(&table, move |_, event: &TableEvent, _| {
                if matches!(event, TableEvent::CellEdited { .. }) {
                    events_sink.borrow_mut().push(event.clone());
                }
            })
            .detach();
            table.update(cx, |t, cx| t.edit_cell(1, 0, window, cx));
        });
        cx.run_until_parked();
        let cell = opened.borrow().clone().expect("editor rendered");
        assert_eq!((cell.row, cell.value.as_ref()), (1, "Viewer"));

        cx.update(|window, cx| cell.commit("Admin", window, cx));
        cx.run_until_parked();
        assert_eq!(*events.borrow(), vec![edited(1, 0, "Admin")]);
        table.read_with(cx, |t, _| assert_eq!(t.editing_cell(), None));

        cx.update(|window, cx| cell.commit("Other", window, cx));
        assert_eq!(events.borrow().len(), 1);
    }

    #[gpui::test]
    fn only_a_value_with_line_breaks_opens_the_larger_editor(cx: &mut TestAppContext) {
        let (table, cx, events) = editable_table(cx);
        let long = "a value far too long to fit in the narrow cell of this column";
        table.update(cx, |t, cx| {
            t.set_column_width(0, px(80.), cx);
            t.set_cell(0, 0, long, cx);
            t.set_cell(1, 0, "two\nlines", cx);
        });
        cx.run_until_parked();
        let open = |row: usize, cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| table.update(cx, |t, cx| t.edit_cell(row, 0, window, cx)));
            cx.run_until_parked();
            table.read_with(cx, |t, _| t.editing.as_ref().is_some_and(|e| e.expanded))
        };

        assert!(!open(0, cx), "one line, however long, edits in its cell");
        assert_eq!(editor_text(&table, cx), long, "the whole value, not a cut");
        cx.simulate_keystrokes("x enter");
        cx.run_until_parked();
        assert_eq!(*events.borrow(), vec![edited(0, 0, &format!("{long}x"))]);

        assert!(open(1, cx), "line breaks");
        assert!(cx.debug_bounds("table-expanded-editor").is_some());
        assert_eq!(
            editor_text(&table, cx),
            "two\nlines",
            "kept, not turned into spaces"
        );
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        table.read_with(cx, |t, _| {
            assert_eq!(t.editing_cell(), None, "Escape cancels");
        });
        assert_eq!(events.borrow().len(), 1);

        assert!(!open(2, cx), "a short value edits in place");

        table.update(cx, |t, _| t.expand_editor = true);
        assert!(open(2, cx), "unless every edit is expanded");
        assert_eq!(editor_text(&table, cx), "n2");
    }

    #[gpui::test]
    fn custom_editor_control_takes_focus(cx: &mut TestAppContext) {
        use crate::components::{Select, SelectItem};
        cx.update(crate::init);
        let (table, cx) = cx.add_window_view(|_, cx| {
            Table::new(
                vec![Column::new("Role").editor(|cell, _, _| {
                    let cell = cell.clone();
                    Select::new("role")
                        .items(["Owner", "Viewer"].map(|r| SelectItem::new(r, r)))
                        .value(Some(cell.value.clone()))
                        .on_change(move |value, window, cx| cell.commit(value.clone(), window, cx))
                        .into_any_element()
                })],
                cx,
            )
            .rows(vec![vec!["Owner".into()], vec!["Viewer".into()]])
        });
        cx.update(|window, cx| {
            window.focus(&table.focus_handle(cx), cx);
            table.update(cx, |t, cx| t.edit_cell(0, 0, window, cx));
        });
        cx.run_until_parked();
        let (wrapper, inside) = cx.update(|window, cx| {
            let t = table.read(cx);
            (
                t.editor_focus.is_focused(window),
                t.editor_focus.contains_focused(window, cx),
            )
        });
        assert!(!wrapper && inside, "the Select's trigger has focus");
    }

    #[gpui::test]
    fn sizes_set_the_row_height(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, cx| {
            Table::new(vec![Column::new("N")], cx)
                .xsmall()
                .rows(vec![vec!["a".into()], vec!["b".into()]])
        });
        cx.run_until_parked();
        let first = cx.debug_bounds("table-row-0").expect("row 0");
        let second = cx.debug_bounds("table-row-1").expect("row 1");
        assert_eq!(first.size.height, px(28.));
        assert_eq!(first.top(), px(1. + 28.), "under a 28px header");
        assert_eq!(second.top(), first.bottom());
    }

    #[gpui::test]
    fn right_click_opens_the_menu_for_the_cell(cx: &mut TestAppContext) {
        use crate::components::MenuItem;
        cx.update(crate::init);
        let targets: Rc<std::cell::RefCell<Vec<TableMenuTarget>>> = Rc::default();
        let picked = Rc::new(std::cell::Cell::new(false));
        let (sink, pick) = (targets.clone(), picked.clone());
        let (table, cx) = cx.add_window_view(move |_, cx| {
            let (sink, pick) = (sink.clone(), pick.clone());
            Table::new(vec![Column::new("A").sortable(), Column::new("B")], cx)
                .multi_select(true)
                .rows(
                    (0..4)
                        .map(|i| vec![format!("a{i}").into(), format!("b{i}").into()])
                        .collect(),
                )
                .context_menu(move |menu, target, _, _| {
                    sink.borrow_mut().push(target.clone());
                    let pick = pick.clone();
                    menu.item(MenuItem::new("Pick").on_select(move |_, _| pick.set(true)))
                })
        });
        cx.run_until_parked();
        let right_click = |cx: &mut gpui::VisualTestContext, position| {
            cx.simulate_mouse_move(position, None, Modifiers::default());
            cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
            cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
        };
        /*
         * Two flexible columns split the 1920px window; 36px rows under a
         * 36px header, inside a 1px border.
         */
        let cell =
            |col: f32, row: f32| point(px(1. + 959. * col + 20.), px(1. + 36. + 36. * row + 18.));

        right_click(cx, cell(1., 2.));
        assert!(cx.debug_bounds("ui-popup").is_some(), "menu open");
        let last = targets.borrow().last().cloned().expect("menu built");
        assert_eq!(last.row, Some(2));
        assert_eq!(last.column, 1);
        assert_eq!(last.cells, vec![SharedString::from("a2"), "b2".into()]);
        assert_eq!(last.rows, vec![2], "selects the clicked row");

        cx.simulate_keystrokes("down enter");
        assert!(picked.get(), "keyboard picks an item");
        assert!(
            cx.debug_bounds("ui-popup").is_none(),
            "closed after picking"
        );
        let focused = cx.update(|window, cx| table.focus_handle(cx).is_focused(window));
        assert!(focused, "focus returns to the table");

        cx.simulate_keystrokes("shift-down");
        right_click(cx, cell(0., 3.));
        let last = targets.borrow().last().cloned().unwrap();
        assert_eq!((last.row, last.rows), (Some(3), vec![2, 3]));
        cx.simulate_keystrokes("escape");
        assert!(cx.debug_bounds("ui-popup").is_none());

        right_click(cx, point(px(20.), px(18.)));
        let last = targets.borrow().last().cloned().unwrap();
        assert_eq!((last.row, last.column), (None, 0));
        assert!(last.cells.is_empty());
        table.read_with(cx, |t, _| assert_eq!(t.sort(), None));
    }

    #[gpui::test]
    fn rows_still_scroll_vertically(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, cx| {
            Table::new(vec![Column::new("N")], cx)
                .rows((0..500).map(|ix| vec![ix.to_string().into()]).collect())
        });
        cx.run_until_parked();
        let header = cx.debug_bounds("table-content").expect("content rendered");
        assert!(
            cx.debug_bounds("table-row-0").is_some(),
            "row 0 starts in view"
        );

        cx.simulate_event(gpui::ScrollWheelEvent {
            position: point(px(400.), px(400.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            ..Default::default()
        });
        cx.run_until_parked();
        let row = cx.debug_bounds("table-row-0");
        assert!(row.is_none(), "row 0 scrolled out of view");
        assert_eq!(
            cx.debug_bounds("table-content").map(|b| b.origin),
            Some(header.origin),
            "the header stays put"
        );
    }
}
