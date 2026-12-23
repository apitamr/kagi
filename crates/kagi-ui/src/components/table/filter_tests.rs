//! Interaction tests for the table's sort keys and filters.

use std::{cell::RefCell, rc::Rc};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px};

use super::*;

type Events = Rc<RefCell<Vec<TableEvent>>>;

fn people(
    cx: &mut TestAppContext,
    filter_row: bool,
) -> (Entity<Table>, &mut VisualTestContext, Events) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(move |_, cx| {
        Table::new(
            vec![
                Column::new("City").sortable().width(px(120.)),
                Column::new("Name").sortable().width(px(120.)),
                Column::new("Age").sortable().width(px(120.)),
            ],
            cx,
        )
        .filter_row(filter_row)
        .rows(vec![
            vec!["Rome".into(), "Eve".into(), "30".into()],
            vec!["Paris".into(), "Bob".into(), "9".into()],
            vec!["Paris".into(), "Ada".into(), "41".into()],
            vec!["Rome".into(), "Dan".into(), "25".into()],
        ])
    });
    let events = Events::default();
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&table, move |_, event: &TableEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    cx.run_until_parked();
    (table, cx, events)
}

fn order(table: &Entity<Table>, cx: &VisualTestContext) -> Vec<usize> {
    table.read_with(cx, |t, _| t.order.iter().collect())
}

fn click_header(cx: &mut VisualTestContext, column: usize, modifiers: Modifiers) {
    let selector = ["table-header-0", "table-header-1", "table-header-2"][column];
    let header = cx.debug_bounds(selector).expect("header painted");
    cx.simulate_click(header.center(), modifiers);
}

#[gpui::test]
fn shift_clicking_headers_adds_sort_keys(cx: &mut TestAppContext) {
    let (table, cx, events) = people(cx, false);
    click_header(cx, 0, Modifiers::none());
    assert_eq!(
        order(&table, cx),
        [1, 2, 0, 3],
        "Paris first, then Rome, data order within"
    );
    click_header(cx, 1, Modifiers::shift());
    assert_eq!(order(&table, cx), [2, 1, 3, 0], "by city, then name");
    table.read_with(cx, |t, _| {
        assert_eq!(
            t.sorts(),
            [(0, SortDirection::Ascending), (1, SortDirection::Ascending)]
        );
    });
    click_header(cx, 1, Modifiers::shift());
    assert_eq!(
        order(&table, cx),
        [1, 2, 0, 3],
        "name descending within a city"
    );
    click_header(cx, 1, Modifiers::shift());
    table.read_with(cx, |t, _| {
        assert_eq!(t.sorts(), [(0, SortDirection::Ascending)]);
    });
    let changes = events
        .borrow()
        .iter()
        .filter(|e| matches!(e, TableEvent::SortChange))
        .count();
    assert_eq!(changes, 4, "one per click");
    click_header(cx, 2, Modifiers::none());
    table.read_with(cx, |t, _| {
        assert_eq!(
            t.sorts(),
            [(2, SortDirection::Ascending)],
            "a plain click starts over"
        );
    });
}

#[gpui::test]
fn sort_keys_can_be_set_and_cleared_from_code(cx: &mut TestAppContext) {
    let (table, cx, _) = people(cx, false);
    table.update(cx, |t, cx| {
        t.sort_by(2, SortDirection::Descending, cx);
        t.add_sort(0, SortDirection::Ascending, cx);
        assert_eq!(t.order, [2, 0, 3, 1]);
        assert_eq!(t.sort(), Some((2, SortDirection::Descending)));
        t.clear_sort(cx);
        assert_eq!(t.order, [0, 1, 2, 3]);
        assert!(t.sorts().is_empty());
    });
}

#[gpui::test]
fn the_filter_hides_rows_and_keeps_the_sort(cx: &mut TestAppContext) {
    let (table, cx, events) = people(cx, false);
    table.update(cx, |t, cx| {
        t.sort_by(1, SortDirection::Ascending, cx);
        t.set_filter("ROME", cx);
        assert_eq!(t.order, [3, 0], "Dan, Eve");
        assert_eq!((t.visible_row_count(), t.row_count()), (2, 4));
        assert_eq!(t.filter(), "ROME");
        t.set_filter("ROME", cx);
        t.set_filter("", cx);
        assert_eq!(t.order, [2, 1, 3, 0]);
    });
    let changes = events
        .borrow()
        .iter()
        .filter(|e| matches!(e, TableEvent::FilterChange))
        .count();
    assert_eq!(changes, 2, "setting the same text again is not a change");
}

#[gpui::test]
fn hidden_rows_stay_selected_and_the_cursor_restarts(cx: &mut TestAppContext) {
    let (table, cx, _) = people(cx, false);
    table.update(cx, |t, cx| {
        t.select_display(1, false, false, cx);
        t.set_filter("rome", cx);
        assert_eq!(t.selected_rows(), Vec::<usize>::new(), "Bob is hidden");
        assert_eq!(t.selected_row(), None);
        assert_eq!(t.active_display(), None);
        assert_eq!(t.next_display(), 0, "the next key press starts at the top");
        t.set_filter("", cx);
        assert_eq!(t.selected_rows(), [1], "Bob is still selected once shown");
    });
}

#[gpui::test]
fn edits_and_new_rows_follow_the_filter(cx: &mut TestAppContext) {
    let (table, cx, _) = people(cx, false);
    table.update(cx, |t, cx| {
        t.set_filter("paris", cx);
        assert_eq!(t.order, [1, 2]);
        t.set_cell(0, 0, "Paris", cx);
        assert_eq!(t.order, [0, 1, 2], "an edited cell can make a row match");
        t.set_cell(1, 0, "Oslo", cx);
        assert_eq!(t.order, [0, 2]);
        t.set_rows(vec![vec!["Paris".into()], vec!["Rome".into()]], cx);
        assert_eq!(t.order, [0], "new rows are filtered too");
    });
}

#[gpui::test]
fn the_filter_row_filters_by_column(cx: &mut TestAppContext) {
    let (table, cx, events) = people(cx, true);
    let boxed = cx
        .debug_bounds("table-filter-1")
        .expect("filter row painted");
    cx.simulate_click(boxed.center(), Modifiers::none());
    cx.simulate_input("a");
    table.read_with(cx, |t, _| {
        assert_eq!(t.column_filter(1), "a");
        assert_eq!(t.order, [2, 3], "Ada and Dan");
    });
    let city = cx.debug_bounds("table-filter-0").expect("painted");
    cx.simulate_click(city.center(), Modifiers::none());
    cx.simulate_input("rom");
    assert_eq!(order(&table, cx), [3], "both boxes apply");
    table.update(cx, |t, cx| {
        t.set_column_filter(1, "", cx);
        t.set_column_filter(9, "x", cx);
        assert_eq!(t.order, [0, 3]);
        assert_eq!(
            t.column_filter(9),
            "",
            "a column that doesn't exist is ignored"
        );
    });
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| matches!(e, TableEvent::FilterChange))
    );
}

#[gpui::test]
fn without_the_filter_row_there_are_no_boxes(cx: &mut TestAppContext) {
    let (_, cx, _) = people(cx, false);
    assert!(cx.debug_bounds("table-filter-0").is_none());
}

fn selected_table(cx: &mut TestAppContext) -> (Entity<Table>, &mut VisualTestContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("Name"), Column::new("Note")], cx)
            .multi_select(true)
            .rows(vec![
                vec!["Ada".into(), "plain".into()],
                vec!["Bob".into(), "two\nlines".into()],
                vec!["Cy".into(), "say \"hi\"".into()],
            ])
    });
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(&table, cx), cx));
    cx.run_until_parked();
    (table, cx)
}

#[gpui::test]
fn selected_rows_become_quoted_tab_separated_text(cx: &mut TestAppContext) {
    let (table, cx) = selected_table(cx);
    table.update(cx, |t, cx| {
        assert_eq!(
            t.selected_text(true),
            "",
            "nothing selected, nothing to copy"
        );
        assert!(!t.copy_selected_rows(false, cx));
        t.select_display(2, false, false, cx);
        t.select_display(0, false, true, cx);
        assert_eq!(t.selected_text(false), "Ada\tplain\nCy\t\"say \"\"hi\"\"\"");
        assert_eq!(t.selected_text(true).lines().next(), Some("Name\tNote"));
        t.sort_by(0, SortDirection::Descending, cx);
        assert_eq!(
            t.selected_text(false),
            "Cy\t\"say \"\"hi\"\"\"\nAda\tplain",
            "display order"
        );
    });
}

#[gpui::test]
fn copy_without_a_cell_range_copies_the_selected_rows(cx: &mut TestAppContext) {
    let (table, cx) = selected_table(cx);
    table.update(cx, |t, cx| t.select_display(1, false, false, cx));
    cx.simulate_keystrokes("secondary-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("Bob\t\"two\nlines\""));
}

#[gpui::test]
fn copying_only_shows_what_the_filter_shows(cx: &mut TestAppContext) {
    let (table, cx) = selected_table(cx);
    table.update(cx, |t, cx| {
        t.select_display(0, false, false, cx);
        t.select_display(2, false, true, cx);
        t.set_filter("cy", cx);
        assert_eq!(t.selected_text(false), "Cy\t\"say \"\"hi\"\"\"");
    });
}

#[gpui::test]
fn server_order_reports_sorts_and_filters_but_keeps_the_rows(cx: &mut TestAppContext) {
    let (table, cx, events) = people(cx, false);
    table.update(cx, |t, cx| {
        *t = Table::new(
            vec![
                Column::new("City").sortable().width(px(120.)),
                Column::new("Name").sortable().width(px(120.)),
                Column::new("Age").sortable().width(px(120.)),
            ],
            cx,
        )
        .server_order(true)
        .rows(t.rows.clone());
        cx.notify();
    });
    cx.run_until_parked();
    click_header(cx, 1, Modifiers::none());
    table.update(cx, |t, cx| t.set_column_filter(0, "rome", cx));
    assert_eq!(order(&table, cx), [0, 1, 2, 3], "rows stay as given");
    table.read_with(cx, |t, _| {
        assert_eq!(t.sorts(), [(1, SortDirection::Ascending)]);
        assert_eq!(t.column_filter(0), "rome");
    });
    {
        let events = events.borrow();
        assert!(events.contains(&TableEvent::SortChange));
        assert!(events.contains(&TableEvent::FilterChange));
    }

    table.update(cx, |t, cx| t.set_filter("o", cx));
    let found = order(&table, cx);
    assert!(
        !found.is_empty() && found.windows(2).all(|w| w[0] < w[1]),
        "{found:?}"
    );
    let found_rows: Vec<bool> = table.read_with(cx, |t, _| {
        (0..t.rows.len())
            .map(|ix| t.rows[ix].iter().any(|c| c.to_lowercase().contains('o')))
            .collect()
    });
    let expected: Vec<usize> = (0..found_rows.len()).filter(|&ix| found_rows[ix]).collect();
    assert_eq!(found, expected);
    table.update(cx, |t, cx| t.set_filter("", cx));
    assert_eq!(order(&table, cx), [0, 1, 2, 3]);

    table.update(cx, |t, cx| {
        t.set_rows(vec![vec!["Rome".into(), "Eve".into(), "30".into()]], cx);
    });
    assert_eq!(order(&table, cx), [0]);
    table.read_with(cx, |t, _| {
        assert_eq!(t.sorts(), [(1, SortDirection::Ascending)]);
    });

    events.borrow_mut().clear();
    let keys = [
        (2, SortDirection::Descending),
        (0, SortDirection::Ascending),
    ];
    table.update(cx, |t, cx| t.set_sorts(&keys, cx));
    cx.run_until_parked();
    table.read_with(cx, |t, _| assert_eq!(t.sorts(), keys));
    assert_eq!(*events.borrow(), [TableEvent::SortChange]);
}

#[gpui::test]
fn the_filter_row_toggles_and_hiding_it_clears_its_filters(cx: &mut TestAppContext) {
    let (table, cx, events) = people(cx, false);
    table.update_in(cx, |t, window, cx| t.set_filter_row(true, window, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-filter-0").is_some(), "boxes show");
    table.update(cx, |t, cx| t.set_column_filter(0, "rome", cx));
    assert_eq!(order(&table, cx), [0, 3]);

    events.borrow_mut().clear();
    table.update_in(cx, |t, window, cx| t.set_filter_row(false, window, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-filter-0").is_none(), "boxes gone");
    table.read_with(cx, |t, _| {
        assert!(!t.has_filter_row());
        assert_eq!(t.column_filter(0), "");
    });
    assert_eq!(order(&table, cx), [0, 1, 2, 3], "every row again");
    assert_eq!(*events.borrow(), [TableEvent::FilterChange]);
}

#[gpui::test]
fn rows_are_selected_from_code_but_not_while_filtered_out(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("City"), Column::new("Name")], cx)
            .multi_select(true)
            .rows(vec![
                vec!["Rome".into(), "Eve".into()],
                vec!["Paris".into(), "Bob".into()],
                vec!["Rome".into(), "Dan".into()],
            ])
    });
    table.update(cx, |table, cx| {
        assert!(table.select_row(2, false, cx));
        assert!(table.select_row(0, true, cx), "added");
    });
    assert_eq!(table.read_with(cx, |t, _| t.selected_rows()), [0, 2]);
    assert_eq!(table.read_with(cx, |t, _| t.selected_row()), Some(0));
    table.update(cx, |table, cx| {
        assert!(table.select_row(2, true, cx), "taken out again");
        assert!(!table.select_row(9, false, cx), "missing");
        table.set_filter("Rome", cx);
        assert!(!table.select_row(1, false, cx), "filtered out");
    });
    assert_eq!(table.read_with(cx, |t, _| t.selected_rows()), [0]);
}
