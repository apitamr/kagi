/*!
 * Charts in the style of [Evil Charts](https://evilcharts.com): line, area,
 * bar, composed, pie and radial charts drawn on a canvas,
 * with a grid, axes, a hover tooltip, a legend that picks out one series,
 * and a reveal animation (off with reduced motion).
 *
 * Every chart is stateless: data and options come in through builders,
 * and hover, the picked series and the reveal clock live in keyed state,
 * so chart ids must be unique among siblings.
 */

mod cartesian;
pub(crate) mod curve;
pub(crate) mod paint;
mod picture;
mod pie;
mod radial;
pub(crate) mod scale;

use std::{rc::Rc, time::Instant};

use gpui::{
    AnyElement, App, ElementId, Entity, Hsla, IntoElement, KeyBinding, Pixels, Point, SharedString,
    Size, StyleRefinement, Window, actions, div, prelude::*, px,
};

pub use cartesian::{AreaChart, BarChart, BarVariant, ComposedChart, LineChart};
pub use picture::{ChartPicture, PictureKind};
pub use pie::{PieChart, PieSlice};
pub use radial::{RadialBar, RadialChart, RadialShape};

use crate::{styled::FocusRingExt, theme::ActiveTheme};

/// How a line passes through its points (d3's curve of the same name).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Curve {
    /// Straight lines between points.
    #[default]
    Linear,
    /// Smooth, and never overshoots between two points (`monotoneX`).
    Monotone,
    /// A natural cubic spline: smoothest, but may overshoot.
    Natural,
    /// Steps halfway between points.
    Step,
    /// Steps at each point, before moving on to it.
    StepBefore,
    /// Steps at the next point, after holding each value.
    StepAfter,
    /// S-shaped links that leave and reach each point flat.
    Bump,
}

/// How a line (or an area's outline) is stroked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StrokeStyle {
    /// A continuous line.
    #[default]
    Solid,
    /// A dashed line.
    Dashed,
    /// Dashes that march along the line (still with reduced motion).
    AnimatedDashed,
}

/// How an area is filled under its line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AreaFill {
    /// The series color fading out toward the baseline.
    #[default]
    Gradient,
    /// Faint at the line, stronger toward the baseline.
    GradientReverse,
    /// An even, translucent tint.
    Solid,
    /// Diagonal hatching over a faint tint.
    Hatched,
    /// A grid of small dots under the line.
    Dotted,
    /// Thin vertical lines from the line down to the baseline.
    Lines,
    /// No fill: only the line.
    None,
}

/// How series share a category.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Stacking {
    /// Side by side (bars) or overlapping (areas), each from zero.
    #[default]
    None,
    /// On top of each other, adding up.
    Stacked,
    /// On top of each other as shares of the category's total (100%).
    Expanded,
}

/// The legend's (and tooltip's) color marker.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LegendMarker {
    /// A filled square.
    #[default]
    Square,
    /// A square outline.
    SquareOutline,
    /// A thin upright bar.
    VerticalBar,
    /// A short horizontal line.
    HorizontalBar,
}

/**
 * One series of values, one per category of the chart.
 *
 * ```ignore
 * Series::new("desktop", "Desktop", [186., 305., 237.])
 * ```
 */
#[derive(Debug, Clone)]
pub struct Series {
    key: SharedString,
    label: SharedString,
    values: Vec<f64>,
    color: Option<Hsla>,
    glow: bool,
}

impl Series {
    /**
     * A series identified by `key` (for selection) and shown as `label`.
     * Missing or non-finite values count as zero.
     */
    #[must_use]
    pub fn new(
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        values: impl IntoIterator<Item = f64>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            values: values.into_iter().collect(),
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

    /// Gives the series a soft glow.
    #[must_use]
    pub fn glow(mut self) -> Self {
        self.glow = true;
        self
    }

    /// The key it was created with.
    #[must_use]
    pub fn key(&self) -> &SharedString {
        &self.key
    }

    fn value(&self, index: usize) -> f64 {
        self.values
            .get(index)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(0.)
    }
}

type Formatter = Rc<dyn Fn(f64) -> SharedString>;
type SelectionHandler = Rc<dyn Fn(&Option<SharedString>, &mut Window, &mut App)>;

#[derive(Clone)]
#[allow(clippy::struct_excessive_bools)] // Independent display options.
struct Common {
    id: ElementId,
    grid: bool,
    x_axis: bool,
    y_axis: bool,
    legend: bool,
    marker: LegendMarker,
    tooltip: bool,
    loading: bool,
    format: Option<Formatter>,
    default_selected: Option<SharedString>,
    on_select: Option<SelectionHandler>,
    style: StyleRefinement,
}

impl Common {
    fn new(id: ElementId) -> Self {
        Self {
            id,
            grid: true,
            x_axis: true,
            y_axis: true,
            legend: true,
            marker: LegendMarker::default(),
            tooltip: true,
            loading: false,
            format: None,
            default_selected: None,
            on_select: None,
            style: StyleRefinement::default(),
        }
    }

    fn format(&self, value: f64) -> SharedString {
        match &self.format {
            Some(format) => format(value),
            None => scale::format_number(value).into(),
        }
    }
}

/**
 * Builder methods shared by every chart, given the path to its
 * [`Common`] options (`common_builders!(inner.common)`).
 */
macro_rules! common_builders {
    ($($field:ident).+) => {
        /// Shows the dashed grid lines (default: on).
        #[must_use]
        pub fn grid(mut self, grid: bool) -> Self {
            self.$($field).+.grid = grid;
            self
        }

        /// Shows the category axis labels (default: on).
        #[must_use]
        pub fn x_axis(mut self, show: bool) -> Self {
            self.$($field).+.x_axis = show;
            self
        }

        /// Shows the value axis labels (default: on).
        #[must_use]
        pub fn y_axis(mut self, show: bool) -> Self {
            self.$($field).+.y_axis = show;
            self
        }

        /**
         * Shows the legend under the chart (default: on). Clicking an
         * entry picks that series out; clicking it again shows all.
         */
        #[must_use]
        pub fn legend(mut self, show: bool) -> Self {
            self.$($field).+.legend = show;
            self
        }

        /// The color marker in the legend and tooltip.
        #[must_use]
        pub fn legend_marker(mut self, marker: $crate::components::chart::LegendMarker) -> Self {
            self.$($field).+.marker = marker;
            self
        }

        /// Shows a tooltip while hovering (default: on).
        #[must_use]
        pub fn tooltip(mut self, show: bool) -> Self {
            self.$($field).+.tooltip = show;
            self
        }

        /// Shows a pulsing placeholder instead of the data.
        #[must_use]
        pub fn loading(mut self, loading: bool) -> Self {
            self.$($field).+.loading = loading;
            self
        }

        /**
         * Formats values on the axis and in the tooltip (default: thousands
         * separators, up to two decimals).
         */
        #[must_use]
        pub fn format_value(mut self, format: impl Fn(f64) -> gpui::SharedString + 'static) -> Self {
            self.$($field).+.format = Some(std::rc::Rc::new(format));
            self
        }

        /// The series (or slice) picked out when the chart first shows.
        #[must_use]
        pub fn default_selected(mut self, key: impl Into<gpui::SharedString>) -> Self {
            self.$($field).+.default_selected = Some(key.into());
            self
        }

        /**
         * Called when a legend click picks a series out (`Some(key)`) or
         * shows all again (`None`).
         */
        #[must_use]
        pub fn on_selection_change(
            mut self,
            handler: impl Fn(&Option<gpui::SharedString>, &mut gpui::Window, &mut gpui::App) + 'static,
        ) -> Self {
            self.$($field).+.on_select = Some(std::rc::Rc::new(handler));
            self
        }
    };
}
pub(crate) use common_builders;

#[derive(Default)]
struct ChartState {
    hover: Option<usize>,
    /**
     * Where the tooltip goes for each hoverable item, within the plot box,
     * as of the last paint. Its length is how far the keyboard can go.
     */
    anchors: Vec<Point<Pixels>>,
    focus: Option<gpui::FocusHandle>,
    pointer: Point<Pixels>,
    size: Size<Pixels>,
    selected: Option<SharedString>,
    /// Whether `selected` was seeded from `default_selected`.
    seeded: bool,
    shown_at: Option<Instant>,
}

/**
 * Stores this frame's tooltip anchors (window coordinates), relative to
 * the plot box at `origin`, dropping a hover at or past `hoverable` (the
 * data shrank).
 */
fn set_anchors(
    state: &Entity<ChartState>,
    anchors: impl IntoIterator<Item = Point<f32>>,
    hoverable: usize,
    origin: Point<Pixels>,
    cx: &mut App,
) {
    let anchors: Vec<Point<Pixels>> = anchors
        .into_iter()
        .map(|p| gpui::point(px(p.x), px(p.y)) - origin)
        .collect();
    state.update(cx, |state, _| {
        if state.hover.is_some_and(|h| h >= hoverable) {
            state.hover = None;
        }
        state.anchors = anchors;
    });
}

const REVEAL_MS: f32 = 700.;

/// Reveal progress from 0 to 1 (eased), and whether it's still running.
fn reveal(shown_at: Instant, cx: &App) -> (f32, bool) {
    if cx.reduce_motion() {
        return (1., false);
    }
    let t = (shown_at.elapsed().as_secs_f32() * 1000. / REVEAL_MS).min(1.);
    let eased = 1. - (1. - t).powi(3);
    (eased, t < 1.)
}

#[derive(Clone)]
struct Entry {
    key: SharedString,
    label: SharedString,
    color: Hsla,
}

fn marker(kind: LegendMarker, color: Hsla) -> gpui::Div {
    let base = div().flex_none();
    match kind {
        LegendMarker::Square => base.size(px(8.)).bg(color),
        LegendMarker::SquareOutline => base.size(px(8.)).border_1().border_color(color),
        LegendMarker::VerticalBar => base.w(px(3.)).h(px(12.)).bg(color),
        LegendMarker::HorizontalBar => base.w(px(12.)).h(px(3.)).bg(color),
    }
}

fn legend(
    common: &Common,
    entries: &[Entry],
    state: gpui::Entity<ChartState>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let selected = state.read(cx).selected.clone();
    div()
        .id("legend")
        .flex()
        .flex_wrap()
        .justify_center()
        .gap_x_4()
        .gap_y_1()
        .text_size(theme.metrics.font_size_sm)
        .text_color(theme.colors.muted_foreground)
        .children(entries.iter().enumerate().map(|(ix, entry)| {
            let dim = selected.as_ref().is_some_and(|key| *key != entry.key);
            let key = entry.key.clone();
            let state = state.clone();
            let on_select = common.on_select.clone();
            let selector = entry.key.clone();
            div()
                .id(ix)
                .debug_selector(move || format!("chart-legend-{selector}"))
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .when(dim, |this| this.opacity(0.4))
                .child(marker(common.marker, entry.color))
                .child(entry.label.clone())
                .on_click(move |_, window, cx| {
                    let picked = state.update(cx, |state, cx| {
                        state.selected = if state.selected.as_ref() == Some(&key) {
                            None
                        } else {
                            Some(key.clone())
                        };
                        cx.notify();
                        state.selected.clone()
                    });
                    if let Some(handler) = &on_select {
                        handler(&picked, window, cx);
                    }
                })
        }))
}

struct TooltipRow {
    color: Hsla,
    label: SharedString,
    value: SharedString,
    dim: bool,
}

const TOOLTIP_GAP: Pixels = px(12.);

fn tooltip(
    title: Option<SharedString>,
    rows: Vec<TooltipRow>,
    marker_kind: LegendMarker,
    state: &ChartState,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let c = theme.colors;
    let pointer = state.pointer;
    let right_half = pointer.x > state.size.width / 2.;
    let top = (pointer.y - px(12.)).max(Pixels::ZERO);
    let panel = div()
        .debug_selector(|| "chart-tooltip".into())
        .absolute()
        .top(top)
        .min_w(px(128.))
        .flex()
        .flex_col()
        .gap_1()
        .px_2p5()
        .py_1p5()
        .bg(c.popover)
        .text_color(c.popover_foreground)
        .border_1()
        .border_color(c.border)
        .text_size(theme.metrics.font_size_sm)
        .shadow_md()
        .rounded(theme.radius(crate::theme::Radius::Lg))
        .when_some(title, |this, title| {
            this.child(div().font_weight(gpui::FontWeight::MEDIUM).child(title))
        })
        .children(rows.into_iter().map(|row| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .when(row.dim, |this| this.opacity(0.5))
                .child(marker(marker_kind, row.color))
                .child(
                    div()
                        .flex_1()
                        .text_color(c.muted_foreground)
                        .child(row.label),
                )
                .child(div().pl_2().child(row.value))
        }));
    let panel = if right_half {
        panel.right(state.size.width - pointer.x + TOOLTIP_GAP)
    } else {
        panel.left(pointer.x + TOOLTIP_GAP)
    };
    // Painted last, so neighboring content never covers it.
    gpui::deferred(panel).with_priority(1).into_any_element()
}

/**
 * The frame every chart shares: the plot box (canvas plus overlays) over
 * the legend. Sized by the caller's style; 240px tall by default.
 */
fn frame(
    common: &Common,
    state: &Entity<ChartState>,
    plot: impl IntoElement,
    overlays: Vec<AnyElement>,
    legend: Option<AnyElement>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let on = |s: Step| {
        let state = state.clone();
        move |window: &mut Window, cx: &mut App| step(&state, s, window, cx)
    };
    let (next, prev, first, last, clear) = (
        on(Step::Next),
        on(Step::Prev),
        on(Step::First),
        on(Step::Last),
        on(Step::Clear),
    );
    let mut root = div()
        .id(common.id.clone())
        .when_some(state.read(cx).focus.clone(), |this, focus| {
            this.track_focus(&focus)
                .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                    /*
                     * Stops a focusable ancestor taking focus back on this same
                     * mouse-down.
                     */
                    window.focus(&focus, cx);
                    window.prevent_default();
                })
        })
        .key_context(KEY_CONTEXT)
        .on_action(move |_: &NextPoint, window, cx| next(window, cx))
        .on_action(move |_: &PrevPoint, window, cx| prev(window, cx))
        .on_action(move |_: &FirstPoint, window, cx| first(window, cx))
        .on_action(move |_: &LastPoint, window, cx| last(window, cx))
        .on_action(move |_: &ClearPoint, window, cx| clear(window, cx))
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(cx.theme().radius(crate::theme::Radius::Md))
        .focus_ring(cx)
        .flex()
        .flex_col()
        .gap_3()
        .w_full()
        .h(px(240.));
    root.style().refine(&common.style);
    root.child(
        div()
            .debug_selector(|| "chart-plot".into())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(plot)
            .children(overlays),
    )
    .children(legend)
}

fn chart_state(common: &Common, window: &mut Window, cx: &mut App) -> Entity<ChartState> {
    let state = window.use_keyed_state(common.id.clone(), cx, |_, cx| ChartState {
        focus: Some(cx.focus_handle().tab_stop(true)),
        ..ChartState::default()
    });
    if !state.read(cx).seeded {
        let initial = common.default_selected.clone();
        state.update(cx, |state, _| {
            state.seeded = true;
            state.selected = initial;
        });
    }
    state
}

actions!(
    chart,
    [NextPoint, PrevPoint, FirstPoint, LastPoint, ClearPoint]
);

const KEY_CONTEXT: &str = "Chart";

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("right", NextPoint, ctx),
        KeyBinding::new("down", NextPoint, ctx),
        KeyBinding::new("left", PrevPoint, ctx),
        KeyBinding::new("up", PrevPoint, ctx),
        KeyBinding::new("home", FirstPoint, ctx),
        KeyBinding::new("end", LastPoint, ctx),
        KeyBinding::new("escape", ClearPoint, ctx),
    ]);
}

#[derive(Clone, Copy)]
enum Step {
    Next,
    Prev,
    First,
    Last,
    Clear,
}

/**
 * Keys the chart can't use (nothing to move to, or Escape with nothing
 * shown) go on to the parent, so a dialog still closes.
 */
fn step(state: &Entity<ChartState>, step: Step, window: &mut Window, cx: &mut App) {
    let (hover, count) = {
        let s = state.read(cx);
        (s.hover, s.anchors.len())
    };
    let next = match (step, hover) {
        _ if count == 0 => None,
        (Step::Clear, None) => None,
        (Step::Clear, Some(_)) => {
            state.update(cx, |s, _| s.hover = None);
            window.refresh();
            return;
        }
        (Step::Next, Some(ix)) => Some((ix + 1).min(count - 1)),
        (Step::Prev, Some(ix)) => Some(ix.saturating_sub(1).min(count - 1)),
        (Step::Next | Step::First, _) => Some(0),
        (Step::Prev | Step::Last, _) => Some(count - 1),
    };
    let Some(ix) = next else {
        cx.propagate();
        return;
    };
    state.update(cx, |s, _| {
        s.hover = Some(ix);
        s.pointer = s.anchors[ix];
    });
    window.refresh();
}

#[cfg(test)]
mod tests;
