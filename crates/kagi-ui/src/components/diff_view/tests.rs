use gpui::{Focusable, Modifiers, TestAppContext, VisualTestContext};

use super::*;

const OLD: &str = "CREATE TABLE users (\n  id integer,\n  name text,\n  age integer\n);\n\nCREATE INDEX a ON users (id);\nCREATE INDEX b ON users (name);\nCREATE INDEX c ON users (age);\nCREATE INDEX d ON users (id, name);\nCREATE INDEX e ON users (id, age);\nCREATE INDEX f ON users (name, age);\n-- end";
const NEW: &str = "CREATE TABLE users (\n  id bigint,\n  name text,\n  email text,\n  age integer\n);\n\nCREATE INDEX a ON users (id);\nCREATE INDEX b ON users (name);\nCREATE INDEX c ON users (age);\nCREATE INDEX d ON users (id, name);\nCREATE INDEX e ON users (id, age);\nCREATE INDEX g ON users (name, age);\n-- end";

fn lines(count: usize, prefix: &str) -> String {
    (0..count)
        .map(|i| format!("{prefix} {i}"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn view<'a>(
    cx: &'a mut TestAppContext,
    old: &'static str,
    new: &'static str,
) -> (gpui::Entity<DiffView>, &'a mut VisualTestContext) {
    cx.update(crate::init);
    let (view, cx) = cx.add_window_view(move |_, cx| DiffView::new(cx).texts(old, new));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (view, cx)
}

#[gpui::test]
fn the_changes_are_counted(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, OLD, NEW);
    view.read_with(cx, |v, _| {
        // id changed (1 del, 1 ins), email added (1 ins), index f -> g (1 del, 1 ins).
        assert_eq!(v.stats(), (2, 3));
        assert_eq!(v.changes(), 3, "three blocks: id, email, and index f/g");
    });
}

#[gpui::test]
fn identical_texts_have_no_changes(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, OLD, OLD);
    view.read_with(cx, |v, _| {
        assert_eq!((v.stats(), v.changes()), ((0, 0), 0));
    });
    view.update(cx, |v, cx| {
        v.next_change(cx);
        assert_eq!(v.current_change(), None, "nowhere to go");
    });
}

#[gpui::test]
fn next_and_previous_wrap_around(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, OLD, NEW);
    view.update(cx, |v, cx| {
        let count = v.changes();
        v.next_change(cx);
        assert_eq!(v.current_change(), Some(0));
        v.next_change(cx);
        v.next_change(cx);
        assert_eq!(v.current_change(), Some(count - 1));
        v.next_change(cx);
        assert_eq!(v.current_change(), Some(0), "wraps to the first");
        v.prev_change(cx);
        assert_eq!(v.current_change(), Some(count - 1), "and back to the last");
    });
}

#[gpui::test]
fn previous_from_the_start_goes_to_the_last_change(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, OLD, NEW);
    view.update(cx, |v, cx| {
        v.prev_change(cx);
        assert_eq!(v.current_change(), v.changes().checked_sub(1));
    });
}

#[gpui::test]
fn unified_lists_deleted_then_added_lines(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "a\nb\nc", "a\nx\ny\nc");
    view.read_with(cx, |v, _| {
        assert_eq!(v.rows.len(), 4, "split pairs b with x, then y");
    });
    view.update(cx, |v, cx| v.set_layout(DiffLayout::Unified, cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.rows.len(), 5, "a, -b, +x, +y, c");
        assert_eq!(v.current_layout(), DiffLayout::Unified);
        assert_eq!(v.stats(), (1, 2));
    });
}

#[gpui::test]
fn whitespace_can_be_ignored(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "a  b\n\tc", "a b\n  c");
    view.read_with(cx, |v, _| assert_eq!(v.changes(), 1));
    view.update(cx, |v, cx| v.set_ignore_whitespace(true, cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.changes(), 0, "only whitespace differs");
    });
    view.update(cx, |v, cx| v.set_ignore_whitespace(false, cx));
    view.read_with(cx, |v, _| assert_eq!(v.changes(), 1));
}

#[gpui::test]
fn far_apart_changes_fold_what_is_between_and_a_click_opens_it(cx: &mut TestAppContext) {
    let old = lines(60, "line");
    let new = old
        .replace("line 5\n", "LINE 5\n")
        .replace("line 50\n", "LINE 50\n");
    let (old, new): (&'static str, &'static str) = (
        Box::leak(old.into_boxed_str()),
        Box::leak(new.into_boxed_str()),
    );
    let (view, cx) = view(cx, old, new);
    let folds = |v: &DiffView| {
        v.items
            .iter()
            .filter(|i| matches!(i, Item::Fold { .. }))
            .count()
    };
    let before = view.read_with(cx, |v, _| (v.items.len(), folds(v)));
    assert!(before.1 >= 2, "the stretch between and the tail fold");
    let start = view.read_with(cx, |v, _| {
        v.items.iter().find_map(|i| match i {
            Item::Fold { start, .. } if *start > 0 => Some(*start),
            _ => None,
        })
    });
    let start = start.expect("a middle fold");
    view.update(cx, |v, cx| v.expand(start, cx));
    view.read_with(cx, |v, _| {
        assert!(v.items.len() > before.0, "its rows are listed now");
        assert_eq!(folds(v), before.1 - 1);
    });
}

#[gpui::test]
fn rows_and_fold_bars_paint(cx: &mut TestAppContext) {
    let (_, cx) = view(cx, OLD, NEW);
    assert!(
        cx.debug_bounds("diff-row-1").is_some(),
        "the changed rows paint"
    );
}

#[gpui::test]
fn clicking_a_fold_bar_expands_it(cx: &mut TestAppContext) {
    let old = lines(40, "line");
    let new = old.replace("line 30\n", "LINE 30\n");
    let (old, new): (&'static str, &'static str) = (
        Box::leak(old.into_boxed_str()),
        Box::leak(new.into_boxed_str()),
    );
    let (view, cx) = view(cx, old, new);
    let bar = cx.debug_bounds("diff-fold-0").expect("the head folds");
    cx.simulate_click(bar.center(), Modifiers::none());
    view.read_with(cx, |v, _| assert!(v.expanded.contains(&0)));
    assert!(cx.debug_bounds("diff-fold-0").is_none(), "opened");
}

#[gpui::test]
fn alt_arrows_move_between_changes(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, OLD, NEW);
    cx.update(|window, cx| window.focus(&view.focus_handle(cx), cx));
    cx.simulate_keystrokes("alt-down alt-down");
    view.read_with(cx, |v, _| assert_eq!(v.current_change(), Some(1)));
    cx.simulate_keystrokes("alt-up");
    view.read_with(cx, |v, _| assert_eq!(v.current_change(), Some(0)));
}

#[gpui::test]
fn new_texts_start_over(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, OLD, NEW);
    view.update(cx, |v, cx| {
        v.next_change(cx);
        v.set_texts("x", "y", cx);
        assert_eq!(
            (v.current_change(), v.changes(), v.stats()),
            (None, 1, (1, 1))
        );
    });
}

#[gpui::test]
fn empty_and_one_sided_texts_work(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "", "");
    view.read_with(cx, |v, _| assert_eq!(v.changes(), 0));
    view.update(cx, |v, cx| v.set_texts("", "a\nb", cx));
    view.read_with(cx, |v, _| assert_eq!((v.stats(), v.changes()), ((0, 2), 1)));
    view.update(cx, |v, cx| v.set_texts("a\nb", "", cx));
    view.read_with(cx, |v, _| assert_eq!((v.stats(), v.changes()), ((2, 0), 1)));
}

#[gpui::test]
fn windows_line_endings_do_not_count_as_changes(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "a\r\nb\r\n", "a\nb\n");
    view.read_with(cx, |v, _| assert_eq!(v.changes(), 0));
}

#[gpui::test]
fn a_big_text_with_a_few_changes_is_quick_and_folds(cx: &mut TestAppContext) {
    let old = lines(50_000, "row");
    let new = old.replace("row 25000\n", "ROW 25000\n");
    let (old, new): (&'static str, &'static str) = (
        Box::leak(old.into_boxed_str()),
        Box::leak(new.into_boxed_str()),
    );
    let (view, cx) = view(cx, old, new);
    view.read_with(cx, |v, _| {
        assert_eq!((v.changes(), v.stats()), (1, (1, 1)));
        assert!(v.items.len() < 20, "only the neighbourhood is listed");
    });
}

#[gpui::test]
fn a_modified_line_is_paired_with_its_new_version(cx: &mut TestAppContext) {
    let (view, cx) = view(
        cx,
        "keep\nalpha one two\nbeta three four\nend",
        "keep\nnovel line here\nalpha one two plus\nbeta three four extra\nend",
    );
    view.read_with(cx, |v, _| {
        assert_eq!(
            v.rows[1],
            Row::Changed {
                old: None,
                new: Some(1)
            },
            "the new line stands alone"
        );
        assert_eq!(
            v.rows[2],
            Row::Changed {
                old: Some(1),
                new: Some(2)
            }
        );
        assert_eq!(
            v.rows[3],
            Row::Changed {
                old: Some(2),
                new: Some(3)
            }
        );
    });
}
