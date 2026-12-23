use std::{cell::RefCell, rc::Rc};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

use super::*;

type Events = Rc<RefCell<Vec<QueryHistoryEvent>>>;

/// 2024-03-10 12:00:00 UTC.
const NOW: i64 = 1_710_072_000;

fn open(cx: &mut TestAppContext) -> (Entity<QueryHistory>, &mut VisualTestContext, Events) {
    cx.update(crate::init);
    let (history, cx) = cx.add_window_view(QueryHistory::new);
    let events = Events::default();
    let sink = events.clone();
    cx.update(|window, cx| {
        window.activate_window();
        cx.subscribe(&history, move |_, event: &QueryHistoryEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    history.update(cx, |h, cx| {
        h.set_now(NOW, cx);
        h.set_entries(
            vec![
                HistoryEntry::new(1, "SELECT * FROM users", NOW - 3600)
                    .rows(10)
                    .duration_ms(12),
                HistoryEntry::new(2, "UPDATE t SET a = 1", NOW - 1800)
                    .error("syntax error")
                    .tag("fix"),
                HistoryEntry::new(3, "SELECT 1", NOW - 3 * 86_400).favourite(true),
            ],
            cx,
        );
    });
    cx.run_until_parked();
    (history, cx, events)
}

fn sel(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn click(cx: &mut VisualTestContext, selector: String) {
    let at = cx
        .debug_bounds(sel(selector.clone()))
        .unwrap_or_else(|| panic!("{selector} not drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
}

fn focus(history: &Entity<QueryHistory>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus(&history.focus_handle(cx), cx));
}

fn selected(history: &Entity<QueryHistory>, cx: &VisualTestContext) -> Option<u64> {
    history.read_with(cx, |h, _| h.selected().map(|e| e.id))
}

#[gpui::test]
fn entries_are_listed_newest_first_under_day_headings(cx: &mut TestAppContext) {
    let (history, cx, _) = open(cx);
    let top = |id: u64, cx: &mut VisualTestContext| {
        cx.debug_bounds(sel(format!("history-row-{id}")))
            .unwrap()
            .top()
    };
    assert!(top(2, cx) < top(1, cx), "newest first");
    assert!(top(1, cx) < top(3, cx), "older after");
    history.read_with(cx, |h, _| assert_eq!(h.entries().len(), 3));
}

#[gpui::test]
fn arrows_move_the_selection_over_entries_and_skip_headings(cx: &mut TestAppContext) {
    let (history, cx, _) = open(cx);
    focus(&history, cx);
    cx.simulate_keystrokes("down");
    assert_eq!(selected(&history, cx), Some(2));
    cx.simulate_keystrokes("down down");
    assert_eq!(selected(&history, cx), Some(3), "across the heading");
    cx.simulate_keystrokes("down");
    assert_eq!(selected(&history, cx), Some(3), "stops at the end");
    cx.simulate_keystrokes("home");
    assert_eq!(selected(&history, cx), Some(2));
    cx.simulate_keystrokes("end up");
    assert_eq!(selected(&history, cx), Some(1));
}

#[gpui::test]
fn enter_opens_and_cmd_enter_runs_the_selected_entry(cx: &mut TestAppContext) {
    let (history, cx, events) = open(cx);
    focus(&history, cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [], "nothing selected yet");
    cx.simulate_keystrokes("down enter secondary-enter");
    assert_eq!(
        *events.borrow(),
        [QueryHistoryEvent::Open(2), QueryHistoryEvent::Run(2)]
    );
}

#[gpui::test]
fn a_double_click_opens_and_a_click_selects(cx: &mut TestAppContext) {
    let (history, cx, events) = open(cx);
    let at = cx.debug_bounds("history-row-1").unwrap();
    let point = gpui::point(at.center().x + gpui::px(60.), at.center().y);
    cx.simulate_click(point, Modifiers::none());
    assert_eq!(selected(&history, cx), Some(1));
    assert_eq!(*events.borrow(), []);
    cx.simulate_event(gpui::MouseDownEvent {
        position: point,
        button: gpui::MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: point,
        button: gpui::MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    assert_eq!(events.borrow().last(), Some(&QueryHistoryEvent::Open(1)));
}

#[gpui::test]
fn the_star_and_space_toggle_a_favourite_and_report_it(cx: &mut TestAppContext) {
    let (history, cx, events) = open(cx);
    click(cx, "history-star-1".into());
    assert_eq!(
        *events.borrow(),
        [QueryHistoryEvent::Favourite {
            id: 1,
            favourite: true
        }]
    );
    assert_eq!(
        selected(&history, cx),
        None,
        "the star doesn't select the row"
    );
    focus(&history, cx);
    history.update(cx, |h, cx| h.select(1, cx));
    cx.simulate_keystrokes("space");
    assert_eq!(
        events.borrow().last(),
        Some(&QueryHistoryEvent::Favourite {
            id: 1,
            favourite: false
        })
    );
}

#[gpui::test]
fn delete_removes_and_selects_the_next_entry(cx: &mut TestAppContext) {
    let (history, cx, events) = open(cx);
    focus(&history, cx);
    cx.simulate_keystrokes("down delete");
    assert_eq!(*events.borrow(), [QueryHistoryEvent::Remove(2)]);
    assert_eq!(selected(&history, cx), Some(1));
    history.read_with(cx, |h, _| assert_eq!(h.entries().len(), 2));
}

#[gpui::test]
fn clear_keeps_favourites_and_reports_once(cx: &mut TestAppContext) {
    let (history, cx, events) = open(cx);
    click(cx, "history-clear".into());
    assert_eq!(*events.borrow(), [QueryHistoryEvent::Clear]);
    history.read_with(cx, |h, _| {
        assert_eq!(h.entries().iter().map(|e| e.id).collect::<Vec<_>>(), [3]);
    });
    click(cx, "history-clear".into());
    assert_eq!(events.borrow().len(), 1, "nothing left to clear");
}

#[gpui::test]
fn typing_in_the_search_box_filters_and_the_favourites_button_narrows(cx: &mut TestAppContext) {
    let (history, cx, _) = open(cx);
    let search = history.read_with(cx, |h, _| h.search.clone());
    cx.update(|window, cx| window.focus(&search.focus_handle(cx), cx));
    cx.simulate_input("users");
    assert!(cx.debug_bounds("history-row-1").is_some());
    assert!(cx.debug_bounds("history-row-2").is_none());
    history.update(cx, |h, cx| h.search.update(cx, |i, cx| i.set_text("", cx)));
    history.update(cx, |h, cx| {
        h.filter.text.clear();
        h.reflow();
        cx.notify();
    });
    click(cx, "history-favourites".into());
    assert!(cx.debug_bounds("history-row-1").is_none());
    assert!(cx.debug_bounds("history-row-3").is_some());
}

#[gpui::test]
fn pushing_an_entry_with_a_known_id_replaces_it(cx: &mut TestAppContext) {
    let (history, cx, _) = open(cx);
    history.update(cx, |h, cx| {
        h.push(HistoryEntry::new(1, "SELECT 2", NOW), cx);
        h.push(HistoryEntry::new(9, "SELECT 9", NOW), cx);
    });
    history.read_with(cx, |h, _| {
        assert_eq!(h.entries().len(), 4);
        assert_eq!(h.entries()[0].sql.as_ref(), "SELECT 2");
    });
}

#[gpui::test]
fn an_empty_history_shows_its_text(cx: &mut TestAppContext) {
    let (history, cx, _) = open(cx);
    history.update(cx, |h, cx| h.set_entries(vec![], cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("history-row-1").is_none());
}

#[gpui::test]
fn an_xsmall_header_is_as_tall_as_a_medium_toolbar(cx: &mut TestAppContext) {
    let (history, cx, _) = open(cx);
    let height = |cx: &mut VisualTestContext| {
        cx.debug_bounds("history-header")
            .expect("the header")
            .size
            .height
    };
    assert!(
        height(cx) > Size::Medium.control_height(),
        "roomy by default"
    );
    history.update(cx, |h, cx| h.set_size(Size::XSmall, cx));
    cx.run_until_parked();
    assert_eq!(height(cx), Size::Medium.control_height());
}
