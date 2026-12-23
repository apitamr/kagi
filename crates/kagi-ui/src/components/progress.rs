//! Progress: a horizontal bar showing how much of a task is done.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, App, ElementId, IntoElement, Pixels, Window, div, ease_in_out,
    prelude::*, px, relative,
};

use crate::styled::{Sizable, StyledExt};
use crate::theme::{ActiveTheme, Radius, Size};

const SWEEP: Duration = Duration::from_millis(1400);
/// Width of the indeterminate segment, as a fraction of the track.
const SEGMENT: f32 = 0.4;

/**
 * A progress bar. Determinate with [`Progress::value`] (a fraction from
 * `0.0` to `1.0`), or indeterminate while the amount of work is unknown.
 *
 * ```ignore
 * Progress::new("upload").value(0.42)
 * Progress::new("sync").indeterminate()
 * ```
 */
#[derive(IntoElement)]
pub struct Progress {
    id: ElementId,
    value: Option<f32>,
    size: Size,
}

impl Progress {
    /// Creates an empty (0%) progress bar.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            value: Some(0.0),
            size: Size::Medium,
        }
    }

    /// Sets the completed fraction, clamped to `0.0..=1.0`. NaN counts as 0.
    #[must_use]
    pub fn value(mut self, value: f32) -> Self {
        self.value = Some(if value.is_nan() {
            0.0
        } else {
            value.clamp(0.0, 1.0)
        });
        self
    }

    /// Shows a looping segment instead of a value.
    #[must_use]
    pub fn indeterminate(mut self) -> Self {
        self.value = None;
        self
    }

    /// The completed fraction, or `None` when indeterminate.
    #[must_use]
    pub fn fraction(&self) -> Option<f32> {
        self.value
    }

    fn height(&self) -> Pixels {
        match self.size {
            Size::XSmall => px(2.),
            Size::Small => px(4.),
            Size::Medium => px(8.),
            Size::Large => px(12.),
        }
    }
}

impl Sizable for Progress {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for Progress {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors;
        let indicator = div().h_full().bg(c.primary).radius(Radius::Full, cx);
        let track = div()
            .id(self.id.clone())
            .relative()
            .w_full()
            .h(self.height())
            .flex_none()
            .overflow_hidden()
            .bg(c.primary.opacity(0.2))
            .radius(Radius::Full, cx);

        match self.value {
            Some(value) => track.child(indicator.w(relative(value))),
            /*
             * A repeating animation rests on its first frame, which would
             * leave the segment off-screen; park it mid-track instead.
             */
            None if cx.reduce_motion() => track.child(
                indicator
                    .absolute()
                    .top_0()
                    .w(relative(SEGMENT))
                    .left(relative((1.0 - SEGMENT) / 2.0)),
            ),
            None => track.child(
                indicator
                    .absolute()
                    .top_0()
                    .w(relative(SEGMENT))
                    .left(relative(-SEGMENT))
                    .with_animation(
                        self.id,
                        Animation::new(SWEEP).repeat().with_easing(ease_in_out),
                        |this, delta| this.left(relative(-SEGMENT + delta * (1.0 + SEGMENT))),
                    ),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_is_clamped() {
        assert_eq!(Progress::new("p").value(1.5).fraction(), Some(1.0));
        assert_eq!(Progress::new("p").value(-0.2).fraction(), Some(0.0));
        assert_eq!(Progress::new("p").value(f32::NAN).fraction(), Some(0.0));
        assert_eq!(Progress::new("p").indeterminate().fraction(), None);
    }
}
