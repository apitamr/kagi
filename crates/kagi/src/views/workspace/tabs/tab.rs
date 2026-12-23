//! What the workspace's tabs have in common: their run state, and every kind of tab behind one type.

use gpui::{AnyView, App, Entity, SharedString, Window};

use super::{
    activity_tab::ActivityTab, compare_tab::CompareTab, diagram_tab::DiagramTab,
    history_tab::HistoryTab, query_tab::QueryTab, table_tab::TableTab,
};

/// Where a tab's last run stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunState {
    /// Nothing has run yet.
    Idle,
    /// A query is running.
    Running,
    /// The last query finished; its one-line summary.
    Done(SharedString),
    /// The last query failed; the database's message.
    Failed(SharedString),
}

/// An open tab of any kind.
#[derive(Clone)]
pub enum TabView {
    /// A "Query N" tab.
    Query(Entity<QueryTab>),
    /// A table opened from the schema.
    Table(Entity<TableTab>),
    /// The connection's query history.
    History(Entity<HistoryTab>),
    /// A schema's entity-relationship diagram.
    Diagram(Entity<DiagramTab>),
    /// The server's sessions.
    Activity(Entity<ActivityTab>),
    /// Two schemas compared.
    Compare(Entity<CompareTab>),
}

impl TabView {
    /// Where the tab's last run stands.
    #[cfg(test)]
    pub fn state(&self, cx: &App) -> RunState {
        match self {
            Self::Query(tab) => tab.read(cx).state().clone(),
            Self::Table(tab) => tab.read(cx).state().clone(),
            Self::History(_) | Self::Diagram(_) | Self::Activity(_) | Self::Compare(_) => {
                RunState::Idle
            }
        }
    }

    /// Whether the tab holds edits not yet applied (only table tabs edit).
    pub fn has_pending_changes(&self, cx: &App) -> bool {
        match self {
            Self::Query(tab) => tab.read(cx).has_pending_changes(),
            Self::History(_) | Self::Diagram(_) | Self::Activity(_) | Self::Compare(_) => false,
            Self::Table(tab) => tab.read(cx).has_unapplied(cx),
        }
    }

    /// Whether keyboard focus is inside the tab.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        match self {
            Self::Query(tab) => tab.read(cx).has_focus(window, cx),
            Self::Table(tab) => tab.read(cx).has_focus(window, cx),
            Self::History(tab) => tab.read(cx).has_focus(window, cx),
            Self::Diagram(tab) => tab.read(cx).has_focus(window, cx),
            Self::Activity(tab) => tab.read(cx).has_focus(window, cx),
            Self::Compare(tab) => tab.read(cx).has_focus(window, cx),
        }
    }

    /// Focuses the tab's main control: the editor, or the grid.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match self {
            Self::Query(tab) => tab.update(cx, |tab, cx| tab.focus(window, cx)),
            Self::Table(tab) => tab.update(cx, |tab, cx| tab.focus(window, cx)),
            Self::History(tab) => tab.update(cx, |tab, cx| tab.focus(window, cx)),
            Self::Diagram(tab) => tab.update(cx, |tab, cx| tab.focus(window, cx)),
            Self::Activity(tab) => tab.update(cx, |tab, cx| tab.focus(window, cx)),
            Self::Compare(tab) => tab.update(cx, |tab, cx| tab.focus(window, cx)),
        }
    }

    /// The view to show as the tab's content.
    pub fn view(&self) -> AnyView {
        match self {
            Self::Query(tab) => tab.clone().into(),
            Self::Table(tab) => tab.clone().into(),
            Self::History(tab) => tab.clone().into(),
            Self::Diagram(tab) => tab.clone().into(),
            Self::Activity(tab) => tab.clone().into(),
            Self::Compare(tab) => tab.clone().into(),
        }
    }
}
