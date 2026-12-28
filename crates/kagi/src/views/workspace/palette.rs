//! What the command palette offers for the connection in front. Ids carry a prefix naming what they run.

use crate::state::keymap;
use gpui::{App, Context, Entity, Window};
use kagi_core::DumpJob;
use ui::prelude::*;

use super::{ACTIVITY_TAB, DIAGRAM_TAB, HISTORY_TAB, QueryTab, TabView, Workspace, schema};

const TAB: &str = "tab:";
const TABLE: &str = "table:";
const NEW_QUERY: &str = "do:new-query";
const HISTORY: &str = "do:history";
const DIAGRAM: &str = "do:diagram";
const ACTIVITY: &str = "do:activity";
const COMPARE: &str = "do:compare";
const ASSISTANT: &str = "do:assistant";
const DUMP: &str = "do:dump";
const RESTORE: &str = "do:restore";
const REFRESH_SCHEMA: &str = "do:refresh-schema";
const COMMIT: &str = "do:commit";
const ROLLBACK: &str = "do:rollback";
const EXPLAIN: &str = "do:explain";
const SAVED: &str = "query:";
const SNIPPET: &str = "snippet:";
const SAVE_SNIPPET: &str = "do:save-snippet";
const COPY_IMAGE: &str = "do:copy-image";
const FIT_COLUMNS: &str = "do:fit-columns";
const FIND_IN_RESULTS: &str = "do:find-in-results";
const FIND_IN_PAGE: &str = "do:find-in-page";
const PRINT_MAP: &str = "do:print-map";
const SPLIT_VIEW: &str = "do:split-view";
const OTHER_PANE: &str = "do:other-pane";

fn with_keys(command: Command, shortcut: &str, cx: &App) -> Command {
    match keymap::hint(shortcut, cx) {
        Some(keys) => command.shortcut(keys),
        None => command,
    }
}

fn tab_icon(id: &str) -> IconName {
    if id == HISTORY_TAB {
        IconName::Clock
    } else if id == DIAGRAM_TAB {
        IconName::Network
    } else if id == ACTIVITY_TAB {
        IconName::Zap
    } else if id.starts_with("query-") {
        IconName::Code
    } else {
        IconName::Table
    }
}

impl Workspace {
    /// The palette's entries for this connection: open tabs, then tables and views, then actions.
    pub fn palette_commands(&self, cx: &App) -> Vec<Command> {
        let tabs = self.tabs.items().iter().map(|item| {
            Command::new(format!("{TAB}{}", item.id()), item.label().clone())
                .group("Open tabs")
                .icon(tab_icon(item.id()))
        });
        let catalog = self.catalog.read(cx);
        let several = catalog.namespaces.len() > 1;
        let engine = self.profile.engine;
        let tables = catalog.namespaces.iter().flat_map(|namespace| {
            namespace.tables.iter().map(move |table| {
                let icon = schema::kind_look(table.kind).icon;
                let (kind, _) = schema::kind_nouns(table.kind, engine);
                let description = if several {
                    format!("{kind} in {}", namespace.name)
                } else {
                    kind.to_owned()
                };
                Command::new(
                    format!("{TABLE}{}", schema::table_id(&namespace.name, &table.name)),
                    table.name.clone(),
                )
                .group("Tables")
                .description(description)
                .keywords([namespace.name.clone()])
                .icon(icon)
            })
        });
        let with_keys = |command, shortcut| with_keys(command, shortcut, cx);
        let queries = self.takes_queries();
        let actions = [
            with_keys(
                Command::new(NEW_QUERY, "New query tab")
                    .icon(IconName::Plus)
                    .disabled(!queries),
                "new-query",
            ),
            with_keys(
                Command::new(HISTORY, "Query history")
                    .icon(IconName::Clock)
                    .disabled(!queries),
                "history",
            ),
            with_keys(
                Command::new(DIAGRAM, "Diagram of the schema")
                    .keywords(["erd", "relations", "foreign keys"])
                    .icon(IconName::Network),
                "diagram",
            ),
            Command::new(COMPARE, "Compare schemas")
                .keywords(["diff", "schema compare", "sync", "migrate"])
                .icon(IconName::GitMerge),
            with_keys(
                Command::new(REFRESH_SCHEMA, "Refresh everything: schema and open table")
                    .keywords(["reload", "schema"])
                    .icon(IconName::RefreshCw),
                "reload-schema",
            ),
        ]
        .into_iter()
        .chain(self.assistant_action(cx))
        .chain(self.now_actions(cx))
        .chain(self.dumps(DumpJob::Dump).then(|| {
            Command::new(DUMP, "Dump the database to a file")
                .keywords(["backup", "pg_dump", "mysqldump", "export"])
                .icon(IconName::Download)
        }))
        .chain(self.dumps(DumpJob::Restore).then(|| {
            Command::new(RESTORE, "Restore the database from a file")
                .keywords(["backup", "pg_restore", "import", "load"])
                .icon(IconName::Upload)
        }))
        .chain(self.profile.engine.lists_activity().then(|| {
            Command::new(ACTIVITY, "Server activity")
                .keywords(["sessions", "processes", "kill", "running queries"])
                .icon(IconName::Zap)
        }))
        .map(|command| command.group("Actions"));
        let saved = self.history.read(cx).saved().into_iter().map(|item| {
            Command::new(
                format!("{SAVED}{}", item.id),
                item.name.clone().unwrap_or_default(),
            )
            .group("Saved queries")
            .keywords([item.sql.clone()])
            .icon(IconName::Star)
        });
        let snippets = self.front_sql(cx).into_iter().flat_map(|tab| {
            tab.read(cx).snippets(cx).into_iter().map(|snippet| {
                Command::new(format!("{SNIPPET}{}", snippet.trigger), snippet.label)
                    .group("Insert snippet")
                    .keywords([snippet.trigger])
                    .icon(IconName::Braces)
            })
        });
        tabs.chain(tables)
            .chain(saved)
            .chain(snippets)
            .chain(actions)
            .collect()
    }

    /// Runs the palette entry `id`; ids that aren't this workspace's are ignored.
    pub fn run_palette_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = id.strip_prefix(TAB) {
            self.show_tab(tab, window, cx);
        } else if let Some(table) = id.strip_prefix(TABLE) {
            self.open_item(table, window, cx);
        } else if let Some(trigger) = id.strip_prefix(SNIPPET) {
            if let Some(tab) = self.front_sql(cx) {
                tab.update(cx, |tab, cx| tab.insert_snippet(trigger, window, cx));
            }
        } else if let Some(saved) = id.strip_prefix(SAVED) {
            let sql = saved
                .parse::<u64>()
                .ok()
                .and_then(|id| Some(self.history.read(cx).get(id)?.sql.clone()));
            match sql {
                Some(sql) => self.query_tab_with(&sql, false, window, cx),
                None => {
                    window.push_toast(
                        cx,
                        Toast::new("That saved query is gone")
                            .description("It was removed from the history."),
                    );
                }
            }
        } else {
            match id {
                NEW_QUERY => self.new_query_tab(window, cx),
                HISTORY => self.open_history(window, cx),
                DIAGRAM => self.open_diagram(window, cx),
                ACTIVITY => self.open_activity(window, cx),
                COMPARE => self.open_compare(window, cx),
                ASSISTANT => self.toggle_assistant(window, cx),
                DUMP => self.start_dump(window, cx),
                RESTORE => self.start_restore(window, cx),
                REFRESH_SCHEMA => self.refresh_all(window, cx),
                COMMIT => self.commit(window, cx),
                ROLLBACK => self.rollback(window, cx),
                SAVE_SNIPPET => {
                    if let Some(tab) = self.front_sql(cx) {
                        tab.update(cx, |tab, cx| tab.save_snippet(window, cx));
                    }
                }
                EXPLAIN => {
                    if let Some(tab) = self.front_query(cx) {
                        tab.update(cx, |tab, cx| tab.explain(window, cx));
                    }
                }
                COPY_IMAGE => match self.active_tab() {
                    Some(TabView::Table(tab)) => {
                        tab.clone()
                            .update(cx, |tab, cx| tab.copy_as_image(window, cx));
                    }
                    Some(TabView::Query(tab)) => {
                        tab.clone()
                            .update(cx, |tab, cx| tab.copy_as_image(window, cx));
                    }
                    _ => {}
                },
                FIT_COLUMNS => self.fit_front_grid(window, cx),
                FIND_IN_RESULTS => {
                    if let Some(tab) = self.front_query_rows(cx) {
                        tab.update(cx, |tab, cx| tab.open_find(window, cx));
                    }
                }
                FIND_IN_PAGE => {
                    if let Some(TabView::Table(tab)) = self.active_tab() {
                        tab.clone()
                            .update(cx, |tab, cx| tab.open_page_find(window, cx));
                    }
                }
                PRINT_MAP => self.print_front_map(window, cx),
                SPLIT_VIEW => self.toggle_split(window, cx),
                OTHER_PANE => self.focus_other_pane(window, cx),
                _ => {}
            }
        }
    }

    fn assistant_action(&self, cx: &App) -> Option<Command> {
        self.takes_queries().then(|| {
            with_keys(
                Command::new(ASSISTANT, "AI assistant")
                    .keywords(["chat", "ask", "write sql", "llm"])
                    .icon(IconName::Sparkles),
                "assistant",
                cx,
            )
        })
    }

    /// The actions that depend on what is going on.
    fn now_actions(&self, cx: &App) -> Vec<Command> {
        let mut actions = Vec::new();
        if self.can_split() {
            actions.push(with_keys(
                Command::new(SPLIT_VIEW, self.split_label())
                    .keywords(["side by side", "pane", "beside"])
                    .icon(IconName::Columns2),
                "split-view",
                cx,
            ));
        }
        if self.beside_tab().is_some() {
            actions.push(with_keys(
                Command::new(OTHER_PANE, "Focus the other pane")
                    .keywords(["split", "side by side"])
                    .icon(IconName::Columns2),
                "focus-other-pane",
                cx,
            ));
        }
        if self.front_query(cx).is_some() {
            actions.push(with_keys(
                Command::new(EXPLAIN, "Explain the query")
                    .keywords(["plan", "query plan"])
                    .icon(IconName::GitBranch),
                "explain-query",
                cx,
            ));
        }
        if self.front_sql(cx).is_some() {
            actions.push(with_keys(
                Command::new(SAVE_SNIPPET, "Save as a snippet")
                    .keywords(["template", "trigger"])
                    .icon(IconName::Braces),
                "save-snippet",
                cx,
            ));
        }
        if self.front_query_rows(cx).is_some() {
            actions.push(with_keys(
                Command::new(FIND_IN_RESULTS, "Find in the results")
                    .keywords(["search", "filter rows"])
                    .icon(IconName::Search),
                "find-in-results",
                cx,
            ));
        }
        if matches!(self.active_tab(), Some(TabView::Table(_))) {
            actions.push(with_keys(
                Command::new(FIND_IN_PAGE, "Find in the page")
                    .keywords(["search", "filter rows", "highlight"])
                    .icon(IconName::Search),
                "find-in-page",
                cx,
            ));
        }
        if self.front_grid(cx) {
            actions.push(with_keys(
                Command::new(FIT_COLUMNS, "Fit every column to its content")
                    .keywords(["resize", "width", "autosize", "auto fit"])
                    .icon(IconName::FitColumns),
                "fit-columns",
                cx,
            ));
            actions.push(with_keys(
                Command::new(COPY_IMAGE, "Copy the selected cells as an image")
                    .keywords(["picture", "png", "screenshot", "share"])
                    .icon(IconName::Image),
                "copy-as-image",
                cx,
            ));
        }
        if self.front_shows_map(cx) {
            actions.push(with_keys(
                Command::new(PRINT_MAP, "Print the map as a page")
                    .keywords(["layout", "pdf", "png", "legend", "export"])
                    .icon(IconName::Printer),
                "print-map",
                cx,
            ));
        }
        if self.transaction_open() {
            actions.push(with_keys(
                Command::new(COMMIT, "Commit the open transaction").icon(IconName::Check),
                "commit",
                cx,
            ));
            actions.push(with_keys(
                Command::new(ROLLBACK, "Roll the open transaction back").icon(IconName::Undo),
                "rollback",
                cx,
            ));
        }
        actions
    }

    fn front_shows_map(&self, cx: &App) -> bool {
        self.front_maps(cx)
            .is_some_and(crate::views::workspace::panes::map_pane::MapPane::shows_map)
    }

    fn print_front_map(&self, window: &mut Window, cx: &mut App) {
        match self.active_tab().cloned() {
            Some(TabView::Table(tab)) => tab.update(cx, |tab, cx| tab.print_map(window, cx)),
            Some(TabView::Query(tab)) => tab.update(cx, |tab, cx| tab.print_map(window, cx)),
            _ => {}
        }
    }

    fn fit_front_grid(&self, window: &mut Window, cx: &mut App) {
        match self.active_tab().cloned() {
            Some(TabView::Table(tab)) => tab.update(cx, |tab, cx| tab.fit_columns(window, cx)),
            Some(TabView::Query(tab)) => tab.update(cx, |tab, cx| tab.fit_columns(window, cx)),
            _ => {}
        }
    }

    fn front_query_rows(&self, cx: &App) -> Option<Entity<QueryTab>> {
        match self.active_tab()? {
            TabView::Query(tab) if tab.read(cx).has_rows() => Some(tab.clone()),
            _ => None,
        }
    }

    fn front_grid(&self, cx: &App) -> bool {
        match self.active_tab() {
            Some(TabView::Table(_)) => true,
            Some(TabView::Query(tab)) => tab.read(cx).has_rows(),
            _ => false,
        }
    }

    /// The query tab in front, if it holds SQL (snippets are SQL).
    fn front_sql(&self, cx: &App) -> Option<Entity<QueryTab>> {
        match self.active_tab()? {
            TabView::Query(tab) if tab.read(cx).is_sql() => Some(tab.clone()),
            _ => None,
        }
    }

    /// The query tab in front, if its engine can explain a statement.
    fn front_query(&self, cx: &App) -> Option<Entity<QueryTab>> {
        match self.active_tab()? {
            TabView::Query(tab) if tab.read(cx).can_explain() => Some(tab.clone()),
            _ => None,
        }
    }
}
