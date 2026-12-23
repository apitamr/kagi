//! Hiding columns: drawing, the cell cursor, range operations, editing.

use std::{cell::RefCell, rc::Rc};

use gpui::{ClipboardItem, Entity, Focusable, TestAppContext, VisualTestContext};

use super::*;

type Events = Rc<RefCell<Vec<TableEvent>>>;

fn grid<'a>(
    cx: &'a mut TestAppContext,
    hidden: &'static [usize],
) -> (Entity<Table>, &'a mut VisualTestContext, Events) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(move |_, cx| {
        Table::new(
            ["A", "B", "C", "D"]
                .into_iter()
                .map(|title| Column::new(title).editable().width(gpui::px(80.)))
                .collect(),
            cx,
        )
        .cell_ranges(true)
        .multi_select(true)
        .filter_row(true)
        .hidden_columns(hidden.iter().copied())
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
            if matches!(
                event,
                TableEvent::CellsEdited { .. }
                    | TableEvent::CellEdited { .. }
                    | TableEvent::ColumnsChange
                    | TableEvent::FilterChange
            ) {
                sink.borrow_mut().push(event.clone());
            }
        })
        .detach();
        window.focus(&table.focus_handle(cx), cx);
    });
    cx.run_until_parked();
    (table, cx, events)
}

fn edited(events: &Events) -> Vec<Vec<(usize, usize, String)>> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            TableEvent::CellsEdited { edits } => Some(
                edits
                    .iter()
                    .map(|e| (e.row, e.column, e.value.to_string()))
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn hidden_columns_are_not_drawn(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, &[1]);
    assert!(cx.debug_bounds("table-header-0").is_some());
    assert!(cx.debug_bounds("table-header-1").is_none());
    assert!(cx.debug_bounds("table-header-2").is_some());
    assert!(cx.debug_bounds("table-cell-0-1").is_none());
    assert!(cx.debug_bounds("table-cell-0-2").is_some());
    assert!(
        cx.debug_bounds("table-filter-1").is_none(),
        "no filter box either"
    );
    table.read_with(cx, |t, _| {
        assert_eq!(t.column_titles()[1], ("B".into(), false));
        assert!(t.column_visible(0) && !t.column_visible(1));
    });
}

#[gpui::test]
fn showing_a_column_draws_it_again_and_reports_the_change(cx: &mut TestAppContext) {
    let (table, cx, events) = grid(cx, &[1, 2]);
    table.update(cx, |t, cx| t.set_column_visible(2, true, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-header-2").is_some());
    assert!(cx.debug_bounds("table-header-1").is_none());
    table.update(cx, |t, cx| {
        t.set_column_visible(2, true, cx);
        t.show_all_columns(cx);
        t.show_all_columns(cx);
    });
    let changes = events
        .borrow()
        .iter()
        .filter(|e| matches!(e, TableEvent::ColumnsChange))
        .count();
    assert_eq!(changes, 2, "only real changes are reported");
}

#[gpui::test]
fn the_last_visible_column_cannot_be_hidden(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, &[0, 1, 2]);
    table.update(cx, |t, cx| t.set_column_visible(3, false, cx));
    table.read_with(cx, |t, _| assert!(t.column_visible(3)));
}

#[gpui::test]
fn the_cell_cursor_skips_hidden_columns(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, &[1]);
    table.update(cx, |t, cx| t.select_display(0, false, false, cx));
    cx.simulate_keystrokes("right");
    table.read_with(cx, |t, _| assert_eq!(t.cursor_cell(), Some((0, 2))));
    cx.simulate_keystrokes("right right right");
    table.read_with(cx, |t, _| {
        assert_eq!(t.cursor_cell(), Some((0, 3)), "stops at the end");
    });
    cx.simulate_keystrokes("left left left");
    table.read_with(cx, |t, _| assert_eq!(t.cursor_cell(), Some((0, 0))));
}

#[gpui::test]
fn hiding_the_cursors_column_moves_it_to_the_nearest_visible_one(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, &[]);
    table.update(cx, |t, cx| t.select_display(0, false, false, cx));
    cx.simulate_keystrokes("right");
    table.update(cx, |t, cx| t.set_column_visible(1, false, cx));
    table.read_with(cx, |t, _| assert_eq!(t.cursor_cell(), Some((0, 2))));
}

#[gpui::test]
fn hiding_a_column_closes_its_editor_and_clears_its_filter(cx: &mut TestAppContext) {
    let (table, cx, events) = grid(cx, &[]);
    table.update(cx, |t, cx| {
        t.set_column_filter(1, "b1", cx);
        assert_eq!(t.visible_row_count(), 1);
        t.select_display(0, false, false, cx);
    });
    table.update(cx, |t, cx| t.set_column_visible(1, false, cx));
    table.read_with(cx, |t, _| {
        assert_eq!((t.column_filter(1), t.visible_row_count()), ("", 3));
    });
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| matches!(e, TableEvent::FilterChange))
    );
}

#[gpui::test]
fn copy_and_selected_text_leave_hidden_columns_out(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, &[1]);
    table.update(cx, |t, cx| t.select_display(0, false, false, cx));
    cx.simulate_keystrokes("shift-right shift-right shift-right secondary-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("a0\tc0\td0"));
    table.update(cx, |t, _| {
        assert_eq!(t.selected_text(true), "A\tC\tD\na0\tc0\td0");
    });
}

#[gpui::test]
fn fill_right_works_among_the_visible_columns(cx: &mut TestAppContext) {
    let (table, cx, events) = grid(cx, &[1]);
    table.update(cx, |t, cx| t.select_display(0, false, false, cx));
    cx.simulate_keystrokes("shift-right secondary-r");
    assert_eq!(
        edited(&events),
        vec![vec![(0, 2, "a0".to_string())]],
        "C takes A's value; hidden B is untouched"
    );
    let _ = table;
}

#[gpui::test]
fn clear_and_paste_skip_hidden_columns(cx: &mut TestAppContext) {
    let (table, cx, events) = grid(cx, &[1]);
    table.update(cx, |t, cx| t.select_display(0, false, false, cx));
    cx.simulate_keystrokes("shift-right delete");
    assert_eq!(
        edited(&events),
        vec![vec![(0, 0, String::new()), (0, 2, String::new())]],
        "A and C, not the hidden B"
    );
    events.borrow_mut().clear();
    cx.write_to_clipboard(ClipboardItem::new_string("x\ty".to_string()));
    // Escape leaves the cursor at the range's end (C); Left skips hidden B.
    cx.simulate_keystrokes("escape left secondary-v");
    assert_eq!(
        edited(&events),
        vec![vec![(0, 0, "x".to_string()), (0, 2, "y".to_string())]],
        "the second pasted value lands in C, past the hidden B"
    );
    let _ = table;
}

#[gpui::test]
fn select_all_cells_ends_at_the_last_visible_column(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, &[3]);
    table.update(cx, |t, cx| t.select_display(0, false, false, cx));
    cx.simulate_keystrokes("secondary-a");
    table.read_with(cx, |t, _| {
        let range = t.selected_range().expect("a range");
        assert_eq!(range.columns, vec![0, 1, 2], "A..C, D is hidden");
    });
}

#[gpui::test]
fn tab_in_an_editor_skips_hidden_columns(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, &[1]);
    table.update(cx, |t, cx| t.select_display(0, false, false, cx));
    cx.simulate_keystrokes("f2 tab");
    table.read_with(cx, |t, _| assert_eq!(t.editing_cell(), Some((0, 2))));
}

#[gpui::test]
fn a_hidden_column_still_has_its_data_and_index(cx: &mut TestAppContext) {
    let (table, cx, _) = grid(cx, &[1]);
    cx.update(|window, cx| {
        table.update(cx, |t, cx| t.edit_cell(0, 1, window, cx));
    });
    table.update(cx, |t, cx| {
        assert_eq!(t.editing_cell(), None, "it can't be edited while hidden");
        t.set_cell(0, 1, "kept", cx);
        assert_eq!(t.row(0).map(|r| r[1].to_string()), Some("kept".into()));
        t.sort_by(1, SortDirection::Descending, cx);
        assert_eq!(
            t.order,
            [0, 2, 1],
            "kept > b2 > b1: sorting by a hidden column works"
        );
    });
}

#[gpui::test]
fn frozen_columns_count_only_the_visible_ones(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            ["A", "B", "C"]
                .into_iter()
                .map(|t| Column::new(t).width(gpui::px(80.)))
                .collect(),
            cx,
        )
        .frozen_columns(2)
        .hidden_columns([1])
        .rows(vec![vec!["a".into(), "b".into(), "c".into()]])
    });
    cx.run_until_parked();
    table.read_with(cx, |t, _| {
        assert_eq!(t.frozen_count(), 1);
        assert_eq!(t.frozen_width(), gpui::px(80.));
    });
}
