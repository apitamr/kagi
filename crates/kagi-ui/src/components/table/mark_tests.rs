//! Marked (changed) cells.

use gpui::TestAppContext;

use super::*;

#[gpui::test]
fn marks_replace_the_earlier_ones(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("A").editable()], cx).rows(vec![vec!["x".into()]])
    });
    table.update(cx, |t, cx| t.set_marked_cells([(0, 0)], cx));
    table.read_with(cx, |t, _| assert!(t.marked.contains(&(0, 0))));
    table.update(cx, |t, cx| t.set_marked_cells([(1, 0)], cx));
    table.read_with(cx, |t, _| {
        assert!(!t.marked.contains(&(0, 0)));
        assert!(t.marked.contains(&(1, 0)));
    });
    table.update(cx, |t, cx| t.set_marked_cells([], cx));
    table.read_with(cx, |t, _| assert_eq!(t.marked.len(), 0));
}

#[gpui::test]
fn deleted_rows_replace_the_earlier_ones_and_are_drawn(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("A")], cx).rows(vec![vec!["x".into()], vec!["y".into()]])
    });
    table.update(cx, |t, cx| t.set_deleted_rows([1], cx));
    cx.run_until_parked();
    table.read_with(cx, |t, _| assert!(t.deleted.contains(&1)));
    assert!(
        cx.debug_bounds("deleted-cell").is_some(),
        "the deleted row is drawn as such"
    );

    table.update(cx, |t, cx| t.set_deleted_rows([], cx));
    cx.run_until_parked();
    table.read_with(cx, |t, _| assert_eq!(t.deleted.len(), 0));
    assert!(cx.debug_bounds("deleted-cell").is_none());
}
