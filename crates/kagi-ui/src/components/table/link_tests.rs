//! Link columns.

use std::{cell::RefCell, rc::Rc};

use gpui::{TestAppContext, VisualTestContext};

use super::*;

fn events(table: &Entity<Table>, cx: &mut VisualTestContext) -> Rc<RefCell<Vec<TableEvent>>> {
    let events = Rc::new(RefCell::new(Vec::new()));
    cx.update(|window, cx| {
        let events = events.clone();
        cx.subscribe(table, move |_, event: &TableEvent, _| {
            if let TableEvent::FollowLink { .. } = event {
                events.borrow_mut().push(event.clone());
            }
        })
        .detach();
        window.focus(&table.focus_handle(cx), cx);
    });
    events
}

#[gpui::test]
fn links_show_on_non_null_cells_and_follow_by_click_or_key(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("id"), Column::new("user_id")], cx)
            .cell_ranges(true)
            .link_columns([1])
            .rows(vec![
                vec!["1".into(), "7".into()],
                vec!["2".into(), NULL_CELL.into()],
            ])
    });
    let followed = events(&table, cx);
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-link-0-1").is_some());
    assert!(
        cx.debug_bounds("table-link-1-1").is_none(),
        "NULL leads nowhere"
    );
    assert!(
        cx.debug_bounds("table-link-0-0").is_none(),
        "not a link column"
    );

    let arrow = cx.debug_bounds("table-link-0-1").unwrap().center();
    cx.simulate_click(arrow, gpui::Modifiers::default());
    assert!(
        table.read_with(cx, |t, _| t.selected_range().is_none()),
        "the click is the arrow's, not a range"
    );

    table.update(cx, |t, cx| {
        t.active = Some(0);
        t.active_column = Some(1);
        cx.notify();
    });
    cx.simulate_keystrokes("secondary-enter");
    table.update(cx, |t, cx| {
        t.active = Some(1);
        cx.notify();
    });
    cx.simulate_keystrokes("secondary-enter");
    assert_eq!(
        *followed.borrow(),
        vec![
            TableEvent::FollowLink { row: 0, column: 1 },
            TableEvent::FollowLink { row: 0, column: 1 },
        ]
    );

    table.update(cx, |t, cx| t.set_link_columns([], cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-link-0-1").is_none());
}

#[gpui::test]
fn each_of_a_rows_links_follows_its_own_click(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("order_id"), Column::new("product_id")], cx)
            .link_columns([0, 1])
            .rows(vec![vec!["1".into(), "38".into()]])
    });
    let followed = events(&table, cx);
    cx.run_until_parked();

    for arrow in ["table-link-0-1", "table-link-0-0"] {
        let arrow = cx.debug_bounds(arrow).unwrap().center();
        cx.simulate_click(arrow, gpui::Modifiers::default());
    }
    assert_eq!(
        *followed.borrow(),
        vec![
            TableEvent::FollowLink { row: 0, column: 1 },
            TableEvent::FollowLink { row: 0, column: 0 },
        ]
    );
}

#[gpui::test]
fn a_guessed_link_is_still_followed_and_says_it_is_a_guess(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("id"), Column::new("user_id")], cx)
            .cell_ranges(true)
            .link_columns([1])
            .rows(vec![vec!["1".into(), "7".into()]])
    });
    let followed = events(&table, cx);
    table.update(cx, |table, cx| {
        table.set_guessed_links([1], "No foreign key: a guess", cx);
    });
    cx.run_until_parked();
    assert!(table.read_with(cx, |t, _| t.is_guessed_link(1)));
    assert!(!table.read_with(cx, |t, _| t.is_guessed_link(0)));
    let arrow = cx
        .debug_bounds("table-link-0-1")
        .expect("an arrow")
        .center();
    cx.simulate_click(arrow, gpui::Modifiers::none());
    assert_eq!(
        *followed.borrow(),
        [TableEvent::FollowLink { row: 0, column: 1 }]
    );
}
