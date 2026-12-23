//! Two connections side by side over `kagi_core::TabSplit`: each side is a connection's own strip, and the side with focus is the front connection.

use gpui::{AnyElement, App, Context, WeakEntity, Window, div, prelude::*, px};
use kagi_core::{ConnectionId, TabSplit};
use ui::prelude::*;

use super::{KEY_CONTEXT, Shell, ToggleSides, nav::WorkspaceKey};
use crate::state::keymap::Shortcut;

/// In percent of the tab area.
const SIDE_MIN: f32 = 30.;
/// Palette command id prefix for showing a connection beside.
pub(super) const BESIDE_PREFIX: &str = "beside:";
pub(super) const CLOSE_SIDES: &str = "close-sides";

/// The shortcut that shows the next connection beside the front one.
pub(super) fn shortcut() -> Shortcut {
    Shortcut::new(
        "split-connections",
        "Connections side by side",
        "Connections",
        "secondary-alt-b",
        Some(KEY_CONTEXT),
        || Box::new(ToggleSides),
    )
}

impl Shell {
    /// Whether two connections show side by side.
    pub(super) fn has_sides(&self) -> bool {
        self.sides.is_some()
    }

    /// Whether there are two connections to show, or two shown.
    pub(super) fn can_show_sides(&self) -> bool {
        self.has_sides() || self.connected().len() > 1
    }

    /// Closes the sides, else shows the connection after the front one beside it.
    pub(super) fn toggle_sides(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Behind a page, the sides are brought back rather than closed unseen.
        if self.sides.is_some() && !self.shows_session() {
            self.show_session(cx);
            return;
        }
        if self.sides.take().is_some() {
            cx.notify();
            return;
        }
        let connected = self.connected();
        let front = self.front.as_ref().map(|front| &front.profile);
        let at = connected.iter().position(|id| Some(id) == front);
        let next = at
            .map(|at| (at + 1) % connected.len())
            .and_then(|at| connected.get(at))
            .filter(|next| Some(*next) != front);
        if let Some(next) = next.cloned() {
            self.show_beside(&next, window, cx);
        }
    }

    /// Shows open connection `id` beside the front one, in the other side when two show already.
    pub(super) fn show_beside(
        &mut self,
        id: &ConnectionId,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(front) = self.front.as_ref().map(|front| front.profile.0.clone()) else {
            return;
        };
        match &mut self.sides {
            Some(sides) => sides.put_beside(&id.0),
            None => self.sides = TabSplit::new(front, id.0.clone()),
        }
        self.show_session(cx);
        cx.notify();
    }

    /// Brings the connection of the other side forward.
    pub(super) fn focus_other_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(beside) = self.sides.as_ref().map(TabSplit::beside) {
            let beside = ConnectionId(beside.to_owned());
            self.activate_profile(&beside, window, cx);
        }
    }

    /// Brings the sides in line with the sessions and the front one; a connection closed with no other to take its side ends them.
    pub(super) fn sync_sides(&mut self) {
        let front = self.front.as_ref().map(|front| front.profile.0.as_str());
        self.sides = self.sides.take().and_then(|sides| {
            sides.follow(front, |id| {
                self.sessions.iter().any(|open| open.key.profile.0 == id)
            })
        });
    }

    /// Focus came into session `key`: while its connection shows beside, it comes forward, leaving focus where it went.
    pub(super) fn session_focused(
        &mut self,
        key: &WorkspaceKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let beside = self.sides.as_ref().map(TabSplit::beside);
        if beside == Some(key.profile.0.as_str()) {
            self.mark_front(key.clone(), window, cx);
        }
    }

    /// The session connection `id` shows: the one last in front in it.
    fn side_session(&self, id: &str) -> Option<WorkspaceKey> {
        let profile = ConnectionId(id.to_owned());
        self.last_front
            .get(&profile)
            .filter(|key| self.workspace(key).is_some())
            .cloned()
            .or_else(|| {
                self.sessions
                    .iter()
                    .find(|open| open.key.profile == profile)
                    .map(|open| open.key.clone())
            })
    }

    /// The two sides, while there are two.
    pub(super) fn render_sides(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sides = self.sides.as_ref()?;
        let left = self.side_session(sides.left())?;
        let right = self.side_session(sides.right())?;
        Some(
            ResizablePanelGroup::horizontal("sides")
                .initial_sizes(&self.side_sizes)
                .on_resize(cx.listener(|this, sizes: &[f32], _, _| {
                    this.side_sizes = sizes.to_vec();
                }))
                .child(
                    ResizablePanel::new()
                        .min_size(SIDE_MIN)
                        .child(self.render_side("side-left", "tabs-left", left, cx)),
                )
                .child(
                    ResizablePanel::new()
                        .min_size(SIDE_MIN)
                        .child(self.render_side("side-right", "tabs-right", right, cx)),
                )
                .into_any_element(),
        )
    }

    /// A press in it brings it forward before the press lands, so the strip's own events find it in front.
    fn render_side(
        &self,
        side: &'static str,
        strip: &'static str,
        key: WorkspaceKey,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let in_front = self.front.as_ref().map(|front| &front.profile) == Some(&key.profile);
        let line = cx.theme().colors.primary;
        let content = self.render_strip(strip, &key, cx);
        div()
            .id(side)
            .relative()
            .size_full()
            .capture_any_mouse_down(cx.listener(move |this, _, window, cx| {
                let front = this.front.as_ref().map(|front| &front.profile);
                if front != Some(&key.profile) {
                    this.set_front(key.clone(), window, cx);
                }
            }))
            .child(content)
            .when(in_front, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(1.))
                        .bg(line),
                )
            })
    }

    /// A connection's menu item: show it beside the front one, or close the sides it is one of.
    pub(super) fn sides_entry(
        &self,
        shell: &WeakEntity<Self>,
        id: &ConnectionId,
    ) -> Option<MenuItem> {
        let shell = shell.clone();
        if self.sides.as_ref().is_some_and(|sides| sides.shows(&id.0)) {
            return Some(
                MenuItem::new("Close Side by Side")
                    .icon(IconName::Columns2)
                    .on_select(move |window, cx: &mut App| {
                        shell
                            .update(cx, |this, cx| this.toggle_sides(window, cx))
                            .ok();
                    }),
            );
        }
        let front = self.front.as_ref()?;
        let id = id.clone();
        (front.profile != id).then(|| {
            MenuItem::new("Show Beside")
                .icon(IconName::Columns2)
                .on_select(move |window, cx: &mut App| {
                    shell
                        .update(cx, |this, cx| this.show_beside(&id, window, cx))
                        .ok();
                })
        })
    }
}
