//! What a connection keeps between runs: its tabs put back, saved as they change, and `.sql` files opened.

use std::{path::PathBuf, time::Duration};

use gpui::{App, Context, Entity, PathPromptOptions, PromptLevel, SharedString, Task, Window};
use kagi_core::{History, OpenTabs, SavedChats, SavedTab, SavedTabs};
#[cfg(any(test, feature = "snapshot"))]
use kagi_core::{MemoryHistory, MemoryTabs};
use ui::prelude::*;

use super::{Workspace, schema};
use crate::views::workspace::tabs::{
    query_tab::{QueryTab, read_sql},
    tab::TabView,
};

const SAVE_PAUSE: Duration = Duration::from_millis(500);

/// What a connection keeps between runs of the app.
pub struct Kept {
    /// The query history.
    pub history: History,
    /// The open tabs as last saved.
    pub tabs: OpenTabs,
    /// The chat with the assistant.
    pub chat: SavedChats,
    /// Closed earlier in this run: its tabs come back whatever the startup setting says.
    pub reopened: bool,
}

impl Kept {
    /// What a connection's files hold.
    pub fn new(history: History, tabs: OpenTabs, chat: SavedChats) -> Self {
        Self {
            history,
            tabs,
            chat,
            reopened: false,
        }
    }

    /// Nothing kept, and nothing saved, for tests and the snapshots.
    #[cfg(any(test, feature = "snapshot"))]
    pub fn in_memory() -> Self {
        Self::new(
            History::open(Box::<MemoryHistory>::default()).0,
            OpenTabs::open(Box::<MemoryTabs>::default()).0,
            SavedChats::default(),
        )
    }
}

/// The label of a query tab without a file: "Query 2" for `query-2`.
pub fn untitled_label(id: &str) -> String {
    format!("Query {}", id.strip_prefix("query-").unwrap_or(id))
}

impl Workspace {
    /// Opens the tabs kept from the last run; tables that are gone are skipped.
    pub(super) fn restore_tabs(
        &mut self,
        saved: SavedTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut opened: Vec<Option<SharedString>> = Vec::with_capacity(saved.tabs.len());
        for tab in saved.tabs {
            match tab {
                SavedTab::Query { text, file } => {
                    let tab = self.open_query_tab(window, cx);
                    tab.update(cx, |tab, cx| tab.restore(&text, file, window, cx));
                }
                SavedTab::Table { namespace, table } => {
                    if self.catalog.read(cx).table(&namespace, &table).is_none() {
                        opened.push(None);
                        continue;
                    }
                    self.open_item(&schema::table_id(&namespace, &table), window, cx);
                }
            }
            opened.push(self.tabs.active().cloned());
        }
        if self.documents.is_empty() && self.takes_queries() {
            self.new_query_tab(window, cx);
        } else if let Some(Some(front)) = saved.active.and_then(|ix| opened.get(ix)) {
            self.activate_tab(front);
            self.focus_active(window, cx);
        }
        let pane = |ix: usize| opened.get(ix).cloned().flatten();
        if let Some([left, right]) = saved.split
            && let (Some(left), Some(right)) = (pane(left), pane(right))
        {
            self.restore_split(&left, &right);
        }
    }

    /// The tabs open now, as they are kept.
    pub fn tabs_to_keep(&self, cx: &App) -> SavedTabs {
        let mut saved = SavedTabs::default();
        let mut panes = [None; 2];
        for item in self.tabs.items() {
            let Some(doc) = self.documents.iter().find(|doc| &doc.id == item.id()) else {
                continue;
            };
            let tab = match &doc.tab {
                TabView::Query(tab) => {
                    let tab = tab.read(cx);
                    SavedTab::Query {
                        text: tab.text(cx),
                        file: tab.file().map(PathBuf::from),
                    }
                }
                TabView::Table(tab) => {
                    let (namespace, table) = tab.read(cx).table_name();
                    SavedTab::Table {
                        namespace: namespace.to_owned(),
                        table: table.to_owned(),
                    }
                }
                TabView::History(_)
                | TabView::Diagram(_)
                | TabView::Activity(_)
                | TabView::Compare(_) => continue,
            };
            if self.tabs.active() == Some(item.id()) {
                saved.active = Some(saved.tabs.len());
            }
            if let Some(split) = &self.split {
                for (pane, id) in panes.iter_mut().zip([split.left(), split.right()]) {
                    if item.id().as_ref() == id {
                        *pane = Some(saved.tabs.len());
                    }
                }
            }
            saved.tabs.push(tab);
        }
        if let [Some(left), Some(right)] = panes {
            saved.split = Some([left, right]);
        }
        saved
    }

    /// Saves the tabs now; a failure says so once.
    pub(super) fn save_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_tabs_task = None;
        let tabs = self.tabs_to_keep(cx);
        match self.kept_tabs.set(tabs) {
            Ok(()) => self.tabs_save_failed = false,
            Err(error) if !self.tabs_save_failed => {
                self.tabs_save_failed = true;
                window.push_toast(
                    cx,
                    Toast::new("Could not keep the open tabs")
                        .description(error.to_string())
                        .variant(ToastVariant::Warning),
                );
            }
            Err(_) => {}
        }
    }

    /// Saves the tabs without a window to report a failure to.
    pub fn flush_tabs(&mut self, cx: &mut Context<Self>) {
        self.save_tabs_task = None;
        let tabs = self.tabs_to_keep(cx);
        self.kept_tabs.set(tabs).ok();
    }

    /// Saves the tabs once typing pauses.
    pub(super) fn save_tabs_soon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let task: Task<()> = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SAVE_PAUSE).await;
            this.update_in(cx, Workspace::save_tabs).ok();
        });
        self.save_tabs_task = Some(task);
    }

    /// A query tab's text, file or saved state changed.
    pub(super) fn query_tab_changed(
        &mut self,
        id: &SharedString,
        tab: &Entity<QueryTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = tab.read(cx);
        let label = tab.title().unwrap_or_else(|| untitled_label(id));
        let dirty = tab.is_dirty(cx);
        self.tabs.set_label(id, label);
        self.tabs.set_dirty(id, dirty);
        self.save_tabs_soon(window, cx);
        cx.notify();
    }

    /// Asks for a `.sql` file and opens it in a query tab.
    pub fn open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read_path = path.clone();
            let text = cx
                .background_executor()
                .spawn(async move { read_sql(&read_path) })
                .await;
            this.update_in(cx, |this, window, cx| match text {
                Ok(text) => this.show_file(path, &text, window, cx),
                Err(message) => {
                    window.push_toast(
                        cx,
                        Toast::new("Could not open the file")
                            .description(message)
                            .variant(ToastVariant::Destructive),
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    /// Shows `text`, read from `path`, in the tab that has the file open, else a new one.
    pub(super) fn show_file(
        &mut self,
        path: PathBuf,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.documents.iter().find_map(|doc| match &doc.tab {
            TabView::Query(tab) if tab.read(cx).file() == Some(path.as_path()) => {
                Some(doc.id.clone())
            }
            _ => None,
        });
        if let Some(id) = open {
            self.activate_tab(&id);
            self.focus_active(window, cx);
            cx.notify();
            return;
        }
        let tab = self.open_query_tab(window, cx);
        tab.update(cx, |tab, cx| tab.open_file(path, text, cx));
    }

    /// The query tabs among `ids` whose text differs from their file.
    pub(super) fn unsaved_among(&self, ids: &[SharedString], cx: &App) -> Vec<String> {
        self.documents
            .iter()
            .filter(|doc| ids.contains(&doc.id))
            .filter_map(|doc| match &doc.tab {
                TabView::Query(tab) if tab.read(cx).is_dirty(cx) => tab.read(cx).title(),
                _ => None,
            })
            .collect()
    }

    /// Asks before closing tabs whose files have unsaved changes.
    pub(super) fn confirm_close_unsaved(
        names: &[String],
        close: impl FnOnce(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let title = match names {
            [one] => format!("Close {one} without saving?"),
            many => format!("Close {} files without saving?", many.len()),
        };
        let description = match crate::state::keymap::hint("save-file", cx) {
            Some(keys) => {
                format!("Their changes since the last save are lost. {keys} saves first.")
            }
            None => "Their changes since the last save are lost.".to_owned(),
        };
        crate::windows::confirm::confirm(
            PromptLevel::Warning,
            &title,
            &description,
            "Close without saving",
            close,
            window,
            cx,
        );
    }
}
