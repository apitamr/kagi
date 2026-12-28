use std::{cell::RefCell, collections::HashSet, rc::Rc};

use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point};

use super::{model::Forest, *};
use crate::components::MenuItem;

/**
 * src/{main.rs, ui/{button.rs, input.rs}}, Cargo.toml, target (lazy),
 * with `locked` disabled.
 */
fn items() -> Vec<TreeItem> {
    vec![
        TreeItem::new("src", "src").children([
            TreeItem::new("main", "main.rs"),
            TreeItem::new("ui", "ui").children([
                TreeItem::new("button", "button.rs"),
                TreeItem::new("input", "input.rs"),
            ]),
            TreeItem::new("locked", "locked.rs").disabled(true),
        ]),
        TreeItem::new("cargo", "Cargo.toml"),
        TreeItem::new("target", "target").lazy(),
    ]
}

fn row(ix: f32) -> gpui::Point<Pixels> {
    point(px(120.), px(28. * ix + 14.))
}

fn labels(tree: &Tree) -> Vec<&str> {
    tree.rows
        .iter()
        .map(|r| tree.forest.nodes[r.node].item.label.as_ref())
        .collect()
}

fn open(
    cx: &mut TestAppContext,
    build: impl FnOnce(Tree) -> Tree,
) -> (
    Entity<Tree>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<TreeEvent>>>,
) {
    cx.update(crate::init);
    let (tree, cx) = cx.add_window_view(|_, cx| build(Tree::new(cx).items(items())));
    let events = Rc::new(RefCell::new(Vec::new()));
    cx.update(|window, cx| {
        let events = events.clone();
        cx.subscribe(&tree, move |_, event: &TreeEvent, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
        window.focus(&tree.focus_handle(cx), cx);
    });
    (tree, cx, events)
}

use gpui::Entity;

fn select(id: &str) -> TreeEvent {
    TreeEvent::Select(id.to_string().into())
}

#[test]
fn rows_follow_expansion_and_filter() {
    let forest = Forest::new(items());
    let names = |rows: &[model::Row]| -> Vec<String> {
        rows.iter()
            .map(|r| forest.nodes[r.node].item.id.to_string())
            .collect()
    };
    let none = HashSet::new();
    assert_eq!(names(&forest.rows(&none, None)), ["src", "cargo", "target"]);
    let open: HashSet<SharedString> = ["src".into(), "ui".into()].into();
    assert_eq!(
        names(&forest.rows(&open, None)),
        [
            "src", "main", "ui", "button", "input", "locked", "cargo", "target"
        ]
    );
    // "put" matches input.rs: its ancestors open even though closed.
    assert_eq!(
        names(&forest.rows(&none, Some("put"))),
        ["src", "ui", "input"]
    );
    let rows = forest.rows(&open, Some("ui"));
    assert_eq!(names(&rows), ["src", "ui", "button", "input"]);
    assert!(!rows[0].matched && rows[1].matched && !rows[2].matched);
}

#[test]
fn checks_flow_down_and_up() {
    let forest = Forest::new(items());
    let mut checked = HashSet::new();
    let ui = forest.find("ui").unwrap();
    forest.set_checked(ui, true, &mut checked);
    let states = forest.check_states(&checked);
    assert_eq!(states[ui], CheckState::Checked);
    assert_eq!(states[forest.find("src").unwrap()], CheckState::Mixed);
    // Checking src skips the disabled leaf, so it stays mixed.
    forest.set_checked(forest.find("src").unwrap(), true, &mut checked);
    assert_eq!(checked.len(), 3);
    let states = forest.check_states(&checked);
    assert_eq!(states[forest.find("src").unwrap()], CheckState::Mixed);
    forest.set_checked(forest.find("src").unwrap(), false, &mut checked);
    assert!(checked.is_empty());
}

#[test]
fn round_trips_through_the_arena() {
    assert_eq!(Forest::new(items()).into_items(), items());
}

#[gpui::test]
fn arrows_move_open_and_close(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t);
    cx.simulate_keystrokes("down right right down right right");
    tree.read_with(cx, |t, _| {
        assert_eq!(t.current_id().map(AsRef::as_ref), Some("button"));
        assert_eq!(
            labels(t),
            [
                "src",
                "main.rs",
                "ui",
                "button.rs",
                "input.rs",
                "locked.rs",
                "Cargo.toml",
                "target"
            ]
        );
    });
    cx.simulate_keystrokes("left left left");
    tree.read_with(cx, |t, _| {
        assert_eq!(t.current_id().map(AsRef::as_ref), Some("src"));
        assert!(!t.is_expanded("ui"));
    });
    cx.simulate_keystrokes("down down down end");
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(e, TreeEvent::Select(_)))
            .cloned()
            .collect::<Vec<_>>(),
        [
            select("src"),
            select("main"),
            select("ui"),
            select("button"),
            select("ui"),
            select("src"),
            select("main"),
            select("ui"),
            select("cargo"),
            select("target"),
        ]
    );
}

#[gpui::test]
fn a_raised_row_is_inset_over_its_accents_stripe(cx: &mut TestAppContext) {
    let (tree, cx, _) = open(cx, |t| {
        t.items(vec![TreeItem::new("prod", "prod").accent(LabelColor::Red)])
    });
    cx.update(|_, cx| crate::theme::Theme::set_style(crate::theme::ControlStyle::Raised, cx));
    tree.update(cx, |t, cx| t.select("prod", cx));
    cx.run_until_parked();
    let stripe = cx
        .debug_bounds("tree-accent-0")
        .expect("picked, still striped");
    let row = cx.debug_bounds("tree-row-0").unwrap();
    assert!(
        stripe.right() <= row.left(),
        "beside the pick, not under it"
    );
    assert_eq!(stripe.size.height, row.size.height);
}

#[gpui::test]
fn an_accent_marks_the_item_and_everything_under_it(cx: &mut TestAppContext) {
    let (tree, cx, _) = open(cx, |t| {
        t.items(vec![
            TreeItem::new("plain", "plain"),
            TreeItem::new("prod", "prod")
                .accent(LabelColor::Red)
                .children([
                    TreeItem::new("public", "public").children([TreeItem::new("users", "users")]),
                    TreeItem::new("audit", "audit").accent(LabelColor::Blue),
                ]),
            TreeItem::new("after", "after"),
        ])
    });
    tree.update(cx, Tree::expand_all);
    cx.run_until_parked();
    // plain, prod, public, users, audit, after
    assert!(cx.debug_bounds("tree-accent-0").is_none());
    let stripe = cx.debug_bounds("tree-accent-1").expect("prod is striped");
    assert_eq!(stripe.size.width, px(ACCENT_STRIPE));
    for under in ["tree-accent-2", "tree-accent-3", "tree-accent-4"] {
        assert!(cx.debug_bounds(under).is_some(), "{under}, under prod");
    }
    assert!(cx.debug_bounds("tree-accent-5").is_none(), "after it, none");
    tree.read_with(cx, |t, _| {
        let prod = &t.forest.nodes[t.rows[1].node].item;
        assert_eq!(prod.accent_color(), Some(LabelColor::Red));
    });
}

#[gpui::test]
fn opening_a_lazy_item_asks_for_children(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t);
    cx.simulate_keystrokes("end right");
    assert!(
        events
            .borrow()
            .contains(&TreeEvent::LoadChildren("target".into()))
    );
    tree.update(cx, |t, cx| {
        assert!(t.set_children("target", vec![TreeItem::new("debug", "debug")], cx));
    });
    cx.simulate_keystrokes("right");
    tree.read_with(cx, |t, _| {
        assert_eq!(t.current_id().map(AsRef::as_ref), Some("debug"));
    });
}

#[gpui::test]
fn without_confirm_toggles_only_the_chevron_and_arrows_open(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t.confirm_toggles(false));
    cx.simulate_keystrokes("down enter");
    assert!(events.borrow().contains(&TreeEvent::Confirm("src".into())));
    tree.read_with(cx, |t, _| {
        assert!(!t.is_expanded("src"), "Enter only confirms");
    });
    events.borrow_mut().clear();
    let (position, button) = (row(0.), MouseButton::Left);
    for click_count in [1, 2] {
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            button,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position,
            button,
            modifiers: Modifiers::none(),
            click_count,
        });
    }
    assert!(events.borrow().contains(&TreeEvent::Confirm("src".into())));
    tree.read_with(cx, |t, _| {
        assert!(!t.is_expanded("src"), "nor does a double-click");
    });
    cx.simulate_keystrokes("right");
    tree.read_with(cx, |t, _| {
        assert!(t.is_expanded("src"), "the arrow still opens it");
    });
}

#[gpui::test]
fn enter_confirms_and_toggles(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t);
    cx.simulate_keystrokes("down enter");
    assert!(events.borrow().contains(&TreeEvent::Confirm("src".into())));
    tree.read_with(cx, |t, _| assert!(t.is_expanded("src")));
    cx.simulate_keystrokes("enter");
    tree.read_with(cx, |t, _| assert!(!t.is_expanded("src")));
}

#[gpui::test]
fn typing_jumps_to_labels(cx: &mut TestAppContext) {
    let (tree, cx, _) = open(cx, |t| t.default_expanded(["src"]));
    cx.simulate_keystrokes("c");
    tree.read_with(cx, |t, _| {
        assert_eq!(t.current_id().map(AsRef::as_ref), Some("cargo"));
    });
    cx.executor().advance_clock(TYPEAHEAD_TIMEOUT * 2);
    cx.simulate_keystrokes("m a");
    tree.read_with(cx, |t, _| {
        assert_eq!(t.current_id().map(AsRef::as_ref), Some("main"));
    });
}

#[gpui::test]
fn clicks_select_and_chevrons_toggle(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t.multi_select(true));
    // The chevron of src sits at x 4..20.
    cx.simulate_click(point(px(12.), px(14.)), Modifiers::default());
    tree.read_with(cx, |t, _| {
        assert!(t.is_expanded("src"));
        assert!(t.selected_ids().is_empty(), "the chevron doesn't select");
    });
    cx.simulate_click(row(1.), Modifiers::default());
    cx.simulate_click(row(4.), Modifiers::shift());
    tree.read_with(cx, |t, _| {
        // The disabled item inside the range stays out.
        assert_eq!(
            t.selected_ids(),
            ["main", "ui", "cargo"].map(SharedString::from)
        );
    });
    let secondary = cx.update(|_, cx| Modifiers::secondary_key(cx));
    cx.simulate_click(row(2.), secondary);
    tree.read_with(cx, |t, _| {
        assert_eq!(t.selected_ids(), ["main", "cargo"].map(SharedString::from));
    });
    assert!(events.borrow().contains(&TreeEvent::SelectionChange));
}

#[gpui::test]
fn space_and_clicks_toggle_checks(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t.checkable(true).default_expanded(["src"]));
    cx.simulate_keystrokes("down space");
    tree.read_with(cx, |t, _| {
        assert_eq!(t.check_state("src"), Some(CheckState::Mixed));
        assert_eq!(
            t.checked_ids(),
            ["main", "ui", "button", "input"].map(SharedString::from)
        );
    });
    assert_eq!(
        events.borrow().last(),
        Some(&TreeEvent::Check {
            id: "src".into(),
            checked: true
        })
    );
    // The checkbox of main.rs: after the guide, chevron and gap.
    cx.simulate_click(
        point(px(4. + 16. + 16. + 6. + 7.), px(28. + 14.)),
        Modifiers::default(),
    );
    tree.read_with(cx, |t, _| {
        assert_eq!(t.check_state("main"), Some(CheckState::Unchecked));
    });
}

#[gpui::test]
fn filter_narrows_and_keeps_the_cursor(cx: &mut TestAppContext) {
    let (tree, cx, _) = open(cx, |t| t);
    tree.update(cx, |t, cx| {
        assert!(t.select("input", cx));
        t.set_filter("BUT", cx);
        assert_eq!(labels(t), ["src", "ui", "button.rs"]);
        assert_eq!(t.visible_ids(), ["src", "ui", "button"]);
        t.set_filter("", cx);
        assert_eq!(t.current_id().map(AsRef::as_ref), Some("input"));
    });
}

#[gpui::test]
fn collapsing_moves_a_hidden_cursor_to_the_item(cx: &mut TestAppContext) {
    let (tree, cx, _) = open(cx, |t| t);
    tree.update(cx, |t, cx| {
        t.select("button", cx);
        t.set_expanded("src", false, cx);
        assert_eq!(t.current_id().map(AsRef::as_ref), Some("src"));
    });
}

#[gpui::test]
fn right_click_builds_the_menu_for_that_item(cx: &mut TestAppContext) {
    let seen = Rc::new(RefCell::new(None));
    let (tree, cx, _) = open(cx, |t| {
        let seen = seen.clone();
        t.context_menu(move |menu, item, _, _| {
            *seen.borrow_mut() = Some(item.id().clone());
            menu.item(MenuItem::new("Rename"))
        })
    });
    cx.simulate_mouse_down(row(1.), MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(row(1.), MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    tree.read_with(cx, |t, cx| {
        assert_eq!(t.current_id().map(AsRef::as_ref), Some("cargo"));
        assert!(t.menu_state.read(cx).open);
    });
    assert_eq!(seen.borrow().as_deref(), Some("cargo"));
}

#[gpui::test]
fn set_items_keeps_state_by_id(cx: &mut TestAppContext) {
    let (tree, cx, _) = open(cx, |t| t.checkable(true));
    tree.update(cx, |t, cx| {
        t.select("button", cx);
        t.set_checked("input", true, cx);
        let mut more = items();
        more.insert(0, TreeItem::new("readme", "README.md"));
        t.set_items(more, cx);
        assert_eq!(t.current_id().map(AsRef::as_ref), Some("button"));
        assert!(t.is_expanded("ui"));
        assert_eq!(t.checked_ids(), [SharedString::from("input")]);
        t.set_items(vec![TreeItem::new("cargo", "Cargo.toml")], cx);
        assert_eq!(t.current_id(), None);
        assert!(t.checked_ids().is_empty());
    });
}

fn drag(cx: &mut VisualTestContext, from: gpui::Point<Pixels>, to: gpui::Point<Pixels>) {
    cx.simulate_mouse_move(from, None, Modifiers::default());
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    for step in 1..=4_u8 {
        let t = f32::from(step) / 4.;
        let p = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        cx.simulate_mouse_move(p, MouseButton::Left, Modifiers::default());
    }
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

fn moved(events: &Rc<RefCell<Vec<TreeEvent>>>) -> Vec<TreeEvent> {
    events
        .borrow()
        .iter()
        .filter(|e| matches!(e, TreeEvent::Move { .. }))
        .cloned()
        .collect()
}

fn children_of(tree: &Entity<Tree>, cx: &mut VisualTestContext, id: &str) -> Vec<String> {
    tree.read_with(cx, |t, _| {
        let ix = t.forest.find(id).expect("an item");
        t.forest.nodes[ix]
            .children
            .iter()
            .map(|c| t.forest.nodes[*c].item.id.to_string())
            .collect()
    })
}

fn expanded_tree(
    cx: &mut TestAppContext,
) -> (
    Entity<Tree>,
    &mut VisualTestContext,
    Rc<RefCell<Vec<TreeEvent>>>,
) {
    open(cx, |t| t.draggable(true).default_expanded(["src", "ui"]))
}

#[gpui::test]
fn dropping_on_the_middle_of_a_folder_moves_it_inside(cx: &mut TestAppContext) {
    let (tree, cx, events) = expanded_tree(cx);
    // Rows: src, main, ui, button, input, locked, cargo, target.
    drag(cx, row(1.), row(2.));
    assert_eq!(
        moved(&events),
        [TreeEvent::Move {
            id: "main".into(),
            target: "ui".into(),
            place: DropPlace::Into,
        }]
    );
    assert_eq!(children_of(&tree, cx, "ui"), ["button", "input", "main"]);
    assert_eq!(children_of(&tree, cx, "src"), ["ui", "locked"]);
}

#[gpui::test]
fn dropping_on_a_row_edge_puts_the_item_before_or_after(cx: &mut TestAppContext) {
    let (tree, cx, events) = expanded_tree(cx);
    // The top quarter of `main` (row 1, y 28..56).
    drag(cx, row(6.), point(px(120.), px(28. + 3.)));
    assert_eq!(
        moved(&events),
        [TreeEvent::Move {
            id: "cargo".into(),
            target: "main".into(),
            place: DropPlace::Before,
        }]
    );
    assert_eq!(
        children_of(&tree, cx, "src"),
        ["cargo", "main", "ui", "locked"]
    );
    tree.read_with(cx, |t, _| {
        assert_eq!(t.forest.roots.len(), 2, "no longer at the top level");
        assert_eq!(t.to_items().len(), 2);
    });
}

#[gpui::test]
fn a_folder_cannot_be_dropped_into_itself(cx: &mut TestAppContext) {
    let (tree, cx, events) = expanded_tree(cx);
    drag(cx, row(0.), row(3.));
    assert!(moved(&events).is_empty());
    assert_eq!(children_of(&tree, cx, "src"), ["main", "ui", "locked"]);
}

#[gpui::test]
fn disabled_items_are_not_dragged(cx: &mut TestAppContext) {
    let (_tree, cx, events) = expanded_tree(cx);
    drag(cx, row(5.), row(6.));
    assert!(moved(&events).is_empty());
}

#[gpui::test]
fn the_rules_narrow_what_drags_and_where_it_lands(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| {
        t.draggable(true)
            .default_expanded(["src", "ui"])
            .can_drag(|id| id != "cargo")
            .can_drop(|_, target, _| target != "ui")
    });
    // Rows: src, main, ui, button, input, locked, cargo, target.
    drag(cx, row(6.), row(0.));
    drag(cx, row(1.), row(2.));
    assert!(moved(&events).is_empty(), "neither may move there");
    assert_eq!(children_of(&tree, cx, "src"), ["main", "ui", "locked"]);
    drag(cx, row(1.), row(0.));
    assert_eq!(moved(&events).len(), 1, "elsewhere it moves");
}

#[gpui::test]
fn a_tree_is_not_draggable_unless_asked(cx: &mut TestAppContext) {
    let (_tree, cx, events) = open(cx, |t| t.default_expanded(["src", "ui"]));
    drag(cx, row(1.), row(2.));
    assert!(moved(&events).is_empty());
}

#[gpui::test]
fn move_item_works_from_code_and_keeps_the_selection(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t.default_expanded(["src"]));
    tree.update(cx, |t, cx| {
        t.select("main", cx);
        assert!(t.move_item("main", "cargo", DropPlace::After, cx));
        assert!(
            !t.move_item("main", "cargo", DropPlace::After, cx),
            "already there"
        );
        assert!(
            !t.move_item("src", "ui", DropPlace::Into, cx),
            "into its own subtree"
        );
        assert!(t.selected_ids().iter().any(|id| id.as_ref() == "main"));
    });
    assert_eq!(moved(&events).len(), 1);
}

fn renamed(events: &Rc<RefCell<Vec<TreeEvent>>>) -> Vec<TreeEvent> {
    events
        .borrow()
        .iter()
        .filter(|e| matches!(e, TreeEvent::Rename { .. }))
        .cloned()
        .collect()
}

fn label_of(tree: &Entity<Tree>, cx: &mut VisualTestContext, id: &str) -> String {
    tree.read_with(cx, |t, _| {
        let ix = t.forest.find(id).expect("an item");
        t.forest.nodes[ix].item.label.to_string()
    })
}

#[gpui::test]
fn f2_renames_the_current_item_in_place(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t);
    cx.simulate_keystrokes("down f2");
    tree.read_with(cx, |t, _| assert!(t.renaming.is_some()));
    cx.simulate_input("source");
    cx.simulate_keystrokes("enter");
    assert_eq!(label_of(&tree, cx, "src"), "source");
    assert_eq!(
        renamed(&events),
        [TreeEvent::Rename {
            id: "src".into(),
            label: "source".into(),
        }]
    );
    tree.read_with(cx, |t, _| assert!(t.renaming.is_none()));
}

#[gpui::test]
fn the_tree_keys_do_not_act_while_typing_a_name(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t);
    cx.simulate_keystrokes("down f2");
    // Up, Down and letters belong to the text box now.
    cx.simulate_keystrokes("down down x");
    tree.read_with(cx, |t, _| {
        assert_eq!(t.cursor.as_deref(), Some("src"), "the cursor stayed");
        assert!(t.renaming.is_some());
    });
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| matches!(e, TreeEvent::Select(id) if id == "cargo"))
    );
}

#[gpui::test]
fn escape_and_empty_or_unchanged_names_cancel(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t);
    cx.simulate_keystrokes("down f2");
    cx.simulate_input("changed");
    cx.simulate_keystrokes("escape");
    assert_eq!(label_of(&tree, cx, "src"), "src");
    tree.read_with(cx, |t, _| assert!(t.renaming.is_none()));

    cx.simulate_keystrokes("f2 backspace enter");
    assert_eq!(
        label_of(&tree, cx, "src"),
        "src",
        "an empty name is refused"
    );

    cx.simulate_keystrokes("f2 enter");
    assert_eq!(label_of(&tree, cx, "src"), "src");
    assert!(renamed(&events).is_empty(), "nothing changed, nothing sent");
}

#[gpui::test]
fn leaving_the_box_keeps_the_name(cx: &mut TestAppContext) {
    let (tree, cx, events) = open(cx, |t| t);
    cx.update(|window, _| window.activate_window());
    cx.simulate_keystrokes("down f2");
    cx.simulate_input("elsewhere");
    cx.update(|window, cx| window.focus(&tree.focus_handle(cx), cx));
    cx.run_until_parked();
    assert_eq!(label_of(&tree, cx, "src"), "elsewhere");
    assert_eq!(renamed(&events).len(), 1);
}

#[gpui::test]
fn a_disabled_or_unknown_item_cannot_be_renamed(cx: &mut TestAppContext) {
    let (tree, cx, _) = open(cx, |t| t.default_expanded(["src"]));
    cx.update(|window, cx| {
        tree.update(cx, |t, cx| {
            assert!(!t.start_rename("locked", window, cx));
            assert!(!t.start_rename("nope", window, cx));
            assert!(t.renaming.is_none());
            assert!(t.start_rename("main", window, cx));
        });
    });
}

mod sticky {
    use super::super::model::{Row, sticky};

    /// Rows from depths: `[0, 1, 2, 2, 1, 0]` is a, a/b, a/b/c, a/b/d, a/e, f.
    fn rows(depths: &[usize]) -> Vec<Row> {
        depths
            .iter()
            .enumerate()
            .map(|(node, &depth)| Row {
                node,
                depth,
                expanded: true,
                matched: true,
            })
            .collect()
    }

    #[test]
    fn nothing_is_pinned_at_the_top() {
        assert!(sticky(&rows(&[0, 1, 2, 2, 1, 0]), 0).is_empty());
        assert!(sticky(&[], 0).is_empty());
    }

    #[test]
    fn the_ancestors_of_the_top_row_are_pinned_outermost_first() {
        // a, a/b, a/b/c, a/b/d, a/e, f, f/g
        let rows = rows(&[0, 1, 2, 2, 1, 0, 1]);
        assert_eq!(sticky(&rows, 2), [0, 1]);
        assert_eq!(sticky(&rows, 3), [0, 1], "a sibling has the same ancestors");
        assert_eq!(sticky(&rows, 4), [0]);
        assert_eq!(sticky(&rows, 6), [5]);
    }

    #[test]
    fn a_root_row_has_no_ancestors() {
        assert!(sticky(&rows(&[0, 0, 0]), 1).is_empty());
        assert!(sticky(&rows(&[0, 1, 0]), 2).is_empty(), "left the subtree");
    }

    #[test]
    fn a_top_past_the_end_is_clamped() {
        assert_eq!(sticky(&rows(&[0, 1, 1]), 50), [0]);
    }
}

fn long(sticky: bool) -> impl FnOnce(&mut Context<Tree>) -> Tree {
    move |cx| {
        let kids = (0..100).map(|i| TreeItem::new(format!("k{i}"), format!("child {i}")));
        Tree::new(cx)
            .items(vec![
                TreeItem::new("big", "big").children(kids),
                TreeItem::new("after", "after"),
            ])
            .default_expanded(["big"])
            .sticky_scroll(sticky)
    }
}

fn scrolled(cx: &mut VisualTestContext, rows: i32) {
    cx.simulate_event(gpui::ScrollEvent {
        position: point(px(100.), px(100.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-(rows as f32) * 28.))),
        modifiers: Modifiers::default(),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    });
    // Each frame can change what the next one needs (scroll, then pin).
    for frame in 0..4 {
        cx.run_until_parked();
        let x = px(5. + frame as f32);
        cx.simulate_mouse_move(point(x, px(5.)), None, Modifiers::default());
    }
}

#[gpui::test]
fn the_parent_stays_pinned_while_its_children_scroll_by(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, cx| long(true)(cx));
    cx.run_until_parked();
    cx.simulate_mouse_move(point(px(5.), px(5.)), None, Modifiers::default());
    assert!(
        cx.debug_bounds("tree-sticky").is_none(),
        "nothing above the top"
    );
    scrolled(cx, 50);
    let pinned = cx.debug_bounds("tree-sticky").expect("big is pinned");
    assert!(pinned.size.height >= px(20.), "one row tall: {pinned:?}");
    assert!(pinned.size.height < px(40.));
    scrolled(cx, -50);
    assert!(
        cx.debug_bounds("tree-sticky").is_none(),
        "unpinned back at the top"
    );
}

#[gpui::test]
fn scrolling_on_at_the_bottom_keeps_the_pinned_rows(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (tree, cx) = cx.add_window_view(|_, cx| long(true)(cx));
    cx.run_until_parked();
    scrolled(cx, 500);
    let top = tree.read_with(cx, |t, _| t.sticky_top);
    // One frame each, as a trackpad's momentum sends them.
    for _ in 0..3 {
        cx.simulate_event(gpui::ScrollEvent {
            position: point(px(100.), px(100.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-3000.))),
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(tree.read_with(cx, |t, _| t.sticky_top), top);
        assert!(cx.debug_bounds("tree-sticky").is_some());
    }
}

#[gpui::test]
fn clicking_a_pinned_row_selects_it(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (tree, cx) = cx.add_window_view(|_, cx| long(true)(cx));
    cx.run_until_parked();
    scrolled(cx, 50);
    let at = cx.debug_bounds("tree-sticky").expect("pinned").center();
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.simulate_click(at, Modifiers::default());
    tree.read_with(cx, |t, _| assert!(t.selected.contains("big")));
}

#[gpui::test]
fn sticky_scroll_can_be_turned_off(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, cx| long(false)(cx));
    cx.run_until_parked();
    scrolled(cx, 50);
    assert!(cx.debug_bounds("tree-sticky").is_none());
}

#[gpui::test]
fn an_item_without_menu_entries_opens_no_menu(cx: &mut TestAppContext) {
    let (tree, cx, _) = open(cx, |t| t.context_menu(|menu, _, _, _| menu));
    cx.simulate_mouse_down(row(1.), MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(row(1.), MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    tree.read_with(cx, |t, cx| assert!(!t.menu_state.read(cx).open));
}
