//! A table whose rows arrive on their own (a broker's messages): reloaded quietly while Live is on.

use std::time::Duration;

use gpui::{Context, IntoElement, Task, Window, prelude::*};
use ui::prelude::*;

use super::TableTab;

const EVERY: Duration = Duration::from_millis(750);

/// The tab's live state.
pub(super) struct Live {
    /// Whether arrivals reload the page.
    pub(super) on: bool,
    /// The session's count when the shown page was read.
    seen: u64,
    /// The session's count when last looked at.
    now: u64,
    /// A tab not drawn since the last look isn't read again.
    drawn: bool,
    _poll: Task<()>,
}

impl TableTab {
    /// Starts following arrivals, where the session has them.
    pub(super) fn follow_arrivals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = &self.source;
        let Some(count) = self
            .session
            .arrivals_for(Some(&source.namespace), &source.table.name)
        else {
            return;
        };
        let poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                if this.update_in(cx, Self::look_at_arrivals).is_err() {
                    break;
                }
            }
        });
        self.live = Some(Live {
            on: true,
            seen: count,
            now: count,
            drawn: true,
            _poll: poll,
        });
    }

    /// Notes the session's count as the page read now shows it.
    pub(super) fn note_read(&mut self) {
        let count = self.session.arrivals();
        if let (Some(live), Some(count)) = (self.live.as_mut(), count) {
            live.seen = count;
            live.now = count;
        }
    }

    /// Notes the tab was drawn.
    pub(super) fn note_drawn(&mut self) {
        if let Some(live) = self.live.as_mut() {
            live.drawn = true;
        }
    }

    fn look_at_arrivals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(count) = self.session.arrivals() else {
            return;
        };
        let pending = self.editing.as_ref().is_some_and(|e| !e.changes.is_empty());
        let busy = self.is_busy() || self.load_task.is_some() || pending;
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let changed = live.now != count;
        live.now = count;
        if live.on && live.drawn && count != live.seen && !busy {
            live.drawn = false;
            self.reload_quietly(window, cx);
        } else if changed && !live.on {
            cx.notify();
        }
    }

    /// The Live switch, saying how many arrived while paused.
    pub(super) fn render_live(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let live = self.live.as_ref()?;
        let waiting = live.now.saturating_sub(live.seen);
        let label = if live.on || waiting == 0 {
            if live.on { "Live" } else { "Paused" }.to_owned()
        } else {
            format!("Paused \u{b7} {waiting} new")
        };
        Some(
            Button::new("live")
                .icon(if live.on {
                    IconName::CircleStop
                } else {
                    IconName::Play
                })
                .label(label)
                .outline()
                .xsmall()
                .when(live.on, Button::secondary)
                .tooltip(if live.on {
                    "New messages show as they arrive; pause to read the page as it is"
                } else {
                    "Show new messages as they arrive"
                })
                .on_click(cx.listener(|this, _, window, cx| this.toggle_live(window, cx))),
        )
    }

    fn toggle_live(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        live.on = !live.on;
        let behind = live.on && live.now != live.seen;
        if behind {
            self.reload_quietly(window, cx);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn pause_live(&mut self) {
        if let Some(live) = self.live.as_mut() {
            live.on = false;
        }
    }

    #[cfg(test)]
    pub fn resume_live(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.live.as_ref().is_some_and(|live| !live.on) {
            self.toggle_live(window, cx);
        }
    }

    #[cfg(test)]
    pub fn select_page_row(&self, row: usize, cx: &mut Context<Self>) {
        if let Some(grid) = &self.grid {
            grid.update(cx, |grid, cx| {
                grid.select_row(row, false, cx);
            });
        }
    }

    #[cfg(test)]
    pub fn selected_page_row(&self, cx: &gpui::App) -> Option<usize> {
        self.grid.as_ref()?.read(cx).selected_row()
    }
}
