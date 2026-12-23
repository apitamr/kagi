use gpui::{Focusable, TestAppContext, VisualTestContext};

use super::*;
use crate::NULL_CELL;

fn set(columns: &[&str], rows: &[&[&str]]) -> ResultSet {
    ResultSet::new(
        columns
            .iter()
            .map(|c| SharedString::from((*c).to_owned()))
            .collect(),
        rows.iter()
            .map(|row| {
                row.iter()
                    .map(|c| SharedString::from((*c).to_owned()))
                    .collect()
            })
            .collect(),
    )
}

fn id() -> Vec<SharedString> {
    vec!["id".into()]
}

fn old_set() -> ResultSet {
    set(
        &["id", "name", "plan"],
        &[
            &["1", "ann", "free"],
            &["2", "bob", "pro"],
            &["3", "cy", "free"],
            &["4", "dee", "pro"],
            &["5", "eve", NULL_CELL],
        ],
    )
}

fn new_set() -> ResultSet {
    set(
        &["id", "name", "plan"],
        &[
            &["1", "ann", "free"],
            &["2", "bobby", "pro"],
            &["4", "dee", "pro"],
            &["5", "eve", ""],
            &["6", "fay", "free"],
        ],
    )
}

fn view(
    cx: &mut TestAppContext,
    old: ResultSet,
    new: ResultSet,
) -> (gpui::Entity<RowDiffView>, &mut VisualTestContext) {
    cx.update(crate::init);
    let (view, cx) = cx.add_window_view(move |_, cx| RowDiffView::new(cx).results(old, new, id()));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (view, cx)
}

#[gpui::test]
fn rows_are_counted_and_only_changes_are_listed(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, old_set(), new_set());
    view.read_with(cx, |v, _| {
        assert_eq!(
            v.stats(),
            RowStats {
                added: 1,
                removed: 1,
                changed: 2,
                same: 2
            },
            "bob renamed, eve's NULL became '', cy gone, fay new"
        );
        assert_eq!(v.listed(), 4, "unchanged rows are hidden");
        assert!(v.is_keyed());
    });
}

#[gpui::test]
fn the_unchanged_toggle_lists_every_row(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, old_set(), new_set());
    view.update(cx, |v, cx| v.set_show_unchanged(true, cx));
    view.read_with(cx, |v, _| assert_eq!(v.listed(), 6));
    view.update(cx, |v, cx| v.set_show_unchanged(false, cx));
    view.read_with(cx, |v, _| assert_eq!(v.listed(), 4));
}

#[gpui::test]
fn changes_are_blocks_of_consecutive_changed_rows(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, old_set(), new_set());
    /*
     * Listed: bob (changed), cy (removed), eve (changed), fay (added): all
     * unchanged rows are hidden, so they run together as one block.
     */
    view.read_with(cx, |v, _| assert_eq!(v.changes(), 1));
    view.update(cx, |v, cx| v.set_show_unchanged(true, cx));
    view.read_with(cx, |v, _| {
        // ann, bob~ cy-, dee, eve~ fay+: two blocks.
        assert_eq!(v.changes(), 2);
    });
}

#[gpui::test]
fn next_and_previous_wrap_around(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, old_set(), new_set());
    view.update(cx, |v, cx| {
        v.set_show_unchanged(true, cx);
        v.next_change(cx);
        assert_eq!(v.current_change(), Some(0));
        v.next_change(cx);
        assert_eq!(v.current_change(), Some(1));
        v.next_change(cx);
        assert_eq!(v.current_change(), Some(0), "wraps");
        v.prev_change(cx);
        assert_eq!(v.current_change(), Some(1), "and back");
    });
}

#[gpui::test]
fn identical_results_have_nothing_to_show(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, old_set(), old_set());
    view.read_with(cx, |v, _| {
        assert_eq!((v.changes(), v.listed(), v.stats().same), (0, 0, 5));
    });
    view.update(cx, |v, cx| {
        v.next_change(cx);
        assert_eq!(v.current_change(), None);
    });
    assert!(cx.debug_bounds("rowdiff-row-0").is_none());
}

#[gpui::test]
fn rows_paint(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, old_set(), new_set());
    assert!(cx.debug_bounds("rowdiff-row-0").is_some());
    assert!(cx.debug_bounds("rowdiff-row-3").is_some());
    view.update(cx, |v, cx| {
        v.set_results(ResultSet::default(), ResultSet::default(), id(), cx);
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("rowdiff-row-0").is_none(),
        "nothing to compare"
    );
}

#[gpui::test]
fn columns_one_side_lacks_are_listed(cx: &mut TestAppContext) {
    let old = set(&["id", "name"], &[&["1", "ann"]]);
    let new = set(&["id", "email"], &[&["1", "a@x"]]);
    let (view, cx) = view(cx, old, new);
    view.read_with(cx, |v, _| {
        assert_eq!(v.comparison.columns.len(), 3);
        assert_eq!(v.stats().same, 1, "only the shared columns decide");
    });
}

#[gpui::test]
fn without_a_key_rows_match_by_position(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (view, cx) =
        cx.add_window_view(|_, cx| RowDiffView::new(cx).results(old_set(), new_set(), Vec::new()));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(!v.is_keyed()));
}

#[gpui::test]
fn alt_arrows_step_through_the_changes(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, old_set(), new_set());
    view.update(cx, |v, cx| v.set_show_unchanged(true, cx));
    cx.update(|window, cx| window.focus(&view.focus_handle(cx), cx));
    cx.simulate_keystrokes("alt-down alt-down");
    view.read_with(cx, |v, _| assert_eq!(v.current_change(), Some(1)));
    cx.simulate_keystrokes("alt-up");
    view.read_with(cx, |v, _| assert_eq!(v.current_change(), Some(0)));
}

#[gpui::test]
fn column_widths_follow_the_content_but_stay_bounded(cx: &mut TestAppContext) {
    let long = "x".repeat(500);
    let old = set(&["id", "v"], &[&["1", "a"]]);
    let new = ResultSet::new(
        vec!["id".into(), "v".into()],
        vec![vec!["1".into(), long.into()]],
    );
    let (view, cx) = view(cx, old, new);
    view.read_with(cx, |v, _| {
        assert!(v.widths[0] >= 5, "at least the name and padding");
        assert!(v.widths[1] <= FIT_CHARS + 2, "bounded: {:?}", v.widths);
    });
}

#[gpui::test]
fn a_big_comparison_stays_small_on_screen(cx: &mut TestAppContext) {
    let cols: Vec<SharedString> = vec!["id".into(), "v".into()];
    let rows = |edit: bool| -> Vec<Vec<SharedString>> {
        (0..30_000)
            .map(|i| {
                let value = if edit && i % 3000 == 0 {
                    "edited".to_owned()
                } else {
                    format!("v{i}")
                };
                vec![SharedString::from(i.to_string()), SharedString::from(value)]
            })
            .collect()
    };
    let (view, cx) = view(
        cx,
        ResultSet::new(cols.clone(), rows(false)),
        ResultSet::new(cols, rows(true)),
    );
    view.read_with(cx, |v, _| {
        assert_eq!((v.stats().changed, v.listed()), (10, 10));
    });
}
