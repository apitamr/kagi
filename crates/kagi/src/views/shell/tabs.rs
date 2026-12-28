//! The front connection's tab strip: its sessions' tabs in one order, each event handed to the session the tab is of.

use crate::state::keymap;
use std::collections::HashMap;

use gpui::{
    AnyElement, App, Context, IntoElement, PromptLevel, SharedString, Window, div, prelude::*, rems,
};
use kagi_core::ConnectionId;
use ui::prelude::*;

use super::{
    Shell,
    nav::{self, NavId, WorkspaceKey},
};
use crate::views::workspace::Workspace;
use crate::{
    state::{app_settings, connections::Connected},
    windows::confirm,
};

impl Shell {
    /// Brings the strip's order in line with the sessions' tabs. When the front session's last tab was closed, the session of the tab that took its place comes forward.
    pub(super) fn sync_tabs(&mut self, cx: &mut Context<Self>) {
        let mut open = Vec::new();
        let mut pinned = Vec::new();
        for session in &self.sessions {
            for item in session.workspace.read(cx).tab_list().items() {
                let id = tab_id(&session.key, item.id());
                if item.is_pinned() {
                    pinned.push(id.clone());
                }
                open.push(id);
            }
        }
        /*
         * Only the front session's own tab, just closed, hands the front on,
         * and only to a session of the same connection.
         */
        let was_at = self
            .last_active
            .as_ref()
            .filter(|id| session_of(id).as_ref() == self.front.as_ref())
            .and_then(|id| self.front_tabs().iter().position(|tab| tab == id));
        nav::reconcile(
            &mut self.tab_order,
            &open,
            &pinned,
            self.last_active.as_deref(),
        );
        if self.active_tab(cx).is_none()
            && let Some(at) = was_at
        {
            let tabs = self.front_tabs();
            if let Some(key) = tabs
                .get(at.min(tabs.len().saturating_sub(1)))
                .and_then(|tab| session_of(tab))
            {
                self.last_front.insert(key.profile.clone(), key.clone());
                self.front = Some(key);
            }
        }
        self.last_active = self.active_tab(cx);
        self.sync_sides();
        self.follow_front_table(cx);
    }

    /// Closes the front connection's tab in front, where the tab strip's own Cmd+W binding doesn't reach (focus in the sidebar).
    pub fn close_front_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_tab(cx) {
            self.on_tab_event(&TabBarEvent::Close(vec![id.into()]), window, cx);
        }
    }

    /// Closes the front connection, asking first; `false`, doing nothing, with none open, so the window closes.
    pub fn close_front_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(front) = self.front.as_ref().map(|key| key.profile.clone()) else {
            return false;
        };
        let pending = self.connected_state(&front, cx) == Connected::WithEdits;
        if pending || !app_settings::confirm(cx).close_connection {
            // The edits' own question, or none.
            self.request_close(front, window, cx);
            return true;
        }
        let name = self.profile_name(&front, cx);
        let this = cx.weak_entity();
        confirm::confirm(
            PromptLevel::Info,
            &format!("Disconnect \u{201c}{name}\u{201d}?"),
            "Its tabs close, and come back when it is opened again.",
            "Disconnect",
            move |window, cx| {
                this.update(cx, |this, cx| this.request_close(front, window, cx))
                    .ok();
            },
            window,
            cx,
        );
        true
    }

    /// Whether the front connection has a tab open; without one, Cmd+W disconnects it.
    pub fn has_open_tab(&self, cx: &App) -> bool {
        self.active_tab(cx).is_some()
    }

    /// The strip's tab in front: the front session's.
    pub(super) fn active_tab(&self, cx: &App) -> Option<String> {
        self.active_tab_of(self.front.as_ref()?, cx)
    }

    fn active_tab_of(&self, key: &WorkspaceKey, cx: &App) -> Option<String> {
        let local = self.workspace(key)?.read(cx).tab_list().active()?.clone();
        Some(tab_id(key, &local))
    }

    /// Runs `action` on the front session, shown in place of any page over it.
    pub(super) fn on_front(
        &mut self,
        action: fn(&mut Workspace, &mut Window, &mut Context<Workspace>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(workspace) = self.active_workspace().cloned() {
            self.show_session(cx);
            workspace.update(cx, |workspace, cx| action(workspace, window, cx));
        }
    }

    /// Shows or hides the front session's assistant. One under a page is shown, not hidden unseen.
    pub(super) fn toggle_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let action = if self.shows_session() {
            Workspace::toggle_assistant
        } else {
            Workspace::show_assistant
        };
        self.on_front(action, window, cx);
    }

    fn front_tabs(&self) -> Vec<String> {
        let profile = self.front.as_ref().map(|front| &front.profile);
        self.tab_order
            .iter()
            .filter(|tab| session_of(tab).map(|key| key.profile).as_ref() == profile)
            .cloned()
            .collect()
    }

    /// Connection `profile`'s tabs in order, each with its database as its detail when the connection has sessions on more than one.
    pub(super) fn strip_items(&self, profile: &ConnectionId, cx: &App) -> Vec<TabBarItem> {
        let sessions: Vec<_> = self
            .sessions
            .iter()
            .filter(|session| session.key.profile == *profile)
            .collect();
        let several = sessions.len() > 1;
        let mut items: HashMap<String, TabBarItem> = HashMap::new();
        for session in sessions {
            let whose = several
                .then(|| match &session.key.database {
                    Some(database) => Some(database.clone()),
                    None => self
                        .servers
                        .get(profile)
                        .and_then(|databases| databases.as_ref())
                        .map(|databases| databases.current.clone()),
                })
                .flatten();
            for item in session.workspace.read(cx).tab_list().items() {
                let id = tab_id(&session.key, item.id());
                let mut strip = TabBarItem::new(id.clone(), item.label().clone())
                    .dirty(item.is_dirty())
                    .pinned(item.is_pinned())
                    .preview(item.is_preview());
                if let Some(icon) = item.icon_name() {
                    strip = strip.icon(icon);
                }
                if let Some(detail) = item
                    .detail_text()
                    .cloned()
                    .or(whose.clone().map(Into::into))
                {
                    strip = strip.detail(detail);
                }
                if let Some(tooltip) = item.tooltip_text() {
                    strip = strip.tooltip(tooltip.clone());
                }
                items.insert(id, strip);
            }
        }
        self.tab_order
            .iter()
            .filter_map(|id| items.remove(id))
            .collect()
    }

    /// Applies what the user did to the strip to the sessions the tabs are of.
    pub(super) fn on_tab_event(
        &mut self,
        event: &TabBarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TabBarEvent::Activate(id) => {
                if let Some((key, local)) = split(id) {
                    self.set_front(key.clone(), window, cx);
                    self.forward(&key, &TabBarEvent::Activate(local), window, cx);
                }
            }
            TabBarEvent::Close(ids) => {
                let mut by_session: Vec<(WorkspaceKey, Vec<SharedString>)> = Vec::new();
                for (key, local) in ids.iter().filter_map(|id| split(id)) {
                    match by_session.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, locals)) => locals.push(local),
                        None => by_session.push((key, vec![local])),
                    }
                }
                for (key, locals) in by_session {
                    self.forward(&key, &TabBarEvent::Close(locals), window, cx);
                }
            }
            TabBarEvent::Move { id, to } => {
                /*
                 * `to` counts the front connection's tabs, the ones shown;
                 * their places in the whole order are kept, refilled in the
                 * new order.
                 */
                let mut shown = self.front_tabs();
                let Some(from) = shown.iter().position(|tab| tab == id.as_ref()) else {
                    return;
                };
                let tab = shown.remove(from);
                let to = (*to).min(shown.len());
                shown.insert(to, tab);
                let mut moved = shown.iter();
                for slot in &mut self.tab_order {
                    if session_of(slot).map(|key| key.profile)
                        == self.front.as_ref().map(|front| front.profile.clone())
                        && let Some(tab) = moved.next()
                    {
                        slot.clone_from(tab);
                    }
                }
                /*
                 * Its session keeps (and saves) the same order among its own
                 * tabs: its place counts the session's tabs before it.
                 */
                if let Some((key, local)) = split(id) {
                    let to = shown[..to]
                        .iter()
                        .filter(|tab| session_of(tab).as_ref() == Some(&key))
                        .count();
                    self.forward(&key, &TabBarEvent::Move { id: local, to }, window, cx);
                }
                cx.notify();
            }
            TabBarEvent::Pin { id, pinned } => {
                if let Some((key, local)) = split(id) {
                    let event = TabBarEvent::Pin {
                        id: local,
                        pinned: *pinned,
                    };
                    self.forward(&key, &event, window, cx);
                }
            }
            TabBarEvent::KeepOpen(id) => {
                if let Some((key, local)) = split(id) {
                    self.forward(&key, &TabBarEvent::KeepOpen(local), window, cx);
                }
            }
            TabBarEvent::Beside(id) => {
                if let Some((key, local)) = split(id) {
                    self.set_front(key.clone(), window, cx);
                    self.forward(&key, &TabBarEvent::Beside(local), window, cx);
                }
            }
            TabBarEvent::DropBeside { id, side } => {
                if let Some((key, local)) = split(id) {
                    let side = *side;
                    self.set_front(key.clone(), window, cx);
                    let event = TabBarEvent::DropBeside { id: local, side };
                    self.forward(&key, &event, window, cx);
                }
            }
        }
    }

    fn forward(
        &mut self,
        key: &WorkspaceKey,
        event: &TabBarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(workspace) = self.workspace(key).cloned() {
            workspace.update(cx, |workspace, cx| {
                workspace.on_tab_event(event, window, cx);
            });
        }
    }

    /// The tab area: the two sides, or the front session's strip.
    pub(super) fn render_tab_area(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(page) = self.render_page(window, cx) {
            return page;
        }
        if let Some(sides) = self.render_sides(cx) {
            return sides;
        }
        match self.front.clone() {
            Some(front) if self.workspace(&front).is_some() => {
                self.render_strip("tabs", &front, cx)
            }
            _ => div().into_any_element(),
        }
    }

    /// Session `key`'s connection's strip over its tab's content.
    pub(super) fn render_strip(
        &self,
        id: &'static str,
        key: &WorkspaceKey,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(front) = self.workspace(key).cloned() else {
            return div().into_any_element();
        };
        let workspace = front.read(cx);
        let (can_split, left_share) = (workspace.can_split(), workspace.left_share());
        let beside = workspace.beside_tab().map(|local| tab_id(key, local));
        let mut bar = TabBar::new(id)
            .small()
            .items(self.strip_items(&key.profile, cx))
            .left_share(left_share)
            .on_event(cx.listener(|this, event: &TabBarEvent, window, cx| {
                this.on_tab_event(event, window, cx);
            }));
        // Which connection this is, as the title bar names only the front one.
        if self.has_sides() {
            bar = bar.end_slot(side_name(id, self.profile_name(&key.profile, cx), cx));
        }
        if can_split {
            bar = bar.offers_beside();
        }
        if let Some(active) = self.active_tab_of(key, cx) {
            bar = bar.active(active);
        }
        if let Some(beside) = beside {
            bar = bar.beside(beside);
        }
        bar.content(front).into_any_element()
    }
}

fn side_name(strip: &'static str, name: String, cx: &App) -> impl IntoElement {
    div()
        .debug_selector(move || format!("side-name-{strip}"))
        .px_2()
        .max_w(rems(10.))
        .truncate()
        .text_xs()
        .text_color(cx.theme().colors.muted_foreground)
        .child(name)
}

/// A button that runs `action` on the front session, its tooltip showing `shortcut`'s keys.
pub(super) fn front_button(
    id: &'static str,
    icon: IconName,
    tooltip: &'static str,
    shortcut: &'static str,
    action: fn(&mut Workspace, &mut Window, &mut Context<Workspace>),
    cx: &mut Context<Shell>,
) -> Button {
    title_button(id, icon, tooltip, shortcut, cx)
        .on_click(cx.listener(move |this, _, window, cx| this.on_front(action, window, cx)))
}

/// A button of the title bar with its shortcut in its tooltip, doing nothing yet.
pub(super) fn title_button(
    id: &'static str,
    icon: IconName,
    tooltip: &'static str,
    shortcut: &'static str,
    cx: &App,
) -> Button {
    Button::new(id)
        .icon(icon)
        .ghost()
        .xsmall()
        .tooltip_keys(tooltip, keymap::hint(shortcut, cx).unwrap_or_default())
}

fn tab_id(key: &WorkspaceKey, local: &str) -> String {
    NavId::Session {
        key: key.clone(),
        local: local.to_owned(),
    }
    .to_id()
}

fn session_of(id: &str) -> Option<WorkspaceKey> {
    split(id).map(|(key, _)| key)
}

fn split(id: &str) -> Option<(WorkspaceKey, SharedString)> {
    match NavId::parse(id)? {
        NavId::Session { key, local } => Some((key, local.into())),
        _ => None,
    }
}
