//! Two tabs side by side, driven as the user does.

use std::time::Duration;

use gpui::{Modifiers, SharedString, TestAppContext, VisualTestContext, point};
use kagi_core::{DbObject, SavedTab, SavedTabs};
use ui::{TabBarEvent, TabSide};

use super::{
    Entity, Workspace,
    tests::{active, kept_tabs, open, open_seeded, open_with, tab_labels},
};

const SPLIT: &str = "secondary-\\";
const OTHER_PANE: &str = "secondary-alt-\\";

fn panes(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<[String; 3]> {
    workspace.read_with(cx, |w, _| {
        let label = |id: &str| w.tabs.get(id).expect("an open tab").label().to_string();
        let split = w.split.as_ref()?;
        let front = w.tabs.active_item().expect("a tab in front").label();
        Some([label(split.left()), label(split.right()), front.to_string()])
    })
}

fn expect(left: &str, right: &str, front: &str) -> [String; 3] {
    [left.into(), right.into(), front.into()]
}

fn new_query(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update_in(cx, Workspace::new_query_tab);
    cx.run_until_parked();
}

fn tab_event(workspace: &Entity<Workspace>, event: &TabBarEvent, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |w, window, cx| w.on_tab_event(event, window, cx));
    cx.run_until_parked();
}

fn id_of(workspace: &Entity<Workspace>, label: &str, cx: &mut VisualTestContext) -> SharedString {
    workspace.read_with(cx, |w, _| {
        w.tabs
            .items()
            .iter()
            .find(|item| item.label() == label)
            .expect("a tab of that label")
            .id()
            .clone()
    })
}

#[gpui::test]
fn the_keys_put_the_next_tab_beside_and_close_the_split(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    new_query(&workspace, cx);
    new_query(&workspace, cx);
    let two = id_of(&workspace, "Query 2", cx);
    tab_event(&workspace, &TabBarEvent::Activate(two), cx);

    cx.simulate_keystrokes(SPLIT);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 2", "Query 3", "Query 2"))
    );
    cx.simulate_keystrokes(SPLIT);
    assert_eq!(panes(&workspace, cx), None);
    assert_eq!(tab_labels(&workspace, cx).len(), 3, "no tab closed");
}

#[gpui::test]
fn a_lone_query_tab_gets_a_new_one_beside_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    cx.simulate_keystrokes(SPLIT);
    cx.run_until_parked();
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 2", "Query 2"))
    );
}

#[gpui::test]
fn a_press_or_the_keys_move_focus_to_the_other_pane(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    cx.simulate_keystrokes(SPLIT);
    cx.run_until_parked();

    cx.simulate_keystrokes(OTHER_PANE);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 2", "Query 1"))
    );

    let size = cx.update(|window, _| window.viewport_size());
    cx.simulate_click(
        point(size.width * 0.75, size.height * 0.5),
        Modifiers::none(),
    );
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 2", "Query 2"))
    );
    cx.simulate_click(
        point(size.width * 0.25, size.height * 0.5),
        Modifiers::none(),
    );
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 2", "Query 1"))
    );
}

#[gpui::test]
fn a_tab_brought_forward_goes_in_the_pane_with_focus(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    new_query(&workspace, cx);
    new_query(&workspace, cx);
    let one = id_of(&workspace, "Query 1", cx);
    let two = id_of(&workspace, "Query 2", cx);
    tab_event(&workspace, &TabBarEvent::Activate(one.clone()), cx);
    tab_event(&workspace, &TabBarEvent::Beside(two), cx);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 2", "Query 1"))
    );

    let three = id_of(&workspace, "Query 3", cx);
    tab_event(&workspace, &TabBarEvent::Activate(three.clone()), cx);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 3", "Query 2", "Query 3"))
    );

    tab_event(&workspace, &TabBarEvent::Beside(one), cx);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 3", "Query 1", "Query 3"))
    );
}

#[gpui::test]
fn show_beside_on_the_tab_in_front_splits_it_with_its_neighbour(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    new_query(&workspace, cx);
    let two = id_of(&workspace, "Query 2", cx);
    tab_event(&workspace, &TabBarEvent::Beside(two), cx);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 2", "Query 1", "Query 2"))
    );
}

#[gpui::test]
fn closing_a_panes_tab_of_two_leaves_the_other_alone(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    cx.simulate_keystrokes(SPLIT);
    cx.run_until_parked();
    let two = id_of(&workspace, "Query 2", cx);
    tab_event(&workspace, &TabBarEvent::Close(vec![two]), cx);
    assert_eq!(panes(&workspace, cx), None);
    assert_eq!(tab_labels(&workspace, cx), ["Query 1"]);
}

#[gpui::test]
fn a_table_opened_in_a_pane_leaves_the_tab_beside_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let table = crate::views::workspace::schema::table_id("main", "users");
    workspace.update_in(cx, |w, window, cx| w.open_item(&table, window, cx));
    cx.run_until_parked();
    let query = id_of(&workspace, "Query 1", cx);
    tab_event(&workspace, &TabBarEvent::Beside(query.clone()), cx);
    assert!(workspace.read_with(cx, |w, _| w.split.is_some()));
    tab_event(&workspace, &TabBarEvent::Activate(query), cx);

    let orders = crate::views::workspace::schema::table_id("main", "orders");
    workspace.update_in(cx, |w, window, cx| w.open_item(&orders, window, cx));
    cx.run_until_parked();
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("users", "orders", "orders"))
    );
}

#[gpui::test]
fn a_split_is_kept_and_comes_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let query = |text: &str| SavedTab::Query {
        text: text.into(),
        file: None,
    };
    let saved = SavedTabs {
        tabs: vec![query("SELECT 1"), query("SELECT 2"), query("SELECT 3")],
        active: Some(2),
        split: Some([0, 2]),
    };
    cx.update(|cx| {
        let mut settings = kagi_core::Settings::default();
        settings.startup.open_last_session = true;
        crate::state::app_settings::init_in_memory(settings, cx);
    });
    let (workspace, cx) = open_with(&dir.path().join("a.db"), kept_tabs(saved), cx);
    cx.run_until_parked();
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 3", "Query 3"))
    );

    cx.simulate_keystrokes(OTHER_PANE);
    cx.simulate_keystrokes(SPLIT);
    cx.simulate_keystrokes(SPLIT);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let kept = workspace.read_with(cx, |w, _| w.kept_tabs.saved().clone());
    assert_eq!(kept.split, Some([0, 1]), "Query 1 and the tab after it");
}

#[gpui::test]
fn a_split_of_a_tab_that_isnt_kept_is_left_out(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.update_in(cx, Workspace::open_history);
    cx.run_until_parked();
    cx.simulate_keystrokes(SPLIT);
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.split.is_some()));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let kept = workspace.read_with(cx, |w, _| w.kept_tabs.saved().clone());
    assert_eq!(kept.split, None);
}

#[gpui::test]
fn focus_arriving_in_the_other_pane_brings_its_tab_forward(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    cx.simulate_keystrokes(SPLIT);
    cx.run_until_parked();
    cx.simulate_keystrokes(OTHER_PANE);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 2", "Query 1"))
    );

    // As the Tab key would: focus moves with nothing telling the workspace.
    let two = id_of(&workspace, "Query 2", cx);
    let tab = workspace.read_with(cx, |w, _| w.tab_view(&two).cloned().expect("a tab"));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.update(|window, cx| tab.focus(window, cx));
    cx.run_until_parked();
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 2", "Query 2"))
    );
}

#[gpui::test]
fn a_definition_read_in_the_background_opens_in_the_pane_it_was_asked_from(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_seeded(
        &dir.path().join("a.db"),
        super::Kept::in_memory(),
        &["CREATE VIEW names AS SELECT name FROM users"],
        cx,
    );
    cx.simulate_keystrokes(SPLIT);
    cx.run_until_parked();
    cx.simulate_keystrokes(OTHER_PANE);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 2", "Query 1"))
    );

    let object = DbObject::View {
        namespace: "main".into(),
        name: "names".into(),
    };
    workspace.update_in(cx, |w, window, cx| w.open_object(object, window, cx));
    // Focus moves on before the read comes back.
    workspace.update_in(cx, Workspace::focus_other_pane);
    cx.run_until_parked();
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 3", "Query 2", "Query 3"))
    );
    assert!(active(&workspace, cx).read_with(cx, |tab, cx| tab.text(cx).contains("names")));
}

#[gpui::test]
fn a_tab_dropped_on_a_side_goes_there_with_the_front_tab_opposite(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    new_query(&workspace, cx);
    let one = id_of(&workspace, "Query 1", cx);
    let drop = |id: &SharedString, side| TabBarEvent::DropBeside {
        id: id.clone(),
        side,
    };

    tab_event(&workspace, &drop(&one, TabSide::Left), cx);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 2", "Query 1"))
    );

    tab_event(&workspace, &drop(&one, TabSide::Right), cx);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 2", "Query 1", "Query 1"))
    );

    new_query(&workspace, cx);
    let two = id_of(&workspace, "Query 2", cx);
    tab_event(&workspace, &TabBarEvent::Activate(two.clone()), cx);
    let three = id_of(&workspace, "Query 3", cx);
    tab_event(&workspace, &drop(&three, TabSide::Right), cx);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 2", "Query 3", "Query 3"))
    );
}

#[gpui::test]
fn the_tab_in_front_dropped_on_a_side_gets_its_neighbour_beside_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    new_query(&workspace, cx);
    let two = id_of(&workspace, "Query 2", cx);
    let event = TabBarEvent::DropBeside {
        id: two,
        side: TabSide::Right,
    };
    tab_event(&workspace, &event, cx);
    assert_eq!(
        panes(&workspace, cx),
        Some(expect("Query 1", "Query 2", "Query 2"))
    );
}
