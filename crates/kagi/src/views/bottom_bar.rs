//! The strip along the bottom of the sidebar and of every tab.

use gpui::{App, Div, div, prelude::*};
use ui::prelude::*;

/// How tall the bottom strips are: all alike, as one divider runs under the whole window.
pub const BOTTOM_BAR: Size = Size::Small;

/// An empty bottom strip, on the sidebar's fill.
pub fn bottom_bar(cx: &App) -> Div {
    let theme = cx.theme();
    let c = theme.colors;
    div()
        .flex()
        .flex_none()
        .items_center()
        .overflow_hidden()
        .h(theme.bar_height(BOTTOM_BAR))
        .px_2()
        .border_t_1()
        .border_color(c.border)
        .bg(c.panel)
        .text_size(theme.metrics.font_size)
        .text_color(c.muted_foreground)
}
