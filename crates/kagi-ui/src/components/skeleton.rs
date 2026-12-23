//! Skeleton: a pulsing placeholder for loading content.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ElementId, IntoElement, StyleRefinement, Window,
    bounce, div, ease_in_out, prelude::*,
};

use crate::styled::StyledExt;
use crate::theme::{ActiveTheme, Radius};

/**
 * A loading placeholder. Size it with the usual style methods.
 *
 * ```ignore
 * Skeleton::new("avatar").size_8()
 * ```
 */
#[derive(IntoElement)]
pub struct Skeleton {
    id: ElementId,
    style: StyleRefinement,
}

impl Skeleton {
    /// Creates a skeleton block.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for Skeleton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Skeleton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut block = div().bg(cx.theme().colors.muted).radius(Radius::Md, cx);
        // Merge, don't replace: the caller sets size, we keep the fill.
        block.style().refine(&self.style);
        pulse(self.id, block, cx)
    }
}

/**
 * `element` fading in and out as every skeleton does; still with reduced
 * motion.
 */
pub(crate) fn pulse<E: IntoElement + Styled + 'static>(
    id: impl Into<ElementId>,
    element: E,
    cx: &App,
) -> AnyElement {
    if cx.reduce_motion() {
        return element.into_any_element();
    }
    element
        .with_animation(
            id,
            Animation::new(Duration::from_secs(2))
                .repeat()
                .with_easing(bounce(ease_in_out)),
            |this, delta| this.opacity(1.0 - delta * 0.5),
        )
        .into_any_element()
}
