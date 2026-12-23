//! The home page's recent queries, whichever connection they ran on.

use std::collections::HashMap;

use gpui::{AnyElement, App, Context, Div, FontWeight, IntoElement, Task, Window, div, prelude::*};
use kagi_core::{ConnectionId, HistoryItem, RecentQuery, opened_ago, recent_queries};
use ui::prelude::*;

use super::{Shell, nav::WorkspaceKey};
use crate::{assets::profile_icon, platform::storage, state::last_session};

/// Connections opened last whose runs are read.
const LATELY: usize = 8;
const SHOWN: usize = 10;
/// Runs kept per closed session: enough for [`SHOWN`] different ones.
const RUNS: usize = 50;

/// The last runs of the sessions that are closed, read from their files, and what waits for one to open.
#[derive(Default)]
pub(super) struct RecentWork {
    closed: Vec<(WorkspaceKey, Vec<HistoryItem>)>,
    reading: Option<Task<()>>,
    /// The query each session on its way was asked for, and the session it is for: another database's opens after its connection's own.
    wanted: HashMap<WorkspaceKey, (WorkspaceKey, String)>,
}

impl RecentWork {
    /// Forgets what every session of connection `id` was asked for.
    pub(super) fn forget(&mut self, id: &ConnectionId) {
        self.wanted.retain(|key, _| key.profile != *id);
    }
}

/// The last runs of session `key`, with the saved queries' names; an unreadable file counts as empty here, as connecting reports it.
fn read_runs(key: &WorkspaceKey) -> Vec<HistoryItem> {
    let id = key.profile.kept_as(key.database.as_deref());
    let mut runs = storage::history_store(&id).load().unwrap_or_default();
    let mut left = runs.len();
    runs.retain(|run| {
        left -= 1;
        left < RUNS || run.name.is_some()
    });
    runs
}

impl Shell {
    /// Reads what the connections opened lately ran, on each of their databases.
    pub(super) fn read_recent_work(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<ConnectionId> = last_session::recent(cx)
            .into_iter()
            .map(|recent| recent.id)
            .take(LATELY)
            .collect();
        // An open session's runs are read from its own history.
        let open: Vec<_> = self.sessions.iter().map(|open| open.key.clone()).collect();
        let read = cx.background_executor().spawn(async move {
            ids.into_iter()
                .flat_map(|id| {
                    let others = storage::history_databases(&id);
                    let others = others.into_iter().map(Some);
                    let databases: Vec<_> = std::iter::once(None).chain(others).collect();
                    databases.into_iter().map(move |database| WorkspaceKey {
                        profile: id.clone(),
                        database,
                    })
                })
                .filter(|key| !open.contains(key))
                .map(|key| {
                    let runs = read_runs(&key);
                    (key, runs)
                })
                .collect()
        });
        self.recent_work.reading = Some(cx.spawn(async move |this, cx| {
            let closed = read.await;
            this.update(cx, |this, cx| {
                this.recent_work.closed = closed;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Shows `runs` as closed connection `id`'s, without files.
    #[cfg(any(test, feature = "snapshot"))]
    pub fn set_recent_work(
        &mut self,
        id: ConnectionId,
        runs: Vec<HistoryItem>,
        cx: &mut Context<Self>,
    ) {
        self.recent_work.reading = None;
        self.recent_work
            .closed
            .push((WorkspaceKey::primary(id), runs));
        cx.notify();
    }

    /// Opens the run `id` of session `key`, as [`Self::open_work`] does.
    fn open_run(
        &mut self,
        key: &WorkspaceKey,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let run = self
            .runs(cx)
            .find(|(on, _)| *on == key)
            .and_then(|(_, runs)| runs.iter().find(|run| run.id == id));
        if let Some(sql) = run.map(|run| run.sql.clone()) {
            self.open_work(key.clone(), sql, window, cx);
        }
    }

    #[cfg(test)]
    pub(super) fn waits_for_work(&self, key: &WorkspaceKey) -> bool {
        self.recent_work.wanted.contains_key(key)
    }

    /// Puts query `sql` in a tab of session `key`, connecting first if it is closed.
    pub(super) fn open_work(
        &mut self,
        key: WorkspaceKey,
        sql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.activate_session(&key.profile, key.database.as_deref(), window, cx) {
            if let Some(workspace) = self.workspace(&key).cloned() {
                workspace.update(cx, |workspace, cx| workspace.open_query(&sql, window, cx));
            }
        } else {
            // Another database's session opens only beside its connection's own.
            let first = if self.servers.contains_key(&key.profile) {
                key.clone()
            } else {
                WorkspaceKey::primary(key.profile.clone())
            };
            // After, as a new connect forgets what the one before it was for.
            self.request_connect(first.clone(), cx);
            self.recent_work.wanted.insert(first, (key, sql));
        }
    }

    /// Opens the query asked for on session `key`, now that it is open, or connects on to the database it is for.
    pub(super) fn open_wanted_work(
        &mut self,
        key: &WorkspaceKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((wanted, sql)) = self.recent_work.wanted.remove(key) {
            self.open_work(wanted, sql, window, cx);
        }
    }

    /// Forgets what session `key`, given up on, was asked for.
    pub(super) fn forget_wanted_work(&mut self, key: &WorkspaceKey) {
        self.recent_work.wanted.remove(key);
    }

    /// What each session ran, the open ones' from their histories.
    fn runs<'a>(
        &'a self,
        cx: &'a App,
    ) -> impl Iterator<Item = (&'a WorkspaceKey, &'a [HistoryItem])> {
        let open = self
            .sessions
            .iter()
            .map(|open| (&open.key, open.workspace.read(cx).runs(cx)));
        let closed = self
            .recent_work
            .closed
            .iter()
            .filter(|(key, _)| self.workspace(key).is_none())
            .map(|(key, runs)| (key, &runs[..]));
        open.chain(closed)
    }

    /// The queries run lately; `None` where there are none.
    pub(super) fn render_recent_queries(&self, cx: &mut Context<Self>) -> Option<Div> {
        let now = last_session::now();
        let runs = self.runs(cx).map(|(key, runs)| (key.clone(), runs));
        let queries = recent_queries(runs, SHOWN).into_iter().enumerate();
        let rows: Vec<_> = queries
            .filter_map(|(ix, query)| self.query_row(ix, query, now, cx))
            .collect();
        let c = cx.theme().colors;
        (!rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Recent queries"),
                )
                .child(
                    div()
                        .py_1()
                        .radius(Radius::Xl, cx)
                        .border_1()
                        .border_color(c.border)
                        .bg(c.card)
                        .children(rows),
                )
        })
    }

    /// `None` for a connection deleted meanwhile.
    fn query_row(
        &self,
        ix: usize,
        query: RecentQuery<WorkspaceKey>,
        now: u64,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let RecentQuery {
            on: key,
            id,
            label,
            at,
        } = query;
        let profile = self.profile(&key.profile, cx)?;
        let when = opened_ago(now.saturating_sub(u64::try_from(at).unwrap_or_default()));
        let c = cx.theme().colors;
        let size = Size::Small;
        let on = key.name(&profile);
        let selector = format!("home-query-{label}");
        Some(
            div()
                .id(("recent-query", ix))
                .debug_selector(move || selector)
                .flex()
                .items_center()
                .gap_3()
                .h(size.control_height())
                .px_3()
                .text_size(size.text_size())
                .cursor_pointer()
                .hover(|this| this.bg(c.element_hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_run(&key, id, window, cx);
                }))
                .child(SvgImage::new(profile_icon(&profile, cx), size.icon_size()).flex_none())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_mono(cx)
                        .child(label),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(c.muted_foreground)
                        .child(format!("{on} \u{b7} {when}")),
                )
                .into_any_element(),
        )
    }
}
