/*!
 * Shared builder traits and Lyra style helpers.
 *
 * Every component exposes the same vocabulary (`.small()`, `.disabled(true)`,
 * `.selected(true)`) through these traits, so APIs stay uniform.
 */

use std::time::{Duration, Instant};

use gpui::{
    Along, App, Axis, InteractiveElement, Pixels, Point, ScrollHandle, ScrollWheelEvent,
    StatefulInteractiveElement, Styled, TouchPhase, Window, point,
};

use crate::theme::{ActiveTheme, Radius, Size, ThemeColors};

/// Components that come in the [`Size`] scale.
pub trait Sizable: Sized {
    /// Sets the size.
    #[must_use]
    fn with_size(self, size: Size) -> Self;

    /// Shorthand for [`Size::XSmall`].
    #[must_use]
    fn xsmall(self) -> Self {
        self.with_size(Size::XSmall)
    }

    /// Shorthand for [`Size::Small`].
    #[must_use]
    fn small(self) -> Self {
        self.with_size(Size::Small)
    }

    /// Shorthand for [`Size::Large`].
    #[must_use]
    fn large(self) -> Self {
        self.with_size(Size::Large)
    }
}

/// Components that can be disabled.
pub trait Disableable {
    /// Disables interaction and dims the component.
    #[must_use]
    fn disabled(self, disabled: bool) -> Self;
}

/// Components with a selected / checked state.
pub trait Selectable {
    /// Marks the component as selected.
    #[must_use]
    fn selected(self, selected: bool) -> Self;
}

/// Opacity applied to disabled components.
pub const DISABLED_OPACITY: f32 = 0.5;

/// Lyra style helpers on top of GPUI's [`Styled`].
pub trait StyledExt: Styled + Sized {
    /// 1px border in the theme's container border color.
    #[must_use]
    fn lyra_border(self, cx: &App) -> Self {
        self.border_1().border_color(cx.theme().colors.border)
    }

    /**
     * Rounds corners by a step of the theme's radius scale. With the
     * default base radius of `0` this is a no-op, so the Lyra look stays
     * square. This is the only way components may round corners.
     */
    #[must_use]
    fn radius(self, step: Radius, cx: &App) -> Self {
        self.rounded(cx.theme().radius(step))
    }

    /// Height, horizontal padding and font size of a single-line control.
    #[must_use]
    fn control_size(self, size: Size) -> Self {
        self.h(size.control_height())
            .px(size.padding_x())
            .text_size(size.text_size())
    }

    /**
     * The theme's monospace family, for data and code laid out by
     * columns.
     */
    #[must_use]
    fn font_mono(self, cx: &App) -> Self {
        self.font_family(cx.theme().mono_font_family.clone())
    }

    /// Theme font family and base font size.
    #[must_use]
    fn lyra_text(self, cx: &App) -> Self {
        let theme = cx.theme();
        self.font_family(theme.font_family.clone())
            .text_size(theme.metrics.font_size)
    }
}

impl<E: Styled> StyledExt for E {}

/// Focus helpers for interactive elements.
pub trait FocusRingExt: InteractiveElement + Sized {
    /**
     * Shows the focus ring (border in `ring` color) on keyboard focus.
     *
     * The element must already have a 1px border (transparent is fine) so
     * focusing does not shift layout.
     */
    #[must_use]
    fn focus_ring(self, cx: &App) -> Self {
        let ring = cx.theme().colors.ring;
        self.focus_visible(move |style| style.border_color(ring))
    }
}

impl<E: InteractiveElement> FocusRingExt for E {}

/// A list row's two states, alike in every list.
pub trait RowStateExt: InteractiveElement + Styled + Sized {
    /**
     * Marks a `selected` row, which keeps its color under the pointer;
     * any other row tints on hover.
     */
    #[must_use]
    fn row_state(self, selected: bool, c: &ThemeColors) -> Self {
        self.row_state_unless(false, selected, c)
    }

    /**
     * [`Self::row_state`] for a list with disabled rows: a `disabled` row
     * can still show as selected, but never reacts to the pointer.
     */
    #[must_use]
    fn row_state_unless(self, disabled: bool, selected: bool, c: &ThemeColors) -> Self {
        let hover = c.element_hover;
        if selected {
            self.bg(c.element_selected).text_color(c.accent_foreground)
        } else if disabled {
            self
        } else {
            self.hover(move |s| s.bg(hover))
        }
    }
}

impl<E: InteractiveElement + Styled> RowStateExt for E {}

/**
 * Scroll helpers for scroll containers.
 *
 * GPUI gives each wheel event to every scroll container under the pointer,
 * so a list inside a scrolling page moves both. These keep the wheel in the
 * innermost container that can scroll that way.
 */
pub trait ScrollContainExt: StatefulInteractiveElement + Sized {
    /**
     * Tracks the scroll with `handle` (like `track_scroll`) and stops wheel
     * events from also scrolling the containers around this one, as long as
     * this one has room to scroll along the wheel's axis. A container whose
     * content fits lets the wheel through.
     */
    #[must_use]
    fn contain_scroll(self, handle: &ScrollHandle) -> Self {
        let max = handle.clone();
        self.track_scroll(handle)
            .on_scroll_wheel(move |event, window, cx| {
                contain_wheel(event, max.max_offset(), window, cx);
            })
    }
}

impl<E: StatefulInteractiveElement> ScrollContainExt for E {}

/**
 * Stops `event` from reaching outer scroll containers when a container
 * with `max_offset` of scroll room can move along the wheel's main axis.
 * Call it from the container's own wheel listener: those run after its
 * scrolling (and its children's), so the container itself still moves.
 */
pub(crate) fn contain_wheel(
    event: &ScrollWheelEvent,
    max_offset: Point<Pixels>,
    window: &Window,
    cx: &mut App,
) {
    let delta = event.delta.pixel_delta(window.line_height());
    let axis = if delta.y.abs() >= delta.x.abs() {
        Axis::Vertical
    } else {
        Axis::Horizontal
    };
    contain_axis(axis, max_offset, cx);
}

/// [`contain_wheel`] for a container that knows the axis it moved along.
pub(crate) fn contain_axis(axis: Axis, max_offset: Point<Pixels>, cx: &mut App) {
    if max_offset.along(axis) > Pixels::ZERO {
        cx.stop_propagation();
    }
}

/// A pause this long between wheel events ends a swipe.
const SWIPE_PAUSE: Duration = Duration::from_millis(100);

/// How much of the travel so far still counts at the next event.
const TRAVEL_KEPT: f32 = 0.8;

/// How far the other direction must outweigh a swipe's own to take over.
const TURN: f32 = 1.9;

/**
 * Keeps a swipe going one way. A trackpad's swipe drifts sideways, and
 * picking the axis event by event makes the content stop and jolt; this
 * picks it from the recent travel and holds it, through the momentum after
 * the fingers lift too, until the swipe clearly turns. GPUI's own lock,
 * `OngoingScroll`, stays on the wrong axis through a slow swipe and lets
 * both go after a turn.
 */
#[derive(Default)]
pub(crate) struct SwipeAxis {
    axis: Option<Axis>,
    travel: Point<f32>,
    last: Option<Instant>,
}

impl SwipeAxis {
    /// The axis the swipe moves along, given its next wheel event.
    pub(crate) fn follow(&mut self, delta: Point<Pixels>, phase: TouchPhase) -> Axis {
        self.follow_at(delta, phase, Instant::now())
    }

    fn follow_at(&mut self, delta: Point<Pixels>, phase: TouchPhase, now: Instant) -> Axis {
        let paused = self
            .last
            .is_none_or(|last| now.duration_since(last) >= SWIPE_PAUSE);
        if paused || phase == TouchPhase::Started {
            *self = Self::default();
        }
        self.last = Some(now);
        self.travel = point(
            self.travel.x * TRAVEL_KEPT + f32::from(delta.x.abs()),
            self.travel.y * TRAVEL_KEPT + f32::from(delta.y.abs()),
        );
        let Point { x, y } = self.travel;
        let axis = match self.axis {
            Some(Axis::Vertical) if x > y * TURN => Axis::Horizontal,
            Some(Axis::Horizontal) if y > x * TURN => Axis::Vertical,
            Some(axis) => axis,
            None if x > y => Axis::Horizontal,
            None => Axis::Vertical,
        };
        // An event that moves nothing (fingers resting) decides nothing.
        if x > 0. || y > 0. {
            self.axis = Some(axis);
        }
        axis
    }
}

#[cfg(test)]
mod swipe_tests {
    use gpui::px;

    use super::*;

    fn follow(swipe: &mut SwipeAxis, at: Instant, deltas: &[(f32, f32)]) -> Vec<Axis> {
        deltas
            .iter()
            .map(|&(x, y)| swipe.follow_at(point(px(x), px(y)), TouchPhase::Moved, at))
            .collect()
    }

    #[test]
    fn a_drifting_swipe_keeps_its_axis() {
        let deltas = [(-1., -8.), (-6., -5.), (-2., -9.), (-7., -6.), (-2., -1.)];
        let axes = follow(&mut SwipeAxis::default(), Instant::now(), &deltas);
        assert_eq!(axes, [Axis::Vertical; 5]);
    }

    #[test]
    fn a_slow_swipe_recovers_from_a_sideways_first_event() {
        let deltas = [(-1., 0.), (0., -2.), (0., -2.)];
        let axes = follow(&mut SwipeAxis::default(), Instant::now(), &deltas);
        assert_eq!(axes, [Axis::Horizontal, Axis::Vertical, Axis::Vertical]);
    }

    #[test]
    fn a_clear_turn_a_pause_and_a_new_touch_change_the_axis() {
        let now = Instant::now();
        let mut swipe = SwipeAxis::default();
        assert_eq!(follow(&mut swipe, now, &[(0., -9.)]), [Axis::Vertical]);
        let turned = follow(&mut swipe, now, &[(-20., 0.), (-20., 0.)]);
        assert_eq!(turned, [Axis::Horizontal; 2]);
        let later = now + SWIPE_PAUSE;
        assert_eq!(follow(&mut swipe, later, &[(0., -1.)]), [Axis::Vertical]);
        let touch = swipe.follow_at(point(px(-1.), px(0.)), TouchPhase::Started, later);
        assert_eq!(touch, Axis::Horizontal);
    }
}
