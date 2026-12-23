//! Two connections side by side, driven by keys, presses and the palette.

use gpui::{Modifiers, TestAppContext, VisualTestContext, point};
use kagi_core::ConnectionId;

use super::{
    Entity, Shell,
    nav::WorkspaceKey,
    tests::{connect, connections, open},
};

const SIDES: &str = "secondary-alt-b";
const OTHER: &str = "secondary-alt-\\";

/// The sides' connections, left then right, and the front one.
fn sides(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<[String; 3]> {
    shell.read_with(cx, |shell, _| {
        let sides = shell.sides.as_ref()?;
        let front = shell.front.as_ref().expect("a connection in front");
        Some([
            sides.left().to_owned(),
            sides.right().to_owned(),
            front.profile.0.clone(),
        ])
    })
}

fn expect(left: &str, right: &str, front: &str) -> [String; 3] {
    [left.into(), right.into(), front.into()]
}

#[gpui::test]
fn the_keys_show_the_next_connection_beside_and_close_the_sides(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);

    cx.simulate_keystrokes(SIDES);
    assert_eq!(sides(&shell, cx), Some(expect("b", "a", "b")));
    cx.simulate_keystrokes(SIDES);
    assert_eq!(sides(&shell, cx), None);
    assert_eq!(connections(&shell, cx).0.len(), 2, "both stay open");
}

#[gpui::test]
fn one_connection_has_nothing_to_show_beside_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a"], cx);
    connect(&shell, &path, "a", cx);
    cx.simulate_keystrokes(SIDES);
    assert_eq!(sides(&shell, cx), None);
}

#[gpui::test]
fn a_press_or_the_keys_bring_the_other_side_forward(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    cx.simulate_keystrokes(SIDES);

    cx.simulate_keystrokes(OTHER);
    assert_eq!(sides(&shell, cx), Some(expect("b", "a", "a")));

    let size = cx.update(|window, _| window.viewport_size());
    let left = point(size.width * 0.4, size.height * 0.5);
    cx.simulate_click(left, Modifiers::none());
    assert_eq!(sides(&shell, cx), Some(expect("b", "a", "b")));
}

#[gpui::test]
fn a_connection_brought_forward_takes_the_side_with_focus(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b", "c"], cx);
    for id in ["a", "b", "c"] {
        connect(&shell, &path, id, cx);
    }
    cx.simulate_keystrokes(SIDES);
    assert_eq!(sides(&shell, cx), Some(expect("c", "a", "c")));

    let b = ConnectionId("b".into());
    shell.update_in(cx, |shell, window, cx| {
        shell.activate_profile(&b, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(sides(&shell, cx), Some(expect("b", "a", "b")));
}

#[gpui::test]
fn the_palette_puts_a_connection_in_the_other_side(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b", "c"], cx);
    for id in ["a", "b", "c"] {
        connect(&shell, &path, id, cx);
    }
    let run = |id: &str, cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| shell.run_command(id, window, cx));
        cx.run_until_parked();
    };
    run("beside:a", cx);
    assert_eq!(sides(&shell, cx), Some(expect("c", "a", "c")));
    run("beside:b", cx);
    assert_eq!(sides(&shell, cx), Some(expect("c", "b", "c")));
    run("close-sides", cx);
    assert_eq!(sides(&shell, cx), None);
}

#[gpui::test]
fn disconnecting_a_side_ends_the_sides(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    cx.simulate_keystrokes(SIDES);

    let a = ConnectionId("a".into());
    shell.update_in(cx, |shell, window, cx| shell.disconnect(&a, window, cx));
    cx.run_until_parked();
    assert_eq!(sides(&shell, cx), None);
    assert_eq!(connections(&shell, cx).1, "b");
}

#[gpui::test]
fn closing_the_front_side_hands_over_to_the_other_and_ends_the_sides(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b", "c"], cx);
    for id in ["a", "b", "c"] {
        connect(&shell, &path, id, cx);
    }
    cx.simulate_keystrokes(SIDES);
    assert_eq!(sides(&shell, cx), Some(expect("c", "a", "c")));

    let c = ConnectionId("c".into());
    shell.update_in(cx, |shell, window, cx| shell.disconnect(&c, window, cx));
    cx.run_until_parked();
    assert_eq!(sides(&shell, cx), None);
    assert_eq!(connections(&shell, cx).1, "a");
}

#[gpui::test]
fn each_side_names_its_connection(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    assert!(cx.debug_bounds("side-name-tabs-left").is_none());
    cx.simulate_keystrokes(SIDES);
    assert!(cx.debug_bounds("side-name-tabs-left").is_some());
    assert!(cx.debug_bounds("side-name-tabs-right").is_some());
}

#[gpui::test]
fn focus_arriving_in_the_other_side_brings_it_forward(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    cx.simulate_keystrokes(SIDES);
    assert_eq!(sides(&shell, cx), Some(expect("b", "a", "b")));

    let key = WorkspaceKey::primary(ConnectionId("a".into()));
    let beside = shell.read_with(cx, |shell, _| shell.workspace(&key).cloned().expect("open"));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    beside.update_in(cx, |workspace, window, cx| workspace.focus(window, cx));
    cx.run_until_parked();
    assert_eq!(sides(&shell, cx), Some(expect("b", "a", "a")));
}

#[gpui::test]
fn the_other_pane_comes_before_the_other_side(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    cx.simulate_keystrokes(SIDES);
    let front = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, cx| {
            let workspace = shell.active_workspace().expect("a session in front");
            let active = workspace.read(cx).tab_list().active_item();
            active.expect("a tab").label().to_string()
        })
    };
    cx.simulate_keystrokes("secondary-\\");
    cx.run_until_parked();
    assert_eq!(front(cx), "Query 2");

    cx.simulate_keystrokes(OTHER);
    cx.run_until_parked();
    assert_eq!(front(cx), "Query 1", "the pane moved");
    assert_eq!(
        sides(&shell, cx),
        Some(expect("b", "a", "b")),
        "the side didn't"
    );
}

#[gpui::test]
fn showing_a_connection_beside_brings_the_sessions_back_from_a_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.show_home(window, cx);
        shell.toggle_sides(window, cx);
        assert!(shell.has_sides() && shell.shows_session());
        shell.show_home(window, cx);
        shell.toggle_sides(window, cx);
        assert!(
            shell.has_sides() && shell.shows_session(),
            "not closed unseen"
        );
    });
}
