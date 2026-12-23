//! Tree columns: the header and every row share the column boxes.

use gpui::{Modifiers, TestAppContext, VisualTestContext, px};

use super::*;

fn schema() -> Vec<TreeItem> {
    vec![
        TreeItem::new("public", "public").children([TreeItem::new("users", "users")
            .cells(["table", "12 kB"])
            .children([
                TreeItem::new("users.id", "id").cells(["bigint", "8"]),
                TreeItem::new("users.name", "name").cells(["text"]),
            ])]),
        TreeItem::new("other", "other").cells(["schema", "0"]),
    ]
}

fn open(cx: &mut TestAppContext) -> (gpui::Entity<Tree>, &mut VisualTestContext) {
    cx.update(crate::init);
    let (tree, cx) = cx.add_window_view(|_, cx| {
        Tree::new(cx)
            .columns(vec![
                TreeColumn::new("Name"),
                TreeColumn::new("Type").width(px(100.)),
                TreeColumn::new("Size").width(px(80.)).align_end(),
            ])
            .items(schema())
            .default_expanded(["public", "users"])
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (tree, cx)
}

/// `tree-cell-{row}-{column}` for the five rows, per column.
const CELLS: [(&str, [&str; 5]); 2] = [
    (
        "tree-head-0",
        [
            "tree-cell-0-0",
            "tree-cell-1-0",
            "tree-cell-2-0",
            "tree-cell-3-0",
            "tree-cell-4-0",
        ],
    ),
    (
        "tree-head-1",
        [
            "tree-cell-0-1",
            "tree-cell-1-1",
            "tree-cell-2-1",
            "tree-cell-3-1",
            "tree-cell-4-1",
        ],
    ),
];

#[gpui::test]
fn cells_line_up_with_the_header_at_every_depth(cx: &mut TestAppContext) {
    let (_, cx) = open(cx);
    for (head, cells) in CELLS {
        let header = cx.debug_bounds(head).expect("header painted");
        for selector in cells {
            let cell = cx.debug_bounds(selector).expect("cell painted");
            assert_eq!(cell.left(), header.left(), "{selector}");
            assert_eq!(cell.size.width, header.size.width, "{selector}");
        }
    }
}

#[gpui::test]
fn clicking_a_cell_selects_its_row(cx: &mut TestAppContext) {
    let (tree, cx) = open(cx);
    let cell = cx.debug_bounds("tree-cell-4-0").expect("painted");
    cx.simulate_click(cell.center(), Modifiers::none());
    tree.read_with(cx, |t, _| {
        assert!(t.selected.contains(&SharedString::from("other")));
    });
}

#[gpui::test]
fn without_columns_there_is_no_header(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, cx| Tree::new(cx).items(schema()));
    cx.run_until_parked();
    assert!(cx.debug_bounds("tree-head-0").is_none());
    assert!(cx.debug_bounds("tree-cell-0-0").is_none());
}

#[test]
fn cells_survive_the_arena() {
    let forest = Forest::new(schema());
    let back = forest.into_items();
    assert_eq!(back, schema());
}
