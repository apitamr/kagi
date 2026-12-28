//! One query tab: a SQL editor over the read-only grid of its last result.

mod check;
mod definition;
mod edits;
mod explain;
mod file;
mod find;
mod format;
mod guard;
mod params;
mod save;
mod script;
mod snippet;
mod sql_editor;
pub use sql_editor::{Completing, code_language, follow_settings, new_editor, text_editor};

pub use self::file::read_sql;

use crate::state::keymap::{self, Shortcut};
use crate::views::{bottom_bar::bottom_bar, tool_bar::tool_bar};
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, IntoElement, Render, SharedString,
    Subscription, Task, Window, actions, div, prelude::*,
};
use kagi_core::{
    Catalog, ChartKind, CompletionKind, DbObject, Dialect, Engine, Error, FailedRun, History,
    JoinGraph, QueryGrammar, QueryRequest, Result, ResultSet, Run, complete,
};
use ui::{CompletionKind as EditorCompletionKind, prelude::*};

use super::{history_tab::unix_now, tab::RunState};
use crate::state::{
    app_settings::{self, AppSettings},
    session::{LiveSession, RunId},
};
use crate::views::workspace::{
    editing,
    io::{
        copy_as::CopySource,
        export::{self, ExportSource, selected_rows},
    },
    join_keys::JoinKeys,
    panes::{
        chart_pane::{ChartPane, ChartView},
        json_pane::{DataView, JsonPane},
        map_pane::{Layout, MapPane},
        results::{grid_size, loaded_rows, results_table, selection_label},
        row_view::RowPane,
        values,
    },
};

// A table tab's, so one menu item reaches either kind of tab.
use super::table_tab::{
    CopyAsImage, ExportRows, FitColumns, GoToColumn, PrintMap, copy_as_image_shortcut,
    fit_columns_shortcut, go_to_column_shortcut, print_map_shortcut,
};

actions!(
    query_tab,
    [
        StopQuery,
        ExplainQuery,
        RunScript,
        FormatSql,
        SaveQuery,
        SaveSnippet,
        SaveFile,
        SaveFileAs
    ]
);

const KEY_CONTEXT: &str = "QueryTab";

pub use find::FindInResults;

/// Explaining a statement, in `context`: a query's, or a table page's.
pub fn explain_shortcut(context: &'static str) -> Shortcut {
    Shortcut::new(
        "explain-query",
        "Explain the statement's plan",
        "Queries",
        "secondary-shift-enter",
        Some(context),
        || Box::new(ExplainQuery),
    )
}

/// Registers the query tab's keybindings.
pub fn shortcuts() -> Vec<Shortcut> {
    let ctx = Some(KEY_CONTEXT);
    vec![
        Shortcut::new(
            "stop-query",
            "Stop the running query",
            "Queries",
            "secondary-.",
            ctx,
            || Box::new(StopQuery),
        ),
        // Bound in the editor, which asks the tab to run (ui's `RunStatement`).
        Shortcut::new(
            "run-statement",
            "Run the statement at the cursor",
            "Queries",
            "secondary-enter",
            Some("Editor"),
            || Box::new(ui::RunStatement),
        )
        .in_field("Query editor"),
        Shortcut::new(
            "run-script",
            "Run every statement in turn",
            "Queries",
            "secondary-alt-enter",
            ctx,
            || Box::new(RunScript),
        ),
        Shortcut::new(
            "save-query",
            "Save as a named query",
            "Queries",
            "secondary-alt-s",
            ctx,
            || Box::new(SaveQuery),
        ),
        snippet::shortcut(),
        Shortcut::new(
            "format-sql",
            "Format the SQL",
            "Queries",
            "secondary-alt-l",
            ctx,
            || Box::new(FormatSql),
        ),
        explain_shortcut(KEY_CONTEXT),
        // The same command as a table's, in a query tab.
        Shortcut::new(
            "export-rows",
            "Export rows",
            "Tables",
            "secondary-shift-e",
            ctx,
            || Box::new(ExportRows),
        ),
        go_to_column_shortcut(KEY_CONTEXT),
        find::find_shortcut(),
        fit_columns_shortcut(KEY_CONTEXT),
        copy_as_image_shortcut(KEY_CONTEXT),
        print_map_shortcut(KEY_CONTEXT),
        Shortcut::new(
            "save-file",
            "Save to a .sql file (or apply the rows' pending changes)",
            "Queries",
            "secondary-s",
            ctx,
            || Box::new(SaveFile),
        ),
        Shortcut::new(
            "save-file-as",
            "Save as another file",
            "Queries",
            "secondary-shift-s",
            ctx,
            || Box::new(SaveFileAs),
        ),
        // A query's editable rows take a table's commands; in the editor, its own undo wins.
        Shortcut::new(
            "undo-change",
            "Undo the last change",
            "Tables",
            "secondary-z",
            ctx,
            || Box::new(ui::edit::Undo),
        ),
        Shortcut::new(
            "redo-change",
            "Redo the undone change",
            "Tables",
            "secondary-shift-z",
            ctx,
            || Box::new(ui::edit::Redo),
        )
        .elsewhere("ctrl-y"),
    ]
}

/// What a tab tells the workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryTabEvent {
    /// A statement without rows ran (a write, CREATE, DROP): the schema may have changed.
    SchemaMayHaveChanged,
    /// The text, the file or whether it is saved changed: the tab's label and the kept tabs follow.
    Changed,
}

/// A SQL editor and the grid of its last result.
pub struct QueryTab {
    session: LiveSession,
    engine: Engine,
    catalog: Entity<Catalog>,
    completing: Completing,
    /// The schema as the SQL check reads it, off the UI thread.
    checked_schema: Arc<Catalog>,
    /// The SQL check waiting for typing to pause; replacing it drops the old one.
    check_task: Option<Task<()>>,
    dialect: Option<Dialect>,
    /// The object whose definition the tab holds, which Save to database writes back.
    object: Option<DbObject>,
    history: Entity<History>,
    editor: Entity<Editor>,
    /// `None` until a query returns rows.
    results: Option<Entity<Table>>,
    last_result: Option<Arc<ResultSet>>,
    values: values::ValuePane,
    maps: MapPane,
    charts: ChartPane,
    json: JsonPane,
    rows: RowPane,
    grid_subscription: Option<Subscription>,
    find: Option<crate::views::workspace::panes::find_bar::FindBar>,
    /// The shown rows' edits, when their query reads one table with its primary key.
    editing: Option<editing::Editing>,
    /// Why the shown rows can't be edited, for SQL that gave rows.
    read_only: Option<&'static str>,
    /// The statement the shown rows came from, run again after a save.
    shown_sql: Option<String>,
    /// The editor's share of the tab at first, in percent.
    editor_share: f32,
    /// The last plan explained, shown instead of the rows until a query returns rows again.
    plan: Option<Entity<QueryPlan>>,
    /// The last script run, its tabs shown instead of the rows until a single query or a plan.
    script: Option<script::ScriptRun>,
    /// The values last given to each query parameter (`:city`, `$1`).
    param_values: HashMap<String, String>,
    file: Option<PathBuf>,
    /// The file's text as last read or written; `None` when untitled or while a restored file is read.
    saved_text: Option<String>,
    state: RunState,
    /// What failed in the last run, for the assistant.
    failed: Option<FailedRun>,
    /// The running query; replacing it drops (and so ignores) the old one.
    run_task: Option<Task<()>>,
    /// The running query on the session, to stop it and no other tab's.
    run_id: Option<RunId>,
    _subscriptions: [Subscription; 4],
}

impl QueryTab {
    /// An empty tab.
    pub fn new(
        session: LiveSession,
        catalog: Entity<Catalog>,
        join_keys: Entity<JoinKeys>,
        history: Entity<History>,
        engine: Engine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dialect = Dialect::of(engine);
        let editor = new_editor(&session, engine, window, cx);
        let completing = Completing {
            session: session.clone(),
            catalog: catalog.clone(),
            join_keys: join_keys.clone(),
            engine,
        };
        let subscriptions = [
            cx.subscribe_in(
                &editor,
                window,
                |this, editor, event: &EditorEvent, window, cx| match event {
                    EditorEvent::RunRequested { text, .. } => {
                        this.run(text.to_string(), window, cx);
                    }
                    EditorEvent::Change => {
                        this.schedule_check(cx);
                        this.completing.read_join_keys(editor, cx);
                        cx.emit(QueryTabEvent::Changed);
                    }
                    // Vim's `:w`.
                    EditorEvent::Save => this.save(false, window, cx),
                    EditorEvent::CompletionRequested { .. } => {
                        this.completing.read_join_keys(editor, cx);
                        this.completing.offer(editor, cx);
                    }
                    _ => {}
                },
            ),
            cx.observe(&catalog, |this, _, cx| this.follow_schema(cx)),
            // Joins read while the menu is open join it at once.
            cx.observe(&join_keys, |this, _, cx| {
                this.completing.refresh(&this.editor, cx);
            }),
            cx.observe_global::<AppSettings>(|this, cx| {
                this.schedule_check(cx);
                if let Some(results) = &this.results {
                    let size = grid_size(cx);
                    results.update(cx, |grid, cx| grid.set_size(size, cx));
                }
                cx.notify();
            }),
        ];
        let checked_schema = Arc::new(catalog.read(cx).clone());
        let mut tab = Self {
            session,
            engine,
            catalog,
            completing,
            checked_schema,
            check_task: None,
            dialect,
            object: None,
            editor,
            results: None,
            state: RunState::Idle,
            failed: None,
            run_task: None,
            run_id: None,
            last_result: None,
            values: values::ValuePane::default(),
            maps: MapPane::default(),
            charts: ChartPane::default(),
            json: JsonPane::default(),
            rows: RowPane::default(),
            grid_subscription: None,
            find: None,
            editing: None,
            read_only: None,
            shown_sql: None,
            editor_share: 40.,
            plan: None,
            script: None,
            param_values: HashMap::new(),
            file: None,
            saved_text: None,
            history,
            _subscriptions: subscriptions,
        };
        tab.schedule_check(cx);
        tab
    }

    #[cfg(test)]
    pub fn state(&self) -> &RunState {
        &self.state
    }

    #[cfg(test)]
    pub fn is_vim_mode(&self, cx: &App) -> bool {
        self.editor.read(cx).is_vim_mode()
    }

    /// Replaces the editor's text and returns the completion labels offered at its end.
    #[cfg(test)]
    pub fn complete_at_end(&mut self, text: &str, cx: &mut Context<Self>) -> Vec<String> {
        self.editor
            .update(cx, |editor, cx| editor.set_text(text.to_owned(), cx));
        let editor = self.editor.read(cx);
        let end = editor.offset_to_position(text.len());
        let joins = self.completing.join_keys.read(cx).graph();
        let grammar = self.engine.query_grammar();
        completions(self.catalog.read(cx), joins, grammar, editor, end)
            .items
            .into_iter()
            .map(|item| item.label.to_string())
            .collect()
    }

    /// Whether keyboard focus is in this tab: its editor or its grid.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.editor
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
            || self
                .results
                .as_ref()
                .is_some_and(|table| table.read(cx).focus_handle(cx).contains_focused(window, cx))
    }

    /// Focuses the editor.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.editor.read(cx).focus_handle(cx);
        handle.focus(window, cx);
    }

    /// Runs `sql` on the background executor and shows the outcome.
    pub fn run(&mut self, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        self.run_then(sql, |_, _| {}, window, cx);
    }

    /// [`Self::run`], calling `started` once it runs: never when it is refused or not agreed to.
    pub fn run_then(
        &mut self,
        sql: String,
        started: impl FnOnce(&mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One run at a time: another would cut a running script short.
        if sql.trim().is_empty()
            || self.state == RunState::Running
            || self.refuses_while_editing(window, cx)
        {
            return;
        }
        self.with_guard(vec![sql], window, cx, |this, statements, window, cx| {
            this.with_params(statements, window, cx, |this, mut bound, window, cx| {
                if let Some(bound) = bound.pop() {
                    this.run_bound(bound, window, cx);
                    started(window, cx);
                }
            });
        });
    }

    /// Runs a statement, its parameters given values; the history keeps it as written.
    fn run_bound(&mut self, bound: params::Bound, window: &mut Window, cx: &mut Context<Self>) {
        let sql = bound.run.clone();
        let request = self.request(bound.run, cx);
        self.script = None;
        self.failed = None;
        self.start(
            request,
            Some(bound.written),
            window,
            cx,
            move |this, outcome, window, cx| match outcome {
                Ok((result, elapsed)) => {
                    let summary = result.summary(elapsed).into();
                    // Statements without rows (writes, CREATE, DROP) keep the previous grid.
                    if this.may_change_schema(Some(&result), &sql) {
                        cx.emit(QueryTabEvent::SchemaMayHaveChanged);
                    }
                    if !result.columns.is_empty() {
                        this.show_result(&result, Some(&sql), window, cx);
                    }
                    RunState::Done(summary)
                }
                Err(error) => {
                    if this.may_change_schema(None, &sql) {
                        cx.emit(QueryTabEvent::SchemaMayHaveChanged);
                    }
                    ended(error)
                }
            },
        );
    }

    /// Whether `sql`'s run may have changed the schema: it gave no rows, or says so whatever it shows.
    fn may_change_schema(&self, result: Option<&ResultSet>, sql: &str) -> bool {
        result.is_some_and(|result| result.columns.is_empty())
            || kagi_core::changes_schema_whatever_it_shows(self.engine, sql)
    }

    /// The editor's selected text, when something but blanks is selected.
    fn selected_text(&self, cx: &App) -> Option<String> {
        let editor = self.editor.read(cx);
        let text = editor.text().get(editor.selection())?;
        (!text.trim().is_empty()).then(|| text.to_owned())
    }

    /// What a question to the assistant is about: the selection, else the whole text, and what failed last while the tab still holds it.
    pub fn asked_about(&self, cx: &App) -> (String, Option<FailedRun>) {
        let text = self.text(cx);
        let failed = self
            .failed
            .clone()
            .filter(|failed| text.contains(failed.statement.trim()));
        (self.selected_text(cx).unwrap_or(text), failed)
    }

    fn request(&self, sql: String, cx: &App) -> QueryRequest {
        QueryRequest {
            text: sql,
            row_limit: Some(app_settings::query(cx).row_limit()),
        }
    }

    /// Runs `request` as the tab's run (Stop ends it); `done` shows the outcome, `history` is the text kept.
    fn start(
        &mut self,
        request: QueryRequest,
        history: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(
            &mut Self,
            Result<(ResultSet, Duration)>,
            &mut Window,
            &mut Context<Self>,
        ) -> RunState
        + 'static,
    ) {
        self.state = RunState::Running;
        // A plan explained before would sit over what this run says.
        self.plan = None;
        self.set_grid_loading(true, cx);
        cx.notify();

        let started = unix_now();
        let open_before = self.session.transaction_open();
        let (id, task) = self.session.run(request, cx);
        self.run_id = Some(id);
        self.run_task = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = task.await;
            this.update_in(cx, |this, window, cx| {
                this.run_task = None;
                this.run_id = None;
                // Of a script's, the first: the others often follow from it.
                if let (Err(error), Some(sql), None) = (&outcome, &history, &this.failed) {
                    this.failed = FailedRun::new(sql.clone(), error);
                }
                if let Some(sql) = history {
                    this.record(sql, started, &outcome, window, cx);
                }
                this.set_grid_loading(false, cx);
                let stopped = matches!(outcome, Err(Error::Cancelled));
                this.state = done(this, outcome, window, cx);
                // A server that can only give up the connection's stream (libSQL's) takes the transaction with it.
                if stopped && open_before && !this.session.transaction_open() {
                    this.state =
                        RunState::Done("Cancelled: the open transaction was rolled back".into());
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.last_result.clone() else {
            return;
        };
        let source = ExportSource {
            shown,
            selected: selected_rows(self.results.as_ref(), cx),
            table: None,
            name: "query_result".into(),
        };
        export::open(source, window, cx);
    }

    /// Gives most of the tab to the rows, where a table's page was a moment ago.
    pub fn favour_rows(&mut self) {
        self.editor_share = 20.;
    }

    /// Puts `sql` in the editor, replacing what was there.
    pub fn set_sql(&mut self, sql: &str, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.set_text(sql.to_owned(), cx));
    }

    /// Adds the run to the connection's history; one that can't be saved says so in a toast.
    fn record(
        &self,
        sql: String,
        started: i64,
        outcome: &Result<(ResultSet, Duration)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let run = match outcome {
            Ok((result, elapsed)) => Run {
                duration_ms: Some(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)),
                rows: result
                    .rows_affected
                    .or(u64::try_from(result.rows.len()).ok()),
                error: None,
                sql,
                at: started,
            },
            Err(error) => Run {
                duration_ms: None,
                rows: None,
                error: Some(error.to_string()),
                sql,
                at: started,
            },
        };
        let saved = self.history.update(cx, |history, cx| {
            let saved = history.record(run);
            cx.notify();
            saved
        });
        if let Err(error) = saved {
            window.push_toast(
                cx,
                Toast::new("Could not save the query history")
                    .description(error.to_string())
                    .variant(ToastVariant::Warning),
            );
        }
    }

    #[cfg(test)]
    pub fn editor_text(&self, cx: &App) -> String {
        self.editor.read(cx).text().to_owned()
    }

    #[cfg(test)]
    pub fn diagnostic_counts(&self, cx: &App) -> (usize, usize) {
        let (errors, warnings, _) = self.editor.read(cx).diagnostic_counts();
        (errors, warnings)
    }

    #[cfg(test)]
    pub fn results(&self) -> Option<Entity<Table>> {
        self.results.clone()
    }

    #[cfg(test)]
    pub fn run_id(&self) -> Option<RunId> {
        self.run_id
    }

    /// Asks the database to stop the running query; it then ends as "Cancelled".
    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.run_id {
            editing::stop_run(&self.session, id, "Could not stop the query", window, cx);
        }
    }

    /// Fits every column of the results to its content.
    pub(in crate::views::workspace) fn fit_columns(&self, window: &mut Window, cx: &mut App) {
        if let Some(grid) = &self.results {
            grid.update(cx, |grid, cx| grid.fit_columns(window, cx));
        }
    }

    /// Copies a picture of the results' selected cells (see [`CopySource::copy_image`]).
    pub(in crate::views::workspace) fn copy_as_image(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(grid), Some(result)) = (self.results.clone(), self.last_result.clone()) {
            self.copy_source(result).copy_image(&grid, window, cx);
        }
    }

    /// Asks how to print the map and saves it; says so when no map shows.
    pub(in crate::views::workspace) fn print_map(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let printed = self
            .last_result
            .clone()
            .is_some_and(|result| self.maps.print_layout(&result, window, cx));
        if !printed {
            crate::views::workspace::panes::map_pane::no_map(window, cx);
        }
    }

    /// Whether it shows rows to copy.
    pub(in crate::views::workspace) fn has_rows(&self) -> bool {
        self.results.is_some()
    }

    /// "Copy as" `INSERT`s go into a `query_result` table, as an export's do.
    fn copy_source(&self, result: Arc<ResultSet>) -> CopySource {
        CopySource::fixed(result, self.dialect, "query_result".into())
    }

    /// Shows `result`, which `sql` gave, in a new grid, editable where `edits` allows.
    fn show_result(
        &mut self,
        result: &ResultSet,
        sql: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = loaded_rows(result);
        let shown = Arc::new(result.clone());
        let copy = self.copy_source(shown.clone());
        let target = self.follow_editing(sql, result, cx);
        let grid = cx.new(|cx| results_table(result, rows, target.as_ref(), None, copy, cx));
        self.grid_subscription = Some(cx.subscribe_in(&grid, window, Self::on_grid_event));
        self.maps.show((&grid, result), None, window, cx);
        self.charts.show(&shown);
        self.json.invalidate();
        self.results = Some(grid);
        self.apply_find(cx);
        self.last_result = Some(shown);
        // A new result replaces what was typed and not applied.
        self.follow_json(Some(window), true, cx);
        self.follow_values(cx);
        self.follow_rows(window, cx);
    }

    /// Shows or hides the row view beside the rows (read only here).
    pub fn toggle_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Nothing to listen to: no box takes edits here.
        let _ = self.rows.toggle(cx);
        self.follow_rows(window, cx);
        cx.notify();
    }

    /// Esc in the grid: hides the value viewer and the row view, or passes the key on when neither shows.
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
    }

    fn follow_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(result) = self.last_result.clone() else {
            return;
        };
        self.rows
            .follow(self.results.as_ref(), &result, |_| false, window, cx);
    }

    /// Whether rows are shown for the value viewer to sit beside: not a plan, a script or a failure.
    pub fn can_show_values(&self) -> bool {
        self.results.is_some()
            && self.plan.is_none()
            && self.script.is_none()
            && !matches!(self.state, RunState::Failed(_))
    }

    /// Shows or hides the value viewer beside the rows.
    pub fn toggle_values(&mut self, cx: &mut Context<Self>) {
        self.values.toggle(cx);
        self.follow_values(cx);
        cx.notify();
    }

    fn follow_values(&mut self, cx: &mut Context<Self>) {
        let rows = self.results.as_ref().zip(self.last_result.as_deref());
        self.values.follow(rows, cx);
    }

    fn set_grid_loading(&self, loading: bool, cx: &mut Context<Self>) {
        if let Some(results) = &self.results {
            results.update(cx, |table, cx| table.set_loading(loading, cx));
        }
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.state == RunState::Running;
        let panels = self.panel_tools(cx);
        let save = self.render_save_definition(cx);
        let hint = |id: &str| keymap::hint(id, cx).unwrap_or_default();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                tool_bar("query-toolbar", cx)
                    .child(if running {
                        tool(
                            "stop",
                            "Stop",
                            IconName::Square,
                            "Stop the running query",
                            hint("stop-query"),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.stop(window, cx)))
                    } else {
                        let tip = "Run the selection or the statement at the cursor";
                        tool("run", "Run", IconName::Play, tip, hint("run-statement"))
                            .variant(ButtonVariant::Primary)
                            .keys(hint("run-statement"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.editor.update(cx, Editor::request_run);
                            }))
                    })
                    .child(
                        tool(
                            "run-script",
                            "Run script",
                            IconName::ListOrdered,
                            "Run every statement of the selection, or of all the text, in turn",
                            hint("run-script"),
                        )
                        .disabled(self.dialect.is_none() || running)
                        .on_click(cx.listener(|this, _, window, cx| this.run_script(window, cx))),
                    )
                    .child(
                        tool(
                            "explain",
                            "Explain",
                            IconName::GitBranch,
                            "Show the plan of the selection or the statement at the cursor",
                            hint("explain-query"),
                        )
                        .disabled(!self.can_explain() || running)
                        .on_click(cx.listener(|this, _, window, cx| this.explain(window, cx))),
                    )
                    .children(save)
                    .child(div().flex_1())
                    .children(panels)
                    .child(
                        tool(
                            "format",
                            "Format",
                            IconName::AlignLeft,
                            "Format the selection, or all the SQL",
                            hint("format-sql"),
                        )
                        .disabled(self.dialect.is_none() || running)
                        .on_click(cx.listener(|this, _, window, cx| this.format(window, cx))),
                    )
                    .child(
                        tool(
                            "export",
                            "Export",
                            IconName::Download,
                            "Export the result to a file",
                            hint("export-rows"),
                        )
                        // A plan or a script hides the rows it would export.
                        .disabled(
                            self.last_result.is_none()
                                || self.plan.is_some()
                                || self.script.is_some(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(self.editor.clone()))
    }

    fn panel_tools(&self, cx: &mut Context<Self>) -> [Button; 2] {
        let hint = |id: &str| keymap::hint(id, cx).unwrap_or_default();
        let shown = self.can_show_values();
        [
            tool(
                "values",
                "Value",
                IconName::Eye,
                "Show the cell's value beside the rows",
                hint("toggle-values"),
            )
            .disabled(!shown)
            .when(self.values.is_shown(), Button::secondary)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_values(cx))),
            tool(
                "row",
                "Row",
                IconName::List,
                "Show the selected row down the side",
                hint("toggle-row"),
            )
            .disabled(!shown)
            .when(self.rows.is_shown(), Button::secondary)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_rows(window, cx))),
        ]
    }

    fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let body = match (&self.state, &self.plan, &self.results) {
            (RunState::Failed(message), _, _) => failure_alert("Query failed", message.clone()),
            (_, Some(plan), _) => plan.clone().into_any_element(),
            _ if let Some(script) = &self.script => self.render_script(script, cx),
            (_, None, Some(table)) => values::with_panels(
                "query-panels",
                self.charts.wrap(
                    self.json.wrap(
                        self.maps.wrap(table.clone().into_any_element()),
                        cx.entity().downgrade(),
                        (Self::apply_json, Self::revert_json),
                        cx,
                    ),
                    cx.entity().downgrade(),
                    Self::set_chart_kind,
                    cx,
                ),
                [self.values.panel(), self.rows.panel()]
                    .into_iter()
                    .flatten()
                    .collect(),
            ),
            (_, None, None) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(c.muted_foreground)
                .child(SharedString::from(
                    match keymap::hint("run-statement", cx) {
                        Some(keys) => format!("Run a query with {keys} to see its rows here"),
                        None => "Run a query to see its rows here".to_owned(),
                    },
                ))
                .into_any_element(),
        };
        let find_bar = self.render_find_bar(cx).filter(|_| self.can_show_values());
        // The pending changes head the rows they are in, then the find bar.
        div()
            .key_context(find::RESULTS_CONTEXT)
            .on_action(cx.listener(|this, _: &find::FindInResults, window, cx| {
                this.open_find(window, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(c.border)
            .children(self.render_pending_bar(cx))
            .children(find_bar)
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl QueryTab {
    fn render_bottom_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let (label, color): (SharedString, _) = match &self.state {
            RunState::Idle => ("Ready".into(), c.muted_foreground),
            RunState::Running => ("Running\u{2026}".into(), c.muted_foreground),
            RunState::Done(summary) => (summary.clone(), c.muted_foreground),
            RunState::Failed(_) => ("Query failed".into(), c.destructive),
        };
        bottom_bar(cx)
            .text_color(color)
            .child(div().min_w_0().truncate().child(label))
            .children(
                self.edit_error()
                    .map(|error| div().ml_2().text_color(c.destructive).child(error)),
            )
            .child(div().flex_1())
            .children(
                self.read_only
                    .filter(|_| self.can_show_values())
                    .map(|why| {
                        div()
                            .id("read-only")
                            .mr_2()
                            .text_color(c.muted_foreground)
                            .child("Read only")
                            .tooltip(Tooltip::text(why))
                    }),
            )
            .children(
                self.results
                    .as_ref()
                    .filter(|_| self.can_show_values())
                    .and_then(|grid| selection_label(grid.read(cx)))
                    .map(|sum| div().text_color(c.muted_foreground).child(sum)),
            )
            .children(
                self.charts
                    .switcher(cx.entity().downgrade(), Self::set_chart_view)
                    .filter(|_| self.can_show_values() && !self.json.shows_json())
                    .map(|switcher| div().ml_2().child(switcher)),
            )
            .children(
                self.json_switcher(cx)
                    .map(|switcher| div().ml_2().child(switcher)),
            )
            .children(
                self.map_switcher(cx)
                    .map(|switcher| div().ml_2().child(switcher)),
            )
    }

    /// Grid | Map | Split, while the rows shown have shapes and no chart stands in for them.
    fn map_switcher(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.maps
            .switcher(cx.entity().downgrade(), Self::set_map_layout)
            .filter(|_| {
                self.can_show_values() && !self.charts.shows_chart() && !self.json.shows_json()
            })
    }

    /// Table | JSON, while rows show and no chart stands in for them.
    fn json_switcher(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.can_show_values() && !self.charts.shows_chart()).then(|| {
            self.json
                .switcher(cx.entity().downgrade(), Self::set_data_view)
        })
    }

    /// Writes the rows as JSON while it shows; typing not applied yet stays unless `replace`.
    pub(in crate::views::workspace) fn follow_json(
        &mut self,
        window: Option<&mut Window>,
        replace: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.json.shows_json() || (!replace && !self.json.is_due()) {
            return;
        }
        if let Some(json) = self
            .editing
            .as_ref()
            .and_then(editing::Editing::rows_as_json)
        {
            self.json.show(&json, true, replace, window, cx);
            self.json.watch(cx);
        } else if let Some(result) = &self.last_result {
            let json = kagi_core::rows_json(result);
            self.json.show(&json, false, replace, window, cx);
        }
    }

    #[cfg(test)]
    pub fn json(&self) -> &JsonPane {
        &self.json
    }

    /// Shows the rows as JSON, or the grid again.
    pub fn set_data_view(&mut self, view: DataView, window: &mut Window, cx: &mut Context<Self>) {
        self.json.set_view(view);
        self.follow_json(Some(window), false, cx);
        cx.notify();
    }

    /// The map pane.
    pub fn maps(&self) -> &MapPane {
        &self.maps
    }

    /// Shows the rows as `layout`: the grid, the map or both.
    pub fn set_map_layout(&mut self, layout: Layout, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(grid), Some(shown)) = (self.results.clone(), self.last_result.clone()) {
            // Filters are a table tab's: no area tool here.
            self.maps
                .set_layout(layout, (&grid, &shown), None, window, cx);
        }
    }

    #[cfg(test)]
    pub fn charts(&self) -> &ChartPane {
        &self.charts
    }

    /// Shows the rows as a chart, or the grid again.
    pub fn set_chart_view(&mut self, view: ChartView, _: &mut Window, cx: &mut Context<Self>) {
        self.follow_chart(cx);
        self.charts.set_view(view);
        cx.notify();
    }

    /// Hands the chart the rows as the grid shows them: its sort, its find.
    pub(in crate::views::workspace) fn follow_chart(&mut self, cx: &App) {
        let Some(grid) = &self.results else {
            return;
        };
        let shown = grid.read(cx).shown_rows().map(<[usize]>::to_vec);
        self.charts.set_order(shown);
    }

    /// Draws the chart as `kind`.
    pub fn set_chart_kind(&mut self, kind: ChartKind, _: &mut Window, cx: &mut Context<Self>) {
        self.charts.set_kind(kind);
        cx.notify();
    }
}

fn tool(
    id: &'static str,
    label: &'static str,
    icon: IconName,
    tip: &'static str,
    keys: impl Into<SharedString>,
) -> Button {
    Button::new(id)
        .label(label)
        .icon(icon)
        .outline()
        .xsmall()
        .tooltip_keys(tip, keys)
}

/// Says in a toast why an action did nothing.
fn refuse(title: &'static str, why: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_toast(cx, Toast::new(title).description(why));
}

fn failure_alert(title: &'static str, message: impl Into<SharedString>) -> AnyElement {
    div()
        .p_3()
        .child(
            Alert::new()
                .destructive()
                .icon(IconName::CircleX)
                .title(title)
                .description(message),
        )
        .into_any_element()
}

/// Where a run that gave no answer stands: stopped, or failed.
fn ended(error: Error) -> RunState {
    match error {
        // Asked for, so said plainly rather than as a failure.
        Error::Cancelled => RunState::Done("Cancelled".into()),
        error => RunState::Failed(error.to_string().into()),
    }
}

impl EventEmitter<QueryTabEvent> for QueryTab {}

impl Render for QueryTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // JSON due when no window was at hand to make its editor in is written as the tab draws.
        if self.json.is_due() {
            self.follow_json(Some(window), false, cx);
        }
        div()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::close_panels))
            .on_action(cx.listener(|this, _: &StopQuery, window, cx| this.stop(window, cx)))
            .on_action(cx.listener(|this, _: &ExplainQuery, window, cx| this.explain(window, cx)))
            .on_action(cx.listener(|this, _: &RunScript, window, cx| this.run_script(window, cx)))
            .on_action(cx.listener(|this, _: &FormatSql, window, cx| this.format(window, cx)))
            .on_action(cx.listener(|this, _: &SaveQuery, window, cx| this.save_query(window, cx)))
            .on_action(
                cx.listener(|this, _: &SaveSnippet, window, cx| this.save_snippet(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ExportRows, window, cx| this.export(window, cx)))
            .on_action(cx.listener(|this, _: &GoToColumn, window, cx| {
                if let Some(grid) = &this.results {
                    crate::views::workspace::panes::results::go_to_column(grid, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FitColumns, window, cx| {
                this.fit_columns(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyAsImage, window, cx| {
                this.copy_as_image(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PrintMap, window, cx| this.print_map(window, cx)))
            // Rows' pending changes are saved first, as a table tab's are.
            .on_action(cx.listener(|this, _: &SaveFile, window, cx| {
                if this.has_pending_changes() {
                    this.apply(window, cx);
                } else {
                    this.save(false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SaveFileAs, window, cx| this.save(true, window, cx)))
            .on_action(cx.listener(|this, _: &ui::edit::Undo, _, cx| this.undo(cx)))
            .on_action(cx.listener(|this, _: &ui::edit::Redo, _, cx| this.redo(cx)))
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().flex_1().min_h_0().child(
                    ResizablePanelGroup::vertical("editor-results")
                        .child(
                            ResizablePanel::new()
                                .default_size(self.editor_share)
                                .min_size(15.)
                                .child(self.render_editor(cx)),
                        )
                        .child(
                            ResizablePanel::new()
                                .min_size(15.)
                                .child(self.render_results(cx)),
                        ),
                ),
            )
            .child(self.render_bottom_bar(cx))
    }
}

/// Autocomplete for the statement around `position`, from the schema and its foreign keys.
pub fn completions(
    catalog: &Catalog,
    joins: &JoinGraph,
    grammar: QueryGrammar,
    editor: &Editor,
    position: Position,
) -> Offered {
    let text = editor.text();
    let cursor = editor.position_to_offset(position);
    let offered = complete(catalog, joins, grammar, text, cursor);
    let items = offered
        .items
        .into_iter()
        .map(|completion| {
            let mut item = CompletionItem::new(completion.label).kind(match completion.kind {
                CompletionKind::Keyword => EditorCompletionKind::Keyword,
                CompletionKind::Namespace => EditorCompletionKind::Module,
                CompletionKind::Table | CompletionKind::View => EditorCompletionKind::Table,
                CompletionKind::Column => EditorCompletionKind::Field,
                CompletionKind::Function => EditorCompletionKind::Function,
                CompletionKind::Join => EditorCompletionKind::Reference,
            });
            if let Some(detail) = completion.detail {
                item = item.detail(detail);
            }
            if let Some(insert) = completion.insert_text {
                item = item.insert_text(insert);
            }
            item
        })
        .collect();
    Offered {
        items,
        from: offered.from.map(|at| editor.offset_to_position(at)),
    }
}

/// Completions for the editor, and where the text they replace starts.
pub struct Offered {
    /// What is offered.
    pub items: Vec<CompletionItem>,
    /// Where the replaced text starts; `None`: the word at the cursor.
    pub from: Option<Position>,
}

impl Offered {
    /// Shows these in `editor`'s completion menu.
    pub fn show(self, editor: &mut Editor, cx: &mut Context<Editor>) {
        match self.from {
            Some(from) => editor.show_completions_from(self.items, from, cx),
            None => editor.show_completions(self.items, cx),
        }
    }
}
