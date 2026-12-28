//! The workspace of one open session in the workspace window: its tabs and the one in front.

mod assistant;
#[cfg(test)]
mod assistant_tests;
pub mod ddl;
#[cfg(test)]
mod document_tests;
mod editing;
pub mod io;
mod join_keys;
mod keep;
mod palette;
pub mod panes;
pub mod schema;
mod split;
#[cfg(test)]
mod split_tests;
#[cfg(test)]
mod storage_tests;
pub mod tabs;
#[cfg(test)]
pub(crate) mod tests;
mod trail;
mod transaction;

use crate::state::keymap::{self, Shortcut};
use crate::views::bottom_bar::bottom_bar;
use futures::StreamExt as _;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, Render, SharedString, Subscription,
    Task, Window, actions, div, prelude::*,
};
use kagi_core::{
    Catalog, ConnectionProfile, DbObject, Dialect, History, HistoryItem, OpenTabs, Pane, RowLink,
    SavedChats, TabSplit, TabTrail, TableKind,
};
use ui::prelude::*;

pub use self::keep::Kept;
use self::{
    editing::TableSource,
    panes::{assistant_pane, find_bar, map_pane, values},
    schema::Node,
    tabs::{query_tab, table_tab},
};
use crate::state::session::LiveSession;
use crate::views::workspace::tabs::{
    activity_tab::ActivityTab,
    compare_tab::{CompareSide, CompareTab, Peers},
    diagram_tab::{DiagramTab, DiagramTabEvent},
    history_tab::{HistoryTab, HistoryTabEvent},
    query_tab::{QueryTab, QueryTabEvent},
    tab::TabView,
    table_tab::{TableTab, TableTabEvent},
};

#[cfg(feature = "snapshot")]
pub use crate::views::workspace::panes::map_ground::LAND_CREDIT;
#[cfg(feature = "snapshot")]
pub use crate::views::workspace::tabs::history_tab::unix_now;

pub use crate::views::workspace::tabs::query_tab::{
    follow_settings as follow_editor_settings, text_editor,
};
/// The tabs' commands, for the app menu.
pub use crate::views::workspace::tabs::{
    query_tab::{
        ExplainQuery, FindInResults, FormatSql, RunScript, SaveFile, SaveFileAs, SaveQuery,
        StopQuery,
    },
    table_tab::{
        ApplyChanges, ExportRows, FindInPage, FitColumns, GoToColumn, Reload, ToggleFilter,
    },
};

actions!(
    workspace,
    [
        NewQueryTab,
        OpenHistory,
        OpenFile,
        OpenDiagram,
        ToggleValues,
        ToggleRow,
        Commit,
        Rollback,
        GoBack,
        GoForward,
        ToggleSplit,
        FocusOtherPane,
        ToggleAssistant
    ]
);

const KEY_CONTEXT: &str = "Workspace";
const HISTORY_TAB: &str = "history";
const DIAGRAM_TAB: &str = "diagram";
const COMPARE_TAB: &str = "compare";
const ACTIVITY_TAB: &str = "activity";
/// Starts a table tab's id; the rest is the table's tree item id.
const TABLE_TAB_PREFIX: &str = "table-";

/// Registers the workspace's keybindings.
pub fn init(cx: &mut App) {
    keymap::bind_defaults(shortcuts(), cx);
    table_tab::init(cx);
    find_bar::init(cx);
    values::init(cx);
}

/// The shortcuts of a session's tabs (see [`crate::state::keymap`]).
pub fn shortcuts() -> Vec<Shortcut> {
    let ctx = Some(KEY_CONTEXT);
    let mut shortcuts = vec![
        Shortcut::new(
            "new-query",
            "New query tab",
            "Tabs",
            "secondary-t",
            ctx,
            || Box::new(NewQueryTab),
        ),
        Shortcut::new(
            "history",
            "Query history",
            "Tabs",
            "secondary-y",
            ctx,
            || Box::new(OpenHistory),
        )
        // Ctrl+Y is Redo there.
        .elsewhere("ctrl-shift-h"),
        Shortcut::new(
            "open-file",
            "Open a .sql file",
            "Tabs",
            "secondary-o",
            ctx,
            || Box::new(OpenFile),
        ),
        Shortcut::new(
            "diagram",
            "Diagram of the schema",
            "Tabs",
            "secondary-shift-d",
            ctx,
            || Box::new(OpenDiagram),
        ),
        Shortcut::new(
            "toggle-values",
            "Show the cell's value beside the rows",
            "Tables",
            "secondary-alt-v",
            ctx,
            || Box::new(ToggleValues),
        ),
        Shortcut::new(
            "toggle-row",
            "Show the selected row down the side",
            "Tables",
            "secondary-alt-r",
            ctx,
            || Box::new(ToggleRow),
        ),
        Shortcut::new(
            "commit",
            "Commit the open transaction",
            "Transactions",
            "secondary-alt-y",
            ctx,
            || Box::new(Commit),
        ),
        Shortcut::new(
            "rollback",
            "Roll the open transaction back",
            "Transactions",
            "secondary-alt-z",
            ctx,
            || Box::new(Rollback),
        ),
        Shortcut::new(
            "go-back",
            "Back to the tab before",
            "Tabs",
            "secondary-[",
            ctx,
            || Box::new(GoBack),
        )
        .elsewhere("alt-left"),
        Shortcut::new(
            "go-forward",
            "Forward to the tab left by Back",
            "Tabs",
            "secondary-]",
            ctx,
            || Box::new(GoForward),
        )
        .elsewhere("alt-right"),
        Shortcut::new(
            "assistant",
            "Show or hide the AI assistant",
            "Queries",
            "secondary-shift-a",
            ctx,
            || Box::new(ToggleAssistant),
        ),
    ];
    shortcuts.extend(assistant_pane::shortcuts());
    shortcuts.extend(split::shortcuts());
    shortcuts.extend(table_tab::shortcuts());
    shortcuts.extend(query_tab::shortcuts());
    shortcuts
}

struct Document {
    id: SharedString,
    tab: TabView,
    _subscriptions: Vec<Subscription>,
}

/// The workspace view of one connection.
pub struct Workspace {
    profile: ConnectionProfile,
    session: LiveSession,
    catalog: Entity<Catalog>,
    join_keys: Entity<join_keys::JoinKeys>,
    history: Entity<History>,
    kept_tabs: OpenTabs,
    /// Saves the tabs once typing pauses; replacing it restarts the wait.
    save_tabs_task: Option<Task<()>>,
    /// Whether the last save of the tabs failed (said once, not per key).
    tabs_save_failed: bool,
    tabs: TabList,
    trail: TabTrail,
    split: Option<TabSplit>,
    /// The panes' sizes as last dragged, so a new split keeps them.
    split_sizes: Vec<f32>,
    pane_focus: [FocusHandle; 2],
    _pane_watch: [Subscription; 2],
    documents: Vec<Document>,
    /// The running schema read; replacing it drops (and so ignores) the old one.
    schema_task: Option<Task<()>>,
    schema_error: Option<SharedString>,
    focus_handle: FocusHandle,
    _subscriptions: [Subscription; 1],
    /// Says when the connection was opened again after it dropped.
    _reopens: Task<()>,
    peers: Option<Peers>,
    assistant: Option<assistant::Assistant>,
    /// The chat kept from before, until the assistant is opened and goes on with it.
    kept_chat: SavedChats,
}

/// A tab was opened or brought forward by a command, which a page over the session would hide.
#[derive(Debug, Clone, Copy)]
pub struct TabShown;

impl gpui::EventEmitter<TabShown> for Workspace {}

impl Workspace {
    /// A workspace over an open `session` whose schema is `catalog`, with what the connection `kept`.
    pub fn new(
        profile: ConnectionProfile,
        session: LiveSession,
        catalog: &Catalog,
        kept: Kept,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = [
            // Text typed just before quitting is still kept.
            cx.on_app_quit(|this, cx| {
                this.flush_tabs(cx);
                async {}
            }),
        ];
        /*
         * Off, a connection's first session of a run starts with fresh tabs;
         * what was kept is written over as soon as they change.
         */
        let saved = if kept.reopened
            || crate::state::app_settings::current(cx)
                .startup
                .open_last_session
        {
            kept.tabs.saved().clone()
        } else {
            kagi_core::SavedTabs::default()
        };
        let reopens = Self::follow_reopens(&session, window, cx);
        let pane_focus = [cx.focus_handle(), cx.focus_handle()];
        let pane_watch = [Pane::Left, Pane::Right].map(|pane| {
            let handle = &pane_focus[split::pane_index(pane)];
            cx.on_focus_in(handle, window, move |this, window, cx| {
                this.pane_focused(pane, window, cx);
            })
        });
        let catalog = cx.new(|_| catalog.clone());
        let join_keys = cx.new(|cx| join_keys::JoinKeys::new(&catalog, cx));
        let mut workspace = Self {
            profile,
            session,
            catalog,
            join_keys,
            history: cx.new(|_| kept.history),
            kept_tabs: kept.tabs,
            save_tabs_task: None,
            tabs_save_failed: false,
            tabs: TabList::new(),
            trail: TabTrail::default(),
            split: None,
            split_sizes: Vec::new(),
            pane_focus,
            _pane_watch: pane_watch,
            documents: Vec::new(),
            schema_task: None,
            schema_error: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
            _reopens: reopens,
            peers: None,
            assistant: None,
            kept_chat: kept.chat,
        };
        workspace.restore_tabs(saved, window, cx);
        workspace
    }

    /// Says each time `session` was opened again after its connection dropped.
    fn follow_reopens(
        session: &LiveSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let mut reopens = session.watch_reopens();
        cx.spawn_in(window, async move |this, cx| {
            while reopens.next().await.is_some() {
                let shown = this.update_in(cx, |this, window, cx| {
                    window.push_toast(
                        cx,
                        Toast::new(format!(
                            "Reconnected to \u{201c}{}\u{201d}",
                            this.profile.name
                        ))
                        .description(
                            "The connection had dropped. A transaction left open \
                                 before it (BEGIN without COMMIT) was rolled back.",
                        )
                        .variant(ToastVariant::Warning),
                    );
                });
                if shown.is_err() {
                    break;
                }
            }
        })
    }

    fn toggle_values(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_tab().cloned() {
            Some(TabView::Query(tab)) if tab.read(cx).can_show_values() => {
                tab.update(cx, QueryTab::toggle_values);
            }
            Some(TabView::Table(tab)) if tab.read(cx).can_show_values() => {
                tab.update(cx, TableTab::toggle_values);
            }
            _ => {
                window.push_toast(
                    cx,
                    Toast::new("No rows here").description("Open a table or run a query first."),
                );
            }
        }
    }

    fn toggle_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_tab().cloned() {
            Some(TabView::Query(tab)) if tab.read(cx).can_show_values() => {
                tab.update(cx, |tab, cx| tab.toggle_rows(window, cx));
            }
            Some(TabView::Table(tab)) if tab.read(cx).can_show_values() => {
                tab.update(cx, |tab, cx| tab.toggle_rows(window, cx));
            }
            _ => {
                window.push_toast(
                    cx,
                    Toast::new("No rows here").description("Open a table or run a query first."),
                );
            }
        }
    }

    /// The focus handle everything in the workspace is inside.
    pub fn root_focus(&self) -> &FocusHandle {
        &self.focus_handle
    }

    fn active_tab(&self) -> Option<&TabView> {
        self.tab_view(self.tabs.active()?)
    }

    fn tab_view(&self, id: &str) -> Option<&TabView> {
        self.documents
            .iter()
            .find(|doc| doc.id.as_ref() == id)
            .map(|doc| &doc.tab)
    }

    /// Whether its engine takes statements, and so query tabs.
    pub fn takes_queries(&self) -> bool {
        self.profile.engine.has_queries()
    }

    /// Opens an empty "Query N" tab in front; nothing for an engine that takes no statements.
    pub fn new_query_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes_queries() {
            return;
        }
        self.open_query_tab(window, cx);
    }

    fn query_tab_with(
        &mut self,
        sql: &str,
        run: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.open_query_tab(window, cx);
        tab.update(cx, |tab, cx| {
            tab.set_sql(sql, cx);
            if run {
                tab.run(sql.to_owned(), window, cx);
            }
        });
    }

    /// What it ran, the oldest first, for the home page.
    pub fn runs<'a>(&self, cx: &'a App) -> &'a [HistoryItem] {
        self.history.read(cx).items()
    }

    /// Shows `sql` in the tab that holds it, else the empty one in front, else a new one, not run.
    pub fn open_query(&mut self, sql: &str, window: &mut Window, cx: &mut Context<Self>) {
        let holding = self.documents.iter().find_map(|doc| match &doc.tab {
            TabView::Query(tab) if tab.read(cx).text(cx) == sql => Some(doc.id.clone()),
            _ => None,
        });
        if let Some(id) = holding {
            self.show_tab(&id, window, cx);
            return;
        }
        match self.active_tab() {
            Some(TabView::Query(tab))
                if tab.read(cx).file().is_none() && tab.read(cx).text(cx).is_empty() =>
            {
                tab.clone().update(cx, |tab, cx| tab.set_sql(sql, cx));
            }
            _ => self.query_tab_with(sql, false, window, cx),
        }
    }

    /// Opens the History tab, or brings it to the front.
    pub fn open_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_tab(HISTORY_TAB, window, cx) {
            return;
        }
        let tab = cx.new(|cx| HistoryTab::new(self.history.clone(), window, cx));
        let subscriptions = vec![cx.subscribe_in(
            &tab,
            window,
            |this, _, event: &HistoryTabEvent, window, cx| match event {
                HistoryTabEvent::Open { sql, run } => this.query_tab_with(sql, *run, window, cx),
            },
        )];
        let item = TabBarItem::new(HISTORY_TAB, "History").icon(IconName::Clock);
        self.open_tab(item, TabView::History(tab), subscriptions, window, cx);
    }

    /// Opens the Diagram tab, or brings it to the front.
    pub fn open_diagram(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_tab(DIAGRAM_TAB, window, cx) {
            return;
        }
        let namespace = self.diagram_namespace(cx);
        let tab = cx.new(|cx| {
            DiagramTab::new(
                self.session.clone(),
                self.catalog.clone(),
                namespace,
                window,
                cx,
            )
        });
        let subscriptions = vec![cx.subscribe_in(
            &tab,
            window,
            |this, _, event: &DiagramTabEvent, window, cx| match event {
                DiagramTabEvent::OpenTable { namespace, table } => {
                    this.open_item(&schema::table_id(namespace, table), window, cx);
                }
            },
        )];
        let item = TabBarItem::new(DIAGRAM_TAB, "Diagram").icon(IconName::Network);
        self.open_tab(item, TabView::Diagram(tab), subscriptions, window, cx);
    }

    /// Lists the open sessions the Compare tab may compare with.
    pub fn set_peers(&mut self, peers: Peers) {
        self.peers = Some(peers);
    }

    /// This session as the Compare tab names it.
    pub fn compare_side(&self) -> CompareSide {
        let label = match &self.profile.database {
            Some(database) => format!("{} / {database}", self.profile.name),
            None => self.profile.name.clone(),
        };
        CompareSide {
            key: format!(
                "{}@{}",
                self.profile.id.0,
                self.profile.database.as_deref().unwrap_or_default()
            )
            .into(),
            label: label.into(),
            session: self.session.clone(),
            catalog: self.catalog.clone(),
            dialect: Dialect::of(self.profile.engine),
        }
    }

    /// Opens the Compare tab, or brings it to the front.
    pub fn open_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_tab(COMPARE_TAB, window, cx) {
            return;
        }
        let Some(peers) = self.peers.clone() else {
            window.push_toast(
                cx,
                Toast::new("Compare needs the workspace window's connections"),
            );
            return;
        };
        let source = self.compare_side();
        let namespace = self.diagram_namespace(cx);
        let tab = cx.new(|cx| CompareTab::new(source, namespace, peers, cx));
        let item = TabBarItem::new(COMPARE_TAB, "Compare").icon(IconName::GitMerge);
        self.open_tab(item, TabView::Compare(tab), Vec::new(), window, cx);
    }

    /// Opens the server's sessions in the Activity tab, or brings it to the front.
    pub fn open_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.profile.engine.lists_activity() {
            window.push_toast(
                cx,
                Toast::new("No server activity here")
                    .description("A database file has no other sessions."),
            );
            return;
        }
        if self.show_tab(ACTIVITY_TAB, window, cx) {
            return;
        }
        let engine = self.profile.engine;
        let tab = cx.new(|cx| ActivityTab::new(&self.session, engine, window, cx));
        let item = TabBarItem::new(ACTIVITY_TAB, "Activity").icon(IconName::Zap);
        self.open_tab(item, TabView::Activity(tab), Vec::new(), window, cx);
    }

    /// The front table's schema, else the default one.
    fn diagram_namespace(&self, cx: &App) -> String {
        if let Some(TabView::Table(tab)) = self.active_tab() {
            return tab.read(cx).table_name().0.to_owned();
        }
        default_namespace(self.catalog.read(cx))
    }

    fn open_query_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<QueryTab> {
        let n = lowest_free(
            self.documents
                .iter()
                .filter_map(|doc| doc.id.strip_prefix("query-")?.parse().ok()),
        );
        let id = format!("query-{n}");
        let item = TabBarItem::new(id.clone(), keep::untitled_label(&id)).icon(IconName::Code);
        let tab = cx.new(|cx| {
            QueryTab::new(
                self.session.clone(),
                self.catalog.clone(),
                self.join_keys.clone(),
                self.history.clone(),
                self.profile.engine,
                window,
                cx,
            )
        });
        let subscriptions = vec![
            // The status bar shows the front tab's state.
            cx.observe(&tab, |_, _, cx| cx.notify()),
            cx.subscribe_in(&tab, window, {
                let id = SharedString::from(id);
                move |this, tab, event: &QueryTabEvent, window, cx| match event {
                    QueryTabEvent::SchemaMayHaveChanged => this.refresh_schema(cx),
                    QueryTabEvent::Changed => this.query_tab_changed(&id, tab, window, cx),
                }
            }),
        ];
        self.open_tab(item, TabView::Query(tab.clone()), subscriptions, window, cx);
        tab
    }

    fn open_tab(
        &mut self,
        item: TabBarItem,
        tab: TabView,
        subscriptions: Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.documents.push(Document {
            id: item.id().clone(),
            tab,
            _subscriptions: subscriptions,
        });
        self.tabs.open(item);
        self.note_front_tab();
        self.focus_active(window, cx);
        self.save_tabs(window, cx);
        cx.emit(TabShown);
        cx.notify();
    }

    /// Opens the Compare tab and gives it back, for the snapshots.
    #[cfg(feature = "snapshot")]
    pub fn preview_compare(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<CompareTab>> {
        self.open_compare(window, cx);
        match self.active_tab() {
            Some(TabView::Compare(tab)) => Some(tab.clone()),
            _ => None,
        }
    }

    /// The import dialog over the file at `path`, for the table tab in front.
    #[cfg(feature = "snapshot")]
    pub fn preview_import(
        &self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), String> {
        match self.active_tab().cloned() {
            Some(TabView::Table(tab)) => {
                tab.update(cx, |tab, cx| tab.preview_import(path, window, cx))
            }
            _ => Err("no table tab in front".into()),
        }
    }

    /// The map the table tab in front shows, for the snapshots.
    #[cfg(feature = "snapshot")]
    pub fn front_map(&self, cx: &App) -> Option<Entity<ui::ShapeMap>> {
        self.front_maps(cx)?.map().cloned()
    }

    fn front_maps<'a>(&'a self, cx: &'a App) -> Option<&'a map_pane::MapPane> {
        match self.active_tab()? {
            TabView::Table(tab) => Some(tab.read(cx).maps()),
            TabView::Query(tab) => Some(tab.read(cx).maps()),
            _ => None,
        }
    }

    /// Opens `namespace.table` as double-clicking it in the tree does.
    #[cfg(feature = "snapshot")]
    pub fn open_table(
        &mut self,
        namespace: &str,
        table: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_item(&schema::table_id(namespace, table), window, cx);
    }

    /// Opens bucket `namespace` as its files: its one table, the objects.
    fn open_bucket(&mut self, namespace: &str, window: &mut Window, cx: &mut Context<Self>) {
        let table = self
            .catalog
            .read(cx)
            .namespaces
            .iter()
            .find(|ns| ns.name == namespace)
            .and_then(|ns| ns.tables.first())
            .map(|table| table.name.clone());
        if let Some(table) = table {
            self.open_item(&schema::table_id(namespace, &table), window, cx);
        }
    }

    /// Whether sidebar item `id` (without its scope) opens in a tab when double-clicked.
    pub fn opens_item(&self, id: &str) -> bool {
        match Node::from_id(id) {
            Some(Node::Table { .. } | Node::Object(_)) => true,
            Some(Node::Namespace(_)) => self.profile.engine.lists_files(),
            _ => false,
        }
    }

    /// Opens a schema tree item (its id without the scope) in its tab, or brings that tab forward.
    pub fn open_item(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (namespace, table) = match Node::from_id(id) {
            Some(Node::Table { namespace, table }) => (namespace, table),
            Some(Node::Object(object)) => return self.open_object(object, window, cx),
            Some(Node::Namespace(namespace)) if self.profile.engine.lists_files() => {
                return self.open_bucket(&namespace, window, cx);
            }
            _ => return,
        };
        let tab_id: SharedString = format!("{TABLE_TAB_PREFIX}{id}").into();
        if self.show_tab(&tab_id, window, cx) {
            return;
        }
        let Some(def) = self.catalog.read(cx).table(&namespace, &table).cloned() else {
            return;
        };
        // A store's files (a bucket's objects): the store's own icon.
        let lists_files = self
            .session
            .files()
            .is_some_and(|files| files.store(&namespace, &table).is_some());
        let icon = if lists_files {
            IconName::Package
        } else {
            schema::kind_look(def.kind).icon
        };
        let namespace_label = namespace.clone();
        let source = TableSource {
            namespace,
            table: def,
        };
        let tab = cx.new(|cx| {
            TableTab::new(
                self.session.clone(),
                self.catalog.clone(),
                self.join_keys.clone(),
                source,
                self.profile.engine,
                window,
                cx,
            )
        });
        let titled = tab_id.clone();
        let subscriptions = vec![
            cx.observe(&tab, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &tab,
                window,
                move |this, _, event: &TableTabEvent, window, cx| match event {
                    TableTabEvent::OpenLink(link) => this.open_link(link, window, cx),
                    TableTabEvent::SchemaChanged => this.refresh_schema(cx),
                    TableTabEvent::Query {
                        text,
                        statement,
                        explain,
                    } => this.query_table(&titled, text, statement, *explain, window, cx),
                    TableTabEvent::Titled(title) => {
                        this.tabs.set_label(titled.as_ref(), title.clone());
                        cx.notify();
                    }
                },
            ),
        ];
        // Files are named by their place until it is shown.
        let label = if self.profile.engine.lists_files() {
            namespace_label
        } else {
            table.clone()
        };
        let item = TabBarItem::new(tab_id, label).icon(icon);
        self.open_tab(item, TabView::Table(tab), subscriptions, window, cx);
    }

    /**
     * Opens the SQL written over table tab `id`'s rows in a query tab: with the plan of
     * `statement` beside the table, or running it in the table's place. The table tab stays while
     * it doesn't run (refused, or not agreed to), and when it is pinned.
     */
    fn query_table(
        &mut self,
        id: &SharedString,
        text: &str,
        statement: &str,
        explain: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.open_query_tab(window, cx);
        let (this, id) = (cx.weak_entity(), id.clone());
        tab.update(cx, |tab, cx| {
            tab.set_sql(text, cx);
            if explain {
                return tab.explain_statement(statement, window, cx);
            }
            tab.favour_rows();
            let started = move |window: &mut Window, cx: &mut Context<QueryTab>| {
                // Later, as the workspace may be what started it.
                window.defer(cx, move |window, cx| {
                    this.update(cx, |this, cx| this.close_queried_table(id, window, cx))
                        .ok();
                });
            };
            tab.run_then(statement.to_owned(), started, window, cx);
        });
    }

    /// Closes table tab `id`, whose query took its place, unless it is pinned or was edited since.
    fn close_queried_table(
        &mut self,
        id: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kept = self.tabs.get(&id).is_none_or(TabBarItem::is_pinned)
            || self
                .tab_view(&id)
                .is_some_and(|tab| tab.has_pending_changes(cx));
        if !kept {
            self.apply_tab_event(&TabBarEvent::Close(vec![id]), window, cx);
        }
    }

    /// Reads `object`'s definition and opens it in a new query tab, not run.
    pub fn open_object(&mut self, object: DbObject, window: &mut Window, cx: &mut Context<Self>) {
        let task = self.session.definition(object.clone(), cx);
        let from = self.tabs.active().cloned();
        cx.spawn_in(window, async move |this, cx| {
            let definition = task.await;
            this.update_in(cx, |this, window, cx| match definition {
                Ok(sql) => {
                    this.back_to_pane(from.as_ref());
                    let tab = this.open_query_tab(window, cx);
                    tab.update(cx, |tab, cx| {
                        tab.set_sql(&sql, cx);
                        tab.set_definition(object, cx);
                    });
                }
                Err(error) => {
                    window.push_toast(
                        cx,
                        Toast::new("Could not read the definition")
                            .description(error.to_string())
                            .variant(ToastVariant::Destructive),
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    /// Opens a followed foreign key's table showing only the row it references.
    pub(crate) fn open_link(
        &mut self,
        link: &RowLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = schema::table_id(&link.namespace, &link.table);
        self.open_item(&id, window, cx);
        let tab_id = format!("{TABLE_TAB_PREFIX}{id}");
        let opened = self.documents.iter().find_map(|doc| match &doc.tab {
            TabView::Table(tab) if doc.id.as_ref() == tab_id => Some(tab.clone()),
            _ => None,
        });
        match opened {
            Some(tab) => tab.update(cx, |tab, cx| {
                tab.show_matching(link.filters.clone(), window, cx);
            }),
            None => {
                window.push_toast(
                    cx,
                    Toast::new(format!(
                        "\u{201c}{}.{}\u{201d} isn't in the schema",
                        link.namespace, link.table
                    ))
                    .description("Read the schema again if it was just created.")
                    .variant(ToastVariant::Warning),
                );
            }
        }
    }

    pub fn on_tab_event(
        &mut self,
        event: &TabBarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TabBarEvent::Beside(id) => return self.show_beside(id, window, cx),
            TabBarEvent::DropBeside { id, side } => {
                let pane = match side {
                    TabSide::Left => Pane::Left,
                    TabSide::Right => Pane::Right,
                };
                return self.drop_beside(id, pane, window, cx);
            }
            _ => {}
        }
        if let TabBarEvent::Close(ids) = event {
            let unsaved = self.unsaved_among(ids, cx);
            if !unsaved.is_empty() && crate::state::app_settings::confirm(cx).close_unsaved {
                let (this, event) = (cx.weak_entity(), event.clone());
                let close = move |window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| this.apply_tab_event(&event, window, cx))
                        .ok();
                };
                Self::confirm_close_unsaved(&unsaved, close, window, cx);
                return;
            }
        }
        self.apply_tab_event(event, window, cx);
    }

    fn apply_tab_event(
        &mut self,
        event: &TabBarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        /*
         * Focus follows the switch only when it was in a tab's content
         * (Cmd+W or Cmd+2 from the editor). On the tab strip it stays put, so
         * arrow keys and Delete keep moving through the tabs.
         */
        let focus_in_content = self
            .active_tab()
            .is_some_and(|tab| tab.has_focus(window, cx));
        self.tabs.apply(event);
        let open: Vec<SharedString> = self.tabs.items().iter().map(|i| i.id().clone()).collect();
        self.documents.retain(|doc| open.contains(&doc.id));
        self.trail.retain(|id| self.tabs.get(id).is_some());
        self.note_front_tab();
        if self.documents.is_empty() {
            /*
             * The closed tab held focus; the workspace takes it so Cmd+T
             * still reaches it.
             */
            window.focus(&self.focus_handle, cx);
        } else if focus_in_content {
            self.focus_active(window, cx);
        }
        self.save_tabs(window, cx);
        cx.notify();
    }

    fn focus_active(&self, window: &mut Window, cx: &mut App) {
        if let Some(tab) = self.active_tab() {
            tab.focus(window, cx);
        }
    }

    /// Focuses the tab in front, or the workspace when no tab is open.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        if self.active_tab().is_some() {
            self.focus_active(window, cx);
        } else {
            window.focus(&self.focus_handle, cx);
        }
    }

    /// The open session, shared with every tab.
    pub fn session(&self) -> &LiveSession {
        &self.session
    }

    /// The saved connection this workspace is connected with.
    pub fn profile(&self) -> &ConnectionProfile {
        &self.profile
    }

    /// Whether closing the connection would lose unapplied edits or an open transaction.
    pub fn has_pending_changes(&self, cx: &App) -> bool {
        self.session.transaction_open()
            || self
                .documents
                .iter()
                .any(|doc| doc.tab.has_pending_changes(cx))
    }

    /// Reads the schema again; the sidebar, watching the catalog, follows.
    pub fn refresh_schema(&mut self, cx: &mut Context<Self>) {
        let task = self.session.catalog(cx);
        self.schema_task = Some(cx.spawn(async move |this, cx| {
            let catalog = task.await;
            this.update(cx, |this, cx| this.take_catalog(catalog, cx))
                .ok();
        }));
    }

    /// Reloads the table tab in front; `false` when no table is in front.
    pub fn reload_front_table(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.front_table().cloned() else {
            return false;
        };
        tab.update(cx, |tab, cx| tab.reload(window, cx));
        true
    }

    /// Whether a table tab is in front.
    pub fn has_front_table(&self) -> bool {
        self.front_table().is_some()
    }

    /// Whether the table in front is reading a page.
    pub fn front_table_loading(&self, cx: &App) -> bool {
        self.front_table()
            .is_some_and(|tab| tab.read(cx).is_loading())
    }

    /// Refreshes everything: the schema read again, and the table in front reloaded.
    pub fn refresh_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_schema(cx);
        self.reload_front_table(window, cx);
    }

    fn take_catalog(&mut self, catalog: kagi_core::Result<Catalog>, cx: &mut Context<Self>) {
        self.schema_task = None;
        match catalog {
            Ok(catalog) => {
                self.schema_error = None;
                self.catalog.update(cx, |current, cx| {
                    *current = catalog;
                    cx.notify();
                });
            }
            Err(error) => self.schema_error = Some(error.to_string().into()),
        }
        cx.notify();
    }

    /// The schema tree id (without its scope) of the table in front.
    pub fn front_table_item(&self) -> Option<String> {
        let id = self.tabs.active()?.strip_prefix(TABLE_TAB_PREFIX)?;
        // A bucket's files are the bucket's item.
        match Node::from_id(id) {
            Some(Node::Table { namespace, .. }) if self.profile.engine.lists_files() => {
                Some(schema::namespace_id(&namespace))
            }
            _ => Some(id.to_owned()),
        }
    }

    /// The schema as last read.
    pub fn catalog(&self) -> &Entity<Catalog> {
        &self.catalog
    }

    /// Whether the schema is being read again.
    pub fn schema_loading(&self) -> bool {
        self.schema_task.is_some()
    }

    /// Why the last schema read failed, until one succeeds.
    pub fn schema_error(&self) -> Option<&SharedString> {
        self.schema_error.as_ref()
    }

    /// The open tabs, in this session's order, and the one in front.
    pub fn tab_list(&self) -> &TabList {
        &self.tabs
    }

    fn render_content(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(split) = self.render_split(cx) {
            return split;
        }
        match self.active_tab() {
            Some(tab) => tab.view().into_any_element(),
            None => self.render_no_tabs(cx).into_any_element(),
        }
    }

    /// Over an empty bottom bar so the sidebar footer's divider still runs the full width.
    fn render_no_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                EmptyState::new()
                    .icon(IconName::Code)
                    .title("No open tabs")
                    .description(if self.takes_queries() {
                        "Open a table from the sidebar, or start a query."
                    } else {
                        "Open a bucket's objects from the sidebar."
                    })
                    .when(self.takes_queries(), |empty| {
                        empty.action(
                            Button::new("empty-new-query")
                                .label("New query")
                                .icon(IconName::Plus)
                                .outline()
                                .xsmall()
                                .tooltip_keys(
                                    "New query tab",
                                    keymap::hint("new-query", cx).unwrap_or_default(),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.new_query_tab(window, cx);
                                })),
                        )
                    }),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(empty)
            .child(bottom_bar(cx))
    }
}

/// A toolbar's line saying why something failed.
pub fn error_line(error: SharedString, cx: &App) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .min_w_0()
        .text_xs()
        .text_color(cx.theme().colors.destructive)
        .child(Icon::new(IconName::CircleAlert).xsmall())
        .child(div().truncate().child(error))
}

/// "3 tables · 1 view" for the sidebar's footer; "9 buckets" for object storage.
pub fn relation_count(catalog: &Catalog, engine: kagi_core::Engine) -> String {
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    if engine.lists_files() {
        return count(catalog.namespaces.len(), "bucket", "buckets");
    }
    let (mut tables, mut views, mut collections) = (0, 0, 0);
    for table in catalog.namespaces.iter().flat_map(|ns| &ns.tables) {
        match table.kind {
            TableKind::Table => tables += 1,
            TableKind::View => views += 1,
            TableKind::Collection => collections += 1,
        }
    }
    let mut parts = Vec::new();
    if tables > 0 || collections == 0 {
        parts.push(count(tables, "table", "tables"));
    }
    let mut named = |n, kind| {
        let (one, many) = schema::kind_nouns(kind, engine);
        parts.push(count(n, one, many));
    };
    if collections > 0 {
        named(collections, TableKind::Collection);
    }
    if views > 0 {
        named(views, TableKind::View);
    }
    parts.join(" \u{b7} ")
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        div()
            .id("workspace")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &OpenFile, window, cx| {
                this.open_file(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenHistory, window, cx| {
                this.open_history(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenDiagram, window, cx| {
                this.open_diagram(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleValues, window, cx| {
                this.toggle_values(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleRow, window, cx| {
                this.toggle_rows(window, cx);
            }))
            .when(self.takes_queries(), |this| {
                this.on_action(cx.listener(|this, _: &NewQueryTab, window, cx| {
                    this.new_query_tab(window, cx);
                }))
                .on_action(cx.listener(
                    |this, _: &ToggleAssistant, window, cx| {
                        this.toggle_assistant(window, cx);
                    },
                ))
            })
            .when(self.can_split(), |this| {
                this.on_action(cx.listener(|this, _: &ToggleSplit, window, cx| {
                    this.toggle_split(window, cx);
                }))
            })
            .when(self.split.is_some(), |this| {
                this.on_action(cx.listener(|this, _: &FocusOtherPane, window, cx| {
                    this.focus_other_pane(window, cx);
                }))
            })
            .on_action(cx.listener(|this, _: &Commit, window, cx| this.commit(window, cx)))
            .on_action(cx.listener(|this, _: &Rollback, window, cx| this.rollback(window, cx)))
            // Without one to go to, the menu greys the item out.
            .when(self.can_go_back(cx), |this| {
                this.on_action(cx.listener(|this, _: &GoBack, window, cx| {
                    this.go_back(window, cx);
                }))
            })
            .when(self.can_go_forward(cx), |this| {
                this.on_action(cx.listener(|this, _: &GoForward, window, cx| {
                    this.go_forward(window, cx);
                }))
            })
            .size_full()
            .flex()
            .flex_col()
            .bg(c.background)
            .text_color(c.foreground)
            .font_family(cx.theme().font_family.clone())
            .child(self.beside_assistant(self.render_content(cx), cx))
    }
}

fn lowest_free(used: impl Iterator<Item = usize>) -> usize {
    let used: std::collections::BTreeSet<usize> = used.collect();
    // With k numbers taken, one of 1..=k+1 is free.
    (1..=used.len() + 1)
        .find(|n| !used.contains(n))
        .unwrap_or(1)
}

/// The schema shown first: the usual default, else the one with the most tables.
pub(super) fn default_namespace(catalog: &Catalog) -> String {
    let namespaces = &catalog.namespaces;
    namespaces
        .iter()
        .find(|ns| matches!(ns.name.as_str(), "public" | "main" | "dbo"))
        .or_else(|| namespaces.iter().max_by_key(|ns| ns.tables.len()))
        .map_or_default(|ns| ns.name.clone())
}
