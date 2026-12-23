/*!
 * Line, area and bar charts: categories along one axis, values along the
 * other.
 */

use std::{rc::Rc, time::Instant};

use gpui::{
    App, Background, Bounds, Corners, ElementId, Entity, Hitbox, HitboxBehavior, Hsla, IntoElement,
    MouseMoveEvent, Pixels, Point, ShapedLine, SharedString, StyleRefinement, TextAlign, Window,
    canvas, fill, linear_color_stop, linear_gradient, pattern_slash, point, prelude::*, px, size,
};

use super::{
    AreaFill, ChartState, Common, Curve, Entry, Series, Stacking, StrokeStyle, TooltipRow,
    chart_state, common_builders, curve, frame, legend,
    paint::{self, Text},
    reveal,
    scale::{self, Scale},
    set_anchors, tooltip,
};
use crate::theme::{ActiveTheme, Radius};

/// How bars are filled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BarVariant {
    /// Solid color.
    #[default]
    Default,
    /// The color fading toward the baseline.
    Gradient,
    /// Diagonal hatching over a faint tint.
    Hatched,
    /// Split lengthwise: a solid half and a lighter half.
    Duotone,
    /// [`BarVariant::Duotone`] with the halves swapped.
    DuotoneReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Line,
    Area,
    Bar,
    Composed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Bar,
    Line,
}

/// Share of a band left empty around a bar group.
const BAND_GAP: f32 = 0.2;
const BAR_GAP: f32 = 4.;
const LABEL_GAP: f32 = 8.;
/// Value-axis intervals to aim for.
const TICKS: usize = 4;

#[derive(Clone)]
#[allow(clippy::struct_excessive_bools)] // Independent display options.
struct Cartesian {
    common: Common,
    kind: Kind,
    categories: Vec<SharedString>,
    series: Vec<Series>,
    /// How each series is drawn, in step with `series`.
    marks: Vec<Mark>,
    curve: Curve,
    stroke: StrokeStyle,
    stroke_width: f32,
    dots: bool,
    buffer: bool,
    fill: AreaFill,
    stacking: Stacking,
    variant: BarVariant,
    horizontal: bool,
    hover_highlight: bool,
}

impl Cartesian {
    fn new(id: ElementId, kind: Kind, categories: Vec<SharedString>) -> Self {
        Self {
            common: Common::new(id),
            kind,
            categories,
            series: Vec::new(),
            marks: Vec::new(),
            curve: Curve::default(),
            stroke: StrokeStyle::default(),
            stroke_width: 2.,
            dots: false,
            buffer: false,
            fill: AreaFill::default(),
            stacking: Stacking::default(),
            variant: BarVariant::default(),
            horizontal: false,
            hover_highlight: false,
        }
    }

    fn color(&self, ix: usize, cx: &App) -> Hsla {
        self.series[ix]
            .color
            .unwrap_or_else(|| cx.theme().colors.chart(ix))
    }

    /**
     * Whether points sit on the ends of the axis (lines, areas) rather
     * than in the middle of bands (bars).
     */
    fn is_point(&self) -> bool {
        matches!(self.kind, Kind::Line | Kind::Area)
    }

    fn push(&mut self, series: Series, mark: Mark) {
        self.series.push(series);
        self.marks.push(mark);
    }

    fn marked(&self, mark: Mark) -> impl Iterator<Item = usize> + '_ {
        (0..self.series.len()).filter(move |&ix| self.marks[ix] == mark)
    }

    /// Whether the value axis is shares of 100%.
    fn expanded(&self) -> bool {
        self.stacking == Stacking::Expanded && matches!(self.kind, Kind::Area | Kind::Bar)
    }

    fn stacked(&self) -> Vec<Vec<(f64, f64)>> {
        let values: Vec<&[f64]> = self.series.iter().map(|s| s.values.as_slice()).collect();
        let stacking = if matches!(self.kind, Kind::Area | Kind::Bar) {
            self.stacking
        } else {
            Stacking::None
        };
        scale::stack(&values, self.categories.len(), stacking)
    }

    fn value_label(&self, value: f64) -> SharedString {
        if self.expanded() {
            format!("{:.0}%", value * 100.).into()
        } else {
            self.common.format(value)
        }
    }

    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = chart_state(&self.common, window, cx);
        let entries: Vec<Entry> = (0..self.series.len())
            .map(|ix| Entry {
                key: self.series[ix].key.clone(),
                label: self.series[ix].label.clone(),
                color: self.color(ix, cx),
            })
            .collect();

        let mut overlays = Vec::new();
        let current = state.read(cx);
        if let Some(index) = current
            .hover
            .filter(|_| self.common.tooltip && !self.common.loading)
        {
            let rows = self
                .series
                .iter()
                .enumerate()
                .map(|(ix, series)| TooltipRow {
                    color: entries[ix].color,
                    label: series.label.clone(),
                    value: self.common.format(series.value(index)),
                    dim: current
                        .selected
                        .as_ref()
                        .is_some_and(|key| *key != series.key),
                })
                .collect();
            overlays.push(tooltip(
                self.categories.get(index).cloned(),
                rows,
                self.common.marker,
                current,
                cx,
            ));
        }

        let legend = (self.common.legend && !self.common.loading && !self.series.is_empty())
            .then(|| legend(&self.common, &entries, state.clone(), cx).into_any_element());
        let chart = Rc::new(self);
        let plot = plot_canvas(chart.clone(), state.clone());
        frame(&chart.common, &state, plot, overlays, legend, cx)
    }
}

struct Layout {
    plot: Bounds<Pixels>,
    scale: Scale,
    stacked: Vec<Vec<(f64, f64)>>,
    value_labels: Vec<(f64, ShapedLine)>,
    category_labels: Vec<Option<ShapedLine>>,
    hitbox: Hitbox,
}

#[derive(Clone, Copy)]
struct Geometry {
    plot: Bounds<Pixels>,
    count: usize,
    point: bool,
    horizontal: bool,
    min: f64,
    max: f64,
}

impl Geometry {
    fn category_len(&self) -> f32 {
        f32::from(if self.horizontal {
            self.plot.size.height
        } else {
            self.plot.size.width
        })
    }

    fn category_start(&self) -> f32 {
        f32::from(if self.horizontal {
            self.plot.top()
        } else {
            self.plot.left()
        })
    }

    /**
     * Width of one category's band (bars), or the distance between
     * neighboring points.
     */
    fn band(&self) -> f32 {
        let len = self.category_len();
        if self.point {
            len / (self.count.max(2) - 1) as f32
        } else {
            len / self.count.max(1) as f32
        }
    }

    fn category(&self, index: usize) -> f32 {
        if self.point {
            if self.count == 1 {
                self.category_start() + self.category_len() / 2.
            } else {
                self.category_start() + self.band() * index as f32
            }
        } else {
            self.category_start() + self.band() * (index as f32 + 0.5)
        }
    }

    fn value(&self, value: f64) -> f32 {
        let fraction = ((value - self.min) / (self.max - self.min)) as f32;
        if self.horizontal {
            f32::from(self.plot.left()) + fraction * f32::from(self.plot.size.width)
        } else {
            f32::from(self.plot.bottom()) - fraction * f32::from(self.plot.size.height)
        }
    }

    fn at(&self, index: usize, value: f64) -> Point<f32> {
        let (c, v) = (self.category(index), self.value(value));
        if self.horizontal {
            point(v, c)
        } else {
            point(c, v)
        }
    }

    fn index_at(&self, position: Point<Pixels>) -> Option<usize> {
        if self.count == 0 {
            return None;
        }
        let along = f32::from(if self.horizontal {
            position.y
        } else {
            position.x
        }) - self.category_start();
        let index = if self.point {
            if self.count == 1 {
                0.
            } else {
                (along / self.band()).round()
            }
        } else {
            (along / self.band()).floor()
        };
        Some((index.max(0.) as usize).min(self.count - 1))
    }
}

fn plot_canvas(chart: Rc<Cartesian>, state: Entity<ChartState>) -> impl IntoElement {
    let prepaint_chart = chart.clone();
    canvas(
        move |bounds, window, cx| layout(&prepaint_chart, bounds, window, cx),
        move |bounds, layout, window, cx| {
            let shown_at = state.update(cx, |state, _| {
                state.size = bounds.size;
                *state.shown_at.get_or_insert_with(Instant::now)
            });
            let (progress, revealing) = reveal(shown_at, cx);
            let geometry = Geometry {
                plot: layout.plot,
                count: chart.categories.len(),
                point: chart.is_point(),
                horizontal: chart.horizontal && chart.kind == Kind::Bar,
                min: layout.scale.min,
                max: layout.scale.max,
            };
            let (hover, selected) = {
                let s = state.read(cx);
                (s.hover, s.selected.clone())
            };
            /*
             * The keyboard walks the categories; the tooltip sits on the
             * top of each one's tallest value.
             */
            let anchors: Vec<Point<f32>> = if chart.common.loading {
                Vec::new()
            } else {
                (0..chart.categories.len())
                    .map(|i| {
                        let top = layout
                            .stacked
                            .iter()
                            .map(|s| s[i].1)
                            .fold(f64::NEG_INFINITY, f64::max);
                        geometry.at(i, if top.is_finite() { top } else { 0. })
                    })
                    .collect()
            };
            set_anchors(&state, anchors, chart.categories.len(), bounds.origin, cx);
            paint_grid(&chart, &layout, &geometry, window, cx);
            let mut animating = revealing;
            if chart.common.loading {
                paint_loading(&chart, &geometry, window, cx);
                animating |= !cx.reduce_motion();
            } else {
                let ctx = PaintCtx {
                    chart: &chart,
                    layout: &layout,
                    geometry,
                    hover,
                    selected,
                    progress,
                };
                match chart.kind {
                    Kind::Bar => paint_bars(&ctx, window, cx),
                    Kind::Line | Kind::Area => paint_lines(&ctx, window, cx),
                    Kind::Composed => {
                        paint_bars(&ctx, window, cx);
                        paint_lines(&ctx, window, cx);
                    }
                }
                animating |= chart.stroke == StrokeStyle::AnimatedDashed
                    && chart.kind != Kind::Bar
                    && !cx.reduce_motion();
                paint_labels(&layout, &geometry, window, cx);
            }
            if animating {
                window.request_animation_frame();
            }
            listen(
                layout.hitbox,
                geometry,
                bounds.origin,
                state.clone(),
                window,
            );
        },
    )
    .size_full()
}

#[allow(clippy::too_many_lines)] // Labels, margins and label thinning.
fn layout(chart: &Cartesian, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Layout {
    let text = Text::new(cx);
    let stacked = chart.stacked();
    let scale = if chart.expanded() {
        Scale::unit()
    } else {
        let (lo, hi) = scale::extent(&stacked);
        Scale::nice(lo, hi, TICKS)
    };
    let loading = chart.common.loading;
    let value_labels: Vec<(f64, ShapedLine)> = if chart.common.y_axis && !loading {
        scale
            .ticks
            .iter()
            .map(|&tick| (tick, text.shape(&chart.value_label(tick), window)))
            .collect()
    } else {
        Vec::new()
    };
    let mut category_labels: Vec<Option<ShapedLine>> = if chart.common.x_axis && !loading {
        chart
            .categories
            .iter()
            .map(|label| Some(text.shape(label, window)))
            .collect()
    } else {
        Vec::new()
    };
    let widest = |lines: &mut dyn Iterator<Item = &ShapedLine>| {
        lines.map(ShapedLine::width).fold(Pixels::ZERO, Pixels::max)
    };
    let value_w = widest(&mut value_labels.iter().map(|(_, l)| l));
    let category_w = widest(&mut category_labels.iter().flatten());
    let gap = px(LABEL_GAP);
    let line_h = text.line_height;
    let horizontal = chart.horizontal && chart.kind == Kind::Bar;

    let (mut left, mut right, mut top, mut bottom) = (Pixels::ZERO, px(1.), px(4.), Pixels::ZERO);
    if horizontal {
        if !category_labels.is_empty() {
            left = category_w + gap;
        }
        if !value_labels.is_empty() {
            bottom = line_h + gap / 2.;
            right = right.max(
                value_labels
                    .last()
                    .map_or(Pixels::ZERO, |(_, l)| l.width() / 2.),
            );
            left = left.max(value_labels[0].1.width() / 2.);
        }
    } else {
        if !value_labels.is_empty() {
            left = value_w + gap;
            top = top.max(line_h / 2.);
        }
        if !category_labels.is_empty() {
            bottom = line_h + gap / 2.;
            if chart.is_point() {
                let first = category_labels
                    .first()
                    .and_then(Option::as_ref)
                    .map_or(Pixels::ZERO, |l| l.width() / 2.);
                let last = category_labels
                    .last()
                    .and_then(Option::as_ref)
                    .map_or(Pixels::ZERO, |l| l.width() / 2.);
                left = left.max(first);
                right = right.max(last);
            }
        }
    }
    let plot = Bounds::new(
        point(bounds.left() + left, bounds.top() + top),
        size(
            (bounds.size.width - left - right).max(Pixels::ZERO),
            (bounds.size.height - top - bottom).max(Pixels::ZERO),
        ),
    );

    /*
     * Leave out labels that would run into each other, keeping every
     * `step`th one.
     */
    let count = chart.categories.len();
    if count > 1 && !category_labels.is_empty() {
        let axis = if horizontal {
            plot.size.height
        } else {
            plot.size.width
        };
        let spacing = f32::from(axis) / if chart.is_point() { count - 1 } else { count } as f32;
        let needed = f32::from(if horizontal {
            line_h
        } else {
            category_w + gap * 2.
        });
        let step = (needed / spacing.max(1.)).ceil().max(1.) as usize;
        for (ix, label) in category_labels.iter_mut().enumerate() {
            if ix % step != 0 {
                *label = None;
            }
        }
    }

    let hitbox = window.insert_hitbox(plot, HitboxBehavior::Normal);
    Layout {
        plot,
        scale,
        stacked,
        value_labels,
        category_labels,
        hitbox,
    }
}

fn listen(
    hitbox: Hitbox,
    geometry: Geometry,
    origin: Point<Pixels>,
    state: Entity<ChartState>,
    window: &mut Window,
) {
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if !phase.bubble() {
            return;
        }
        let index = if hitbox.is_hovered(window) {
            geometry.index_at(event.position)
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

fn paint_grid(
    chart: &Cartesian,
    layout: &Layout,
    geometry: &Geometry,
    window: &mut Window,
    cx: &App,
) {
    if !chart.common.grid {
        return;
    }
    let color = cx.theme().colors.border;
    let plot = layout.plot;
    for &tick in &layout.scale.ticks {
        let at = px(geometry.value(tick));
        if geometry.horizontal {
            grid_line_clamped(
                point(at, plot.top()),
                plot.size.height,
                true,
                plot,
                color,
                window,
            );
        } else {
            grid_line_clamped(
                point(plot.left(), at),
                plot.size.width,
                false,
                plot,
                color,
                window,
            );
        }
    }
}

/// A grid line kept inside the plot (the last tick sits on its edge).
fn grid_line_clamped(
    from: Point<Pixels>,
    len: Pixels,
    vertical: bool,
    plot: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    let from = if vertical {
        point(from.x.min(plot.right() - px(1.)), from.y)
    } else {
        point(from.x, from.y.min(plot.bottom() - px(1.)))
    };
    paint::grid_line(from, len, vertical, color, window);
}

fn paint_labels(layout: &Layout, geometry: &Geometry, window: &mut Window, cx: &mut App) {
    let text = Text::new(cx);
    let gap = px(LABEL_GAP);
    let plot = layout.plot;
    let label_y = plot.bottom() + gap / 2. + text.line_height / 2.;
    for (tick, line) in &layout.value_labels {
        let at = px(geometry.value(*tick));
        if geometry.horizontal {
            text.paint(line, at, label_y, TextAlign::Center, window, cx);
        } else {
            text.paint(line, plot.left() - gap, at, TextAlign::Right, window, cx);
        }
    }
    for (ix, line) in layout.category_labels.iter().enumerate() {
        let Some(line) = line else { continue };
        let at = px(geometry.category(ix));
        if geometry.horizontal {
            text.paint(line, plot.left() - gap, at, TextAlign::Right, window, cx);
        } else {
            text.paint(line, at, label_y, TextAlign::Center, window, cx);
        }
    }
}

struct PaintCtx<'a> {
    chart: &'a Cartesian,
    layout: &'a Layout,
    geometry: Geometry,
    hover: Option<usize>,
    selected: Option<SharedString>,
    progress: f32,
}

impl PaintCtx<'_> {
    /// How strongly series `ix` shows: dimmed while another is picked.
    fn strength(&self, ix: usize) -> f32 {
        match &self.selected {
            Some(key) if *key != self.chart.series[ix].key => 0.25,
            _ => 1.,
        }
    }
}

fn paint_lines(ctx: &PaintCtx, window: &mut Window, cx: &mut App) {
    let chart = ctx.chart;
    let geometry = ctx.geometry;
    let plot = ctx.layout.plot;
    let count = chart.categories.len();
    let background = cx.theme().colors.background;
    let cursor = cx.theme().colors.border;

    // A composed chart's bars already mark the hovered band.
    if let Some(index) = ctx.hover.filter(|_| chart.kind != Kind::Composed) {
        let x = px(geometry.category(index)).round();
        window.paint_quad(fill(
            Bounds::new(point(x, plot.top()), size(px(1.), plot.size.height)),
            cursor,
        ));
    }

    // Reveal left to right.
    let revealed = Bounds::new(
        plot.origin - point(px(8.), px(8.)),
        size(
            plot.size.width * ctx.progress + px(16.),
            plot.size.height + px(16.),
        ),
    );
    let march = if cx.reduce_motion() {
        0.
    } else {
        (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0., |d| d.as_secs_f32())
            * 20.)
            % 10.
    };

    let mut tops: Vec<(usize, Vec<Point<f32>>)> = Vec::new();
    window.with_content_mask(Some(gpui::ContentMask { bounds: revealed }), |window| {
        for ix in chart.marked(Mark::Line) {
            let strength = ctx.strength(ix);
            let color = chart.color(ix, cx).opacity(strength);
            let high: Vec<Point<f32>> = (0..count)
                .map(|i| geometry.at(i, ctx.layout.stacked[ix][i].1))
                .collect();
            let segments = curve::segments(&high, chart.curve);
            let line = curve::join(&segments);

            if chart.kind == Kind::Area && chart.fill != AreaFill::None && count > 1 {
                let bottom: Vec<Point<f32>> = if chart.stacking == Stacking::None {
                    let base = geometry.value(0f64.max(ctx.layout.scale.min));
                    vec![point(high[count - 1].x, base), point(high[0].x, base)]
                } else {
                    let low: Vec<Point<f32>> = (0..count)
                        .map(|i| geometry.at(i, ctx.layout.stacked[ix][i].0))
                        .collect();
                    let mut low = curve::polyline(&low, chart.curve);
                    low.reverse();
                    low
                };
                paint_area(&line, &bottom, chart.fill, color, strength, window);
            }

            if chart.series[ix].glow {
                paint::glow_line(&line, chart.stroke_width, color, window);
            }
            let (main, tail) = if chart.buffer && segments.len() >= 2 {
                (
                    curve::join(&segments[..segments.len() - 1]),
                    segments.last().cloned(),
                )
            } else {
                (line.clone(), None)
            };
            match chart.stroke {
                StrokeStyle::Solid => paint::stroke(&main, chart.stroke_width, color, window),
                StrokeStyle::Dashed => {
                    paint::stroke_dashed(&main, chart.stroke_width, 0., color, window);
                }
                StrokeStyle::AnimatedDashed => {
                    paint::stroke_dashed(&main, chart.stroke_width, march, color, window);
                }
            }
            if let Some(tail) = tail {
                paint::stroke_dashed(&tail, chart.stroke_width, 0., color, window);
            }
            if chart.dots {
                for p in &high {
                    paint::dot(*p, 3.5, color, window);
                    paint::dot(*p, 2., background, window);
                }
            }
            tops.push((ix, high));
        }
    });

    if let Some(index) = ctx.hover {
        for (ix, high) in &tops {
            let ix = *ix;
            let color = chart.color(ix, cx).opacity(ctx.strength(ix));
            paint::dot(high[index], 5.5, background, window);
            paint::dot(high[index], 4., color, window);
        }
    }
}

const PATTERN_STEP: f32 = 5.;

/// Fills between `top` (left to right) and `bottom` (right to left).
fn paint_area(
    top: &[Point<f32>],
    bottom: &[Point<f32>],
    fill_kind: AreaFill,
    color: Hsla,
    strength: f32,
    window: &mut Window,
) {
    let polygon: Vec<Point<f32>> = top.iter().chain(bottom.iter()).copied().collect();
    let polygon = polygon.as_slice();
    /*
     * Columns across the area, each with the span it covers there. Aligned
     * to a fixed grid so the pattern doesn't swim as the data changes.
     */
    let columns = || {
        let (left, right) = (top[0].x, top[top.len() - 1].x);
        let first = (left / PATTERN_STEP).ceil() as i32;
        let last = (right / PATTERN_STEP).floor() as i32;
        (first..=last).filter_map(move |k| {
            let x = k as f32 * PATTERN_STEP;
            let (a, b) = (curve::y_at(top, x)?, curve::y_at(bottom, x)?);
            Some((x, a.min(b), a.max(b)))
        })
    };
    let faint = color.opacity(0.02 * strength);
    let strong = color.opacity(0.4 * strength);
    let background: Background = match fill_kind {
        AreaFill::Gradient => linear_gradient(
            180.,
            linear_color_stop(strong, 0.),
            linear_color_stop(faint, 1.),
        ),
        AreaFill::GradientReverse => linear_gradient(
            180.,
            linear_color_stop(faint, 0.),
            linear_color_stop(strong, 1.),
        ),
        AreaFill::Solid => color.opacity(0.25 * strength).into(),
        AreaFill::Hatched => {
            paint::fill_polygon(polygon, color.opacity(0.08 * strength), window);
            pattern_slash(color.opacity(0.55 * strength), 1., 5.)
        }
        AreaFill::Dotted => {
            let mut centers = Vec::new();
            for (x, lo, hi) in columns() {
                let mut y = (lo / PATTERN_STEP).ceil() * PATTERN_STEP;
                while y <= hi {
                    centers.push(point(x, y));
                    y += PATTERN_STEP;
                }
            }
            paint::dots(&centers, 1., color.opacity(0.6 * strength), window);
            return;
        }
        AreaFill::Lines => {
            let lines: Vec<_> = columns()
                .map(|(x, lo, hi)| (point(x, lo), point(x, hi)))
                .collect();
            paint::lines(&lines, 1., color.opacity(0.35 * strength), window);
            return;
        }
        AreaFill::None => return,
    };
    paint::fill_polygon(polygon, background, window);
}

#[allow(clippy::too_many_lines)] // Band geometry, corners and fills.
fn paint_bars(ctx: &PaintCtx, window: &mut Window, cx: &mut App) {
    let chart = ctx.chart;
    let geometry = ctx.geometry;
    let plot = ctx.layout.plot;
    let colors = cx.theme().colors;
    let radius = cx.theme().radius(Radius::Sm);
    let band = geometry.band();
    let stacked = chart.stacking != Stacking::None;
    let bars: Vec<usize> = chart.marked(Mark::Bar).collect();
    let lanes = if stacked { 1 } else { bars.len().max(1) };
    let group = band * (1. - BAND_GAP);
    let gap = if lanes > 1 {
        BAR_GAP.min(group / lanes as f32 / 4.)
    } else {
        0.
    };
    let bar = ((group - gap * (lanes - 1) as f32) / lanes as f32).max(1.);
    let last = bars.last().copied().unwrap_or_default();

    if let Some(index) = ctx.hover {
        let start = geometry.category(index) - band / 2.;
        let cursor = if geometry.horizontal {
            Bounds::new(
                point(plot.left(), px(start)),
                size(plot.size.width, px(band)),
            )
        } else {
            Bounds::new(
                point(px(start), plot.top()),
                size(px(band), plot.size.height),
            )
        };
        window.paint_quad(fill(cursor, colors.muted.opacity(0.7)));
    }

    for (rank, &ix) in bars.iter().enumerate() {
        let mut strength = ctx.strength(ix);
        let base_color = chart.color(ix, cx);
        for i in 0..chart.categories.len() {
            let (lo, hi) = ctx.layout.stacked[ix][i];
            if (hi - lo).abs() < f64::EPSILON {
                continue;
            }
            let p = f64::from(ctx.progress);
            let (a, b) = (geometry.value(lo * p), geometry.value(hi * p));
            let lane = if stacked { 0 } else { rank };
            let cross = geometry.category(i) - group / 2. + lane as f32 * (bar + gap);
            let (lo_px, hi_px) = (a.min(b), a.max(b));
            let bounds = if geometry.horizontal {
                Bounds::new(
                    point(px(lo_px), px(cross)),
                    size(px(hi_px - lo_px), px(bar)),
                )
            } else {
                Bounds::new(
                    point(px(cross), px(lo_px)),
                    size(px(bar), px(hi_px - lo_px)),
                )
            };
            let dimmed = chart.hover_highlight && ctx.hover.is_some_and(|h| h != i);
            if dimmed {
                strength = strength.min(0.3);
            }
            let color = base_color.opacity(strength);
            // Round only the end away from the baseline (the stack's top).
            let outer = !stacked || ix == last;
            let positive = hi >= 0.;
            let r = if outer {
                radius.min(px(bar / 2.))
            } else {
                Pixels::ZERO
            };
            let corners = match (geometry.horizontal, positive) {
                (false, true) => Corners {
                    top_left: r,
                    top_right: r,
                    ..Corners::default()
                },
                (false, false) => Corners {
                    bottom_left: r,
                    bottom_right: r,
                    ..Corners::default()
                },
                (true, true) => Corners {
                    top_right: r,
                    bottom_right: r,
                    ..Corners::default()
                },
                (true, false) => Corners {
                    top_left: r,
                    bottom_left: r,
                    ..Corners::default()
                },
            };
            if chart.series[ix].glow {
                paint::glow_box(bounds, color, window);
            }
            paint_bar(
                bounds,
                corners,
                chart.variant,
                geometry.horizontal,
                color,
                window,
            );
            strength = ctx.strength(ix);
        }
    }
}

fn paint_bar(
    bounds: Bounds<Pixels>,
    corners: Corners<Pixels>,
    variant: BarVariant,
    horizontal: bool,
    color: Hsla,
    window: &mut Window,
) {
    let strong = color;
    let light = color.opacity(color.a * 0.55);
    match variant {
        BarVariant::Default => window.paint_quad(fill(bounds, strong).corner_radii(corners)),
        BarVariant::Gradient => {
            // Strong at the far end, faint at the baseline.
            let background = if horizontal {
                linear_gradient(
                    90.,
                    linear_color_stop(color.opacity(color.a * 0.2), 0.),
                    linear_color_stop(strong, 1.),
                )
            } else {
                linear_gradient(
                    180.,
                    linear_color_stop(strong, 0.),
                    linear_color_stop(color.opacity(color.a * 0.2), 1.),
                )
            };
            window.paint_quad(fill(bounds, background).corner_radii(corners));
        }
        BarVariant::Hatched => {
            window.paint_quad(fill(bounds, color.opacity(color.a * 0.15)).corner_radii(corners));
            window.paint_quad(fill(bounds, pattern_slash(strong, 1., 4.)).corner_radii(corners));
        }
        BarVariant::Duotone | BarVariant::DuotoneReverse => {
            let (first, second) = if variant == BarVariant::Duotone {
                (strong, light)
            } else {
                (light, strong)
            };
            window.paint_quad(fill(bounds, second).corner_radii(corners));
            let half = if horizontal {
                Bounds::new(
                    bounds.origin,
                    size(bounds.size.width, bounds.size.height / 2.),
                )
            } else {
                Bounds::new(
                    bounds.origin,
                    size(bounds.size.width / 2., bounds.size.height),
                )
            };
            let half_corners = if horizontal {
                Corners {
                    top_right: corners.top_right,
                    top_left: corners.top_left,
                    ..Corners::default()
                }
            } else {
                Corners {
                    top_left: corners.top_left,
                    bottom_left: corners.bottom_left,
                    ..Corners::default()
                }
            };
            window.paint_quad(fill(half, first).corner_radii(half_corners));
        }
    }
}

fn paint_loading(chart: &Cartesian, geometry: &Geometry, window: &mut Window, cx: &App) {
    const HEIGHTS: [f32; 8] = [0.45, 0.7, 0.55, 0.9, 0.6, 0.8, 0.5, 0.65];
    let pulse = if cx.reduce_motion() {
        0.5
    } else {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0., |d| d.as_secs_f32());
        0.5 + 0.5 * (t * 3.).sin()
    };
    let color = cx
        .theme()
        .colors
        .muted_foreground
        .opacity(0.12 + 0.12 * pulse);
    let plot = geometry.plot;
    let (w, h) = (f32::from(plot.size.width), f32::from(plot.size.height));
    let (left, bottom) = (f32::from(plot.left()), f32::from(plot.bottom()));
    match chart.kind {
        Kind::Bar | Kind::Composed => {
            let band = w / HEIGHTS.len() as f32;
            for (i, fraction) in HEIGHTS.iter().enumerate() {
                let bar = band * (1. - BAND_GAP);
                let x = left + band * i as f32 + (band - bar) / 2.;
                let top = bottom - h * fraction;
                window.paint_quad(fill(
                    Bounds::new(point(px(x), px(top)), size(px(bar), px(bottom - top))),
                    color,
                ));
            }
        }
        Kind::Line | Kind::Area => {
            let points: Vec<Point<f32>> = (0..12)
                .map(|i| {
                    let x = left + w * i as f32 / 11.;
                    let y = bottom - h * (0.5 + 0.25 * (i as f32 * 0.9).sin());
                    point(x, y)
                })
                .collect();
            let line = curve::polyline(&points, Curve::Monotone);
            if chart.kind == Kind::Area {
                let mut polygon = line.clone();
                polygon.push(point(left + w, bottom));
                polygon.push(point(left, bottom));
                paint::fill_polygon(&polygon, color.opacity(color.a * 0.5), window);
            }
            paint::stroke(&line, 2., color, window);
        }
    }
}

macro_rules! cartesian_builders {
    ($name:ident) => {
        impl $name {
            /// Adds a series. Its values line up with the categories.
            #[must_use]
            pub fn series(mut self, series: Series) -> Self {
                let mark = if self.inner.kind == Kind::Bar {
                    Mark::Bar
                } else {
                    Mark::Line
                };
                self.inner.push(series, mark);
                self
            }
        }

        impl Styled for $name {
            fn style(&mut self) -> &mut StyleRefinement {
                &mut self.inner.common.style
            }
        }

        impl RenderOnce for $name {
            fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
                self.inner.render(window, cx)
            }
        }
    };
}

/**
 * A line chart: one line per series across the categories.
 *
 * ```ignore
 * LineChart::new("visitors", ["Jan", "Feb", "Mar"])
 *     .series(Series::new("desktop", "Desktop", [186., 305., 237.]))
 *     .curve(Curve::Monotone)
 *     .h(px(260.))
 * ```
 */
#[derive(IntoElement)]
pub struct LineChart {
    inner: Cartesian,
}

/// An area chart: lines with the space under them filled, optionally stacked.
#[derive(IntoElement)]
pub struct AreaChart {
    inner: Cartesian,
}

/// A bar chart: vertical or horizontal bars, side by side or stacked.
#[derive(IntoElement)]
pub struct BarChart {
    inner: Cartesian,
}

impl LineChart {
    /// A line chart over `categories` (the x axis, left to right).
    #[must_use]
    pub fn new<S: Into<SharedString>>(
        id: impl Into<ElementId>,
        categories: impl IntoIterator<Item = S>,
    ) -> Self {
        Self {
            inner: Cartesian::new(
                id.into(),
                Kind::Line,
                categories.into_iter().map(Into::into).collect(),
            ),
        }
    }
}

impl AreaChart {
    /// An area chart over `categories` (the x axis, left to right).
    #[must_use]
    pub fn new<S: Into<SharedString>>(
        id: impl Into<ElementId>,
        categories: impl IntoIterator<Item = S>,
    ) -> Self {
        Self {
            inner: Cartesian::new(
                id.into(),
                Kind::Area,
                categories.into_iter().map(Into::into).collect(),
            ),
        }
    }

    /// How the areas are filled (default: gradient).
    #[must_use]
    pub fn fill(mut self, fill: AreaFill) -> Self {
        self.inner.fill = fill;
        self
    }

    /// Stacks the areas (default: overlapping, each from zero).
    #[must_use]
    pub fn stacking(mut self, stacking: Stacking) -> Self {
        self.inner.stacking = stacking;
        self
    }
}

impl BarChart {
    /**
     * A bar chart over `categories` (left to right, or top to bottom
     * when horizontal).
     */
    #[must_use]
    pub fn new<S: Into<SharedString>>(
        id: impl Into<ElementId>,
        categories: impl IntoIterator<Item = S>,
    ) -> Self {
        Self {
            inner: Cartesian::new(
                id.into(),
                Kind::Bar,
                categories.into_iter().map(Into::into).collect(),
            ),
        }
    }

    /// How the bars are filled (default: solid).
    #[must_use]
    pub fn variant(mut self, variant: BarVariant) -> Self {
        self.inner.variant = variant;
        self
    }

    /**
     * Stacks the bars (default: side by side). `Expanded` shows each
     * category as 100%.
     */
    #[must_use]
    pub fn stacking(mut self, stacking: Stacking) -> Self {
        self.inner.stacking = stacking;
        self
    }

    /**
     * Lays the bars out sideways: categories down the left, values along
     * the bottom.
     */
    #[must_use]
    pub fn horizontal(mut self) -> Self {
        self.inner.horizontal = true;
        self
    }

    /// Dims the other categories while one is hovered.
    #[must_use]
    pub fn hover_highlight(mut self, highlight: bool) -> Self {
        self.inner.hover_highlight = highlight;
        self
    }
}

macro_rules! line_builders {
    ($name:ident) => {
        impl $name {
            /// How the line passes through its points (default: linear).
            #[must_use]
            pub fn curve(mut self, curve: Curve) -> Self {
                self.inner.curve = curve;
                self
            }

            /// Solid, dashed or marching dashes (default: solid).
            #[must_use]
            pub fn stroke(mut self, stroke: StrokeStyle) -> Self {
                self.inner.stroke = stroke;
                self
            }

            /// Line width in pixels (default: 2).
            #[must_use]
            pub fn stroke_width(mut self, width: f32) -> Self {
                self.inner.stroke_width = width.max(0.5);
                self
            }

            /// Marks every point with a dot.
            #[must_use]
            pub fn dots(mut self, dots: bool) -> Self {
                self.inner.dots = dots;
                self
            }

            /// Dashes the last segment, for a period that isn't over yet.
            #[must_use]
            pub fn buffer(mut self, buffer: bool) -> Self {
                self.inner.buffer = buffer;
                self
            }
        }
    };
}

line_builders!(LineChart);
line_builders!(AreaChart);
cartesian_builders!(LineChart);
cartesian_builders!(AreaChart);
cartesian_builders!(BarChart);

macro_rules! chart_common {
    ($name:ident) => {
        impl $name {
            common_builders!(inner.common);
        }
    };
}
chart_common!(LineChart);
chart_common!(AreaChart);
chart_common!(BarChart);

/**
 * Bars and lines over the same categories and value axis: each series is
 * added as one or the other. Lines pass through the middle of the bands.
 *
 * ```ignore
 * ComposedChart::new("revenue", ["Q1", "Q2", "Q3"])
 *     .bar(Series::new("sales", "Sales", [120., 180., 150.]))
 *     .line(Series::new("target", "Target", [130., 160., 170.]))
 * ```
 */
#[derive(IntoElement)]
pub struct ComposedChart {
    inner: Cartesian,
}

impl ComposedChart {
    /// A composed chart over `categories` (the x axis, left to right).
    #[must_use]
    pub fn new<S: Into<SharedString>>(
        id: impl Into<ElementId>,
        categories: impl IntoIterator<Item = S>,
    ) -> Self {
        Self {
            inner: Cartesian::new(
                id.into(),
                Kind::Composed,
                categories.into_iter().map(Into::into).collect(),
            ),
        }
    }

    /// Adds a series drawn as bars (side by side with the other bars).
    #[must_use]
    pub fn bar(mut self, series: Series) -> Self {
        self.inner.push(series, Mark::Bar);
        self
    }

    /// Adds a series drawn as a line.
    #[must_use]
    pub fn line(mut self, series: Series) -> Self {
        self.inner.push(series, Mark::Line);
        self
    }

    /// How the bars are filled (default: solid).
    #[must_use]
    pub fn variant(mut self, variant: BarVariant) -> Self {
        self.inner.variant = variant;
        self
    }

    /// Dims the other categories' bars while one is hovered.
    #[must_use]
    pub fn hover_highlight(mut self, highlight: bool) -> Self {
        self.inner.hover_highlight = highlight;
        self
    }
}

impl Styled for ComposedChart {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.inner.common.style
    }
}

impl RenderOnce for ComposedChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.inner.render(window, cx)
    }
}

line_builders!(ComposedChart);
chart_common!(ComposedChart);
