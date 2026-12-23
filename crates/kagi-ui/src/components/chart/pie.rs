//! Pie and donut charts.

use std::{f32::consts::TAU, rc::Rc, time::Instant};

use gpui::{
    App, ElementId, Entity, Hitbox, HitboxBehavior, Hsla, IntoElement, MouseMoveEvent, Pixels,
    Point, SharedString, StyleRefinement, TextAlign, Window, canvas, div, point, prelude::*, px,
};

use super::{
    ChartState, Common, Entry, TooltipRow, chart_state, common_builders, frame, legend,
    paint::{self, Text},
    reveal, set_anchors, tooltip,
};
use crate::theme::ActiveTheme;

/// How far a hovered slice grows past the others.
const POP: f32 = 6.;
/// Room kept around the pie for the pop and the glow.
const MARGIN: f32 = 8.;

/**
 * One slice of a [`PieChart`], or one bar of a [`super::RadialChart`]
 * (also exported as [`super::RadialBar`]).
 */
#[derive(Debug, Clone)]
pub struct PieSlice {
    pub(super) key: SharedString,
    pub(super) label: SharedString,
    pub(super) value: f64,
    pub(super) color: Option<Hsla>,
    pub(super) glow: bool,
}

impl PieSlice {
    /**
     * A slice identified by `key` (for selection), shown as `label`.
     * Negative and non-finite values count as zero.
     */
    #[must_use]
    pub fn new(key: impl Into<SharedString>, label: impl Into<SharedString>, value: f64) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            value: if value.is_finite() { value.max(0.) } else { 0. },
            color: None,
            glow: false,
        }
    }

    /// Overrides the color (default: the theme's `chart_1`..`chart_5`, by position).
    #[must_use]
    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Gives the slice a soft glow.
    #[must_use]
    pub fn glow(mut self) -> Self {
        self.glow = true;
        self
    }
}

/**
 * A pie chart, or a donut with [`PieChart::inner_radius`]. Hovering a
 * slice pops it out and shows its value.
 *
 * ```ignore
 * PieChart::new("browsers")
 *     .slice(PieSlice::new("chrome", "Chrome", 275.))
 *     .slice(PieSlice::new("safari", "Safari", 200.))
 *     .inner_radius(0.6)
 *     .center_label("475", "Visitors")
 * ```
 */
#[derive(IntoElement)]
pub struct PieChart {
    common: Common,
    slices: Vec<PieSlice>,
    inner_radius: f32,
    pad_angle: f32,
    labels: bool,
    center: Option<(SharedString, SharedString)>,
}

impl PieChart {
    /// An empty pie chart.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            common: Common::new(id.into()),
            slices: Vec::new(),
            inner_radius: 0.,
            pad_angle: 0.,
            labels: false,
            center: None,
        }
    }

    /// Adds a slice.
    #[must_use]
    pub fn slice(mut self, slice: PieSlice) -> Self {
        self.slices.push(slice);
        self
    }

    /**
     * Cuts a hole in the middle, as a fraction of the radius (`0.6` for a
     * typical donut). Default: `0`, a full pie.
     */
    #[must_use]
    pub fn inner_radius(mut self, fraction: f32) -> Self {
        self.inner_radius = fraction.clamp(0., 0.95);
        self
    }

    /// Leaves a gap of `degrees` between slices.
    #[must_use]
    pub fn pad_angle(mut self, degrees: f32) -> Self {
        self.pad_angle = degrees.clamp(0., 20.);
        self
    }

    /// Shows each slice's value beside it.
    #[must_use]
    pub fn labels(mut self, labels: bool) -> Self {
        self.labels = labels;
        self
    }

    /// Text in the hole of a donut: a large `value` over a muted `caption`.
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
        self.slices[ix]
            .color
            .unwrap_or_else(|| cx.theme().colors.chart(ix))
    }

    fn total(&self) -> f64 {
        self.slices.iter().map(|s| s.value).sum()
    }
}

impl Styled for PieChart {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.common.style
    }
}

impl RenderOnce for PieChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = chart_state(&self.common, window, cx);
        let entries: Vec<Entry> = (0..self.slices.len())
            .map(|ix| Entry {
                key: self.slices[ix].key.clone(),
                label: self.slices[ix].label.clone(),
                color: self.color(ix, cx),
            })
            .collect();

        let mut overlays = Vec::new();
        if let (Some((value, caption)), true, false) =
            (&self.center, self.inner_radius > 0., self.common.loading)
        {
            let theme = cx.theme();
            overlays.push(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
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
            let slice = &self.slices[ix];
            let row = TooltipRow {
                color: entries[ix].color,
                label: slice.label.clone(),
                value: self.common.format(slice.value),
                dim: false,
            };
            overlays.push(tooltip(None, vec![row], self.common.marker, current, cx));
        }

        let legend = (self.common.legend && !self.common.loading && !self.slices.is_empty())
            .then(|| legend(&self.common, &entries, state.clone(), cx).into_any_element());
        let chart = Rc::new(self);
        frame(
            &chart.common,
            &state,
            pie_canvas(chart.clone(), state.clone()),
            overlays,
            legend,
            cx,
        )
    }
}

#[derive(Clone, Copy)]
struct Disc {
    center: Point<f32>,
    outer: f32,
    inner: f32,
}

/**
 * Angles of each slice: `(start, end)` in radians clockwise from 12
 * o'clock, scaled by the reveal `progress`.
 */
fn angles(values: &[f64], progress: f32) -> Vec<(f32, f32)> {
    let total: f64 = values.iter().sum();
    let mut at = 0.;
    values
        .iter()
        .map(|v| {
            let sweep = if total > 0. {
                (*v / total) as f32 * TAU * progress
            } else {
                0.
            };
            let span = (at, at + sweep);
            at += sweep;
            span
        })
        .collect()
}

fn slice_at(disc: Disc, spans: &[(f32, f32)], position: Point<f32>) -> Option<usize> {
    let (dx, dy) = (position.x - disc.center.x, position.y - disc.center.y);
    let distance = (dx * dx + dy * dy).sqrt();
    if distance < disc.inner || distance > disc.outer + POP {
        return None;
    }
    // Clockwise from 12 o'clock, like the slices.
    let angle = (dx.atan2(-dy)).rem_euclid(TAU);
    spans.iter().position(|&(a, b)| angle >= a && angle < b)
}

fn sector(disc: Disc, outer: f32, a: f32, b: f32) -> Vec<Point<f32>> {
    paint::ring_sector(disc.center, disc.inner, outer, a, b)
}

#[allow(clippy::too_many_lines)] // Slices, glow, separators and labels.
fn pie_canvas(chart: Rc<PieChart>, state: Entity<ChartState>) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            let shown_at = state.update(cx, |state, _| {
                state.size = bounds.size;
                *state.shown_at.get_or_insert_with(Instant::now)
            });
            let (progress, revealing) = reveal(shown_at, cx);
            let text = Text::new(cx);
            let label_room = if chart.labels {
                f32::from(text.line_height) + 12.
            } else {
                0.
            };
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let outer = (width.min(height) / 2. - MARGIN - label_room).max(4.);
            let disc = Disc {
                center: point(
                    f32::from(bounds.left()) + width / 2.,
                    f32::from(bounds.top()) + height / 2.,
                ),
                outer,
                inner: outer * chart.inner_radius,
            };
            let colors = cx.theme().colors;

            let values: Vec<f64> = chart.slices.iter().map(|s| s.value).collect();
            let spans = angles(&values, progress);
            // The keyboard walks the slices; the tooltip sits mid-slice.
            let anchors: Vec<Point<f32>> = if chart.common.loading {
                Vec::new()
            } else {
                let r = f32::midpoint(disc.inner, disc.outer);
                angles(&values, 1.)
                    .into_iter()
                    .map(|(a, b)| {
                        let mid = f32::midpoint(a, b);
                        point(disc.center.x + r * mid.sin(), disc.center.y - r * mid.cos())
                    })
                    .collect()
            };
            set_anchors(&state, anchors, chart.slices.len(), bounds.origin, cx);
            let (hover, selected) = {
                let s = state.read(cx);
                (s.hover, s.selected.clone())
            };

            if chart.common.loading || chart.total() <= 0. {
                let pulse = if cx.reduce_motion() {
                    0.5
                } else {
                    let t = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0., |d| d.as_secs_f32());
                    0.5 + 0.5 * (t * 3.).sin()
                };
                let color = colors.muted_foreground.opacity(0.12 + 0.12 * pulse);
                paint::fill_polygon(&sector(disc, outer, 0., TAU), color, window);
                if chart.common.loading && !cx.reduce_motion() {
                    window.request_animation_frame();
                }
            } else {
                let pad = chart.pad_angle.to_radians();
                for (ix, &(a, b)) in spans.iter().enumerate() {
                    if b - a <= f32::EPSILON {
                        continue;
                    }
                    let (a, b) = if b - a > pad {
                        (a + pad / 2., b - pad / 2.)
                    } else {
                        (a, b)
                    };
                    let dim = selected
                        .as_ref()
                        .is_some_and(|key| *key != chart.slices[ix].key);
                    let color = chart.color(ix, cx).opacity(if dim { 0.3 } else { 1. });
                    let r = if hover == Some(ix) {
                        outer + POP
                    } else {
                        outer
                    };
                    if chart.slices[ix].glow {
                        for (grow, alpha) in [(6., 0.06), (4., 0.1), (2., 0.16)] {
                            paint::fill_polygon(
                                &sector(disc, r + grow, a, b),
                                color.opacity(alpha),
                                window,
                            );
                        }
                    }
                    let points = sector(disc, r, a, b);
                    paint::fill_polygon(&points, color, window);
                    // Separate touching slices with a thin background line.
                    if pad == 0. && spans.len() > 1 {
                        let mut outline = points.clone();
                        outline.push(points[0]);
                        paint::stroke(&outline, 1.5, colors.background, window);
                    }
                }
                if chart.labels && progress >= 1. {
                    let text = text.with_color(colors.foreground);
                    for (ix, &(a, b)) in spans.iter().enumerate() {
                        if b - a <= f32::EPSILON {
                            continue;
                        }
                        let mid = f32::midpoint(a, b);
                        let r = outer + POP + 6.;
                        let x = disc.center.x + r * mid.sin();
                        let y = disc.center.y - r * mid.cos();
                        let align = if mid.sin() >= 0.1 {
                            TextAlign::Left
                        } else if mid.sin() <= -0.1 {
                            TextAlign::Right
                        } else {
                            TextAlign::Center
                        };
                        let line = text.shape(&chart.common.format(chart.slices[ix].value), window);
                        let y = y - mid.cos() * f32::from(text.line_height) / 2.;
                        text.paint(&line, px(x), px(y), align, window, cx);
                    }
                }
            }
            if revealing {
                window.request_animation_frame();
            }
            // Hit-test the finished layout, not the animated one.
            listen(
                hitbox,
                disc,
                angles(&values, 1.),
                bounds.origin,
                state.clone(),
                window,
            );
        },
    )
    .size_full()
}

fn listen(
    hitbox: Hitbox,
    disc: Disc,
    spans: Vec<(f32, f32)>,
    origin: Point<Pixels>,
    state: Entity<ChartState>,
    window: &mut Window,
) {
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if !phase.bubble() {
            return;
        }
        let index = if hitbox.is_hovered(window) {
            let p = point(f32::from(event.position.x), f32::from(event.position.y));
            slice_at(disc, &spans, p)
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
    fn angles_split_the_circle_by_value() {
        let spans = angles(&[1., 1., 2.], 1.);
        assert!((spans[0].1 - TAU / 4.).abs() < 1e-5);
        assert!((spans[2].0 - TAU / 2.).abs() < 1e-5);
        assert!((spans[2].1 - TAU).abs() < 1e-5);
        assert_eq!(angles(&[0., 0.], 1.), vec![(0., 0.), (0., 0.)]);
    }

    #[test]
    fn hit_testing_follows_the_clock() {
        let disc = Disc {
            center: point(100., 100.),
            outer: 50.,
            inner: 20.,
        };
        let spans = angles(&[1., 1., 1., 1.], 1.);
        // 12 to 3 o'clock is the first quarter, then clockwise.
        assert_eq!(slice_at(disc, &spans, point(130., 70.)), Some(0));
        assert_eq!(slice_at(disc, &spans, point(130., 130.)), Some(1));
        assert_eq!(slice_at(disc, &spans, point(70., 130.)), Some(2));
        assert_eq!(slice_at(disc, &spans, point(70., 70.)), Some(3));
        assert_eq!(slice_at(disc, &spans, point(105., 100.)), None);
        assert_eq!(slice_at(disc, &spans, point(200., 100.)), None);
    }
}
