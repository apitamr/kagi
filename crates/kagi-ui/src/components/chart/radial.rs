//! Radial bar charts: concentric arcs, full circle or semicircle.

use std::{
    f32::consts::{PI, TAU},
    rc::Rc,
    time::Instant,
};

use gpui::{
    App, ElementId, Entity, Hitbox, HitboxBehavior, Hsla, IntoElement, MouseMoveEvent, Pixels,
    Point, SharedString, StyleRefinement, Window, canvas, div, point, prelude::*, px,
};

use super::{
    ChartState, Common, Entry, PieSlice, TooltipRow, chart_state, common_builders, frame, legend,
    paint, reveal, set_anchors, tooltip,
};
use crate::theme::ActiveTheme;

/// One bar of a [`RadialChart`]: a key, a label and a value.
pub type RadialBar = PieSlice;

/// The arc a [`RadialChart`] sweeps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RadialShape {
    /// A full circle, clockwise from 12 o'clock.
    #[default]
    Full,
    /// The top half, from 9 o'clock to 3 o'clock.
    Semi,
}

/// Share of each ring's width left as a gap.
const RING_GAP: f32 = 0.25;
/// Room kept around the rings for the glow.
const MARGIN: f32 = 6.;

/**
 * A radial bar chart: each bar is a ring whose arc is its share of
 * [`RadialChart::max`] (by default the largest value), over a muted
 * track. The first bar is the innermost.
 *
 * ```ignore
 * RadialChart::new("goals")
 *     .bar(RadialBar::new("steps", "Steps", 7_800.))
 *     .bar(RadialBar::new("sleep", "Sleep", 6.5))
 *     .max(10_000.)
 *     .shape(RadialShape::Semi)
 * ```
 */
#[derive(IntoElement)]
pub struct RadialChart {
    common: Common,
    bars: Vec<RadialBar>,
    shape: RadialShape,
    max: Option<f64>,
    inner_radius: f32,
    track: bool,
    center: Option<(SharedString, SharedString)>,
}

impl RadialChart {
    /// An empty radial chart.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            common: Common::new(id.into()),
            bars: Vec::new(),
            shape: RadialShape::default(),
            max: None,
            inner_radius: 0.3,
            track: true,
            center: None,
        }
    }

    /// Adds a bar, outside the ones before it.
    #[must_use]
    pub fn bar(mut self, bar: RadialBar) -> Self {
        self.bars.push(bar);
        self
    }

    /// Full circle (default) or the top half.
    #[must_use]
    pub fn shape(mut self, shape: RadialShape) -> Self {
        self.shape = shape;
        self
    }

    /**
     * The value a full sweep stands for (default: the largest value, so
     * the largest bar fills its arc).
     */
    #[must_use]
    pub fn max(mut self, max: f64) -> Self {
        self.max = (max.is_finite() && max > 0.).then_some(max);
        self
    }

    /// The empty middle, as a fraction of the radius (default `0.3`).
    #[must_use]
    pub fn inner_radius(mut self, fraction: f32) -> Self {
        self.inner_radius = fraction.clamp(0., 0.9);
        self
    }

    /// Shows the muted track behind each bar (default: on).
    #[must_use]
    pub fn track(mut self, track: bool) -> Self {
        self.track = track;
        self
    }

    /// Text in the middle: a large `value` over a muted `caption`.
    #[must_use]
    pub fn center_label(
        mut self,
        value: impl Into<SharedString>,
        caption: impl Into<SharedString>,
    ) -> Self {
        self.center = Some((value.into(), caption.into()));
        self
    }

    common_builders!(common);

    fn color(&self, ix: usize, cx: &App) -> Hsla {
        self.bars[ix]
            .color
            .unwrap_or_else(|| cx.theme().colors.chart(ix))
    }

    fn full_value(&self) -> f64 {
        self.max
            .unwrap_or_else(|| self.bars.iter().map(|b| b.value).fold(0., f64::max))
    }
}

impl Styled for RadialChart {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.common.style
    }
}

impl RenderOnce for RadialChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = chart_state(&self.common, window, cx);
        let entries: Vec<Entry> = (0..self.bars.len())
            .map(|ix| Entry {
                key: self.bars[ix].key.clone(),
                label: self.bars[ix].label.clone(),
                color: self.color(ix, cx),
            })
            .collect();

        let mut overlays = Vec::new();
        if let (Some((value, caption)), false) = (&self.center, self.common.loading) {
            let theme = cx.theme();
            let semi = self.shape == RadialShape::Semi;
            overlays.push(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .when(semi, |this| this.justify_end().pb(px(MARGIN)))
                    .when(!semi, gpui::Styled::justify_center)
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.colors.foreground)
                            .child(value.clone()),
                    )
                    .child(
                        div()
                            .text_size(theme.metrics.font_size_sm)
                            .text_color(theme.colors.muted_foreground)
                            .child(caption.clone()),
                    )
                    .into_any_element(),
            );
        }
        let current = state.read(cx);
        if let Some(ix) = current
            .hover
            .filter(|_| self.common.tooltip && !self.common.loading)
        {
            let bar = &self.bars[ix];
            let row = TooltipRow {
                color: entries[ix].color,
                label: bar.label.clone(),
                value: self.common.format(bar.value),
                dim: false,
            };
            overlays.push(tooltip(None, vec![row], self.common.marker, current, cx));
        }

        let legend = (self.common.legend && !self.common.loading && !self.bars.is_empty())
            .then(|| legend(&self.common, &entries, state.clone(), cx).into_any_element());
        let chart = Rc::new(self);
        frame(
            &chart.common,
            &state,
            radial_canvas(chart.clone(), state.clone()),
            overlays,
            legend,
            cx,
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct Rings {
    center: Point<f32>,
    inner: f32,
    outer: f32,
    count: usize,
    /// Start angle and full sweep, radians clockwise from 12 o'clock.
    start: f32,
    sweep: f32,
}

impl Rings {
    fn new(
        shape: RadialShape,
        origin: Point<f32>,
        width: f32,
        height: f32,
        count: usize,
        inner: f32,
    ) -> Self {
        let (center, outer, start, sweep) = match shape {
            RadialShape::Full => (
                point(origin.x + width / 2., origin.y + height / 2.),
                (width.min(height) / 2. - MARGIN).max(4.),
                0.,
                TAU,
            ),
            RadialShape::Semi => (
                point(origin.x + width / 2., origin.y + height - MARGIN),
                (width / 2.).min(height - MARGIN * 2.).max(4.) - MARGIN,
                -PI / 2.,
                PI,
            ),
        };
        Self {
            center,
            inner: outer * inner,
            outer,
            count,
            start,
            sweep,
        }
    }

    /// Inner and outer radius of ring `ix` (0 innermost).
    fn ring(&self, ix: usize) -> (f32, f32) {
        let band = (self.outer - self.inner) / self.count.max(1) as f32;
        let r0 = self.inner + band * ix as f32;
        (r0 + band * RING_GAP / 2., r0 + band * (1. - RING_GAP / 2.))
    }

    fn ring_at(&self, position: Point<f32>) -> Option<usize> {
        let (dx, dy) = (position.x - self.center.x, position.y - self.center.y);
        let distance = (dx * dx + dy * dy).sqrt();
        let angle = dx.atan2(-dy);
        // Within the swept arc (the semicircle's lower half is empty).
        let offset = (angle - self.start).rem_euclid(TAU);
        if offset > self.sweep + 1e-4 {
            return None;
        }
        (0..self.count).find(|&ix| {
            let (a, b) = self.ring(ix);
            distance >= a && distance <= b
        })
    }
}

#[allow(clippy::too_many_lines)] // Tracks, bars, glow, anchors and hover.
fn radial_canvas(chart: Rc<RadialChart>, state: Entity<ChartState>) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            let shown_at = state.update(cx, |state, _| {
                state.size = bounds.size;
                *state.shown_at.get_or_insert_with(Instant::now)
            });
            let (progress, revealing) = reveal(shown_at, cx);
            let colors = cx.theme().colors;
            let loading = chart.common.loading;
            let count = if loading { 3 } else { chart.bars.len() };
            let rings = Rings::new(
                chart.shape,
                point(f32::from(bounds.left()), f32::from(bounds.top())),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
                count,
                chart.inner_radius,
            );
            let (hover, selected) = {
                let s = state.read(cx);
                (s.hover, s.selected.clone())
            };
            let full = chart.full_value();
            // The keyboard walks the rings; the tooltip sits at each bar's end.
            let anchors: Vec<Point<f32>> = if loading {
                Vec::new()
            } else {
                chart
                    .bars
                    .iter()
                    .enumerate()
                    .map(|(ix, bar)| {
                        let (r0, r1) = rings.ring(ix);
                        let r = f32::midpoint(r0, r1);
                        let fraction = if full > 0. {
                            (bar.value / full).clamp(0., 1.) as f32
                        } else {
                            0.
                        };
                        let angle = rings.start + rings.sweep * fraction;
                        point(
                            rings.center.x + r * angle.sin(),
                            rings.center.y - r * angle.cos(),
                        )
                    })
                    .collect()
            };
            set_anchors(&state, anchors, chart.bars.len(), bounds.origin, cx);
            let track = colors.muted;
            for ix in 0..count {
                let (r0, r1) = rings.ring(ix);
                let whole = paint::ring_sector(
                    rings.center,
                    r0,
                    r1,
                    rings.start,
                    rings.start + rings.sweep,
                );
                if loading {
                    let pulse = if cx.reduce_motion() {
                        0.5
                    } else {
                        let t = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0., |d| d.as_secs_f32());
                        0.5 + 0.5 * (t * 3.).sin()
                    };
                    let color = colors.muted_foreground.opacity(0.12 + 0.12 * pulse);
                    paint::fill_polygon(&whole, color, window);
                    continue;
                }
                if chart.track {
                    paint::fill_polygon(&whole, track, window);
                }
                let bar = &chart.bars[ix];
                let fraction = if full > 0. {
                    (bar.value / full).clamp(0., 1.) as f32
                } else {
                    0.
                };
                if fraction <= 0. {
                    continue;
                }
                let dim = selected.as_ref().is_some_and(|key| *key != bar.key)
                    || hover.is_some_and(|h| h != ix);
                let color = chart.color(ix, cx).opacity(if dim { 0.35 } else { 1. });
                let end = rings.start + rings.sweep * fraction * progress;
                if bar.glow {
                    for (grow, alpha) in [(4., 0.05), (2.5, 0.08), (1., 0.12)] {
                        let glow = paint::ring_sector(
                            rings.center,
                            r0 - grow,
                            r1 + grow,
                            rings.start,
                            end,
                        );
                        paint::fill_polygon(&glow, color.opacity(alpha), window);
                    }
                }
                let arc = paint::ring_sector(rings.center, r0, r1, rings.start, end);
                paint::fill_polygon(&arc, color, window);
            }
            if revealing || (loading && !cx.reduce_motion()) {
                window.request_animation_frame();
            }
            listen(hitbox, rings, bounds.origin, state.clone(), window);
        },
    )
    .size_full()
}

fn listen(
    hitbox: Hitbox,
    rings: Rings,
    origin: Point<Pixels>,
    state: Entity<ChartState>,
    window: &mut Window,
) {
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if !phase.bubble() {
            return;
        }
        let index = if hitbox.is_hovered(window) {
            rings.ring_at(point(
                f32::from(event.position.x),
                f32::from(event.position.y),
            ))
        } else {
            None
        };
        let pointer = event.position - origin;
        let changed = state.update(cx, |state, _| {
            let changed = state.hover != index || (index.is_some() && state.pointer != pointer);
            state.hover = index;
            state.pointer = pointer;
            changed
        });
        if changed {
            window.refresh();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_stack_outward_with_gaps() {
        let rings = Rings::new(RadialShape::Full, point(0., 0.), 212., 212., 2, 0.);
        assert!((rings.outer - 100.).abs() < 1e-3);
        let (a0, b0) = rings.ring(0);
        let (a1, b1) = rings.ring(1);
        assert!(a0 > 0. && b0 < a1 && b1 < 100.);
        assert_eq!(
            rings.ring_at(point(106., 106. - f32::midpoint(a0, b0))),
            Some(0)
        );
        assert_eq!(
            rings.ring_at(point(106., 106. + f32::midpoint(a1, b1))),
            Some(1)
        );
        assert_eq!(rings.ring_at(point(106., 106.)), None);
    }

    #[test]
    fn a_semicircle_ignores_its_empty_half() {
        let rings = Rings::new(RadialShape::Semi, point(0., 0.), 200., 120., 1, 0.5);
        let (a, b) = rings.ring(0);
        let mid = f32::midpoint(a, b);
        let top = point(rings.center.x, rings.center.y - mid);
        let below = point(rings.center.x, rings.center.y + mid);
        assert_eq!(rings.ring_at(top), Some(0));
        assert_eq!(rings.ring_at(below), None);
    }
}
