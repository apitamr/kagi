//! Separator.

use gpui::{App, Axis, IntoElement, Window, div, prelude::*, px};

use crate::theme::ActiveTheme;

/// A 1px divider line.
#[derive(IntoElement)]
pub struct Separator {
    axis: Axis,
}

impl Separator {
    /// A full-width horizontal line.
    #[must_use]
    pub fn horizontal() -> Self {
        Self {
            axis: Axis::Horizontal,
        }
    }

    /// A full-height vertical line.
    #[must_use]
    pub fn vertical() -> Self {
        Self {
            axis: Axis::Vertical,
        }
    }
}

impl RenderOnce for Separator {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let line = div().flex_none().bg(cx.theme().colors.border);
        match self.axis {
            Axis::Horizontal => line.w_full().h(px(1.)),
            Axis::Vertical => line.h_full().w(px(1.)),
        }
    }
}
