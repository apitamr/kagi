/*!
 * Interaction tests for the table's grid features: cell ranges, fills,
 * clipboard and frozen columns.
 */

use std::{cell::RefCell, rc::Rc};

use gpui::{
    ClipboardItem, Entity, Focusable, Modifiers, MouseButton, TestAppContext, VisualTestContext,
    point, px,
};

use super::*;

type Events = Rc<RefCell<Vec<TableEvent>>>;

fn grid(cx: &mut TestAppContext) -> (Entity<Table>, &mut VisualTestContext, Events) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            vec![
                Column::new("A").editable(),
                Column::new("B"),
                Column::new("C").editable(),
            ],
            cx,
        )
        .cell_ranges(true)
        .rows(
            (0..4)
                .map(|r| {
                    vec![
                        format!("a{r}").into(),
                        format!("b{r}").into(),
                        format!("c{r}").into(),
                    ]
                })
                .collect(),
        )
    });
    let events = Events::default();
    let sink = events.clone();
    cx.update(|window, cx| {
        cx.subscribe(&table, move |_, event: &TableEvent, _| {
            if matches!(event, TableEvent::CellsEdited { .. }) {
                sink.borrow_mut().push(event.clone());
            }
        })
        .detach();
        window.focus(&table.focus_handle(cx), cx);
    });
    cx.run_until_parked();
    (table, cx, events)
}

fn range(
    table: &Entity<Table>,
    cx: &VisualTestContext,
) -> Option<(Vec<usize>, std::ops::Range<usize>)> {
    // As a span of column indexes: these tables keep their natural order.
    table.read_with(cx, |t, _| {
        t.selected_range().map(|r| {
            let low = r.columns.iter().min().copied().unwrap_or(0);
            let high = r.columns.iter().max().copied().unwrap_or(0);
            (r.rows, low..high + 1)
        })
    })
}

fn edits(list: &[(usize, usize, &str)]) -> TableEvent {
    TableEvent::CellsEdited {
        edits: list
            .iter()
            .map(|&(row, column, value)| CellEdit {
                row,
                column,
                value: value.to_string().into(),
            })
            .collect(),
    }
}

fn centre(cx: &mut VisualTestContext, selector: &'static str) -> gpui::Point<gpui::Pixels> {
    cx.debug_bounds(selector).expect("cell rendered").center()
}

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Modifiers::default()
    }
}

#[gpui::test]
fn a_plain_table_has_no_range(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("A").editable()], cx).rows(vec![vec!["a".into()]])
    });
    table.read_with(cx, |t, _| assert_eq!(t.selected_range(), None));
}

#[gpui::test]
fn shift_arrows_grow_a_range_from_the_cursor(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx);
    assert_eq!(range(&table, cx), None, "no cursor yet");
    cx.simulate_keystrokes("down");
    assert_eq!(range(&table, cx), Some((vec![0], 0..1)));

    cx.simulate_keystrokes("shift-down shift-right");
    assert_eq!(range(&table, cx), Some((vec![0, 1], 0..2)));
    cx.simulate_keystrokes("shift-down shift-down shift-down shift-right shift-right");
    assert_eq!(
        range(&table, cx),
        Some((vec![0, 1, 2, 3], 0..3)),
        "stops at the table's edges"
    );

    cx.simulate_keystrokes("shift-up shift-left");
    assert_eq!(range(&table, cx), Some((vec![0, 1, 2], 0..2)));
}

#[gpui::test]
fn plain_arrows_and_escape_collapse_the_range(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx);
    cx.simulate_keystrokes("down shift-down shift-right");
    cx.simulate_keystrokes("escape");
    assert_eq!(
        range(&table, cx),
        Some((vec![1], 1..2)),
        "Escape keeps the cursor cell"
    );
    cx.simulate_keystrokes("shift-down shift-down down");
    assert_eq!(
        range(&table, cx),
        Some((vec![3], 1..2)),
        "a plain arrow moves the cursor alone"
    );
    cx.simulate_keystrokes("escape");
    table.read_with(cx, |t, _| {
        assert_eq!(t.selected_row(), None, "a second Escape clears the cursor");
    });
}

#[gpui::test]
fn select_all_covers_every_cell(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx);
    cx.simulate_keystrokes("down secondary-a");
    assert_eq!(range(&table, cx), Some((vec![0, 1, 2, 3], 0..3)));
}

#[gpui::test]
fn clicking_and_dragging_selects_a_rectangle(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx);
    let none = Modifiers::default();
    let at = centre(cx, "table-cell-0-0");
    cx.simulate_mouse_down(at, MouseButton::Left, none);
    let at = centre(cx, "table-cell-1-1");
    cx.simulate_mouse_move(at, Some(MouseButton::Left), none);
    let at = centre(cx, "table-cell-2-2");
    cx.simulate_mouse_move(at, Some(MouseButton::Left), none);
    let at = centre(cx, "table-cell-2-2");
    cx.simulate_mouse_up(at, MouseButton::Left, none);
    assert_eq!(range(&table, cx), Some((vec![0, 1, 2], 0..3)));

    let at = centre(cx, "table-cell-3-0");
    cx.simulate_mouse_move(at, None, none);
    assert_eq!(range(&table, cx), Some((vec![0, 1, 2], 0..3)));

    let at = centre(cx, "table-cell-3-1");
    cx.simulate_click(at, none);
    assert_eq!(
        range(&table, cx),
        Some((vec![3], 1..2)),
        "a click starts over"
    );
    let at = centre(cx, "table-cell-1-0");
    cx.simulate_click(at, shift());
    assert_eq!(
        range(&table, cx),
        Some((vec![1, 2, 3], 0..2)),
        "Shift-click extends"
    );
}

#[gpui::test]
fn dragging_without_a_press_does_nothing(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx);
    let at = centre(cx, "table-cell-0-0");
    cx.simulate_click(at, Modifiers::default());
    let away = centre(cx, "table-cell-2-2");
    cx.simulate_mouse_move(away, Some(MouseButton::Left), Modifiers::default());
    assert_eq!(range(&table, cx), Some((vec![0], 0..1)));
}

#[gpui::test]
fn fill_down_copies_the_top_row_into_editable_columns(cx: &mut TestAppContext) {
    let (_, cx, events) = grid(cx);
    cx.simulate_keystrokes("down shift-down shift-down shift-right shift-right secondary-d");
    assert_eq!(
        *events.borrow(),
        vec![edits(&[
            (1, 0, "a0"),
            (2, 0, "a0"),
            (1, 2, "c0"),
            (2, 2, "c0")
        ])],
        "column B isn't editable"
    );
}

#[gpui::test]
fn fill_right_and_single_cell_fills(cx: &mut TestAppContext) {
    let (_, cx, events) = grid(cx);
    cx.simulate_keystrokes("down shift-right shift-right secondary-r");
    assert_eq!(*events.borrow(), vec![edits(&[(0, 2, "a0")])]);
    events.borrow_mut().clear();

    cx.simulate_keystrokes("escape down secondary-d");
    assert_eq!(*events.borrow(), vec![edits(&[(1, 2, "c0")])]);

    events.borrow_mut().clear();
    cx.simulate_keystrokes("up up secondary-d");
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn fills_follow_the_displayed_order(cx: &mut TestAppContext) {
    let (table, cx, events) = grid(cx);
    table.update(cx, |t, cx| t.sort_by(0, SortDirection::Descending, cx));
    cx.run_until_parked();
    // Displayed a3, a2, a1, a0: the top row is data row 3.
    cx.simulate_keystrokes("down shift-down secondary-d");
    assert_eq!(*events.borrow(), vec![edits(&[(2, 0, "a3")])]);
}

#[gpui::test]
fn a_fill_that_changes_nothing_emits_nothing(cx: &mut TestAppContext) {
    let (table, cx, events) = grid(cx);
    table.update(cx, |t, cx| t.set_cell(1, 0, "a0", cx));
    cx.simulate_keystrokes("down shift-down secondary-d");
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn copy_puts_the_range_on_the_clipboard(cx: &mut TestAppContext) {
    let (_, cx, _) = grid(cx);
    cx.simulate_keystrokes("down shift-down shift-right secondary-c");
    let text = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(text.as_deref(), Some("a0\tb0\na1\tb1"));
}

#[gpui::test]
fn paste_writes_a_block_from_the_top_left(cx: &mut TestAppContext) {
    let (_, cx, events) = grid(cx);
    cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("x\ty\nz\tw".into())));
    cx.simulate_keystrokes("down secondary-v");
    assert_eq!(
        *events.borrow(),
        vec![edits(&[(0, 0, "x"), (1, 0, "z")])],
        "the block's second column lands on B, which isn't editable"
    );
}

#[gpui::test]
fn pasting_one_value_fills_the_range(cx: &mut TestAppContext) {
    let (_, cx, events) = grid(cx);
    cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("q".into())));
    cx.simulate_keystrokes("down shift-down secondary-v");
    assert_eq!(*events.borrow(), vec![edits(&[(0, 0, "q"), (1, 0, "q")])]);
}

#[gpui::test]
fn delete_clears_the_range(cx: &mut TestAppContext) {
    let (_, cx, events) = grid(cx);
    cx.simulate_keystrokes("down shift-down delete");
    assert_eq!(*events.borrow(), vec![edits(&[(0, 0, ""), (1, 0, "")])]);
    events.borrow_mut().clear();
    cx.simulate_keystrokes("right backspace");
    assert!(events.borrow().is_empty(), "column B isn't editable");
}

#[gpui::test]
fn set_cells_applies_every_edit(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx);
    table.update(cx, |t, cx| {
        t.set_cells(
            [
                CellEdit {
                    row: 0,
                    column: 0,
                    value: "p".into(),
                },
                CellEdit {
                    row: 2,
                    column: 2,
                    value: "q".into(),
                },
                CellEdit {
                    row: 9,
                    column: 0,
                    value: "gone".into(),
                },
            ],
            cx,
        );
        assert_eq!(t.row(0).map(|r| r[0].as_ref()), Some("p"));
        assert_eq!(t.row(2).map(|r| r[2].as_ref()), Some("q"));
    });
}

#[gpui::test]
fn frozen_columns_stay_while_the_rest_scroll(cx: &mut TestAppContext) {
    cx.update(crate::init);
    // Four 700px columns overflow the 1920px test window.
    let (_, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            (0..4)
                .map(|ix| Column::new(format!("C{ix}")).width(px(700.)))
                .collect(),
            cx,
        )
        .frozen_columns(1)
        .rows(vec![vec!["a".into(); 4]])
    });
    cx.run_until_parked();
    let left = |cx: &mut VisualTestContext, selector: &'static str| {
        cx.debug_bounds(selector).expect("rendered").left()
    };
    let (frozen, moving, header) = (
        left(cx, "table-cell-0-0"),
        left(cx, "table-cell-0-2"),
        left(cx, "table-header-0"),
    );

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(px(400.), px(60.)),
        delta: gpui::ScrollDelta::Pixels(point(px(-300.), px(0.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(left(cx, "table-cell-0-0"), frozen, "the frozen cell stays");
    assert_eq!(left(cx, "table-header-0"), header, "and so does its header");
    assert_eq!(
        left(cx, "table-cell-0-2"),
        moving - px(300.),
        "the others move"
    );
}

#[gpui::test]
fn a_wide_row_builds_only_the_columns_in_view(cx: &mut TestAppContext) {
    cx.update(crate::init);
    // Forty 200px columns overflow the 1920px test window.
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            (0..40)
                .map(|ix| Column::new(format!("C{ix}")).width(px(200.)))
                .collect(),
            cx,
        )
        .frozen_columns(1)
        .rows(vec![vec!["a".into(); 40]])
    });
    cx.run_until_parked();
    let built =
        |cx: &mut VisualTestContext| table.read_with(cx, |t, _| t.column_window().map(|w| w.range));
    let first = built(cx).expect("some columns are left out");
    assert!(first.contains(&5) && !first.contains(&30), "{first:?}");

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(px(400.), px(60.)),
        delta: gpui::ScrollDelta::Pixels(point(px(-5000.), px(0.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let scrolled = built(cx).expect("some columns are left out");
    assert!(
        scrolled.contains(&30) && !scrolled.contains(&5),
        "{scrolled:?}"
    );
    assert!(cx.debug_bounds("table-cell-0-0").is_some(), "frozen, kept");
    let cell = cx
        .debug_bounds("table-cell-0-30")
        .expect("scrolled into view");
    let header = cx
        .debug_bounds("table-header-30")
        .expect("headers draw all");
    assert_eq!(
        cell.left(),
        header.left(),
        "in its column, as if all were built"
    );
}

fn wide(fixed: bool, cx: &mut TestAppContext) -> (Entity<Table>, &mut VisualTestContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(move |_, cx| {
        Table::new(
            (0..40)
                .map(|ix| {
                    let column = Column::new(format!("C{ix}")).editable();
                    if fixed {
                        column.width(px(200.))
                    } else {
                        column.min_width(px(200.))
                    }
                })
                .collect(),
            cx,
        )
        .cell_ranges(true)
        .frozen_columns(1)
        .rows(vec![vec!["a".into(); 40]])
    });
    cx.run_until_parked();
    (table, cx)
}

fn built(table: &Entity<Table>, cx: &mut VisualTestContext) -> std::ops::Range<usize> {
    table
        .read_with(cx, |t, _| t.column_window().map(|w| w.range))
        .expect("some columns are left out")
}

fn scroll_right(cx: &mut VisualTestContext) {
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(px(400.), px(60.)),
        delta: gpui::ScrollDelta::Pixels(point(px(-5000.), px(0.))),
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn flexible_columns_left_out_keep_the_rest_in_place(cx: &mut TestAppContext) {
    let (table, cx) = wide(false, cx);
    scroll_right(cx);
    assert!(!built(&table, cx).contains(&5));
    let cell = cx
        .debug_bounds("table-cell-0-30")
        .expect("scrolled into view");
    let header = cx
        .debug_bounds("table-header-30")
        .expect("headers draw all");
    assert_eq!(cell.left(), header.left());
}

#[gpui::test]
fn an_open_editor_stays_built_while_scrolled_away(cx: &mut TestAppContext) {
    let (table, cx) = wide(true, cx);
    let cell = cx.debug_bounds("table-cell-0-3").expect("in view");
    cx.simulate_click(cell.center(), Modifiers::default());
    cx.simulate_keystrokes("enter");
    assert!(table.read_with(cx, |t, _| t.editing.is_some()), "editing");
    scroll_right(cx);
    let range = built(&table, cx);
    assert!(range.contains(&3) && range.contains(&30), "{range:?}");
}

#[gpui::test]
fn a_resize_builds_the_columns_it_reveals(cx: &mut TestAppContext) {
    let (table, cx) = wide(true, cx);
    let before = built(&table, cx);
    cx.simulate_resize(gpui::size(px(3000.), px(800.)));
    /*
     * The frame a real window draws on a resize, built with the old
     * sizes, then the next one (`recheck_columns` asks for it; the test
     * window only draws again on input).
     */
    table.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    cx.simulate_mouse_move(point(px(5.), px(5.)), None, Modifiers::default());
    cx.run_until_parked();
    let after = built(&table, cx);
    assert!(after.end > before.end, "{before:?} then {after:?}");
    assert_eq!(
        table.read_with(cx, |t, _| t.drawn_columns.clone()),
        table.read_with(cx, |t, _| t.column_window()),
        "the rows were built with the window the new size gives"
    );
}

#[gpui::test]
fn columns_can_be_frozen_and_unfrozen_while_shown(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            (0..4)
                .map(|ix| Column::new(format!("C{ix}")).width(px(700.)))
                .collect(),
            cx,
        )
        .rows(vec![vec!["a".into(); 4]])
    });
    cx.run_until_parked();
    let left =
        |cx: &mut VisualTestContext| cx.debug_bounds("table-cell-0-1").expect("rendered").left();
    let scroll = |cx: &mut VisualTestContext| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: point(px(400.), px(60.)),
            delta: gpui::ScrollDelta::Pixels(point(px(-300.), px(0.))),
            ..Default::default()
        });
        cx.run_until_parked();
    };

    table.update(cx, |t, cx| t.set_frozen_columns(2, cx));
    cx.run_until_parked();
    let pinned = left(cx);
    scroll(cx);
    assert_eq!(left(cx), pinned, "the second column is frozen too");

    table.update(cx, |t, cx| {
        t.set_frozen_columns(99, cx);
        assert_eq!(t.frozen_column_count(), 4, "no more than there are");
        t.set_frozen_columns(0, cx);
    });
    cx.run_until_parked();
    let before = left(cx);
    scroll(cx);
    assert!(left(cx) < before, "unfrozen, it scrolls away");
}

#[gpui::test]
fn the_cursor_scrolls_its_column_into_view(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            (0..4)
                .map(|ix| Column::new(format!("C{ix}")).width(px(700.)))
                .collect(),
            cx,
        )
        .cell_ranges(true)
        .rows(vec![vec!["a".into(); 4]])
    });
    cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));
    cx.simulate_keystrokes("down right right right");
    cx.run_until_parked();
    let cell = cx.debug_bounds("table-cell-0-3").expect("rendered");
    assert!(
        cell.right() <= px(1920.),
        "the last column is fully shown: {cell:?}"
    );
    assert!(cell.left() >= px(0.));
}

#[gpui::test]
fn go_to_column_moves_the_cursor_there_and_into_view(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            (0..5)
                .map(|ix| Column::new(format!("C{ix}")).width(px(700.)))
                .collect(),
            cx,
        )
        .cell_ranges(true)
        .hidden_columns([4])
        .rows(vec![vec!["a".into(); 5], vec!["b".into(); 5]])
    });
    cx.run_until_parked();
    let moved = table.update(cx, |table, cx| table.go_to_column(3, cx));
    assert!(moved);
    cx.run_until_parked();
    assert_eq!(
        table.read_with(cx, |t, _| t.cursor_cell()),
        Some((0, 3)),
        "the first row, with none active"
    );
    let cell = cx.debug_bounds("table-cell-0-3").expect("rendered");
    assert!(
        cell.right() <= px(1920.) && cell.left() >= px(0.),
        "{cell:?}"
    );

    cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert!(table.update(cx, |table, cx| table.go_to_column(0, cx)));
    assert_eq!(table.read_with(cx, |t, _| t.cursor_cell()), Some((1, 0)));
    assert!(
        !table.update(cx, |table, cx| table.go_to_column(4, cx)),
        "hidden"
    );
    assert!(
        !table.update(cx, |table, cx| table.go_to_column(9, cx)),
        "missing"
    );
    assert_eq!(table.read_with(cx, |t, _| t.cursor_cell()), Some((1, 0)));
    table.update(cx, |table, cx| table.set_rows(Vec::new(), cx));
    assert!(
        !table.update(cx, |table, cx| table.go_to_column(0, cx)),
        "no row to hold it"
    );
}

#[gpui::test]
fn a_mostly_vertical_swipe_leaves_the_columns_alone(cx: &mut TestAppContext) {
    cx.update(crate::init);
    // Four 700px columns overflow the 1920px test window.
    let (_, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            (0..4)
                .map(|ix| Column::new(format!("C{ix}")).width(px(700.)))
                .collect(),
            cx,
        )
        .frozen_columns(1)
        .rows(vec![vec!["a".into(); 4]])
    });
    cx.run_until_parked();
    let before = cx.debug_bounds("table-content").expect("rendered").left();

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(px(400.), px(60.)),
        delta: gpui::ScrollDelta::Pixels(point(px(-4.), px(-120.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("table-content").map(|b| b.left()),
        Some(before),
        "the small sideways part of a vertical swipe is ignored"
    );

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(px(400.), px(60.)),
        delta: gpui::ScrollDelta::Pixels(point(px(-300.), px(-20.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("table-content").map(|b| b.left()),
        Some(before - px(300.)),
        "a mostly sideways swipe still scrolls"
    );
}

#[gpui::test]
fn a_mostly_sideways_swipe_leaves_the_rows_alone(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            (0..4)
                .map(|ix| Column::new(format!("C{ix}")).width(px(700.)))
                .collect(),
            cx,
        )
        .rows(vec![vec!["a".into(); 4]; 200])
    });
    cx.run_until_parked();
    let before = cx.debug_bounds("table-content").expect("rendered").left();

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(px(400.), px(60.)),
        delta: gpui::ScrollDelta::Pixels(point(px(-300.), px(-6.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("table-content").map(|b| b.left()),
        Some(before - px(300.))
    );
    table.read_with(cx, |t, _| {
        assert_eq!(t.scroll_handle.offset_y(), px(0.), "the rows stayed");
    });

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(px(400.), px(60.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-120.))),
        // A swipe of its own.
        touch_phase: gpui::TouchPhase::Started,
        ..Default::default()
    });
    cx.run_until_parked();
    table.read_with(cx, |t, _| {
        assert!(
            t.scroll_handle.offset_y() < px(0.),
            "a vertical swipe still scrolls"
        );
    });
}

#[gpui::test]
fn a_swipe_over_rows_too_few_to_scroll_keeps_the_cursors_top_edge(cx: &mut TestAppContext) {
    /*
     * The wheel moves the offset before layout puts it back, so a render
     * in between took the list for scrolled and left the edge out.
     */
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("A").width(px(200.))], cx)
            .cell_ranges(true)
            .rows(vec![vec!["a".into()]])
    });
    cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(table.read_with(cx, |t, _| t.cursor_cell()), Some((0, 0)));
    assert!(cx.debug_bounds("table-header-outline").is_some());

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(px(100.), px(60.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-20.))),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-header-outline").is_some());
}

#[gpui::test]
fn blank_rows_fill_the_grid_past_its_last_row(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (grid, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("A"), Column::new("B")], cx).cell_ranges(true)
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("table-blank-rows").is_some(),
        "an empty grid is blank rows"
    );

    let one = vec![vec!["a".into(), "b".into()]];
    grid.update(cx, |t, cx| t.set_rows(one, cx));
    cx.run_until_parked();
    let row = cx.debug_bounds("table-row-0").expect("the row");
    let blank = cx.debug_bounds("table-blank-rows").expect("blank rows");
    assert_eq!(blank.top(), row.bottom(), "they start under the last row");

    let full = vec![vec!["a".into(), "b".into()]; FILL_ROWS];
    grid.update(cx, |t, cx| t.set_rows(full, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-blank-rows").is_none());
}

#[gpui::test]
fn a_grid_that_fills_no_rows_ends_at_its_last(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (grid, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("A")], cx)
            .cell_ranges(true)
            .fill_rows(false)
            .column_lines(false)
    });
    grid.update(cx, |t, cx| t.set_rows(vec![vec!["a".into()]], cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-row-0").is_some());
    assert!(
        cx.debug_bounds("table-blank-rows").is_none(),
        "no blank rows"
    );
}

#[gpui::test]
fn stripes_keep_the_column_lines_unless_turned_off(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (grid, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("A"), Column::new("B")], cx).striped(true)
    });
    for style in [
        crate::theme::ControlStyle::Raised,
        crate::theme::ControlStyle::Console,
    ] {
        cx.update(|_, cx| crate::theme::Theme::set_style(style, cx));
        grid.read_with(cx, |t, cx| assert!(t.line_color(cx).is_some()));
    }
    grid.read_with(cx, |t, cx| {
        assert!(!t.has_stripes(cx), "Console's lines do");
    });
    grid.update(cx, |t, _| t.column_lines = false);
    grid.read_with(cx, |t, cx| assert_eq!(t.line_color(cx), None));
}

#[gpui::test]
fn an_empty_plain_table_says_so_in_text(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, cx| Table::new(vec![Column::new("A")], cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-blank-rows").is_none());
}

#[gpui::test]
fn double_clicking_a_blank_row_says_which_column(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (grid, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            vec![
                Column::new("A").width(px(100.)),
                Column::new("B").width(px(100.)),
            ],
            cx,
        )
        .cell_ranges(true)
    });
    let events: Events = Rc::default();
    let seen = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&grid, move |_, event: &TableEvent, _| {
            if matches!(event, TableEvent::BlankRowClick { .. }) {
                seen.borrow_mut().push(event.clone());
            }
        })
        .detach();
    });
    cx.run_until_parked();
    let blank = cx.debug_bounds("table-blank-rows").expect("blank rows");
    let at = blank.origin + point(px(150.), px(60.));
    cx.simulate_click(at, Modifiers::none());
    assert!(events.borrow().is_empty(), "a single click adds nothing");
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    assert!(matches!(
        events.borrow().as_slice(),
        [TableEvent::BlankRowClick { column: 1 }]
    ));
}

#[gpui::test]
fn row_numbers_take_a_column_before_the_cells(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("A").width(px(100.))], cx)
            .cell_ranges(true)
            .row_numbers(true)
            .rows(vec![vec!["a".into()], vec!["b".into()]])
    });
    cx.run_until_parked();
    let content = cx.debug_bounds("table-content").expect("content");
    let cell = cx.debug_bounds("table-cell-0-0").expect("first cell");
    assert!(
        cell.left() > content.left() + px(10.),
        "the numbers sit left of the cells"
    );
}

#[gpui::test]
fn moving_the_cell_cursor_across_a_row_says_so(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx);
    let moves = Rc::new(RefCell::new(0));
    let sink = moves.clone();
    cx.update(|_, cx| {
        cx.subscribe(&table, move |_, event: &TableEvent, _| {
            if matches!(event, TableEvent::RangeChange) {
                *sink.borrow_mut() += 1;
            }
        })
        .detach();
    });
    cx.simulate_keystrokes("down");
    let before = *moves.borrow();
    cx.simulate_keystrokes("right");
    assert_eq!(table.read_with(cx, |t, _| t.cursor_cell()), Some((0, 1)));
    assert!(
        *moves.borrow() > before,
        "a viewer of the cell in front follows"
    );
}

#[gpui::test]
fn a_grid_of_whole_rows_selects_every_column_of_its_rows(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            vec![Column::new("A"), Column::new("B"), Column::new("C")],
            cx,
        )
        .cell_ranges(true)
        .whole_rows(true)
        .rows(
            (0..3)
                .map(|r| vec![format!("a{r}").into(), "b".into(), "c".into()])
                .collect(),
        )
    });
    cx.update(|window, cx| window.focus(&table.focus_handle(cx), cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("down right");
    assert_eq!(range(&table, cx), Some((vec![0], 0..3)));
    assert_eq!(
        table.read_with(cx, |t, _| t.cursor_cell()),
        Some((0, 1)),
        "the cursor's column is kept"
    );
    cx.simulate_keystrokes("shift-down");
    assert_eq!(range(&table, cx), Some((vec![0, 1], 0..3)));
    cx.simulate_keystrokes("escape");
    assert_eq!(range(&table, cx), Some((vec![1], 0..3)));
    cx.simulate_keystrokes("escape");
    assert_eq!(range(&table, cx), None);
}

#[gpui::test]
fn a_swipe_that_drifts_sideways_moves_the_rows_alone_and_never_back(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            (0..20)
                .map(|ix| Column::new(format!("C{ix}")).width(px(200.)))
                .collect(),
            cx,
        )
        .rows(vec![vec!["a".into(); 20]; 2000])
    });
    cx.run_until_parked();
    let mut down = px(0.);
    for (x, y) in [(-1., -8.), (-6., -5.), (-2., -9.), (-7., -6.), (-2., 0.)] {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: point(px(400.), px(200.)),
            delta: gpui::ScrollDelta::Pixels(point(px(x), px(y))),
            ..Default::default()
        });
        down += px(y);
        table.read_with(cx, |t, _| {
            assert_eq!(
                t.scroll_handle.offset_y(),
                down,
                "every event moves the rows"
            );
            assert_eq!(t.x_scroll.offset().x, px(0.), "and not the columns");
        });
    }
}
