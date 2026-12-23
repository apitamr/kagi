//! The History tab: the statements run on this connection, searchable, with favourites.

use crate::views::bottom_bar::bottom_bar;
use gpui::{
    App, Context, Entity, EventEmitter, Focusable, IntoElement, Render, Subscription, Window, div,
    prelude::*,
};
use kagi_core::{History, HistoryItem, Result};
use ui::prelude::*;

/// What the History tab asks the workspace to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryTabEvent {
    /// Put `sql` in a new query tab; run it too when `run` is set.
    Open {
        /// The statement.
        sql: String,
        /// Whether to run it at once (Cmd+Enter).
        run: bool,
    },
}

/// The connection's query history in ui's `QueryHistory` list.
pub struct HistoryTab {
    history: Entity<History>,
    list: Entity<QueryHistory>,
    _subscriptions: [Subscription; 2],
}

impl HistoryTab {
    /// A tab over `history`; it follows its changes.
    pub fn new(history: Entity<History>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| {
            let mut list = QueryHistory::new(window, cx)
                .utc_offset(local_utc_offset())
                .empty_text("Queries you run on this connection show here.")
                // It fills the pane; the selected row shows the focus.
                .focus_ring(false);
            // As tall as the other tabs' toolbars.
            list.set_size(Size::XSmall, cx);
            list
        });
        let subscriptions = [
            cx.observe(&history, |this, _, cx| this.sync(cx)),
            cx.subscribe_in(&list, window, Self::on_list_event),
        ];
        let tab = Self {
            history,
            list,
            _subscriptions: subscriptions,
        };
        tab.sync(cx);
        tab
    }

    /// Whether keyboard focus is in this tab.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.list
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
    }

    /// Focuses the list.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.list.read(cx).focus_handle(cx);
        handle.focus(window, cx);
    }

    fn sync(&self, cx: &mut Context<Self>) {
        let entries = self
            .history
            .read(cx)
            .items()
            .iter()
            .rev()
            .map(entry)
            .collect();
        self.list.update(cx, |list, cx| {
            list.set_now(unix_now(), cx);
            list.set_entries(entries, cx);
        });
    }

    fn on_list_event(
        &mut self,
        _: &Entity<QueryHistory>,
        event: &QueryHistoryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = match *event {
            QueryHistoryEvent::Open(id) => return self.open(id, false, cx),
            QueryHistoryEvent::Run(id) => return self.open(id, true, cx),
            QueryHistoryEvent::Favourite { id, favourite } => {
                self.change(cx, |history| history.set_favourite(id, favourite))
            }
            QueryHistoryEvent::Remove(id) => self.change(cx, |history| history.remove(id)),
            QueryHistoryEvent::Clear => self.change(cx, History::clear),
        };
        if let Err(error) = saved {
            window.push_toast(
                cx,
                Toast::new("Could not save the history")
                    .description(error.to_string())
                    .variant(ToastVariant::Destructive),
            );
        }
    }

    fn open(&self, id: u64, run: bool, cx: &mut Context<Self>) {
        let sql = self.history.read(cx).get(id).map(|item| item.sql.clone());
        if let Some(sql) = sql {
            cx.emit(HistoryTabEvent::Open { sql, run });
        }
    }

    fn change(
        &self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut History) -> Result<()>,
    ) -> Result<()> {
        self.history.update(cx, |history, cx| {
            let saved = change(history);
            cx.notify();
            saved
        })
    }
}

fn entry(item: &HistoryItem) -> HistoryEntry {
    let mut entry = HistoryEntry::new(item.id, item.sql.clone(), item.at).favourite(item.favourite);
    if let Some(ms) = item.duration_ms {
        entry = entry.duration_ms(ms);
    }
    if let Some(rows) = item.rows {
        entry = entry.rows(rows);
    }
    if let Some(error) = &item.error {
        entry = entry.error(error.clone());
    }
    // A saved query shows (and is searched) by its name.
    if let Some(name) = &item.name {
        entry = entry.title(name.clone());
    }
    entry
}

/// Now, in Unix seconds.
pub fn unix_now() -> i64 {
    jiff::Timestamp::now().as_second()
}

fn local_utc_offset() -> i64 {
    i64::from(jiff::Zoned::now().offset().seconds())
}

impl EventEmitter<HistoryTabEvent> for HistoryTab {}

impl Render for HistoryTab {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(self.list.clone()))
            /*
             * An empty bottom bar, so the sidebar footer's divider still
             * runs the full width.
             */
            .child(bottom_bar(cx))
    }
}
