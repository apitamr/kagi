//! A table's own tab: its rows a page at a time (`browsing`), edited in place (`edits`), its structure.

mod browsing;
mod edits;
mod file_card;
mod files;
mod filter_bar;
mod find_page;
mod steps;
pub use find_page::FindInPage;
mod json_edit;
mod links;
mod live;
mod place;
mod preview;
mod publishing;
mod sql_strip;
pub(in crate::views::workspace) mod structure;

use crate::state::{
    app_settings::{self, AppSettings},
    keymap::{self, Shortcut},
};
use crate::views::workspace::error_line;
use crate::views::{bottom_bar::bottom_bar, tool_bar::tool_bar};
use std::{rc::Rc, sync::Arc};

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyBinding, Render,
    SharedString, Subscription, Task, Window, actions, div, prelude::*, rems,
};
use kagi_core::{
    Browse, Catalog, Dialect, EditTarget, Engine, Error, ResultSet, RowEdits, RowLink, TableDef,
    TableKind,
};
use ui::prelude::*;

use self::{
    sql_strip::SqlStrip,
    structure::{StructurePane, StructurePaneEvent},
};
use super::{
    query_tab::{Completing, ExplainQuery, explain_shortcut},
    tab::RunState,
};
use crate::state::session::LiveSession;
use crate::views::workspace::{
    editing::{Editing, TableSource},
    io::{
        copy_as::CopySource,
        export::{self, ExportSource, TableRows, selected_rows},
        import,
    },
    join_keys::JoinKeys,
    panes::{
        files_look::content_column,
        json_pane::{DataView, JsonPane, Place},
        map_pane::{self, MapPane},
        results::{Look, fixed_column, go_to_column, loaded_rows, looking, selection_label},
        row_view::{RowPane, RowView, RowViewEvent},
        values,
    },
};

actions!(
    table_tab,
    [
        ToggleFilter,
        CloseFilter,
        Reload,
        ExportRows,
        ApplyChanges,
        GoToColumn,
        FitColumns,
        CopyAsImage,
        PrintMap
    ]
);

const KEY_CONTEXT: &str = "TableTab";
const FILTER_CONTEXT: &str = "TableFilterBar";

/// Registers Esc closing the filter bar: a fixed key, like closing a dialog, so no rebindable shortcut.
pub fn init(cx: &mut App) {
    // Out of the bar too, once the rows and the panels have no use for the key.
    cx.bind_keys(
        [KEY_CONTEXT, FILTER_CONTEXT]
            .map(|context| KeyBinding::new("escape", CloseFilter, Some(context))),
    );
}

/// Go to a column, in `context`'s grid: a table tab's or a query tab's.
pub(in crate::views::workspace) fn go_to_column_shortcut(context: &'static str) -> Shortcut {
    Shortcut::new(
        "go-to-column",
        "Go to a column",
        "Tables",
        "secondary-j",
        Some(context),
        || Box::new(GoToColumn),
    )
}

/// Fit every column to its content, in `context`'s grid; no keys by default.
pub(in crate::views::workspace) fn fit_columns_shortcut(context: &'static str) -> Shortcut {
    Shortcut::new(
        "fit-columns",
        "Fit every column to its content",
        "Tables",
        "",
        Some(context),
        || Box::new(FitColumns),
    )
}

/// Copy the selected cells as a picture, in `context`'s grid.
pub(in crate::views::workspace) fn copy_as_image_shortcut(context: &'static str) -> Shortcut {
    Shortcut::new(
        "copy-as-image",
        "Copy the selected cells as an image",
        "Tables",
        "secondary-alt-i",
        Some(context),
        || Box::new(CopyAsImage),
    )
}

/// Print the map shown as a page, in `context`'s tab.
pub(in crate::views::workspace) fn print_map_shortcut(context: &'static str) -> Shortcut {
    Shortcut::new(
        "print-map",
        "Print the map as a page",
        "Tables",
        "secondary-alt-p",
        Some(context),
        || Box::new(PrintMap),
    )
}

/// Registers the table tab's keybindings.
pub fn shortcuts() -> Vec<Shortcut> {
    let ctx = Some(KEY_CONTEXT);
    vec![
        Shortcut::new(
            "filter",
            "Filter the rows",
            "Tables",
            "secondary-f",
            ctx,
            || Box::new(ToggleFilter),
        ),
        Shortcut::new(
            "reload-rows",
            "Reload the rows",
            "Tables",
            "secondary-r",
            ctx,
            || Box::new(Reload),
        ),
        Shortcut::new(
            "export-rows",
            "Export rows",
            "Tables",
            "secondary-shift-e",
            ctx,
            || Box::new(ExportRows),
        ),
        explain_shortcut(KEY_CONTEXT),
        find_page::find_shortcut(),
        go_to_column_shortcut(KEY_CONTEXT),
        fit_columns_shortcut(KEY_CONTEXT),
        copy_as_image_shortcut(KEY_CONTEXT),
        print_map_shortcut(KEY_CONTEXT),
        Shortcut::new(
            "apply-changes",
            "Apply the pending changes",
            "Tables",
            "secondary-s",
            ctx,
            || Box::new(ApplyChanges),
        ),
        Shortcut::new(
            "undo-change",
            "Undo the last change",
            "Tables",
            "secondary-z",
            ctx,
            || Box::new(ui::edit::Undo),
        ),
        // Each platform's redo: Cmd+Shift+Z on a Mac, Ctrl+Y elsewhere.
        Shortcut::new(
            "redo-change",
            "Redo the undone change",
            "Tables",
            "secondary-shift-z",
            ctx,
            || Box::new(ui::edit::Redo),
        )
        .elsewhere("ctrl-y"),
        // A cell's editor saves on Enter, like a spreadsheet; Shift+Enter breaks a long value's line.
        Shortcut::new(
            "save-cell",
            "Save the cell being edited",
            "Tables",
            "enter",
            Some(CELL_EDITOR),
            || Box::new(ui::InputSubmit),
        )
        .in_field("Cell editor")
        .plain_keys(),
        Shortcut::new(
            "new-line-in-cell",
            "New line in the cell being edited",
            "Tables",
            "shift-enter",
            Some(CELL_EDITOR),
            || Box::new(ui::InputNewLine),
        )
        .in_field("Cell editor")
        .plain_keys(),
    ]
}

/// The text field of a cell's editor (ui's table puts it there).
const CELL_EDITOR: &str = "TableCellEditor > TextInput";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Data,
    Structure,
}

impl Mode {
    const fn value(self) -> &'static str {
        match self {
            Self::Data => "data",
            Self::Structure => "structure",
        }
    }
}

/// What a table tab asks the workspace to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableTabEvent {
    /// Open a followed foreign key's table at the row it references.
    OpenLink(RowLink),
    /// The table's structure was changed here: the schema is stale.
    SchemaChanged,
    /// Open `text` in a query tab: running `statement` in this tab's place, or beside it with its plan.
    Query {
        /// All the SQL written.
        text: String,
        /// The one of its statements meant.
        statement: String,
        /// Whether to show its plan rather than run it.
        explain: bool,
    },
    /// The tab is named this now: the place its files are shown from.
    Titled(SharedString),
}

struct FileStore {
    /// As its `Files` name it: a bucket, a NATS object store.
    name: String,
    /// Whether New folder makes one in it (object storage's, not a NATS store's).
    folders: bool,
}

/// A table's rows and structure.
pub struct TableTab {
    session: LiveSession,
    catalog: Entity<Catalog>,
    source: TableSource,
    engine: Engine,
    /// Where its rows are a store's files: drawn as a file browser, only deleted.
    store: Option<FileStore>,
    /// Whether shapes are found by area here: PostGIS's `&&`.
    by_area: bool,
    mode: Mode,
    /// The page's statement over its rows; `None` for an engine without SQL.
    sql: Option<Entity<SqlStrip>>,
    /// `None` until the first page arrives.
    grid: Option<Entity<Table>>,
    structure: Entity<StructurePane>,
    state: RunState,
    /// The running page read; replacing it drops (and so ignores) the old one.
    load_task: Option<Task<()>>,
    editing: Option<Editing>,
    /// The edits of a save that stopped partway and how many stayed written, put back on reload.
    carried: Option<(Editing, usize)>,
    /// Said after a save, until the next edit ("Saved 3 rows").
    notice: Option<SharedString>,
    grid_subscription: Option<Subscription>,
    shown: Option<Arc<ResultSet>>,
    values: values::ValuePane,
    maps: MapPane,
    json: JsonPane,
    /// `Some` keeps a second save from going out before it ends.
    saving_documents: Option<Task<()>>,
    rows: RowPane,
    /// Which columns of the page shown can't be edited ([`fixed_column`]).
    binary: Vec<bool>,
    row_subscription: Option<Subscription>,
    grid_columns: Vec<String>,
    /// The sort, filters and page to read.
    browse: Browse,
    /// What the shown page was read with.
    shown_browse: Option<Browse>,
    steps: kagi_core::Steps<steps::Place>,
    titled: Option<String>,
    preview: preview::Preview,
    has_more: bool,
    page_rows: usize,
    /// Rows passing the filters, once counted.
    total: Option<u64>,
    /// The running count; replacing it drops the old one.
    count_task: Option<Task<()>>,
    filter_bar: Option<Entity<FilterBuilder>>,
    page_find: Option<crate::views::workspace::panes::find_bar::FindBar>,
    filter_open: bool,
    filter_events: Option<Subscription>,
    /// Why the last page could not be read; the shown page stays.
    browse_error: Option<SharedString>,
    /// The table shows no rows until filtered: the column, and how.
    filter_needed: Option<(SharedString, SharedString)>,
    focus_handle: FocusHandle,
    _structure_read: Subscription,
    /// Keys guessed from column names (`table_tab/links.rs`).
    guessed_keys: Vec<kagi_core::ForeignKeyDef>,
    /// The grid's columns those keys are made of.
    guessed_links: Vec<usize>,
    _altered: Subscription,
    _schema_read: Subscription,
    /// The table's definition read since the page was, for the next read.
    newer_table: Option<TableDef>,
    /// Rows in a page, as the shown page was read with.
    page_size: usize,
    _settings: Subscription,
    live: Option<live::Live>,
}

impl TableTab {
    /// Which changes its rows take: a store's files are only deleted.
    fn row_edits(&self) -> RowEdits {
        if self.store.is_some() {
            RowEdits::DeleteOnly
        } else {
            RowEdits::All
        }
    }

    /// A tab for `source`'s table; reads its first page.
    pub fn new(
        session: LiveSession,
        catalog: Entity<Catalog>,
        join_keys: Entity<JoinKeys>,
        source: TableSource,
        engine: Engine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dialect = Dialect::of(engine);
        let structure =
            cx.new(|cx| StructurePane::new(session.clone(), source.clone(), dialect, window, cx));
        let altered = cx.subscribe(
            &structure,
            |_, _, event: &StructurePaneEvent, cx| match event {
                StructurePaneEvent::Altered => cx.emit(TableTabEvent::SchemaChanged),
            },
        );
        let schema_read = cx.observe_in(&catalog, window, Self::follow_schema);
        // Read now, not when Structure is first shown: its foreign keys make the grid's links.
        structure.update(cx, StructurePane::ensure_loaded);
        let structure_read = cx.observe(&structure, |this, _, cx| this.show_links(cx));
        let settings = cx.observe_global::<AppSettings>(|this, cx| {
            if let Some(grid) = &this.grid {
                let size = this.look().size(cx);
                grid.update(cx, |grid, cx| grid.set_size(size, cx));
            }
        });
        let store = session.files().and_then(|files| {
            Some(FileStore {
                name: files.store(&source.namespace, &source.table.name)?,
                folders: files.makes_folders(),
            })
        });
        let sql = dialect.map(|_| {
            let completing = Completing {
                session: session.clone(),
                catalog: catalog.clone(),
                join_keys,
                engine,
            };
            let strip = cx.new(|cx| SqlStrip::new(completing, window, cx));
            cx.subscribe_in(&strip, window, Self::on_sql_event).detach();
            strip
        });
        let mut tab = Self {
            session,
            catalog,
            source,
            engine,
            store,
            by_area: dialect.is_some_and(Dialect::finds_by_area),
            mode: Mode::Data,
            sql,
            grid: None,
            structure,
            state: RunState::Idle,
            load_task: None,
            editing: None,
            carried: None,
            notice: None,
            grid_subscription: None,
            shown: None,
            values: values::ValuePane::default(),
            maps: MapPane::default(),
            json: JsonPane::default(),
            saving_documents: None,
            rows: RowPane::default(),
            binary: Vec::new(),
            row_subscription: None,
            grid_columns: Vec::new(),
            browse: Browse::default(),
            shown_browse: None,
            steps: kagi_core::Steps::default(),
            titled: None,
            preview: preview::Preview::default(),
            has_more: false,
            page_rows: 0,
            total: None,
            count_task: None,
            filter_bar: None,
            page_find: None,
            filter_open: false,
            filter_events: None,
            browse_error: None,
            filter_needed: None,
            focus_handle: cx.focus_handle(),
            _structure_read: structure_read,
            guessed_keys: Vec::new(),
            guessed_links: Vec::new(),
            _altered: altered,
            _schema_read: schema_read,
            newer_table: None,
            page_size: app_settings::query(cx).page_size(),
            _settings: settings,
            live: None,
        };
        tab.follow_arrivals(window, cx);
        tab.load(window, cx);
        tab
    }

    #[cfg(test)]
    pub fn state(&self) -> &RunState {
        &self.state
    }

    /// Loading or saving: either would replace the shown rows when it finishes.
    fn is_busy(&self) -> bool {
        self.state == RunState::Running || self.editing.as_ref().is_some_and(|e| e.saving.is_some())
    }

    /// The table's namespace and name.
    pub fn table_name(&self) -> (&str, &str) {
        (&self.source.namespace, &self.source.table.name)
    }

    /// Whether edits wait to be applied or discarded.
    pub fn has_pending_changes(&self) -> bool {
        self.editing.as_ref().is_some_and(|e| !e.changes.is_empty())
    }

    /// Whether row edits, structure edits or JSON typing wait to be applied.
    pub fn has_unapplied(&self, cx: &App) -> bool {
        self.has_pending_changes() || self.structure.read(cx).is_changed() || self.json.is_dirty(cx)
    }

    /// The import dialog over the file at `path`, read as Import reads it.
    #[cfg(feature = "snapshot")]
    pub fn preview_import(
        &self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), String> {
        import::preview(path, self.session.clone(), self.import_target(), window, cx)
    }

    fn import_target(&self) -> EditTarget {
        EditTarget {
            namespace: Some(self.source.namespace.clone()),
            table: self.source.table.name.clone(),
            columns: self.source.table.columns.clone(),
        }
    }

    /// Asks for a file and inserts its rows, then reloads; refused while edits wait.
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy() || self.refuse_while_pending(cx) {
            return;
        }
        let target = self.import_target();
        let this = cx.weak_entity();
        let on_imported: import::OnImported = Rc::new(move |_, window, cx| {
            this.update(cx, |this, cx| {
                // The count changed too.
                this.total = None;
                this.load(window, cx);
            })
            .ok();
        });
        import::start(self.session.clone(), target, on_imported, window, cx);
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.clone() else {
            return;
        };
        let request = self.browse.request(
            Some(&self.source.namespace),
            &self.source.table,
            self.page_size,
        );
        let source = ExportSource {
            shown,
            selected: selected_rows(self.grid.as_ref(), cx),
            table: Some(TableRows {
                session: self.session.clone(),
                request,
                total: self.total,
            }),
            name: self.source.table.name.clone(),
        };
        export::open(source, window, cx);
    }

    /// Fits every column of the rows to its content.
    pub(in crate::views::workspace) fn fit_columns(&self, window: &mut Window, cx: &mut App) {
        if let Some(grid) = &self.grid {
            grid.update(cx, |grid, cx| grid.fit_columns(window, cx));
        }
    }

    /// Copies a picture of the grid's selected cells (see [`CopySource::copy_image`]).
    pub(in crate::views::workspace) fn copy_as_image(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(grid) = self.grid.clone() {
            // The source reads this tab, so not while it's being updated.
            let source = self.copy_source(cx);
            window.defer(cx, move |window, cx| source.copy_image(&grid, window, cx));
        }
    }

    /// Asks how to print the map and saves it; says so when no map shows.
    pub(in crate::views::workspace) fn print_map(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let printed = self
            .shown
            .clone()
            .is_some_and(|result| self.maps.print_layout(&result, window, cx));
        if !printed {
            map_pane::no_map(window, cx);
        }
    }

    /// What the grid's "Copy as" reads: the page shown when it is picked.
    pub(in crate::views::workspace) fn copy_source(&self, cx: &Context<Self>) -> CopySource {
        let tab = cx.weak_entity();
        CopySource {
            result: Rc::new(move |cx| tab.upgrade()?.read(cx).shown.clone()),
            dialect: Dialect::of(self.engine),
            table: format!("{}.{}", self.source.namespace, self.source.table.name).into(),
        }
    }

    /// Takes the table's definition from a schema read again; when it changed, the rows are read again.
    fn follow_schema(
        &mut self,
        catalog: Entity<Catalog>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Tables may have come or gone, and with them the guessed keys.
        self.show_links(cx);
        let Some(def) = catalog
            .read(cx)
            .table(&self.source.namespace, &self.source.table.name)
            .filter(|def| **def != self.source.table)
            .cloned()
        else {
            return;
        };
        // Under pending edits the page keeps its columns; the next read takes the new ones.
        self.newer_table = Some(def);
        if !self.has_pending_changes() {
            self.load(window, cx);
        }
    }

    /// Whether keyboard focus is in this tab.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle.contains_focused(window, cx)
    }

    /// Focuses the grid shown, or the tab while its rows load.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = match (self.mode, &self.grid) {
            (Mode::Data, Some(grid)) => grid.read(cx).focus_handle(cx),
            (Mode::Structure, _) => {
                return self.structure.update(cx, |pane, cx| pane.focus(window, cx));
            }
            (Mode::Data, None) => self.focus_handle.clone(),
        };
        handle.focus(window, cx);
    }

    /// Reads the current page and shows it; refused while edits wait to be saved.
    pub(in crate::views::workspace) fn load(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.read_page(false, window, cx);
    }

    /// Reads the current page again (the title bar's Reload, Cmd+R).
    pub(crate) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load(window, cx);
    }

    /// Whether a page is being read.
    pub(crate) fn is_loading(&self) -> bool {
        self.state == RunState::Running
    }

    /// Reads the current page again without showing it loading, keeping the selected row.
    pub(in crate::views::workspace) fn reload_quietly(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_total();
        self.read_page(true, window, cx);
    }

    fn read_page(&mut self, quiet: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_while_pending(cx) {
            return;
        }
        if let Some(table) = self.newer_table.take() {
            if table.columns != self.source.table.columns {
                self.forget_places();
            }
            self.source.table = table;
        }
        // The old page number counted pages of the old size.
        let page_size = app_settings::query(cx).page_size();
        if page_size != self.page_size {
            self.page_size = page_size;
            self.browse.page = 0;
            self.forget_total();
        }
        let request = self.browse.request(
            Some(&self.source.namespace),
            &self.source.table,
            self.page_size,
        );
        self.show_page_sql(&request, cx);
        self.note_read();
        let keep = quiet.then(|| self.selected_key(cx)).flatten();
        if !quiet {
            self.state = RunState::Running;
            self.preview.forget();
            self.set_grid_loading(true, cx);
        }
        self.browse_error = None;
        self.filter_needed = None;
        cx.notify();

        let task = self.session.browse(request.clone(), cx);
        self.load_task = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = task.await;
            this.update_in(cx, |this, window, cx| {
                this.load_task = None;
                match outcome {
                    Ok((mut result, elapsed)) => {
                        // A full page means more pages, not a cut result.
                        this.has_more = std::mem::take(&mut result.truncated);
                        this.state = RunState::Done(result.summary(elapsed).into());
                        this.page_rows = result.rows.len();
                        this.show_page(result, keep.as_ref(), window, cx);
                        if this.total.is_none() {
                            this.count_rows(request, window, cx);
                        }
                    }
                    Err(Error::FilterNeeded { column, message }) if this.grid.is_none() => {
                        this.state = RunState::Idle;
                        this.filter_needed = Some((column.clone().into(), message.into()));
                        this.set_grid_loading(false, cx);
                        this.show_filter(Some(&column), window, cx);
                    }
                    Err(error) => {
                        let message: SharedString = error.to_string().into();
                        this.state = RunState::Failed(message.clone());
                        // With a page shown, it stays.
                        this.browse_error = this.grid.is_some().then_some(message);
                        this.set_grid_loading(false, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// The selected row's first cell, to find it again on a new page.
    fn selected_key(&self, cx: &Context<Self>) -> Option<kagi_core::Value> {
        let row = self.grid.as_ref()?.read(cx).selected_row()?;
        self.shown.as_ref()?.rows.get(row)?.first().cloned()
    }

    fn reselect(&self, key: &kagi_core::Value, cx: &mut Context<Self>) {
        let (Some(grid), Some(shown)) = (&self.grid, &self.shown) else {
            return;
        };
        if let Some(row) = shown.rows.iter().position(|row| row.first() == Some(key)) {
            grid.update(cx, |grid, cx| {
                grid.select_row(row, false, cx);
            });
        }
    }

    /// Whether changes wait to be saved; then says they must be applied or discarded first.
    pub(in crate::views::workspace) fn refuse_while_pending(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editing) = self.editing.as_mut().filter(|e| !e.changes.is_empty()) else {
            return false;
        };
        editing.error = Some("Apply or discard your changes first".into());
        cx.notify();
        true
    }

    /**
     * Shows a page in the grid already shown, keeping its column widths, unless the columns
     * changed. The row whose first cell is `keep` is selected.
     */
    fn show_page(
        &mut self,
        result: ResultSet,
        keep: Option<&kagi_core::Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = &self.source;
        // A read-only connection shows its rows, not editable.
        let target = EditTarget::for_result(Some(&source.namespace), &source.table, &result)
            .filter(|_| !self.session.refuses_changes());
        let rows = loaded_rows(&result);
        let columns: Vec<String> = result.columns.iter().map(|c| c.name.clone()).collect();
        let reuse = self.grid.clone().filter(|_| self.grid_columns == columns);
        if let Some(grid) = reuse {
            // Reloading the same page (after a save) keeps the scroll.
            let moved = self.shown_browse.as_ref() != Some(&self.browse);
            // A file's listing shows its content; a folder's has none.
            let content = (self.look() == Look::Files)
                .then(|| content_column(&result))
                .flatten();
            grid.update(cx, |grid, cx| {
                if let Some((column, shown)) = content {
                    grid.set_column_visible(column, shown, cx);
                }
                grid.set_rows(rows, cx);
                grid.set_marked_cells(Vec::new(), cx);
                grid.set_deleted_rows(Vec::new(), cx);
                grid.set_loading(false, cx);
                if moved {
                    grid.scroll_to_top(cx);
                }
            });
        } else {
            let links = Self::link_menu(cx);
            let copy = self.copy_source(cx);
            let look = self.look();
            let grid = cx.new(|cx| {
                // Cells take edits only where rows aren't only deleted.
                let cells = target
                    .as_ref()
                    .filter(|_| self.row_edits() == RowEdits::All);
                looking(look, &result, rows, cells, Some(links), copy, cx).server_order(true)
            });
            self.grid_subscription = Some(cx.subscribe_in(&grid, window, Self::on_grid_event));
            self.grid = Some(grid);
            self.grid_columns = columns;
            self.show_browse_in_grid(cx);
            self.show_links(cx);
            // A new grid finds the text the bar holds.
            self.apply_page_find(cx);
        }
        self.binary = (0..result.columns.len())
            .map(|column| fixed_column(&result, column))
            .collect();
        if let Some(grid) = self.grid.clone() {
            let on_area = self.area_filter();
            self.maps.show((&grid, &result), on_area, window, cx);
        }
        let shown = Arc::new(result.clone());
        self.shown = Some(shown);
        self.json.invalidate();
        // Before the panels follow, or they would show no row and then this one anew.
        if let Some(key) = keep {
            self.reselect(key, cx);
        }
        self.follow_values(cx);
        let allowed = self.row_edits();
        self.editing = target.map(|target| Editing::new(target, result, allowed));
        // A new page replaces typing not applied; the same page read again keeps what outlived a save.
        let same_page = self.shown_browse.as_ref() == Some(&self.browse);
        let replace = self.json.typed_over().is_none() || !same_page;
        self.json
            .set_place(if same_page { Place::Kept } else { Place::Top });
        self.follow_json(Some(window), replace, cx);
        if let (Some(editing), Some((before, done))) = (self.editing.as_mut(), self.carried.take())
        {
            editing.carry_from(&before, done);
            if let Some(grid) = &self.grid {
                editing.show(grid, cx);
            }
        }
        self.follow_rows(window, cx);
        self.shown_browse = Some(self.browse.clone());
        self.title_place(cx);
    }

    fn on_grid_event(
        &mut self,
        grid: &Entity<Table>,
        event: &TableEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TableEvent::CellEdited { row, column, value } => {
                self.on_cell_edited(grid, *row, *column, value, window, cx);
            }
            TableEvent::CellsEdited { edits } => self.on_cells_edited(grid, edits, cx),
            TableEvent::SortChange => self.on_sort_change(grid, window, cx),
            TableEvent::FollowLink { row, column } => self.follow_link(*row, *column, cx),
            TableEvent::BlankRowClick { column } => {
                self.start_new_row(grid, *column, window, cx);
            }
            TableEvent::CellActivated { row, .. } => self.open_row(*row, window, cx),
            event if values::moves_cursor(event) => {
                self.maps.follow(grid, cx);
                self.follow_values(cx);
                self.follow_rows(window, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Grid | Map | Split, in the Data half, while its rows aren't shown as JSON.
    fn map_switcher(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        self.maps
            .switcher(cx.entity().downgrade(), Self::set_map_layout)
            .filter(|_| self.mode == Mode::Data && !self.json.shows_json())
    }

    /// Shows the page as JSON, or the grid again.
    pub fn set_data_view(&mut self, view: DataView, window: &mut Window, cx: &mut Context<Self>) {
        self.json.set_view(view);
        self.follow_json(Some(window), false, cx);
        cx.notify();
    }

    #[cfg(test)]
    pub fn json(&self) -> &JsonPane {
        &self.json
    }

    /// Shows the rows as `layout`: the grid, the map or both.
    pub fn set_map_layout(
        &mut self,
        layout: map_pane::Layout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(grid), Some(shown)) = (self.grid.clone(), self.shown.clone()) {
            let on_area = self.area_filter();
            self.maps
                .set_layout(layout, (&grid, &shown), on_area, window, cx);
        }
    }

    /// A box drawn on the map filters the rows, where PostGIS can.
    fn area_filter(&self) -> Option<map_pane::OnArea<Self>> {
        self.by_area.then_some(Self::filter_by_area)
    }

    /// The map pane.
    pub fn maps(&self) -> &MapPane {
        &self.maps
    }

    #[cfg(test)]
    pub fn values(&self) -> Option<Entity<ui::ValueView>> {
        self.values.viewer().cloned()
    }

    /// Whether rows are shown for the value viewer to sit beside.
    pub fn can_show_values(&self) -> bool {
        self.mode == Mode::Data && self.grid.is_some()
    }

    /// Shows or hides the value viewer beside the rows.
    pub fn toggle_values(&mut self, cx: &mut Context<Self>) {
        self.values.toggle(cx);
        self.preview.forget();
        self.follow_values(cx);
        cx.notify();
    }

    /// The value viewer as a panel; a file list's card in its place for what it can't show.
    fn value_panel(&self, cx: &mut Context<Self>) -> Option<values::SidePanel> {
        let panel = self.values.panel()?;
        let Some(card) = self
            .preview
            .card
            .as_ref()
            .filter(|_| self.look() == Look::Files)
        else {
            return Some(panel);
        };
        Some(values::SidePanel {
            content: self.render_file_card(card, cx),
            width: values::VALUE_WIDTH,
        })
    }

    fn follow_values(&mut self, cx: &mut Context<Self>) {
        if self.look() == Look::Files {
            self.follow_preview(cx);
            return;
        }
        let rows = self.grid.as_ref().zip(self.shown.as_deref());
        self.values.follow(rows, cx);
    }

    /// Esc: hides the value viewer and the row view, or passes the key on when neither shows.
    fn close_panels(
        &mut self,
        _: &values::ClosePanels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.values.is_shown() && !self.rows.is_shown() {
            cx.propagate();
            return;
        }
        if self.values.is_shown() {
            self.toggle_values(cx);
        }
        if self.rows.is_shown() {
            self.toggle_rows(window, cx);
        }
        self.focus(window, cx);
    }

    /// Shows or hides the row view beside the rows.
    pub fn toggle_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Edits typed in its boxes and not committed stay, as pending.
        let uncommitted = self
            .rows
            .view()
            .map_or_default(|view| view.read(cx).uncommitted(cx));
        if let (false, Some(grid)) = (uncommitted.is_empty(), self.grid.clone()) {
            self.on_cells_edited(&grid, &uncommitted, cx);
        }
        self.row_subscription = self
            .rows
            .toggle(cx)
            .map(|view| cx.subscribe_in(&view, window, Self::on_row_event));
        self.follow_rows(window, cx);
        cx.notify();
    }

    /// Its boxes take edits where the grid's cells do.
    fn follow_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.clone() else {
            return;
        };
        let editable = self
            .editing
            .as_ref()
            .is_some_and(|editing| editing.changes.edits_cells());
        let binary = &self.binary;
        self.rows.follow(
            self.grid.as_ref(),
            &shown,
            |column| editable && !binary.get(column).copied().unwrap_or(true),
            window,
            cx,
        );
    }

    /// A box of the row view committed: the same as editing the cell.
    fn on_row_event(
        &mut self,
        _: &Entity<RowView>,
        event: &RowViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edits = match event {
            RowViewEvent::Edited(edits) => edits,
            RowViewEvent::DocumentEdited { original, edited } => {
                self.save_document(original, edited, window, cx);
                return;
            }
        };
        let Some(grid) = self.grid.clone() else {
            return;
        };
        self.on_cells_edited(&grid, edits, cx);
        self.follow_rows(window, cx);
        self.follow_values(cx);
    }

    /// What the selected cells add up to, for the bottom bar; in a file list, how many are picked.
    pub fn selection(&self, cx: &App) -> Option<SharedString> {
        let grid = self.grid.as_ref()?.read(cx);
        if self.look() == Look::Files {
            let picked = grid.selected_range()?.rows.len();
            return (picked > 1).then(|| format!("{picked} selected").into());
        }
        selection_label(grid)
    }

    #[cfg(test)]
    pub fn row_view(&self) -> Option<Entity<RowView>> {
        self.rows.view().cloned()
    }

    fn set_grid_loading(&self, loading: bool, cx: &mut Context<Self>) {
        if let Some(grid) = &self.grid {
            grid.update(cx, |grid, cx| grid.set_loading(loading, cx));
        }
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        if mode == Mode::Structure {
            self.structure.update(cx, StructurePane::ensure_loaded);
        }
        self.focus(window, cx);
        cx.notify();
    }

    fn read_only_reason(&self) -> Option<&'static str> {
        if self.editing.is_some() || self.grid.is_none() {
            return None;
        }
        let table = &self.source.table;
        // A broker's messages are sent, not edited: Publish sends.
        if table.publish.is_some() {
            return Some("Read-only: Publish sends messages");
        }
        Some(match table.kind {
            TableKind::View => "Read-only: a view",
            TableKind::Collection => "Read-only: no _id field",
            TableKind::Table if !table.columns.iter().any(|c| c.primary_key) => {
                "Read-only: no primary key"
            }
            TableKind::Table => "Read-only",
        })
    }

    /// What reading the table does (a caution, in the warning color), else why it's read-only.
    fn render_table_note(&self, data: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        if !data {
            return None;
        }
        let caution = self.source.table.caution;
        let text = caution.or_else(|| self.read_only_reason())?;
        let color = match caution {
            Some(_) => cx.theme().syntax.warning,
            None => cx.theme().colors.muted_foreground,
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_1()
                .text_xs()
                .text_color(color)
                .children(caution.map(|_| Icon::new(IconName::TriangleAlert).xsmall()))
                .child(text),
        )
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let busy = self.is_busy();
        let data = self.mode == Mode::Data;
        let filtering = self.filter_open;
        let error = self
            .editing
            .as_ref()
            .and_then(|e| e.error.clone())
            .or_else(|| self.browse_error.clone());
        tool_bar("table-toolbar", cx)
            .when(data, |bar| {
                bar.child(
                    Toggle::new("filter")
                        .outline()
                        .icon(IconName::Filter)
                        .label("Filter")
                        .xsmall()
                        .pressed(filtering)
                        .disabled(self.grid.is_none())
                        .tooltip_keys(
                            "Filter the rows",
                            keymap::hint("filter", cx).unwrap_or_default(),
                        )
                        .keys(keymap::hint("filter", cx).unwrap_or_default())
                        .on_change(cx.listener(|this, _, window, cx| {
                            this.toggle_filter(window, cx);
                        })),
                )
                .when(self.editing.is_some(), |bar| {
                    bar.child(div().h_4().mx_1().child(Separator::vertical()))
                })
                .children(self.render_edit_actions(busy, cx))
            })
            .when(data, |bar| {
                bar.child(div().h_4().mx_1().child(Separator::vertical()))
            })
            .child(self.render_file_actions(busy, cx))
            .children(self.render_table_note(data, cx))
            .children(self.notice.clone().map(|notice| {
                div()
                    .px_1()
                    .text_xs()
                    .text_color(c.muted_foreground)
                    .child(notice)
            }))
            .children(error.map(|error| error_line(error, cx).px_1()))
            .child(div().flex_1())
            .child(self.render_panel_actions(busy, cx))
    }

    /// Import (not for a view) and Export; Reload is the title bar's.
    fn render_file_actions(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_1()
            .when(
                self.engine.takes_rows() && self.source.table.kind != TableKind::View,
                |bar| {
                    bar.child(
                        Button::new("import")
                            .icon(IconName::Upload)
                            .label("Import")
                            .outline()
                            .xsmall()
                            .disabled(busy)
                            .tooltip("Insert rows from a CSV or JSON file")
                            .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
                    )
                },
            )
            .child(
                Button::new("export")
                    .icon(IconName::Download)
                    .label("Export")
                    .outline()
                    .xsmall()
                    .disabled(self.shown.is_none())
                    .tooltip_keys(
                        "Export rows to a file",
                        keymap::hint("export-rows", cx).unwrap_or_default(),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
            )
    }

    fn render_panel_actions(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_1()
            .children(self.render_object_actions(busy, cx))
            .children(self.render_publish(cx))
            .children(self.render_live(cx))
            .when(self.sql.is_some(), |bar| {
                let shown = app_settings::query(cx).table_sql;
                bar.child(
                    Button::new("table-sql")
                        .icon(IconName::Code)
                        .label("SQL")
                        .outline()
                        .xsmall()
                        .when(shown, Button::secondary)
                        .tooltip(if shown {
                            "Hide the page's SQL"
                        } else {
                            "Show the page's SQL over the rows"
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            app_settings::change(|s| s.query.table_sql = !shown, window, cx);
                            // Not left in the editor just hidden.
                            this.focus(window, cx);
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("values")
                    .icon(IconName::Eye)
                    .label("Value")
                    .outline()
                    .xsmall()
                    .disabled(!self.can_show_values())
                    .when(self.values.is_shown(), Button::secondary)
                    .tooltip_keys(
                        "Show the cell's value beside the rows",
                        keymap::hint("toggle-values", cx).unwrap_or_default(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_values(cx))),
            )
            .child(
                Button::new("row")
                    .icon(IconName::List)
                    .label("Row")
                    .outline()
                    .xsmall()
                    .disabled(!self.can_show_values())
                    .when(self.rows.is_shown(), Button::secondary)
                    .tooltip_keys(
                        "Show the selected row down the side, to read and edit",
                        keymap::hint("toggle-row", cx).unwrap_or_default(),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_rows(window, cx))),
            )
    }

    fn render_content(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match (self.mode, &self.grid, &self.state) {
            (Mode::Structure, _, _) => self.structure.clone().into_any_element(),
            (Mode::Data, Some(grid), _) => values::with_panels(
                "table-panels",
                self.json.wrap(
                    self.maps.wrap(grid.clone().into_any_element()),
                    cx.entity().downgrade(),
                    (Self::apply_json, Self::revert_json),
                    cx,
                ),
                [self.value_panel(cx), self.rows.panel()]
                    .into_iter()
                    .flatten()
                    .collect(),
            ),
            (Mode::Data, None, _) if let Some((column, message)) = &self.filter_needed => div()
                .debug_selector(|| "table-filter-needed".into())
                .p_3()
                .child(
                    Alert::new()
                        .icon(IconName::Filter)
                        .title(format!("Filter by {column} to see rows"))
                        .description(message.clone()),
                )
                .into_any_element(),
            (Mode::Data, None, RunState::Failed(message)) => div()
                .p_3()
                .child(
                    Alert::new()
                        .destructive()
                        .icon(IconName::CircleX)
                        .title("Could not read the table")
                        .description(message.clone()),
                )
                .into_any_element(),
            // Before the first page: placeholder rows, a column each.
            (Mode::Data, None, _) => TableSkeleton::new("table-first-load")
                .columns(vec![rems(10.).into(); self.source.table.columns.len()])
                .with_size(self.look().size(cx))
                .into_any_element(),
        };
        div().flex_1().min_h_0().child(body)
    }

    fn render_bottom_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let busy = self.is_busy();
        let right = match (self.mode, &self.shown_browse) {
            (Mode::Data, Some(shown)) => {
                let label = shown.rows_label(self.page_size, self.page_rows, self.total);
                let rows: SharedString = match self.page_summary() {
                    // Past one page, which rows these are too.
                    Some(summary) if self.total.is_none_or(|t| t > self.page_rows as u64) => {
                        format!("{summary} \u{b7} {label}").into()
                    }
                    Some(summary) => summary,
                    None => label.into(),
                };
                // Until the rows are counted, only whether another page follows is known.
                let pager = Pagination::new("pages")
                    .compact()
                    .labels(false)
                    .edges(true)
                    .xsmall()
                    .disabled(busy)
                    .page(shown.page + 1)
                    .on_change(cx.listener(|this, page: &usize, window, cx| {
                        this.go_to_page(page.saturating_sub(1), window, cx);
                    }));
                let pager = match self.total {
                    Some(total) => pager.total_pages(
                        usize::try_from(total)
                            .unwrap_or(usize::MAX)
                            .div_ceil(self.page_size),
                    ),
                    None => pager.has_next(self.has_more),
                };
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .children(self.selection(cx).map(|sum| {
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(c.muted_foreground)
                            .child(sum)
                            .child(div().w_px().h_3().bg(c.border))
                    }))
                    // Short of room the words go first, never the pager.
                    .child(div().min_w_0().truncate().child(rows))
                    .child(div().flex_none().child(pager))
                    .into_any_element()
            }
            (Mode::Data, None) => div().into_any_element(),
            (Mode::Structure, _) => div()
                .child(self.structure.read(cx).summary())
                .into_any_element(),
        };
        bottom_bar(cx)
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(
                        SegmentedControl::new("mode")
                            .xsmall()
                            .item(ToggleItem::new(Mode::Data.value()).label("Data"))
                            .item(ToggleItem::new(Mode::Structure.value()).label("Structure"))
                            .value(self.mode.value())
                            .on_change(cx.listener(|this, value: &SharedString, window, cx| {
                                let mode = if value.as_ref() == Mode::Structure.value() {
                                    Mode::Structure
                                } else {
                                    Mode::Data
                                };
                                this.set_mode(mode, window, cx);
                            })),
                    )
                    .when(self.mode == Mode::Data && self.grid.is_some(), |this| {
                        this.child(
                            self.json
                                .switcher(cx.entity().downgrade(), Self::set_data_view),
                        )
                    })
                    .children(self.map_switcher(cx)),
            )
            .child(right)
    }
}

impl EventEmitter<TableTabEvent> for TableTab {}

impl Focusable for TableTab {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TableTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.note_drawn();
        // JSON due when no window was at hand to make its editor in is written as the tab draws.
        if self.json.is_due() {
            self.follow_json(Some(window), false, cx);
        }
        div()
            .id("table-tab")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &ToggleFilter, window, cx| {
                this.find(window, cx);
            }))
            .on_action(cx.listener(|this, _: &find_page::FindInPage, window, cx| {
                this.open_page_find(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseFilter, window, cx| {
                this.close_filter(window, cx);
            }))
            .on_action(cx.listener(Self::close_panels))
            .on_action(cx.listener(|this, _: &Reload, window, cx| this.load(window, cx)))
            .on_action(cx.listener(|this, _: &ExportRows, window, cx| this.export(window, cx)))
            .on_action(
                cx.listener(|this, _: &ExplainQuery, _, cx| match this.shown_sql(cx) {
                    Some(strip) => strip.update(cx, SqlStrip::explain),
                    // Nothing shown to explain.
                    None => cx.propagate(),
                }),
            )
            .on_action(cx.listener(|this, _: &GoToColumn, window, cx| {
                if let Some(grid) = &this.grid {
                    go_to_column(grid, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FitColumns, window, cx| {
                this.fit_columns(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyAsImage, window, cx| {
                this.copy_as_image(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PrintMap, window, cx| this.print_map(window, cx)))
            .on_action(cx.listener(|this, _: &ApplyChanges, window, cx| this.apply(window, cx)))
            .on_action(cx.listener(|this, _: &ui::edit::Undo, _, cx| this.undo(cx)))
            .on_action(cx.listener(|this, _: &ui::edit::Redo, _, cx| this.redo(cx)))
            .size_full()
            .flex()
            .flex_col()
            // The structure pane has a toolbar of its own.
            .when(self.mode == Mode::Data, |tab| {
                tab.child(self.render_toolbar(cx))
                    .children(self.render_path_bar(cx))
                    .children(self.shown_sql(cx))
                    .children(self.render_filter_bar(cx))
                    .children(self.render_pending_bar(cx))
                    .children(self.render_page_find(cx))
            })
            .child(self.render_content(cx))
            .child(self.render_bottom_bar(cx))
    }
}

/// Hooks for the workspace tests.
#[cfg(test)]
impl TableTab {
    pub fn structure(&self) -> Entity<StructurePane> {
        self.structure.clone()
    }

    pub fn sql_editor(&self, cx: &App) -> Entity<ui::Editor> {
        let strip = self.sql.as_ref().expect("an SQL engine's");
        strip.read(cx).editor().clone()
    }

    pub fn test_show_structure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(Mode::Structure, window, cx);
    }

    pub fn test_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_folder(window, cx);
    }

    pub fn test_upload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.upload(window, cx);
    }

    pub fn test_download(&mut self, rows: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        self.download_rows(rows, window, cx);
    }

    /// `None` when the rows take no changes at all.
    pub fn edits_cells(&self) -> Option<bool> {
        self.editing
            .as_ref()
            .map(|editing| editing.changes.edits_cells())
    }

    pub fn column_texts(&self, name: &str) -> Vec<String> {
        let Some(shown) = &self.shown else {
            return Vec::new();
        };
        let Some(at) = shown.columns.iter().position(|c| c.name == name) else {
            return Vec::new();
        };
        shown
            .rows
            .iter()
            .filter_map(|row| row.get(at)?.cell_text().map(std::borrow::Cow::into_owned))
            .collect()
    }

    pub fn filter_open(&self) -> bool {
        self.filter_open
    }

    pub fn applied_filters(&self) -> &[Vec<(String, kagi_core::Filter)>] {
        &self.browse.filters
    }

    /// Draws `area` on the map over `column`, taking the database for PostGIS.
    pub fn test_draw_area(
        &mut self,
        column: &str,
        area: kagi_core::Area,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.by_area = true;
        self.filter_by_area(column, area, window, cx);
    }

    pub fn filter_conditions(&self, cx: &App) -> usize {
        self.filter_bar
            .as_ref()
            .map_or(0, |bar| bar.read(cx).filter().conditions().len())
    }

    /// Fills the filter bar with `rows` (the first's combinator is ignored) and presses Apply.
    pub fn test_apply_filter(
        &mut self,
        rows: &[(Combinator, &str, FilterOp, &str)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.test_type_filter(rows, window, cx);
        if let Some(bar) = &self.filter_bar {
            bar.update(cx, |_, cx| cx.emit(FilterEvent::Apply));
        }
    }

    pub fn test_type_filter(
        &mut self,
        rows: &[(Combinator, &str, FilterOp, &str)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.filter_open {
            self.toggle_filter(window, cx);
        }
        let bar = self
            .filter_bar
            .clone()
            .expect("the bar is made when it opens");
        bar.update(cx, |bar, cx| {
            bar.clear(cx);
            for (join, column, op, value) in rows {
                // A range is written `low..high`.
                let (value, upper) = value.split_once("..").unwrap_or((value, ""));
                if let Some(id) = bar.push_condition(column, *op, value, window, cx) {
                    bar.set_join(id, *join, cx);
                    if !upper.is_empty() {
                        bar.set_upper(id, upper.to_owned(), window, cx);
                    }
                }
            }
            bar.focus_first_value(window, cx);
        });
    }
}
