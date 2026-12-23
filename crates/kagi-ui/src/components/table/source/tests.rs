//! A table whose rows come from the app a page at a time.

use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui::{Entity, TestAppContext, VisualTestContext, px};

use super::*;
use crate::components::table::{Column, SortDirection};

#[derive(Default)]
struct Asked {
    ranges: Vec<(Range<usize>, u64)>,
    events: Vec<TableEvent>,
}

type Log = Rc<RefCell<Asked>>;

const TOTAL: usize = 1_000_000;

fn page(rows: Range<usize>) -> Vec<Vec<gpui::SharedString>> {
    rows.map(|i| vec![format!("id{i}").into(), format!("name{i}").into()])
        .collect()
}

fn remote(cx: &mut TestAppContext) -> (Entity<Table>, &mut VisualTestContext, Log) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(
            vec![
                Column::new("id").sortable().width(px(120.)),
                Column::new("name").sortable().width(px(120.)),
            ],
            cx,
        )
        .remote_rows(TOTAL)
        .multi_select(true)
    });
    let log = Log::default();
    let sink = log.clone();
    cx.update(|_, cx| {
        cx.subscribe(&table, move |_, event: &TableEvent, _| {
            let mut log = sink.borrow_mut();
            if let TableEvent::NeedRows { rows, epoch } = event {
                log.ranges.push((rows.clone(), *epoch));
            }
            log.events.push(event.clone());
        })
        .detach();
    });
    // The first frame already asked, before anyone listened.
    table.update(cx, Table::invalidate_rows);
    cx.run_until_parked();
    (table, cx, log)
}

fn answer(table: &Entity<Table>, cx: &mut VisualTestContext, epoch: u64, rows: Range<usize>) {
    let data = page(rows.clone());
    table.update(cx, |t, cx| t.provide_rows(epoch, rows.start, data, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn only_the_pages_in_view_are_asked_for(cx: &mut TestAppContext) {
    let (table, cx, log) = remote(cx);
    let asked = log.borrow().ranges.clone();
    assert_eq!(asked.len(), 1, "adjacent pages come as one range");
    let (range, epoch) = asked[0].clone();
    assert_eq!(range.start, 0);
    assert!(range.end >= 100 && range.end <= 500, "{range:?}");
    assert_eq!(range.end % 100, 0, "whole pages");
    table.read_with(cx, |t, _| {
        assert_eq!((t.row_count(), t.rows_epoch()), (TOTAL, epoch));
        assert!(t.is_remote() && t.order.is_identity());
        assert_eq!(t.row(0), None, "not answered yet");
    });
    cx.run_until_parked();
    assert_eq!(
        log.borrow().ranges.len(),
        1,
        "asking again every frame would flood the app"
    );
}

#[gpui::test]
fn answers_fill_the_rows_and_cells_show_them(cx: &mut TestAppContext) {
    let (table, cx, log) = remote(cx);
    let (range, epoch) = log.borrow().ranges[0].clone();
    answer(&table, cx, epoch, range.clone());
    table.read_with(cx, |t, _| {
        assert_eq!(t.row(3).map(|r| r[1].to_string()), Some("name3".into()));
        assert_eq!(t.row(range.end), None);
    });
    assert!(cx.debug_bounds("table-cell-0-0").is_some());
    assert_eq!(log.borrow().ranges.len(), 1, "nothing more to ask");
}

#[gpui::test]
fn scrolling_far_asks_for_the_pages_there_only(cx: &mut TestAppContext) {
    let (table, cx, log) = remote(cx);
    table.update(cx, |t, cx| {
        t.scroll_handle.scroll_to_item_top(500_000);
        cx.notify();
    });
    cx.run_until_parked();
    let far: Vec<_> = log
        .borrow()
        .ranges
        .iter()
        .map(|(r, _)| r.clone())
        .filter(|r| r.start >= 400_000)
        .collect();
    assert_eq!(far.len(), 1, "{far:?}");
    assert!(far[0].start <= 500_000 && far[0].end > 500_000);
    assert!(
        log.borrow()
            .ranges
            .iter()
            .all(|(r, _)| r.end - r.start <= 600),
        "never the whole result"
    );
}

#[gpui::test]
fn sorting_and_filtering_only_report_the_request(cx: &mut TestAppContext) {
    let (table, cx, log) = remote(cx);
    let (range, epoch) = log.borrow().ranges[0].clone();
    answer(&table, cx, epoch, range);
    let asked = log.borrow().ranges.len();
    table.update(cx, |t, cx| {
        t.sort_by(0, SortDirection::Descending, cx);
        t.set_filter("x", cx);
        t.set_column_filter(1, "y", cx);
        assert_eq!(t.sorts(), [(0, SortDirection::Descending)]);
        assert_eq!((t.filter(), t.column_filter(1)), ("x", "y"));
        assert_eq!(
            t.row(0).map(|r| r[0].to_string()),
            Some("id0".into()),
            "nothing reordered"
        );
        assert_eq!(t.visible_row_count(), TOTAL, "nothing hidden");
    });
    cx.run_until_parked();
    let events = &log.borrow().events;
    assert!(events.contains(&TableEvent::Sort(0, SortDirection::Descending)));
    assert!(events.contains(&TableEvent::SortChange));
    assert!(events.contains(&TableEvent::FilterChange));
    assert_eq!(
        log.borrow().ranges.len(),
        asked,
        "the app decides when to fetch"
    );
}

#[gpui::test]
fn a_new_result_forgets_everything_and_drops_late_answers(cx: &mut TestAppContext) {
    let (table, cx, log) = remote(cx);
    let (range, old) = log.borrow().ranges[0].clone();
    answer(&table, cx, old, range.clone());
    table.update(cx, |t, cx| t.select_display(2, false, false, cx));
    table.update(cx, |t, cx| t.set_row_count(5_000, cx));
    cx.run_until_parked();
    table.read_with(cx, |t, _| {
        assert_eq!((t.row_count(), t.row(0)), (5_000, None));
        assert_eq!(t.selected_rows(), Vec::<usize>::new());
        assert!(t.rows_epoch() > old);
    });
    answer(&table, cx, old, range);
    table.read_with(cx, |t, _| {
        assert_eq!(t.row(0), None, "an answer for the old result");
    });
    let again = log.borrow().ranges.last().cloned().expect("asked again");
    assert!(again.1 > old && again.0.start == 0);
    assert!(again.0.end <= 5_000, "no more rows than the result has");
}

#[gpui::test]
fn invalidating_refetches_but_keeps_the_selection(cx: &mut TestAppContext) {
    let (table, cx, log) = remote(cx);
    let (range, epoch) = log.borrow().ranges[0].clone();
    answer(&table, cx, epoch, range);
    table.update(cx, |t, cx| {
        t.select_display(4, false, false, cx);
        t.invalidate_rows(cx);
    });
    cx.run_until_parked();
    table.read_with(cx, |t, _| {
        assert_eq!(t.selected_rows(), [4]);
        assert_eq!(t.row_count(), TOTAL);
        assert_eq!(t.row(0), None);
    });
    assert_eq!(log.borrow().ranges.len(), 2);
}

#[gpui::test]
fn failed_rows_wait_for_a_retry(cx: &mut TestAppContext) {
    let (table, cx, log) = remote(cx);
    let (range, epoch) = log.borrow().ranges[0].clone();
    table.update(cx, |t, cx| t.rows_failed(epoch, range, cx));
    cx.run_until_parked();
    table.read_with(cx, |t, _| assert_eq!(t.row_state(0), RowState::Failed));
    assert_eq!(log.borrow().ranges.len(), 1, "no automatic retry");
    table.update(cx, Table::retry_rows);
    cx.run_until_parked();
    assert_eq!(log.borrow().ranges.len(), 2);
}

#[gpui::test]
fn selection_works_by_position_and_select_all_is_off(cx: &mut TestAppContext) {
    let (table, cx, log) = remote(cx);
    let (range, epoch) = log.borrow().ranges[0].clone();
    answer(&table, cx, epoch, range);
    table.update(cx, |t, cx| {
        t.select_display(1, false, false, cx);
        t.select_display(3, true, false, cx);
        assert_eq!(t.selected_rows(), [1, 2, 3]);
        assert_eq!(t.selected_text(false), "id1\tname1\nid2\tname2\nid3\tname3");
    });
    cx.simulate_keystrokes("secondary-a");
    table.read_with(cx, |t, _| {
        assert_eq!(t.selected_rows().len(), 3, "not a million rows");
    });
}

#[gpui::test]
fn cells_can_be_set_only_where_the_row_is_held(cx: &mut TestAppContext) {
    let (table, cx, log) = remote(cx);
    let (range, epoch) = log.borrow().ranges[0].clone();
    answer(&table, cx, epoch, range);
    table.update(cx, |t, cx| {
        t.set_cell(2, 1, "edited", cx);
        t.set_cell(900_000, 1, "nowhere", cx);
        assert_eq!(t.row(2).map(|r| r[1].to_string()), Some("edited".into()));
        assert_eq!(t.row(900_000), None);
    });
}

#[gpui::test]
fn a_plain_table_is_unchanged(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("a")], cx).rows(vec![vec!["x".into()], vec!["y".into()]])
    });
    cx.run_until_parked();
    table.update(cx, |t, cx| {
        assert!(!t.is_remote());
        t.set_row_count(10, cx);
        t.provide_rows(0, 0, page(0..2), cx);
        t.invalidate_rows(cx);
        t.rows_failed(0, 0..2, cx);
        assert_eq!(
            (t.row_count(), t.rows_epoch()),
            (2, 0),
            "remote calls do nothing"
        );
    });
}
