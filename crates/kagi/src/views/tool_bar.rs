//! The strip along the top of a tab.

use gpui::{App, Div, Stateful, div, prelude::*};
use ui::prelude::*;

/// An empty top strip; narrow, as in a split, its controls scroll rather than clip.
pub fn tool_bar(id: &'static str, cx: &App) -> Stateful<Div> {
    div()
        .id(id)
        .overflow_x_scroll()
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .h(cx.theme().bar_height(Size::Medium))
        .px_2()
        .border_b_1()
        .border_color(cx.theme().colors.border)
}
