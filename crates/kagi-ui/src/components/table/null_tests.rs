//! SQL NULL in table cells: sorting, filtering, copying, editing, fills.

use std::{cell::RefCell, rc::Rc};

use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};

use super::*;

type Events = Rc<RefCell<Vec<TableEvent>>>;

/// Name (editable), Note: row 1's note and row 2's name are NULL.
fn nulls(cx: &mut TestAppContext) -> (Entity<Table>, &mut VisualTestContext, Events) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            vec![
                Column::new("Name").editable().sortable(),
                Column::new("Note").editable(),
            ],
            cx,
        )
        .cell_ranges(true)
        .multi_select(true)
        .rows(vec![
            vec!["bob".into(), "x".into()],
            vec!["ann".into(), NULL_CELL.into()],
            vec![NULL_CELL.into(), "".into()],
        ])
    });
    let events = Events::default();
    let sink = events.clone();
    cx.update(|window, cx| {
        cx.subscribe(&table, move |_, event: &TableEvent, _| {
            if matches!(
                event,
                TableEvent::CellEdited { .. } | TableEvent::CellsEdited { .. }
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

#[test]
fn null_sorts_before_everything_and_equals_itself() {
    assert_eq!(compare_cells(NULL_CELL, "a"), Ordering::Less);
    assert_eq!(compare_cells("a", NULL_CELL), Ordering::Greater);
    assert_eq!(
        compare_cells(NULL_CELL, ""),
        Ordering::Less,
        "before the empty string too"
    );
    assert_eq!(compare_cells(NULL_CELL, NULL_CELL), Ordering::Equal);
    assert_eq!(compare_cells(NULL_CELL, "0"), Ordering::Less);
}

#[test]
fn null_reads_as_the_word_when_shown_or_copied() {
    assert_eq!(null_text(NULL_CELL), "NULL");
    assert_eq!(null_text("NULL"), "NULL");
    assert_eq!(null_text(""), "");
    assert_eq!(null_text("x"), "x");
}

#[gpui::test]
fn sorting_puts_nulls_first_ascending_and_last_descending(cx: &mut TestAppContext) {
    let (table, cx, _) = nulls(cx);
    table.update(cx, |t, cx| {
        t.sort_by(0, SortDirection::Ascending, cx);
        assert_eq!(t.order, [2, 1, 0], "NULL, ann, bob");
        t.sort_by(0, SortDirection::Descending, cx);
        assert_eq!(t.order, [0, 1, 2]);
    });
}

#[gpui::test]
fn the_filter_finds_nulls_by_the_word_and_not_empty_strings(cx: &mut TestAppContext) {
    let (table, cx, _) = nulls(cx);
    table.update(cx, |t, cx| {
        t.set_filter("null", cx);
        assert_eq!(
            t.order,
            [1, 2],
            "the rows with a NULL, not the empty string"
        );
        t.set_filter("", cx);
        t.set_column_filter(1, "NUL", cx);
        assert_eq!(t.order, [1]);
    });
}

#[gpui::test]
fn copies_write_the_word_null(cx: &mut TestAppContext) {
    let (table, cx, _) = nulls(cx);
    table.update(cx, |t, cx| {
        t.select_display(1, false, false, cx);
        assert_eq!(t.selected_text(false), "ann\tNULL");
    });
    cx.simulate_keystrokes("right secondary-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(
        copied.as_deref(),
        Some("NULL"),
        "the cell range is the cursor cell"
    );
}

#[gpui::test]
fn opening_a_null_cell_and_leaving_it_empty_keeps_it_null(cx: &mut TestAppContext) {
    let (table, cx, events) = nulls(cx);
    table.update(cx, |t, cx| t.select_display(1, false, false, cx));
    cx.simulate_keystrokes("right f2");
    table.read_with(cx, |t, cx| {
        let text = t
            .editing
            .as_ref()
            .and_then(|e| e.input.as_ref())
            .map(|i| i.read(cx).text().to_string());
        assert_eq!(t.editing_cell(), Some((1, 1)));
        assert_eq!(text.as_deref(), Some(""), "a NULL opens empty");
    });
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().is_empty(), "still NULL, nothing to report");
    cx.simulate_keystrokes("up f2");
    cx.simulate_input("v");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        events.borrow().len(),
        1,
        "typing a value is an edit: {:?}",
        events.borrow()
    );
}

#[gpui::test]
fn filling_copies_the_null_itself(cx: &mut TestAppContext) {
    let (table, cx, events) = nulls(cx);
    table.update(cx, |t, cx| t.select_display(1, false, false, cx));
    cx.simulate_keystrokes("right shift-down secondary-d");
    let events = events.borrow();
    let filled: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            TableEvent::CellsEdited { edits } => Some(edits.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(filled.len(), 1, "{events:?}");
    assert_eq!(
        filled[0],
        vec![CellEdit {
            row: 2,
            column: 1,
            value: NULL_CELL.into()
        }],
        "the empty string below becomes NULL"
    );
}

#[gpui::test]
fn the_cell_cursor_can_be_read(cx: &mut TestAppContext) {
    let (table, cx, _) = nulls(cx);
    table.read_with(cx, |t, _| assert_eq!(t.cursor_cell(), None));
    table.update(cx, |t, cx| t.select_display(0, false, false, cx));
    table.read_with(cx, |t, _| assert_eq!(t.cursor_cell(), Some((0, 0))));
    cx.simulate_keystrokes("right");
    table.read_with(cx, |t, _| assert_eq!(t.cursor_cell(), Some((0, 1))));
}

#[test]
fn a_custom_renderer_can_ask_whether_the_cell_is_null() {
    let cell = |value: &str| CellContext {
        row: 0,
        column: 0,
        value: value.to_owned().into(),
        selected: false,
    };
    assert!(cell(NULL_CELL).is_null());
    assert!(!cell("").is_null());
    assert!(!cell("NULL").is_null());
}

#[gpui::test]
fn nulls_can_be_pinned_to_one_end_whichever_way_the_column_sorts(cx: &mut TestAppContext) {
    let (table, cx, _) = nulls(cx);
    table.update(cx, |t, cx| {
        // Names: 0 bob, 1 ann, 2 NULL.
        t.set_nulls(NullsOrder::Last, cx);
        t.sort_by(0, SortDirection::Ascending, cx);
        assert_eq!(t.order, [1, 0, 2], "ann, bob, NULL");
        t.sort_by(0, SortDirection::Descending, cx);
        assert_eq!(t.order, [0, 1, 2], "bob, ann, NULL");
        t.set_nulls(NullsOrder::First, cx);
        assert_eq!(t.order, [2, 0, 1], "setting it re-sorts: NULL, bob, ann");
        t.sort_by(0, SortDirection::Ascending, cx);
        assert_eq!(t.order, [2, 1, 0]);
        t.set_nulls(NullsOrder::Smallest, cx);
        t.sort_by(0, SortDirection::Descending, cx);
        assert_eq!(t.order, [0, 1, 2], "the default: NULL last when descending");
    });
}

fn last_edits(events: &Events) -> Vec<CellEdit> {
    events
        .borrow()
        .iter()
        .rev()
        .find_map(|event| match event {
            TableEvent::CellsEdited { edits } => Some(edits.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[gpui::test]
fn delete_sets_a_nullable_column_to_null_and_any_other_to_empty(cx: &mut TestAppContext) {
    let (table, cx, events) = nulls(cx);
    table.update(cx, |t, cx| {
        t.columns[1].nullable = true;
        t.select_display(0, false, false, cx);
    });
    cx.simulate_keystrokes("right delete");
    assert_eq!(
        last_edits(&events),
        vec![CellEdit {
            row: 0,
            column: 1,
            value: NULL_CELL.into()
        }]
    );
    events.borrow_mut().clear();
    cx.simulate_keystrokes("left delete");
    assert_eq!(
        last_edits(&events),
        vec![CellEdit {
            row: 0,
            column: 0,
            value: "".into()
        }]
    );
}

#[gpui::test]
fn a_default_cell_opens_empty_stays_default_and_copies_as_nothing(cx: &mut TestAppContext) {
    let (table, cx, events) = nulls(cx);
    table.update(cx, |t, cx| {
        t.set_rows(vec![vec!["bob".into(), DEFAULT_CELL.into()]], cx);
        t.select_display(0, false, false, cx);
    });
    cx.simulate_keystrokes("right f2");
    table.read_with(cx, |t, cx| {
        let text = t
            .editing
            .as_ref()
            .and_then(|e| e.input.as_ref())
            .map(|i| i.read(cx).text().to_string());
        assert_eq!(text.as_deref(), Some(""), "a DEFAULT opens empty");
    });
    cx.simulate_keystrokes("enter");
    assert!(
        events.borrow().is_empty(),
        "still DEFAULT, nothing to report"
    );
    assert_eq!(null_text(DEFAULT_CELL), "");
}
