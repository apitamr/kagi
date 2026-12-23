//! Fitting every column from the row numbers' header corner.

use gpui::{Modifiers, TestAppContext, VisualTestContext};

use super::*;

fn grid(row_numbers: bool, cx: &mut TestAppContext) -> (Entity<Table>, &mut VisualTestContext) {
    cx.update(crate::init);
    cx.add_window_view(move |_, cx| {
        Table::new(
            vec![
                Column::new("id").width(px(200.)).resizable(),
                Column::new("note").width(px(60.)).resizable(),
            ],
            cx,
        )
        .cell_ranges(true)
        .row_numbers(row_numbers)
        .rows(vec![vec!["1".into(), "word ".repeat(60).into()]])
    })
}

fn click(at: gpui::Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn the_corner_fits_every_column_capping_long_text(cx: &mut TestAppContext) {
    let (table, cx) = grid(true, cx);
    cx.run_until_parked();
    let corner = cx
        .debug_bounds("table-fit-columns")
        .expect("a corner button beside the row numbers");
    click(corner.center(), cx);
    let width = |column, cx: &mut VisualTestContext| {
        table
            .read_with(cx, |t, _| t.column_width(column))
            .expect("fixed")
    };
    let (id, note) = (width(0, cx), width(1, cx));
    assert!(id < px(60.), "narrowed to \"id\": {id:?}");
    assert!(note > px(200.), "widened to the long note: {note:?}");

    table.update_in(cx, |t, window, cx| t.fit_column(1, window, cx));
    let whole = width(1, cx);
    assert!(
        note < whole,
        "capped below its whole text: {note:?} < {whole:?}"
    );
}

#[gpui::test]
fn no_corner_without_row_numbers(cx: &mut TestAppContext) {
    let (_table, cx) = grid(false, cx);
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-fit-columns").is_none());
}

#[test]
fn only_the_longest_distinct_values_are_shaped() {
    let values: Vec<String> = ["ab", "abcd", "abcd", "abc", "a"]
        .map(String::from)
        .to_vec();
    assert_eq!(
        super::fit::widest_candidates(values.iter()),
        ["abcd", "abc"]
    );
    let many: Vec<String> = (0..1000).map(|n| format!("{n:04}")).collect();
    assert_eq!(super::fit::widest_candidates(many.iter()).len(), 64);
    let none: Vec<String> = Vec::new();
    assert!(super::fit::widest_candidates(none.iter()).is_empty());
}
