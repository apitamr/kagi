//! The sidebar sliding out of the way and back.

use std::time::{Duration, Instant};

use gpui::{
    Context, Div, IntoElement, Pixels, Window, div, ease_out_quint, prelude::*, px, relative,
};
use ui::prelude::*;

use super::{SIDEBAR_SIZE, Shell};
use crate::windows::window_options::TITLE_BAR;

const TAKES: Duration = Duration::from_millis(220);

/// A slide on its way.
pub(super) struct Slide {
    /// How much of the sidebar showed as it began: one turned around midway goes on from there.
    from: f32,
    began: Instant,
}

impl Shell {
    /// Hides or shows the sidebar, sliding unless the system asks for less motion.
    pub(super) fn hide_sidebar(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden != self.sidebar_hidden {
            self.sidebar_slide = (!cx.reduce_motion()).then(|| Slide {
                from: self.sidebar_shown(),
                began: Instant::now(),
            });
            self.sidebar_hidden = hidden;
        }
        cx.notify();
    }

    /// How much of the sidebar shows, from 0 to 1.
    pub(super) fn sidebar_shown(&self) -> f32 {
        let to = if self.sidebar_hidden { 0. } else { 1. };
        self.sidebar_slide.as_ref().map_or(to, |slide| {
            let gone = slide.began.elapsed().as_secs_f32() / TAKES.as_secs_f32();
            slide.from + (to - slide.from) * ease_out_quint()(gone.min(1.))
        })
    }

    /// How much of the sidebar this frame shows, asking for the next one; `None` once it rests.
    pub(super) fn follow_slide(&mut self, window: &Window) -> Option<f32> {
        self.sidebar_slide
            .take_if(|slide| slide.began.elapsed() >= TAKES);
        self.sidebar_slide.as_ref()?;
        window.request_animation_frame();
        Some(self.sidebar_shown())
    }

    /// How much of the window the sidebar takes at rest.
    pub(super) fn sidebar_share(&self) -> f32 {
        self.sidebar_sizes.first().unwrap_or(&SIDEBAR_SIZE) / 100.
    }

    /// The room the main title bar leaves for the window's and the sidebar's buttons, which stay put while the sidebar slides from under them.
    pub(super) fn slide_inset(&self, window: &Window) -> Option<Pixels> {
        self.sidebar_slide.as_ref()?;
        // As wide as those buttons are beside the connection's name with the sidebar hidden.
        let scale = ui::theme::ui_scale();
        let buttons = if cfg!(target_os = "macos") {
            ui::TRAFFIC_LIGHT_PADDING + px(69. * scale)
        } else {
            px(85. * scale)
        };
        let sidebar = window.viewport_size().width * self.sidebar_share() * self.sidebar_shown();
        Some((buttons - sidebar).max(px(8. * scale)))
    }

    /// The sidebar with `shown` of it in view, uncovered or covered from its right, and `main` taking the rest.
    pub(super) fn render_slide(
        &self,
        shown: f32,
        main: Div,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = cx.theme().colors;
        let share = self.sidebar_share();
        // Laid out as wide as it rests, so nothing in it moves or wraps.
        let sidebar = div()
            .w(window.viewport_size().width * share)
            .h_full()
            .flex()
            .flex_col()
            .bg(c.panel)
            .child(div().flex_none().h(TITLE_BAR + px(1.)))
            .child(div().flex_1().min_h_0().child(self.render_sidebar(cx)));
        div()
            .relative()
            .size_full()
            .flex()
            .child(
                div()
                    .debug_selector(|| "sidebar-slide".into())
                    .flex_none()
                    .h_full()
                    .w(relative(share * shown))
                    .overflow_hidden()
                    .border_r_1()
                    .border_color(c.border)
                    .child(sidebar),
            )
            .child(div().flex_1().min_w_0().h_full().child(main))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .child(self.render_sidebar_buttons(cx)),
            )
    }
}
