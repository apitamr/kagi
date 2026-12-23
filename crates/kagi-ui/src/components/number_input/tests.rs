#![allow(clippy::float_cmp)] // Values are rounded, so exact.

use std::{cell::RefCell, rc::Rc};

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;

fn setup(
    cx: &mut TestAppContext,
    build: impl FnOnce(NumberInput) -> NumberInput + 'static,
) -> (
    Entity<NumberInput>,
    Rc<RefCell<Vec<NumberInputEvent>>>,
    &mut VisualTestContext,
) {
    cx.update(crate::init);
    let (number, cx) = cx.add_window_view(|window, cx| build(NumberInput::new(window, cx)));
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|window, cx| {
        cx.subscribe(&number, move |_, event: &NumberInputEvent, _| {
            sink.borrow_mut().push(*event);
        })
        .detach();
        window.focus(&number.focus_handle(cx), cx);
    });
    cx.run_until_parked();
    (number, events, cx)
}

fn text(number: &Entity<NumberInput>, cx: &mut VisualTestContext) -> String {
    number.read_with(cx, |n, cx| n.input.read(cx).text().to_string())
}

#[gpui::test]
fn arrow_keys_step_within_limits(cx: &mut TestAppContext) {
    let (number, events, cx) = setup(cx, |n| n.min(0.).max(3.).default_value(2.));
    assert_eq!(text(&number, cx), "2");

    cx.simulate_keystrokes("up up");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 3.));
    assert_eq!(text(&number, cx), "3");

    cx.simulate_keystrokes("down down down down");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 0.));
    assert_eq!(
        *events.borrow(),
        [3., 2., 1., 0.].map(NumberInputEvent::Change),
        "no event for steps blocked by a limit"
    );
}

#[gpui::test]
fn page_keys_and_shift_arrows_take_ten_steps(cx: &mut TestAppContext) {
    let (number, _, cx) = setup(cx, |n| n.step(5.));
    cx.simulate_keystrokes("pageup");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 50.));
    cx.simulate_keystrokes("shift-down down");
    number.read_with(cx, |n, _| assert_eq!(n.value(), -5.));
}

#[gpui::test]
fn steps_land_on_the_grid_without_float_noise(cx: &mut TestAppContext) {
    let (number, _, cx) = setup(cx, |n| n.step(0.1).default_value(0.1));
    cx.simulate_keystrokes("up up");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 0.3));
    assert_eq!(text(&number, cx), "0.3");
}

#[gpui::test]
fn off_the_grid_the_first_step_goes_to_a_neighbor(cx: &mut TestAppContext) {
    let (number, _, cx) = setup(cx, |n| n.precision(1).default_value(3.3));
    cx.simulate_keystrokes("up");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 4.));
    number.update(cx, |n, cx| n.set_value(3.3, cx));
    cx.simulate_keystrokes("down");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 3.));
}

#[gpui::test]
fn typing_updates_the_value_and_enter_clamps(cx: &mut TestAppContext) {
    let (number, events, cx) = setup(cx, |n| n.min(5.).max(10.).step(0.5));
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("7.5");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 7.5));

    // "1" is below min but allowed, since it could still become 10.
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("1");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 7.5, "not a value yet"));
    cx.simulate_keystrokes("enter");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 5.));
    assert_eq!(text(&number, cx), "5.0");
    assert_eq!(events.borrow().last(), Some(&NumberInputEvent::Submit(5.)));
}

#[gpui::test]
fn empty_text_is_restored(cx: &mut TestAppContext) {
    let (number, _, cx) = setup(cx, |n| n.default_value(4.));
    cx.simulate_keystrokes("secondary-a backspace");
    assert_eq!(text(&number, cx), "");
    cx.simulate_keystrokes("enter");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 4.));
    assert_eq!(text(&number, cx), "4");
}

#[gpui::test]
fn step_buttons_step_and_focus_the_field(cx: &mut TestAppContext) {
    let (number, _, cx) = setup(cx, |n| n.max(1.));
    cx.update(gpui::Window::blur);
    let up = cx
        .debug_bounds("number-input-increment")
        .expect("increment button");
    cx.simulate_click(up.center(), gpui::Modifiers::default());
    number.read_with(cx, |n, _| assert_eq!(n.value(), 1.));
    cx.update(|window, cx| {
        assert!(number.focus_handle(cx).is_focused(window));
    });

    cx.simulate_click(up.center(), gpui::Modifiers::default());
    number.read_with(cx, |n, _| assert_eq!(n.value(), 1.));
}

#[test]
fn reachable_text_can_still_become_a_number_in_range() {
    let guests = |text| reachable(text, 1., 10., 0);
    for ok in ["", "1", "10", "5"] {
        assert!(guests(ok), "{ok:?} should be allowed");
    }
    for bad in ["0", "11", "01", "-", "-1", "1.", "a", " 5"] {
        assert!(!guests(bad), "{bad:?} should be rejected");
    }

    // 10..=99: "1" is below min but can still become 15.
    assert!(reachable("1", 10., 99., 0));
    assert!(!reachable("100", 10., 99., 0));

    let opacity = |text| reachable(text, 0., 1., 2);
    for ok in ["0", "0.", ".", "0.8", "0.85", "1", "1.", "1.0", "1.00"] {
        assert!(opacity(ok), "{ok:?} should be allowed");
    }
    for bad in ["0.855", "1.5", "2", "00"] {
        assert!(!opacity(bad), "{bad:?} should be rejected");
    }

    let free = |text| reachable(text, f64::NEG_INFINITY, f64::INFINITY, 1);
    for ok in ["-", "-3", "-3.5", "12345", ".5"] {
        assert!(free(ok), "{ok:?} should be allowed");
    }
    // -20..=-5: "-1" can still become -15, "-3" can't be finished.
    assert!(reachable("-1", -20., -5., 0));
    assert!(!reachable("-3", -20., -5., 0));
    /*
     * Positive text when every allowed number is negative (and min is
     * unbounded) is rejected without looping forever.
     */
    assert!(!reachable("3", f64::NEG_INFINITY, -5., 0));
}

#[gpui::test]
fn keys_that_cannot_lead_to_a_number_in_range_are_ignored(cx: &mut TestAppContext) {
    let (number, _, cx) = setup(cx, |n| n.min(1.).max(10.).default_value(1.));
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("0");
    assert_eq!(text(&number, cx), "1", "0 can't become 1..=10");
    cx.simulate_keystrokes("secondary-a backspace");
    cx.simulate_input("0");
    assert_eq!(text(&number, cx), "");
    cx.simulate_input("7x");
    assert_eq!(text(&number, cx), "7");
    number.read_with(cx, |n, _| assert_eq!(n.value(), 7.));
}
