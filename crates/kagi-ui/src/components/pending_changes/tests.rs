use std::{cell::Cell, rc::Rc};

use gpui::{Context, Modifiers, Render, TestAppContext, Window, div, px};

use super::*;
use crate::theme::Theme;

#[derive(Default)]
struct Clicks {
    apply: Cell<usize>,
    discard: Cell<usize>,
    undo: Cell<usize>,
    stop: Cell<usize>,
}

struct Host {
    clicks: Rc<Clicks>,
    changes: usize,
    applying: bool,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (a, d, u, s) = (
            self.clicks.clone(),
            self.clicks.clone(),
            self.clicks.clone(),
            self.clicks.clone(),
        );
        div().w(px(500.)).child(
            PendingBar::new("pending")
                .changes(self.changes)
                .rows(2)
                .applying(self.applying)
                .on_apply(move |_, _, _| a.apply.set(a.apply.get() + 1))
                .on_discard(move |_, _, _| d.discard.set(d.discard.get() + 1))
                .on_undo(move |_, _, _| u.undo.set(u.undo.get() + 1))
                .on_stop(move |_, _, _| s.stop.set(s.stop.get() + 1)),
        )
    }
}

fn setup(
    cx: &mut TestAppContext,
    changes: usize,
    applying: bool,
) -> (Rc<Clicks>, &mut gpui::VisualTestContext) {
    cx.update(Theme::init);
    let clicks = Rc::new(Clicks::default());
    let shared = clicks.clone();
    let (_, cx) = cx.add_window_view(move |_, _| Host {
        clicks: shared,
        changes,
        applying,
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (clicks, cx)
}

#[test]
fn summary_pluralizes() {
    assert_eq!(summary(1, 0), "1 change");
    assert_eq!(summary(1, 1), "1 change in 1 row");
    assert_eq!(summary(3, 2), "3 changes in 2 rows");
}

#[gpui::test]
fn no_changes_means_no_bar(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, 0, false);
    assert!(cx.debug_bounds("pending-bar").is_none());
}

#[gpui::test]
fn the_buttons_report_clicks(cx: &mut TestAppContext) {
    let (clicks, cx) = setup(cx, 3, false);
    for name in ["pending-apply", "pending-discard", "pending-undo"] {
        let bounds = cx.debug_bounds(name).expect("painted");
        cx.simulate_click(bounds.center(), Modifiers::none());
    }
    assert_eq!(
        (clicks.apply.get(), clicks.discard.get(), clicks.undo.get()),
        (1, 1, 1)
    );
}

#[gpui::test]
fn clicks_do_nothing_while_applying(cx: &mut TestAppContext) {
    let (clicks, cx) = setup(cx, 3, true);
    for name in ["pending-apply", "pending-discard", "pending-undo"] {
        let bounds = cx.debug_bounds(name).expect("painted");
        cx.simulate_click(bounds.center(), Modifiers::none());
    }
    assert_eq!(
        (clicks.apply.get(), clicks.discard.get(), clicks.undo.get()),
        (0, 0, 0)
    );
}

#[gpui::test]
fn stop_shows_only_while_applying(cx: &mut TestAppContext) {
    let (_, idle) = setup(cx, 3, false);
    assert!(idle.debug_bounds("pending-stop").is_none());
}

#[gpui::test]
fn stop_stops_a_save_under_way(cx: &mut TestAppContext) {
    let (clicks, cx) = setup(cx, 3, true);
    let bounds = cx.debug_bounds("pending-stop").expect("painted");
    cx.simulate_click(bounds.center(), Modifiers::none());
    assert_eq!(clicks.stop.get(), 1);
}
