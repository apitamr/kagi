//! The loading overlay.

use gpui::{Modifiers, TestAppContext, point, px};

use super::*;

fn table(
    cx: &mut TestAppContext,
    loading: bool,
) -> (gpui::Entity<Table>, &mut gpui::VisualTestContext) {
    cx.update(crate::init);
    cx.add_window_view(move |_, cx| {
        Table::new(vec![Column::new("N").width(px(120.))], cx)
            .loading(loading)
            .rows((0..4).map(|i| vec![i.to_string().into()]).collect())
    })
}

#[gpui::test]
fn the_overlay_covers_the_table_while_loading(cx: &mut TestAppContext) {
    let (table, cx) = table(cx, false);
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-loading").is_none());
    table.update(cx, |t, cx| t.set_loading(true, cx));
    cx.run_until_parked();
    let overlay = cx.debug_bounds("table-loading").expect("overlay");
    let content = cx.debug_bounds("table-content").expect("content");
    assert!(overlay.contains(&content.center()));
    table.update(cx, |t, cx| t.set_loading(false, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-loading").is_none());
    table.read_with(cx, |t, _| assert!(!t.is_loading()));
}

#[gpui::test]
fn built_loading_shows_at_once(cx: &mut TestAppContext) {
    let (_, cx) = table(cx, true);
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-loading").is_some());
}

#[gpui::test]
fn the_overlay_takes_clicks_so_the_old_rows_are_not_picked(cx: &mut TestAppContext) {
    let (table, cx) = table(cx, true);
    cx.run_until_parked();
    cx.simulate_click(point(px(20.), px(36. + 18.)), Modifiers::none());
    table.read_with(cx, |t, _| assert_eq!(t.selected_row(), None));
}

#[gpui::test]
fn placeholder_rows_stand_in_for_the_rows_under_the_header(cx: &mut TestAppContext) {
    let (table, cx) = table(cx, true);
    cx.run_until_parked();
    let skeleton = cx.debug_bounds("table-skeleton").expect("placeholder rows");
    let content = cx.debug_bounds("table-content").expect("content");
    let header = table.read_with(cx, |t, _| t.row_height());
    assert_eq!(skeleton.top(), content.top() + header, "the header shows");
}
