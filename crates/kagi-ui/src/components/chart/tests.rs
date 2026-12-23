//! Interaction tests for the charts.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    Context, Modifiers, Pixels, Point, Render, SharedString, TestAppContext, VisualTestContext,
    Window, div, point, px,
};

use super::*;

type Picks = Rc<RefCell<Vec<Option<SharedString>>>>;

struct Charts {
    kind: &'static str,
    picks: Picks,
}

impl Render for Charts {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let picks = self.picks.clone();
        let on_pick = move |key: &Option<SharedString>, _: &mut Window, _: &mut App| {
            picks.borrow_mut().push(key.clone());
        };
        let chart = match self.kind {
            "bar" => BarChart::new("chart", ["a", "b", "c", "d"])
                .series(Series::new("one", "One", [1., 2., 3., 4.]))
                .series(Series::new("two", "Two", [4., 3., 2., 1.]))
                .on_selection_change(on_pick)
                .into_any_element(),
            "line" => LineChart::new("chart", ["a", "b", "c", "d"])
                .series(Series::new("one", "One", [1., 2., 3., 4.]))
                .series(Series::new("two", "Two", [4., 3., 2., 1.]))
                .default_selected("two")
                .on_selection_change(on_pick)
                .into_any_element(),
            "composed" => ComposedChart::new("chart", ["a", "b", "c"])
                .bar(Series::new("one", "One", [1., 2., 3.]))
                .line(Series::new("two", "Two", [3., 2., 1.]))
                .into_any_element(),
            "radial" => RadialChart::new("chart")
                .bar(RadialBar::new("one", "One", 1.))
                .inner_radius(0.5)
                .into_any_element(),
            _ => PieChart::new("chart")
                .slice(PieSlice::new("one", "One", 1.))
                .slice(PieSlice::new("two", "Two", 1.))
                .inner_radius(0.5)
                .on_selection_change(on_pick)
                .into_any_element(),
        };
        div().w(px(400.)).h(px(300.)).child(chart)
    }
}

fn setup<'a>(cx: &'a mut TestAppContext, kind: &'static str) -> (Picks, &'a mut VisualTestContext) {
    cx.update(crate::init);
    let picks: Picks = Rc::default();
    let view_picks = picks.clone();
    let (_, cx) = cx.add_window_view(move |_, _| Charts {
        kind,
        picks: view_picks,
    });
    cx.run_until_parked();
    (picks, cx)
}

fn hover(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.run_until_parked();
}

fn has_tooltip(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("chart-tooltip").is_some()
}

#[gpui::test]
fn hovering_the_plot_shows_a_tooltip(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, "bar");
    let plot = cx.debug_bounds("chart-plot").expect("plot rendered");
    assert!(!has_tooltip(cx));
    hover(cx, plot.center());
    assert!(has_tooltip(cx));
    hover(cx, plot.origin + point(px(0.), plot.size.height + px(40.)));
    assert!(!has_tooltip(cx));
}

#[gpui::test]
fn legend_clicks_pick_a_series_and_toggle_back(cx: &mut TestAppContext) {
    let (picks, cx) = setup(cx, "bar");
    let one = cx
        .debug_bounds("chart-legend-one")
        .expect("legend rendered")
        .center();
    let two = cx
        .debug_bounds("chart-legend-two")
        .expect("legend rendered")
        .center();
    cx.simulate_click(one, Modifiers::default());
    cx.simulate_click(two, Modifiers::default());
    cx.simulate_click(two, Modifiers::default());
    assert_eq!(
        *picks.borrow(),
        vec![Some("one".into()), Some("two".into()), None]
    );
}

#[gpui::test]
fn default_selection_is_where_toggling_starts(cx: &mut TestAppContext) {
    let (picks, cx) = setup(cx, "line");
    let two = cx
        .debug_bounds("chart-legend-two")
        .expect("legend rendered")
        .center();
    cx.simulate_click(two, Modifiers::default());
    assert_eq!(*picks.borrow(), vec![None]);
}

#[gpui::test]
fn donut_hole_has_no_tooltip(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, "pie");
    let plot = cx.debug_bounds("chart-plot").expect("plot rendered");
    hover(cx, plot.center());
    assert!(!has_tooltip(cx));
    // A little right of 12 o'clock, inside the ring: the first slice.
    let radius = plot.size.width.min(plot.size.height) / 2. - px(12.);
    hover(cx, plot.center() + point(px(4.), -radius));
    assert!(has_tooltip(cx));
}

#[gpui::test]
fn composed_and_radial_charts_show_tooltips(_: &mut TestAppContext) {
    for kind in ["composed", "radial"] {
        let mut cx = TestAppContext::single();
        let (_, cx) = setup(&mut cx, kind);
        let plot = cx.debug_bounds("chart-plot").expect("plot rendered");
        let radius = plot.size.width.min(plot.size.height) / 2.;
        /*
         * Near the top of the chart: a bar band, or
         * the radial ring (the outer half of the radius, at 12 o'clock).
         */
        hover(cx, plot.center() - point(px(0.), radius * 0.7));
        assert!(has_tooltip(cx), "{kind}");
    }
}

#[gpui::test]
fn arrow_keys_walk_the_points(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, "bar");
    let plot = cx.debug_bounds("chart-plot").expect("plot rendered");
    // Clicking focuses the chart; the pointer then leaves it.
    cx.simulate_click(plot.center(), Modifiers::default());
    hover(cx, plot.origin + point(px(0.), plot.size.height + px(60.)));
    assert!(!has_tooltip(cx));
    let tip = |cx: &mut VisualTestContext| cx.debug_bounds("chart-tooltip").map(|b| b.origin);

    cx.simulate_keystrokes("home");
    let first = tip(cx).expect("home shows the first point");
    cx.simulate_keystrokes("right");
    let second = tip(cx).expect("right moves on");
    assert!(second.x > first.x, "{first:?} -> {second:?}");
    cx.simulate_keystrokes("left");
    assert_eq!(tip(cx), Some(first));
    cx.simulate_keystrokes("escape");
    assert!(!has_tooltip(cx));
}
