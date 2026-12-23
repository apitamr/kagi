//! Moving columns.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    Entity, Focusable, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    point, px,
};

use super::*;

type Events = Rc<RefCell<Vec<TableEvent>>>;

/// Four columns A..D, three rows (a0 b0 c0 d0, ...).
fn grid(
    cx: &mut TestAppContext,
    reorderable: bool,
    frozen: usize,
) -> (Entity<Table>, &mut VisualTestContext, Events) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(move |_, cx| {
        Table::new(
            ["A", "B", "C", "D"]
                .into_iter()
                .map(|title| Column::new(title).editable().sortable().width(px(80.)))
                .collect(),
            cx,
        )
        .cell_ranges(true)
        .multi_select(true)
        .reorderable_columns(reorderable)
        .frozen_columns(frozen)
        .rows(
            (0..3)
                .map(|r| {
                    ["a", "b", "c", "d"]
                        .into_iter()
                        .map(|l| format!("{l}{r}").into())
                        .collect()
                })
                .collect(),
        )
    });
    let events = Events::default();
    let sink = events.clone();
    cx.update(|window, cx| {
        cx.subscribe(&table, move |_, event: &TableEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
        window.focus(&table.focus_handle(cx), cx);
    });
    cx.run_until_parked();
    (table, cx, events)
}

fn order(table: &Entity<Table>, cx: &VisualTestContext) -> Vec<usize> {
    table.read_with(cx, |t, _| t.column_order().to_vec())
}

fn header_x(cx: &mut VisualTestContext, column: &'static str) -> Pixels {
    cx.debug_bounds(column).expect("header painted").left()
}

const HEADERS: [&str; 4] = [
    "table-header-0",
    "table-header-1",
    "table-header-2",
    "table-header-3",
];

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    let (button, none) = (MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_down(from, button, none);
    for step in [0.2, 0.6, 1.0] {
        cx.simulate_mouse_move(from + (to - from) * step, button, none);
    }
    cx.simulate_mouse_up(to, button, none);
    cx.run_until_parked();
}

#[gpui::test]
fn moving_a_column_redraws_headers_and_cells_in_the_new_order(cx: &mut TestAppContext) {
    let (table, cx, events) = grid(cx, false, 0);
    table.update(cx, |t, cx| t.move_column(3, 0, cx));
    cx.run_until_parked();
    assert_eq!(order(&table, cx), [3, 0, 1, 2]);
    let xs: Vec<_> = [3, 0, 1, 2].map(|c| header_x(cx, HEADERS[c])).to_vec();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "{xs:?}");
    assert!(events.borrow().contains(&TableEvent::ColumnsChange));
    let cell_d = cx.debug_bounds("table-cell-0-3").unwrap().left();
    let cell_a = cx.debug_bounds("table-cell-0-0").unwrap().left();
    assert!(cell_d < cell_a);
}

#[gpui::test]
fn indexes_stay_the_columns_own(cx: &mut TestAppContext) {
    let (table, cx, events) = grid(cx, false, 0);
    table.update(cx, |t, cx| {
        t.move_column(2, 0, cx);
        // Display order is C A B D: column 2 shows first.
        t.select_display(0, false, false, cx);
    });
    cx.simulate_keystrokes("enter");
    cx.simulate_input("x");
    cx.simulate_keystrokes("enter");
    let cell_edits: Vec<_> = events
        .borrow()
        .iter()
        .filter_map(|e| match e {
            TableEvent::CellEdited { row, column, value } => {
                Some((*row, *column, value.to_string()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        cell_edits,
        [(0, 2, "c0x".to_string())],
        "column C's own index"
    );
}

#[gpui::test]
fn the_cell_cursor_range_and_copy_follow_the_display_order(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, false, 0);
    table.update(cx, |t, cx| {
        t.move_column(3, 1, cx);
        // Display order: A D B C.
        t.select_display(0, false, false, cx);
    });
    table.read_with(cx, |t, _| assert_eq!(t.cursor_cell(), Some((0, 0))));
    cx.simulate_keystrokes("right");
    table.read_with(cx, |t, _| {
        assert_eq!(t.cursor_cell(), Some((0, 3)), "D comes next");
    });
    cx.simulate_keystrokes("right");
    table.read_with(cx, |t, _| assert_eq!(t.cursor_cell(), Some((0, 1))));
    cx.simulate_keystrokes("left shift-right shift-right");
    let range = table.read_with(cx, |t, _| t.selected_range()).unwrap();
    assert_eq!(range.columns, [3, 1, 2]);
    cx.simulate_keystrokes("secondary-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("d0\tb0\tc0"));
}

#[gpui::test]
fn selected_rows_copy_in_the_display_order_too(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, false, 0);
    table.update(cx, |t, cx| {
        t.move_column(0, 3, cx);
        t.select_display(1, false, false, cx);
    });
    table.read_with(cx, |t, _| {
        assert_eq!(t.selected_text(false), "b1\tc1\td1\ta1");
    });
}

#[gpui::test]
fn frozen_columns_stay_first_and_move_among_themselves(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, false, 2);
    table.update(cx, |t, cx| {
        t.move_column(3, 0, cx);
        assert_eq!(
            t.column_order(),
            [0, 1, 3, 2],
            "a free column stops after the frozen ones"
        );
        t.move_column(0, 3, cx);
        assert_eq!(
            t.column_order(),
            [1, 0, 3, 2],
            "a frozen column stops among the frozen"
        );
    });
}

#[gpui::test]
fn the_order_can_be_reset_and_hidden_columns_keep_their_place(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, false, 0);
    table.update(cx, |t, cx| {
        t.set_column_visible(1, false, cx);
        t.move_column(3, 1, cx);
        assert_eq!(t.column_order(), [0, 3, 1, 2]);
        t.set_column_visible(1, true, cx);
        assert_eq!(t.column_order(), [0, 3, 1, 2], "B comes back after D");
        t.reset_column_order(cx);
        assert_eq!(t.column_order(), [0, 1, 2, 3]);
    });
}

#[gpui::test]
fn dragging_a_header_moves_its_column(cx: &mut TestAppContext) {
    let (table, cx, events) = grid(cx, true, 0);
    let from = cx.debug_bounds("table-header-2").unwrap().center();
    let target = cx.debug_bounds("table-header-0").unwrap();
    drag(cx, from, point(target.left() + px(6.), target.center().y));
    assert_eq!(order(&table, cx), [2, 0, 1, 3]);
    assert!(events.borrow().contains(&TableEvent::ColumnsChange));
    let from = cx.debug_bounds("table-header-2").unwrap().center();
    let target = cx.debug_bounds("table-header-3").unwrap();
    drag(cx, from, point(target.right() - px(6.), target.center().y));
    assert_eq!(order(&table, cx), [0, 1, 3, 2]);
}

#[gpui::test]
fn dropping_a_header_where_it_already_is_changes_nothing(cx: &mut TestAppContext) {
    let (table, cx, events) = grid(cx, true, 0);
    let from = cx.debug_bounds("table-header-1").unwrap().center();
    let next = cx.debug_bounds("table-header-2").unwrap();
    drag(cx, from, point(next.left() + px(6.), next.center().y));
    assert_eq!(order(&table, cx), [0, 1, 2, 3]);
    assert!(!events.borrow().contains(&TableEvent::ColumnsChange));
}

#[gpui::test]
fn without_the_option_a_header_drag_moves_nothing(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, false, 0);
    let from = cx.debug_bounds("table-header-2").unwrap().center();
    let target = cx.debug_bounds("table-header-0").unwrap();
    drag(cx, from, point(target.left() + px(6.), target.center().y));
    assert_eq!(order(&table, cx), [0, 1, 2, 3]);
}

#[gpui::test]
fn clicking_a_header_still_sorts_when_columns_can_move(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, true, 0);
    let header = cx.debug_bounds("table-header-1").unwrap().center();
    cx.simulate_click(header, Modifiers::none());
    table.read_with(cx, |t, _| {
        assert_eq!(t.sort(), Some((1, SortDirection::Ascending)));
    });
}
