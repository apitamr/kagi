use std::{path::Path, time::Duration};

use gpui::{Focusable as _, TestAppContext, VisualTestContext};
use kagi_core::{ConnectionId, Driver, Engine, QueryRequest, Session};
use kagi_drivers::driver_for;

use super::*;
use crate::views::workspace::tabs::{tab::RunState, table_tab::TableTab};

/// A workspace on a SQLite file with two tables and a few rows.
pub(super) fn open<'a>(
    path: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    open_with(path, Kept::in_memory(), cx)
}

/// [`open`] with what the connection kept from the last run.
pub(super) fn open_with<'a>(
    path: &Path,
    kept: Kept,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    open_seeded(path, kept, &[], cx)
}

/// [`open_with`], running `extra` statements after the usual ones.
pub(super) fn open_seeded<'a>(
    path: &Path,
    kept: Kept,
    extra: &[&str],
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    open_wrapped(path, kept, extra, |session| session, cx)
}

/// [`open_seeded`], the session behind `wrap` once seeded.
pub(super) fn open_wrapped<'a>(
    path: &Path,
    kept: Kept,
    extra: &[&str],
    wrap: impl FnOnce(Box<dyn Session>) -> Box<dyn Session>,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    std::fs::write(path, b"").unwrap();
    let profile = ConnectionProfile {
        group: None,
        id: ConnectionId("w".into()),
        name: "shop".into(),
        engine: Engine::Sqlite,
        host: path.to_string_lossy().into_owned(),
        port: None,
        database: None,
        username: None,
        password: None,
        color: None,
        srv: false,
        ssh: None,
        tls: kagi_core::TlsOptions::default(),
        safe_mode: kagi_core::SafeMode::Off,
        commit: kagi_core::CommitMode::Auto,
        via: None,
        database_type: None,
        object_store: None,
        mqtt: None,
        nats: None,
        kafka: None,
    };
    let driver: Box<dyn Driver> = driver_for(Engine::Sqlite).unwrap();
    let mut session = driver.connect(&profile, None).unwrap();
    for sql in [
        "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, note TEXT)",
        "INSERT INTO users (name, note) VALUES ('ana', NULL), ('bo', 'hi')",
        "CREATE TABLE orders (id INTEGER PRIMARY KEY)",
    ]
    .into_iter()
    .chain(extra.iter().copied())
    {
        session
            .execute(&QueryRequest {
                text: sql.into(),
                row_limit: None,
            })
            .unwrap();
    }
    let mut session = wrap(session);
    let catalog = session.catalog().unwrap();
    let live = LiveSession::new(session);
    cx.update(|cx| {
        ui::init(cx);
        init(cx);
        /*
         * The defaults, unless the test set its own first; saving edits
         * doesn't ask, so the tests that edit save at once.
         */
        if !cx.has_global::<crate::state::app_settings::AppSettings>() {
            let mut settings = kagi_core::Settings::default();
            settings.confirm.save_edits = false;
            crate::state::app_settings::init_in_memory(settings, cx);
        }
    });
    // In a ui Root, as in the app, so toasts have somewhere to go.
    let mut workspace = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Workspace::new(profile, live, &catalog, kept, window, cx));
        workspace = Some(view.clone());
        ui::Root::new(view, window, cx)
    });
    (workspace.expect("the window opened"), cx)
}

/// The query tab in front.
pub(super) fn active(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<QueryTab> {
    match workspace.read_with(cx, |w, _| w.active_tab().cloned()) {
        Some(TabView::Query(tab)) => tab,
        _ => panic!("a query tab is in front"),
    }
}

fn active_table(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<TableTab> {
    match workspace.read_with(cx, |w, _| w.active_tab().cloned()) {
        Some(TabView::Table(tab)) => tab,
        _ => panic!("a table tab is in front"),
    }
}

fn state(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> RunState {
    workspace.read_with(cx, |w, cx| w.active_tab().expect("a tab is open").state(cx))
}

pub(super) fn tab_labels(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |w, _| {
        w.tabs
            .items()
            .iter()
            .map(|i| i.label().to_string())
            .collect()
    })
}

fn run(workspace: &Entity<Workspace>, sql: &str, cx: &mut VisualTestContext) {
    let tab = active(workspace, cx);
    tab.update_in(cx, |tab, window, cx| tab.run(sql.into(), window, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_stopped_query_ends_cancelled_and_the_tab_runs_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    let endless = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) \
                   SELECT count(*) FROM n";
    tab.update_in(cx, |tab, window, cx| tab.run(endless.into(), window, cx));
    assert_eq!(state(&workspace, cx), RunState::Running);

    /*
     * The test executor runs the query on this thread, so the cancel comes
     * from another one, as a click would during the query.
     */
    let id = tab.read_with(cx, |tab, _| tab.run_id()).expect("a run");
    let session = workspace.read_with(cx, |w, _| w.session.clone());
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        session.cancel_blocking(id).unwrap();
    });
    cx.run_until_parked();
    stopper.join().unwrap();
    assert_eq!(state(&workspace, cx), RunState::Done("Cancelled".into()));
    run(&workspace, "SELECT 1", cx);
    assert!(
        matches!(state(&workspace, cx), RunState::Done(summary) if summary != "Cancelled"),
        "the session runs again"
    );
}

#[gpui::test]
fn explain_shows_the_plan_until_a_query_shows_rows(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    // Writes to every row on purpose.
    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.unbounded_writes = false, cx).unwrap();
    });
    let tab = active(&workspace, cx);
    let explain = |cx: &mut VisualTestContext| {
        tab.update_in(cx, QueryTab::explain);
        cx.run_until_parked();
    };
    tab.update(cx, |tab, cx| {
        tab.set_sql("SELECT name FROM users WHERE id = 1", cx);
    });
    explain(cx);
    assert!(
        matches!(state(&workspace, cx), RunState::Done(summary) if summary.starts_with("Plan")),
        "{:?}",
        state(&workspace, cx)
    );
    let labels = tab.read_with(cx, QueryTab::plan_labels).expect("a plan");
    assert!(labels[0].starts_with("SEARCH users"), "{labels:?}");

    let offers_explain = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |w, cx| {
            w.palette_commands(cx)
                .iter()
                .any(|c| c.id().as_ref() == "do:explain")
        })
    };
    assert!(offers_explain(cx));
    run(&workspace, "SELECT name FROM users WHERE id = 1", cx);
    assert_eq!(tab.read_with(cx, QueryTab::plan_labels), None);
    workspace.update_in(cx, |w, window, cx| {
        w.run_palette_command("do:explain", window, cx);
    });
    cx.run_until_parked();
    assert!(tab.read_with(cx, QueryTab::plan_labels).is_some());

    run(&workspace, "UPDATE users SET note = note", cx);
    assert_eq!(tab.read_with(cx, QueryTab::plan_labels), None);

    tab.update(cx, |tab, cx| tab.set_sql("SELECT nope FROM missing", cx));
    explain(cx);
    assert!(matches!(state(&workspace, cx), RunState::Failed(_)));

    tab.update(cx, |tab, cx| {
        tab.set_sql("SELECT 1; DELETE FROM users", cx);
    });
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    cx.simulate_keystrokes("secondary-a");
    explain(cx);
    assert_eq!(tab.read_with(cx, QueryTab::plan_labels), None);
    run(&workspace, "SELECT * FROM users", cx);
    assert!(
        matches!(state(&workspace, cx), RunState::Done(summary) if summary.starts_with("2 rows")),
        "{:?}",
        state(&workspace, cx)
    );

    workspace.update_in(cx, Workspace::open_history);
    assert!(!offers_explain(cx), "only for a query tab in front");
}

#[gpui::test]
fn a_script_runs_each_statement_in_turn_and_stops_at_a_failure(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    tab.update(cx, |tab, cx| {
        tab.set_sql(
            "SELECT name FROM users;\n\
             UPDATE users SET note = 'x' WHERE id = 1;\n\
             SELECT nope FROM missing;\n\
             SELECT 1",
            cx,
        );
    });
    let run_script = |cx: &mut VisualTestContext| {
        tab.update_in(cx, QueryTab::run_script);
        cx.run_until_parked();
    };
    run_script(cx);
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.script_labels()),
        Some(vec![
            "1 \u{b7} 2 rows".to_owned(),
            "2 \u{b7} 1 row affected".to_owned(),
            "3 \u{b7} failed".to_owned(),
            "4 \u{b7} skipped".to_owned(),
        ])
    );
    assert!(
        matches!(state(&workspace, cx), RunState::Done(s) if s.starts_with("2 of 4 ran \u{b7} 1 failed")),
        "{:?}",
        state(&workspace, cx)
    );

    cx.update(|_, cx| {
        crate::state::app_settings::update(
            |s| s.query.script_errors = kagi_core::ScriptErrors::Continue,
            cx,
        )
        .unwrap();
    });
    run_script(cx);
    let labels = tab
        .read_with(cx, |tab, _| tab.script_labels())
        .expect("a script");
    assert_eq!(labels[3], "4 \u{b7} 1 row");
    assert!(matches!(state(&workspace, cx), RunState::Done(s) if s.starts_with("3 of 4 ran")));

    run(&workspace, "SELECT 1", cx);
    assert_eq!(tab.read_with(cx, |tab, _| tab.script_labels()), None);
}

#[gpui::test]
fn stopping_a_script_skips_the_rest(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    // Writes to every row on purpose.
    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.unbounded_writes = false, cx).unwrap();
    });
    let tab = active(&workspace, cx);
    tab.update(cx, |tab, cx| {
        tab.set_sql(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) \
             SELECT count(*) FROM n;\nDELETE FROM users",
            cx,
        );
    });
    tab.update_in(cx, QueryTab::run_script);
    let id = tab.read_with(cx, |tab, _| tab.run_id()).expect("a run");
    let session = workspace.read_with(cx, |w, _| w.session.clone());
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        session.cancel_blocking(id).unwrap();
    });
    cx.run_until_parked();
    stopper.join().unwrap();
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.script_labels()),
        Some(vec![
            "1 \u{b7} stopped".to_owned(),
            "2 \u{b7} skipped".to_owned()
        ])
    );
    run(&workspace, "SELECT * FROM users", cx);
    assert!(
        matches!(state(&workspace, cx), RunState::Done(s) if s.starts_with("2 rows")),
        "the DELETE never ran"
    );
}

#[gpui::test]
fn the_sql_is_checked_once_typing_pauses(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    let counts = |cx: &mut VisualTestContext| tab.read_with(cx, QueryTab::diagnostic_counts);
    let check = |sql: &str, cx: &mut VisualTestContext| {
        tab.update(cx, |tab, cx| tab.set_sql(sql, cx));
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
    };
    check("SELECT name FROM users\nSELECT 1", cx);
    assert_eq!(counts(cx), (1, 0), "a missing ;");
    check("SELECT nope FROM users", cx);
    assert_eq!(counts(cx), (0, 1), "a column the schema lacks");
    check("SELECT name FROM users;\nSELECT 1", cx);
    assert_eq!(counts(cx), (0, 0));
    check("SELEC 1", cx);
    tab.update(cx, |_, cx| {
        crate::state::app_settings::update(|s| s.editor.check_sql = false, cx).unwrap();
    });
    cx.run_until_parked();
    assert_eq!(counts(cx), (0, 0), "turned off, nothing is shown");
}

#[gpui::test]
fn format_lays_out_the_sql_as_one_undo_step(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    let typed = "select name from users -- who\nwhere id = 1\n";
    tab.update(cx, |tab, cx| tab.set_sql(typed, cx));
    tab.update_in(cx, QueryTab::format);
    assert_eq!(
        tab.read_with(cx, QueryTab::editor_text),
        "select name\nfrom users -- who\nwhere id = 1\n",
        "the comment and the last line break are kept"
    );
    tab.update_in(cx, QueryTab::format);
    assert_eq!(
        tab.read_with(cx, QueryTab::editor_text),
        "select name\nfrom users -- who\nwhere id = 1\n",
        "formatting again changes nothing"
    );
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(tab.read_with(cx, QueryTab::editor_text), typed);
}

#[gpui::test]
fn format_keeps_the_text_around_a_selection(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    let before = "-- caf\u{e9} first\nSELECT 1;\n";
    tab.update(cx, |tab, cx| {
        tab.set_sql(
            &format!("{before}  select 'caf\u{e9}' as x from users where id = 1"),
            cx,
        );
    });
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    // To the end of the text: the editor's keys for it differ per platform.
    let end = if cfg!(target_os = "macos") {
        "cmd-down"
    } else {
        "ctrl-end"
    };
    cx.simulate_keystrokes(&format!("{end} shift-home"));
    tab.update_in(cx, QueryTab::format);
    assert_eq!(
        tab.read_with(cx, QueryTab::editor_text),
        format!("{before}  select 'caf\u{e9}' as x\nfrom users\nwhere id = 1"),
        "the text before the selection and its indent stay as they were"
    );
}

#[gpui::test]
fn parameters_are_asked_for_and_remembered(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let sql = "SELECT name FROM users WHERE id = :id OR name = :name";
    run(&workspace, sql, cx);
    assert_eq!(
        state(&workspace, cx),
        RunState::Idle,
        "waits for the values"
    );
    cx.simulate_keystrokes("2 enter");
    cx.run_until_parked();
    assert!(
        matches!(state(&workspace, cx), RunState::Done(s) if s.starts_with("1 row")),
        "{:?}",
        state(&workspace, cx)
    );
    run(&workspace, sql, cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(matches!(state(&workspace, cx), RunState::Done(s) if s.starts_with("1 row")));
    run(&workspace, sql, cx);
    cx.simulate_keystrokes("backspace 9 tab");
    cx.simulate_input("O'Brien");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(
        matches!(state(&workspace, cx), RunState::Done(s) if s.starts_with("0 rows")),
        "{:?}",
        state(&workspace, cx)
    );
    let items = workspace.read_with(cx, |w, cx| w.history.read(cx).items().to_vec());
    assert!(items.iter().all(|item| item.sql == sql), "{items:?}");
}

#[gpui::test]
fn a_saved_query_is_named_and_opens_from_the_palette(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    let sql = "SELECT name FROM users WHERE note IS NULL";
    tab.update(cx, |tab, cx| tab.set_sql(sql, cx));
    tab.update_in(cx, QueryTab::save_query);
    cx.simulate_input("No notes");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let saved = workspace.read_with(cx, |w, cx| {
        w.history
            .read(cx)
            .saved()
            .into_iter()
            .map(|item| (item.id, item.name.clone(), item.sql.clone()))
            .collect::<Vec<_>>()
    });
    let [(id, name, saved_sql)] = saved.as_slice() else {
        panic!("one saved query: {saved:?}");
    };
    assert_eq!(
        (name.as_deref(), saved_sql.as_str()),
        (Some("No notes"), sql)
    );

    let command = format!("query:{id}");
    let listed = workspace.read_with(cx, |w, cx| {
        w.palette_commands(cx)
            .iter()
            .any(|c| c.id().as_ref() == command)
    });
    assert!(listed);
    workspace.update_in(cx, |w, window, cx| {
        w.run_palette_command(&command, window, cx);
    });
    cx.run_until_parked();
    let opened = active(&workspace, cx);
    assert_ne!(opened, tab, "a new tab");
    assert_eq!(opened.read_with(cx, QueryTab::editor_text), sql);

    opened.update_in(cx, QueryTab::save_query);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let count = workspace.read_with(cx, |w, cx| w.history.read(cx).saved().len());
    assert_eq!(count, 1, "saved again under the same name");
}

#[gpui::test]
fn a_saved_snippet_inserts_from_the_palette_and_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    let sql = "SELECT * FROM orders WHERE total > $1";
    tab.update(cx, |tab, cx| tab.set_sql(sql, cx));
    tab.update_in(cx, QueryTab::save_snippet);
    cx.simulate_input("big");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    let commands = workspace.read_with(cx, |w, cx| {
        w.palette_commands(cx)
            .iter()
            .map(|c| c.id().to_string())
            .filter(|id| id.starts_with("snippet:"))
            .collect::<Vec<_>>()
    });
    assert_eq!(commands.first().map(String::as_str), Some("snippet:big"));
    assert!(
        commands.iter().any(|id| id == "snippet:sel"),
        "{commands:?}"
    );
    tab.update(cx, |tab, cx| tab.set_sql("", cx));
    workspace.update_in(cx, |w, window, cx| {
        w.run_palette_command("snippet:big", window, cx);
    });
    assert_eq!(tab.read_with(cx, QueryTab::editor_text), sql);

    workspace.update_in(cx, Workspace::new_query_tab);
    cx.run_until_parked();
    cx.simulate_input("big");
    cx.simulate_keystrokes("tab");
    let other = active(&workspace, cx);
    assert_eq!(other.read_with(cx, QueryTab::editor_text), sql);
}

#[gpui::test]
fn starts_with_one_query_tab_and_the_tables(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    assert_eq!(tab_labels(&workspace, cx), ["Query 1"]);
    workspace.read_with(cx, |w, cx| {
        let labels = table_labels(w, cx);
        assert_eq!(labels, ["orders", "users"]);
        assert_eq!(w.catalog.read(cx).table_count(), 2);
    });
}

#[gpui::test]
fn opening_a_table_gets_its_own_tab_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let id = users_item();
    workspace.update_in(cx, |w, window, cx| w.open_item(&id, window, cx));
    assert_eq!(state(&workspace, cx), RunState::Running);
    cx.run_until_parked();

    assert_eq!(tab_labels(&workspace, cx), ["Query 1", "users"]);
    let tab = active_table(&workspace, cx);
    assert!(
        tab.read_with(cx, |tab, _| tab.grid().is_some()),
        "rows shown"
    );
    let RunState::Done(summary) = state(&workspace, cx) else {
        panic!("expected a result");
    };
    assert!(summary.starts_with("2 rows \u{b7} "), "{summary}");

    workspace.update_in(cx, |w, window, cx| {
        w.tabs.activate("query-1");
        w.open_item(&id, window, cx);
    });
    assert_eq!(tab_labels(&workspace, cx), ["Query 1", "users"]);
    assert_eq!(active_table(&workspace, cx), tab);
}

#[gpui::test]
fn back_and_forward_walk_the_tabs_brought_forward(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let front = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |w, _| w.tabs.active().map(ToString::to_string))
    };
    cx.run_until_parked();
    open_users(&workspace, cx);
    cx.run_until_parked();
    let users = front(cx);
    // The shortcuts' own keys: off a Mac, Alt+Left and Alt+Right.
    let back = cx.update(|_, cx| crate::state::keymap::keys("go-back", cx).unwrap());
    let forward = cx.update(|_, cx| crate::state::keymap::keys("go-forward", cx).unwrap());
    assert_ne!(users.as_deref(), Some("query-1"));

    cx.simulate_keystrokes(&back);
    assert_eq!(front(cx).as_deref(), Some("query-1"));
    cx.simulate_keystrokes(&forward);
    assert_eq!(front(cx), users);

    workspace.update_in(cx, |w, window, cx| {
        w.on_tab_event(&TabBarEvent::Close(vec!["query-1".into()]), window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(&back);
    assert_eq!(front(cx), users);
}

#[gpui::test]
fn tabs_keep_their_own_results(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(&workspace, "SELEC broken", cx);
    assert!(matches!(state(&workspace, cx), RunState::Failed(_)));

    cx.simulate_keystrokes("secondary-t");
    assert_eq!(tab_labels(&workspace, cx), ["Query 1", "Query 2"]);
    assert_eq!(
        state(&workspace, cx),
        RunState::Idle,
        "a new tab starts clean"
    );

    workspace.update_in(cx, |w, window, cx| {
        w.on_tab_event(&TabBarEvent::Activate("query-1".into()), window, cx);
    });
    assert!(matches!(state(&workspace, cx), RunState::Failed(_)));
}

#[gpui::test]
fn closing_the_last_tab_leaves_none_and_cmd_t_starts_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.update_in(cx, |w, window, cx| {
        w.on_tab_event(&TabBarEvent::Close(vec!["query-1".into()]), window, cx);
    });
    assert_eq!(tab_labels(&workspace, cx).len(), 0);
    workspace.read_with(cx, |w, _| assert_eq!(w.documents.len(), 0));

    cx.simulate_keystrokes("secondary-t");
    assert_eq!(
        tab_labels(&workspace, cx),
        ["Query 1"],
        "its number is free again"
    );
}

#[test]
fn query_tabs_take_the_lowest_free_number() {
    use super::lowest_free;
    assert_eq!(lowest_free([].into_iter()), 1);
    assert_eq!(lowest_free([1, 2].into_iter()), 3);
    assert_eq!(lowest_free([1, 3].into_iter()), 2);
    assert_eq!(lowest_free([2, 3].into_iter()), 1);
}

#[gpui::test]
fn ddl_refreshes_the_shared_schema(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(&workspace, "CREATE TABLE audit (at TEXT)", cx);
    workspace.read_with(cx, |w, cx| {
        assert_eq!(w.catalog.read(cx).table_count(), 3);
        let labels = table_labels(w, cx);
        assert_eq!(labels, ["audit", "orders", "users"]);
    });
    let RunState::Done(summary) = state(&workspace, cx) else {
        panic!("expected the statement to finish");
    };
    assert!(summary.starts_with("0 rows affected"), "{summary}");
}

#[gpui::test]
fn blank_text_does_not_run(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(&workspace, "   \n", cx);
    assert_eq!(state(&workspace, cx), RunState::Idle);
}

#[gpui::test]
fn the_vim_setting_reaches_every_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    cx.simulate_keystrokes("secondary-t");
    cx.update(|_, cx| {
        crate::state::app_settings::update(|settings| settings.vim_mode = true, cx).unwrap();
    });
    cx.run_until_parked();
    let tabs: Vec<_> = workspace.read_with(cx, |w, _| {
        w.documents
            .iter()
            .filter_map(|d| match &d.tab {
                TabView::Query(tab) => Some(tab.clone()),
                TabView::Table(_)
                | TabView::History(_)
                | TabView::Diagram(_)
                | TabView::Activity(_)
                | TabView::Compare(_) => None,
            })
            .collect()
    });
    for tab in tabs {
        tab.read_with(cx, |tab, cx| assert!(tab.is_vim_mode(cx)));
    }
}

#[gpui::test]
fn after_join_come_the_joins_declared_keys_make(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_seeded(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &["CREATE TABLE notes (id INTEGER PRIMARY KEY, writer INTEGER REFERENCES users(id))"],
        cx,
    );
    let tab = active(&workspace, cx);
    let joins = |cx: &mut VisualTestContext| {
        let offer = tab.update(cx, |tab, cx| {
            tab.complete_at_end("SELECT * FROM users u JOIN ", cx)
        });
        offer
            .into_iter()
            .filter(|label| label.contains(" ON "))
            .collect::<Vec<_>>()
    };
    joins(cx);
    cx.run_until_parked();
    assert_eq!(joins(cx), ["notes n ON n.writer = u.id"]);
}

#[gpui::test]
fn a_mongodb_tab_completes_its_commands_from_the_schema(cx: &mut TestAppContext) {
    use kagi_core::QueryGrammar as Grammar;
    use kagi_core::{Catalog, ColumnDef, JoinGraph, Namespace, TableDef, TableKind};
    use query_tab::completions;

    cx.update(ui::init);
    let (editor, cx) = cx.add_window_view(ui::Editor::new);
    let catalog = Catalog {
        namespaces: vec![Namespace {
            name: "shop".into(),
            tables: vec![TableDef {
                name: "eventco_forms".into(),
                kind: TableKind::Collection,
                columns: vec![ColumnDef {
                    name: "title".into(),
                    data_type: "string".into(),
                    nullable: true,
                    primary_key: false,
                }],
                publish: None,
                caution: None,
            }],
            ..Namespace::default()
        }],
        ..Catalog::default()
    };
    let offered = |text: &str, cx: &mut VisualTestContext| {
        editor.update(cx, |editor, cx| {
            editor.set_text(text.to_owned(), cx);
            let end = editor.offset_to_position(text.len());
            completions(
                &catalog,
                &JoinGraph::default(),
                Grammar::MongoCommands,
                editor,
                end,
            )
            .items
            .into_iter()
            .map(|item| item.label.to_string())
            .collect::<Vec<_>>()
        })
    };
    assert!(offered(r#"{"dr"#, cx).contains(&"drop".to_owned()));
    assert_eq!(offered(r#"{"drop": "ev"#, cx), ["eventco_forms"]);
    assert!(offered(r#"{"find": "eventco_forms", "filter": {"#, cx).contains(&"title".to_owned()));
}

#[gpui::test]
fn line_and_search_tabs_complete_from_the_schema(cx: &mut TestAppContext) {
    use kagi_core::QueryGrammar as Grammar;
    use kagi_core::{Catalog, JoinGraph, LineGrammar, Namespace, TableDef, TableKind};
    use query_tab::completions;

    cx.update(ui::init);
    let (editor, cx) = cx.add_window_view(ui::Editor::new);
    let table = |name: &str| TableDef {
        name: name.into(),
        kind: TableKind::Collection,
        columns: Vec::new(),
        publish: None,
        caution: None,
    };
    let catalog = Catalog {
        namespaces: vec![Namespace {
            name: "Topics".into(),
            tables: vec![table("orders.v1")],
            ..Namespace::default()
        }],
        ..Catalog::default()
    };
    let offered = |grammar: Grammar, text: &str, cx: &mut VisualTestContext| {
        editor.update(cx, |editor, cx| {
            editor.set_text(text.to_owned(), cx);
            let end = editor.offset_to_position(text.len());
            completions(&catalog, &JoinGraph::default(), grammar, editor, end)
                .items
                .into_iter()
                .map(|item| item.label.to_string())
                .collect::<Vec<_>>()
        })
    };
    let kafka = Grammar::Lines(LineGrammar::Kafka);
    assert_eq!(offered(kafka, "TOPICS\nCONSUME ", cx), ["orders.v1"]);
    assert!(offered(Grammar::Lines(LineGrammar::Redis), "hge", cx).contains(&"HGETALL".to_owned()));
    let search = offered(Grammar::ElasticRequests, "GET /", cx);
    assert!(search.contains(&"orders.v1".to_owned()) && search.contains(&"_search".to_owned()));
    editor.update_in(cx, |editor, window, cx| {
        window.focus(&editor.focus_handle(cx), cx);
        let text = "CONSUME orders.v";
        editor.set_text(text.to_owned(), cx);
        editor.go_to(editor.offset_to_position(text.len()), cx);
        let end = editor.offset_to_position(text.len());
        completions(&catalog, &JoinGraph::default(), kafka, editor, end).show(editor, cx);
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.text().to_string()),
        "CONSUME orders.v1"
    );
}

#[gpui::test]
fn completions_come_from_the_schema(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    let labels = |text: &str, cx: &mut VisualTestContext| {
        tab.update(cx, |tab, cx| tab.complete_at_end(text, cx))
    };
    assert_eq!(
        labels("SELECT * FROM users u WHERE u.", cx),
        ["id", "name", "note"]
    );
    let offer = labels("SELECT * FROM users;\nSELECT * FROM orders WHERE ", cx);
    assert_eq!(
        &offer[..2],
        ["id", "count"],
        "orders' column, then functions"
    );
    assert!(offer.contains(&"group_concat".to_owned()), "SQLite's own");
    assert!(!offer.contains(&"name".to_owned()));
    assert_eq!(
        labels("SELECT * FROM ", cx),
        ["orders", "users"],
        "only tables where a table goes"
    );
}

#[gpui::test]
fn focus_follows_tab_switches_only_from_the_content(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    cx.simulate_keystrokes("secondary-t");
    let focused_tab = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let w = workspace.read(cx);
            w.documents
                .iter()
                .position(|doc| doc.tab.has_focus(window, cx))
        })
    };
    assert_eq!(focused_tab(cx), Some(1), "the new tab's editor has focus");

    workspace.update_in(cx, |w, window, cx| {
        w.on_tab_event(&TabBarEvent::Activate("query-1".into()), window, cx);
    });
    assert_eq!(focused_tab(cx), Some(0));

    cx.update(Window::blur);
    workspace.update_in(cx, |w, window, cx| {
        w.on_tab_event(&TabBarEvent::Activate("query-2".into()), window, cx);
    });
    assert_eq!(focused_tab(cx), None);
}

/// Opens `users` from the tree in its own tab and waits for its rows.
pub(super) fn open_users(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<TableTab> {
    let id = users_item();
    workspace.update_in(cx, |w, window, cx| w.open_item(&id, window, cx));
    cx.run_until_parked();
    active_table(workspace, cx)
}

fn edit_cell(
    tab: &Entity<TableTab>,
    row: usize,
    column: usize,
    value: &str,
    cx: &mut VisualTestContext,
) {
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.update(cx, |_, cx| {
        cx.emit(TableEvent::CellEdited {
            row,
            column,
            value: value.to_owned().into(),
        });
    });
    cx.run_until_parked();
}

#[gpui::test]
fn saving_edits_asks_first_unless_settings_say_not_to(cx: &mut TestAppContext) {
    use kagi_core::Value;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let asks = |on, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            crate::state::app_settings::update(|s| s.confirm.save_edits = on, cx).unwrap();
        });
    };
    asks(true, cx);
    let name = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        rows(workspace, "SELECT name FROM users WHERE id = 1", cx)
    };

    let tab = open_users(&workspace, cx);
    edit_cell(&tab, 0, 1, "anna", cx);
    tab.update_in(cx, TableTab::test_apply);
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "saving asks");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(name(&workspace, cx), [vec![Value::Text("ana".into())]]);

    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.update_in(cx, |grid, window, cx| {
        window.focus(&grid.focus_handle(cx), cx);
    });
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "Cmd+S asks");
    cx.simulate_prompt_answer("Apply");
    cx.run_until_parked();
    assert_eq!(name(&workspace, cx), [vec![Value::Text("anna".into())]]);

    workspace.update_in(cx, Workspace::new_query_tab);
    run(&workspace, "SELECT name, id FROM users WHERE id = 2", cx);
    let query = active(&workspace, cx);
    edit_query_cell(&query, 0, 0, "bea", cx);
    query.update_in(cx, QueryTab::test_apply);
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "a query's save asks");
    cx.simulate_prompt_answer("Apply");
    cx.run_until_parked();
    assert_eq!(query.read_with(cx, |tab, _| tab.pending()), 0);

    asks(false, cx);
    edit_query_cell(&query, 0, 0, "bo", cx);
    query.update_in(cx, QueryTab::test_apply);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(query.read_with(cx, |tab, _| tab.pending()), 0, "saved");
}

#[gpui::test]
fn the_save_shortcut_applies_a_table_tabs_changes(cx: &mut TestAppContext) {
    use kagi_core::Value;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.update_in(cx, |grid, window, cx| {
        window.focus(&grid.focus_handle(cx), cx);
    });

    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |tab, _| tab.notice()), None);

    edit_cell(&tab, 0, 1, "anna", cx);
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert_eq!(
        rows(&workspace, "SELECT name FROM users WHERE id = 1", cx),
        [vec![Value::Text("anna".into())]]
    );
    tab.read_with(cx, |tab, _| {
        assert_eq!(tab.pending(), 0);
        assert_eq!(tab.notice().as_deref(), Some("Saved 1 row"));
    });
}

#[gpui::test]
fn undo_and_redo_step_through_a_table_tabs_changes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.update_in(cx, |grid, window, cx| {
        window.focus(&grid.focus_handle(cx), cx);
    });
    let names = |cx: &mut VisualTestContext| {
        grid.read_with(cx, |t, _| {
            (0..t.row_count())
                .map(|r| t.row(r).unwrap()[1].to_string())
                .collect::<Vec<_>>()
        })
    };
    // Redo's keys differ off a Mac (Ctrl+Y).
    let redo = cx.update(|_, cx| crate::state::keymap::keys("redo-change", cx).unwrap());

    edit_cell(&tab, 0, 1, "anna", cx);
    edit_cells(&tab, &[(0, 2, "x"), (1, 2, "y")], cx);
    tab.update(cx, TableTab::test_add_row);
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 4);

    cx.simulate_keystrokes("secondary-z");
    assert_eq!(names(cx).len(), 2, "the added row is gone");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.pending()),
        1,
        "the paste, as one step"
    );
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(names(cx), ["ana", "bo"]);
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 0);

    cx.simulate_keystrokes(&redo);
    assert_eq!(names(cx), ["anna", "bo"]);

    tab.update(cx, TableTab::test_discard);
    assert_eq!(names(cx), ["ana", "bo"]);
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(names(cx), ["anna", "bo"]);
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 1);

    grid.update_in(cx, |grid, window, cx| grid.edit_cell(1, 1, window, cx));
    cx.simulate_input("q");
    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 1);
}

fn rows(
    workspace: &Entity<Workspace>,
    sql: &str,
    cx: &mut VisualTestContext,
) -> Vec<Vec<kagi_core::Value>> {
    let out = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = out.clone();
    workspace.update(cx, |w, cx| {
        let (_, task) = w.session.run(
            QueryRequest {
                text: sql.into(),
                row_limit: None,
            },
            cx,
        );
        cx.spawn(async move |_, _| *slot.borrow_mut() = Some(task.await))
            .detach();
    });
    cx.run_until_parked();
    let result = out.borrow_mut().take().expect("the query finished");
    result.expect("the query ran").0.rows
}

#[gpui::test]
fn a_table_tab_edits_adds_and_deletes_rows_in_one_save(cx: &mut TestAppContext) {
    use kagi_core::Value;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    assert!(tab.read_with(cx, |tab, _| tab.is_editable()));

    edit_cell(&tab, 0, 1, "anna", cx);
    tab.update(cx, |tab, cx| tab.test_delete_rows(&[1], cx));
    tab.update(cx, TableTab::test_add_row);
    edit_cell(&tab, 2, 1, "cy", cx);
    edit_cell(&tab, 1, 1, "nope", cx);
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 3);

    tab.update_in(cx, TableTab::test_apply);
    cx.run_until_parked();
    assert_eq!(
        rows(&workspace, "SELECT id, name FROM users ORDER BY id", cx),
        [
            vec![Value::Int(1), Value::Text("anna".into())],
            // Deletes run first, so SQLite reuses the freed id for the new row.
            vec![Value::Int(2), Value::Text("cy".into())],
        ]
    );
    tab.read_with(cx, |tab, _| {
        assert_eq!(tab.pending(), 0);
        assert_eq!(tab.notice().as_deref(), Some("Saved 3 rows"));
        assert!(tab.is_editable(), "the reloaded table can be edited again");
    });
}

#[gpui::test]
fn review_shows_the_pending_changes_and_applies_them(cx: &mut TestAppContext) {
    use kagi_core::Value;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    edit_cell(&tab, 0, 1, "anna", cx);
    tab.update(cx, |tab, cx| tab.test_delete_rows(&[1], cx));

    let review = cx.debug_bounds("review-changes").expect("a Review button");
    cx.simulate_click(review.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    let apply = cx.debug_bounds("review-apply").expect("the review's Apply");
    cx.simulate_click(apply.center(), gpui::Modifiers::none());
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("review-apply").is_none(),
        "the review closed"
    );
    assert_eq!(
        rows(&workspace, "SELECT id, name FROM users ORDER BY id", cx),
        [vec![Value::Int(1), Value::Text("anna".into())]]
    );
}

fn edit_query_cell(
    tab: &Entity<QueryTab>,
    row: usize,
    column: usize,
    value: &str,
    cx: &mut VisualTestContext,
) {
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("rows are shown"));
    grid.update(cx, |_, cx| {
        cx.emit(TableEvent::CellEdited {
            row,
            column,
            value: value.to_owned().into(),
        });
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_querys_editable_rows_are_edited_as_json(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(&workspace, "SELECT id, name FROM users", cx);
    let tab = active(&workspace, cx);
    tab.update_in(cx, |tab, window, cx| {
        tab.set_data_view(
            crate::views::workspace::panes::json_pane::DataView::Json,
            window,
            cx,
        );
    });
    cx.run_until_parked();
    let compact = |cx: &mut VisualTestContext| {
        tab.read_with(cx, |tab, cx| tab.json().text(cx))
            .expect("written")
            .split_whitespace()
            .collect::<String>()
    };
    assert_eq!(
        compact(cx),
        r#"[{"id":1,"name":"ana"},{"id":2,"name":"bo"}]"#
    );
    tab.update(cx, |tab, cx| {
        tab.json()
            .type_text(r#"[{"id":1,"name":"anna"},{"id":2,"name":"bo"}]"#, cx);
    });
    tab.read_with(cx, |tab, cx| assert!(tab.json().is_dirty(cx), "editable"));
    tab.update_in(cx, QueryTab::apply_json);
    cx.run_until_parked();
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.pending()),
        1,
        "one cell edit"
    );
    assert!(compact(cx).contains(r#""name":"anna""#), "the JSON follows");

    tab.update(cx, QueryTab::undo);
    cx.run_until_parked();
    assert!(compact(cx).contains(r#""name":"ana""#), "{}", compact(cx));

    run(&workspace, "SELECT count(*) AS n FROM users", cx);
    tab.update(cx, |tab, cx| tab.json().type_text("[]", cx));
    tab.read_with(cx, |tab, cx| assert!(!tab.json().is_dirty(cx), "read only"));
}

#[gpui::test]
fn a_querys_rows_of_one_table_are_edited_and_saved(cx: &mut TestAppContext) {
    use kagi_core::Value;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(&workspace, "SELECT name, id FROM users WHERE id = 2", cx);
    let tab = active(&workspace, cx);
    assert!(tab.read_with(cx, |tab, _| tab.is_editable()));

    edit_query_cell(&tab, 0, 0, "bea", cx);
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 1);
    assert!(
        workspace.read_with(cx, Workspace::has_pending_changes),
        "closing or quitting asks"
    );

    run(&workspace, "SELECT 1", cx);
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 1);

    tab.update_in(cx, QueryTab::test_apply);
    cx.run_until_parked();
    assert_eq!(
        rows(&workspace, "SELECT id, name FROM users ORDER BY id", cx),
        [
            vec![Value::Int(1), Value::Text("ana".into())],
            vec![Value::Int(2), Value::Text("bea".into())],
        ]
    );
    tab.read_with(cx, |tab, _| {
        assert_eq!(tab.pending(), 0);
        assert!(tab.is_editable(), "the query ran again, editable again");
    });
    assert_eq!(state(&workspace, cx), RunState::Done("Saved 1 row".into()));
}

#[gpui::test]
fn the_save_shortcut_applies_a_querys_rows_asking_where_the_connection_asks(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.read_with(cx, |w, cx| {
        w.session()
            .set_safe_mode(Engine::Sqlite, kagi_core::SafeMode::Ask, cx);
    });
    run(&workspace, "SELECT name, id FROM users WHERE id = 2", cx);
    let tab = active(&workspace, cx);
    edit_query_cell(&tab, 0, 0, "bea", cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("rows"));
    grid.update_in(cx, |grid, window, cx| {
        window.focus(&grid.focus_handle(cx), cx);
    });
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert!(
        cx.has_pending_prompt(),
        "the rows' change asks, not a file save"
    );
    cx.simulate_prompt_answer("Apply");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 0, "applied");
    assert_eq!(
        rows(&workspace, "SELECT name FROM users WHERE id = 2", cx),
        [vec![kagi_core::Value::Text("bea".into())]]
    );
}

#[gpui::test]
fn a_join_or_rows_without_the_key_stay_read_only(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = active(&workspace, cx);
    let reason = |cx: &mut VisualTestContext| {
        tab.read_with(cx, |tab, _| (tab.is_editable(), tab.read_only_reason()))
    };

    run(&workspace, "SELECT name FROM users", cx);
    let (editable, why) = reason(cx);
    assert!(!editable);
    assert!(why.is_some_and(|why| why.contains("primary key")));

    run(
        &workspace,
        "SELECT u.name, o.id FROM users u JOIN orders o ON o.id = u.id",
        cx,
    );
    let (editable, why) = reason(cx);
    assert!(!editable);
    assert!(why.is_some_and(|why| why.contains("one table")));
}

#[gpui::test]
fn clicking_an_empty_table_starts_its_first_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    // Writes to every row on purpose.
    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.unbounded_writes = false, cx).unwrap();
    });
    run(&workspace, "DELETE FROM users", cx);
    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.update(cx, |_, cx| cx.emit(TableEvent::BlankRowClick { column: 1 }));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 1);
    assert_eq!(
        grid.read_with(cx, |grid, _| grid.editing_cell()),
        Some((0, 1))
    );

    grid.update(cx, |_, cx| cx.emit(TableEvent::BlankRowClick { column: 2 }));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 1);
    assert_eq!(
        grid.read_with(cx, |grid, _| grid.editing_cell()),
        Some((0, 2))
    );
}

#[gpui::test]
fn a_tables_sql_is_dragged_taller_fitted_again_and_hidden(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    open_users(&workspace, cx);
    let height = |cx: &mut VisualTestContext| {
        cx.debug_bounds("table-sql")
            .map(|strip| f32::from(strip.size.height))
    };
    let lines = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| crate::state::app_settings::query(cx).table_sql_lines())
    };
    for shown in [false, true] {
        cx.update(|window, cx| {
            crate::state::app_settings::change(|s| s.query.table_sql = shown, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(height(cx).is_some(), shown);
    }
    let fitted = height(cx).expect("shown");

    let edge = cx.debug_bounds("table-sql-edge").unwrap().center();
    let left = gpui::MouseButton::Left;
    let none = gpui::Modifiers::none();
    cx.simulate_mouse_down(edge, left, none);
    for by in [20., 100.] {
        cx.simulate_mouse_move(edge + gpui::point(gpui::px(0.), gpui::px(by)), left, none);
    }
    cx.simulate_mouse_up(edge + gpui::point(gpui::px(0.), gpui::px(100.)), left, none);
    cx.run_until_parked();
    let taller = height(cx).unwrap();
    assert!((taller - fitted - 100.).abs() < 15., "{fitted} to {taller}");
    assert!(lines(cx).is_some(), "kept for the next table");

    // A height kept from a taller window leaves the rows room.
    cx.simulate_resize(gpui::size(gpui::px(1000.), gpui::px(200.)));
    let kept = height(cx).unwrap();
    assert!(kept <= 100., "half the tab at most: {kept}");
    cx.simulate_resize(gpui::size(gpui::px(1000.), gpui::px(700.)));

    let edge = cx.debug_bounds("table-sql-edge").unwrap().center();
    cx.simulate_event(gpui::MouseDownEvent {
        position: edge,
        button: left,
        modifiers: none,
        click_count: 2,
        first_mouse: false,
    });
    cx.run_until_parked();
    assert_eq!((height(cx), lines(cx)), (Some(fitted), None));
}

#[gpui::test]
fn a_tables_sql_runs_in_its_place_once_changed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    let editor = tab.read_with(cx, TableTab::sql_editor);
    let text = |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.text().to_owned());
    let page = text(cx);
    assert!(
        page.starts_with("SELECT * FROM \"main\".\"users\"\nORDER BY"),
        "{page}"
    );
    let titles = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |w, _| {
            let items = w.tabs.items().iter();
            items.map(|i| i.id().to_string()).collect::<Vec<_>>()
        })
    };
    let table = titles(cx);

    // As it stands: the page again, in the same tab.
    editor.update(cx, ui::Editor::request_run);
    cx.run_until_parked();
    assert_eq!(titles(cx), table);

    // A question answered no: nothing ran, so the table stays.
    editor.update(cx, |e, cx| e.set_text("DELETE FROM users", cx));
    editor.update(cx, ui::Editor::request_run);
    cx.run_until_parked();
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(titles(cx), [&table[..], &["query-2".to_owned()]].concat());
    workspace.update_in(cx, |w, window, cx| {
        w.apply_tab_event(&TabBarEvent::Close(vec!["query-2".into()]), window, cx);
        assert!(w.show_tab(&table[1], window, cx));
    });

    // The user's own text outlives a sort, and doesn't run over edits not saved.
    let own = "SELECT * FROM users WHERE id = 1";
    editor.update(cx, |e, cx| e.set_text(own, cx));
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.update(cx, |t, cx| t.sort_by(1, SortDirection::Descending, cx));
    cx.run_until_parked();
    assert_eq!(text(cx), own);
    edit_cell(&tab, 0, 1, "anna", cx);
    editor.update(cx, ui::Editor::request_run);
    cx.run_until_parked();
    assert_eq!(titles(cx), table, "the table stays with its edits");
    tab.read_with(cx, |tab, _| assert_eq!(tab.pending(), 1));
    tab.update(cx, TableTab::test_discard);

    // Its plan is read beside the table; the rows take its place.
    cx.dispatch_action(crate::views::workspace::tabs::query_tab::ExplainQuery);
    cx.run_until_parked();
    assert_eq!(titles(cx), [&table[..], &["query-2".to_owned()]].concat());
    workspace.update_in(cx, |w, window, cx| {
        assert!(w.show_tab(&table[1], window, cx));
    });
    editor.update(cx, ui::Editor::request_run);
    cx.run_until_parked();
    assert_eq!(titles(cx), ["query-1", "query-3", "query-2"]);
    let query = workspace.read_with(cx, |w, _| match w.active_tab() {
        Some(TabView::Query(tab)) => tab.clone(),
        _ => panic!("the query is in front"),
    });
    query.read_with(cx, |tab, cx| {
        assert_eq!(tab.editor_text(cx), own);
        assert!(
            matches!(tab.state(), RunState::Done(_)),
            "{:?}",
            tab.state()
        );
    });
}

#[gpui::test]
fn pending_changes_block_a_reload_and_discard_restores(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    edit_cell(&tab, 0, 1, "anna", cx);

    cx.dispatch_action(table_tab::Reload);
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| {
        assert!(
            tab.edit_error()
                .is_some_and(|e| e.contains("Apply or discard"))
        );
        assert_eq!(tab.pending(), 1, "the edit is still there");
    });
    assert!(
        workspace.read_with(cx, Workspace::has_pending_changes),
        "closing the connection would ask first"
    );

    tab.update(cx, TableTab::test_discard);
    let grid = tab.read_with(cx, |tab, _| tab.grid().unwrap());
    grid.read_with(cx, |grid, _| assert_eq!(grid.row_count(), 2));
    assert_eq!(tab.read_with(cx, |tab, _| tab.pending()), 0);
    assert!(!workspace.read_with(cx, Workspace::has_pending_changes));
}

#[gpui::test]
fn a_stale_row_saves_nothing_and_keeps_the_changes(cx: &mut TestAppContext) {
    use kagi_core::Value;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    edit_cell(&tab, 0, 1, "anna", cx);
    tab.update(cx, |tab, cx| tab.test_delete_rows(&[1], cx));
    rows(&workspace, "DELETE FROM users WHERE id = 2", cx);

    tab.update_in(cx, TableTab::test_apply);
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| {
        assert!(
            tab.edit_error()
                .is_some_and(|e| e.contains("Nothing was saved"))
        );
        assert_eq!(tab.pending(), 2);
    });
    assert_eq!(
        rows(&workspace, "SELECT name FROM users WHERE id = 1", cx),
        [vec![Value::Text("ana".into())]],
        "the edit before the stale row was rolled back"
    );
}

#[gpui::test]
fn a_table_tab_shows_its_structure(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    tab.update_in(cx, TableTab::test_show_structure);
    cx.run_until_parked();
    let pane = tab.read_with(cx, |tab, _| tab.structure());
    let rows = |grid: Entity<Table>, cx: &mut VisualTestContext| {
        grid.read_with(cx, |t, _| {
            (0..t.row_count())
                .filter_map(|ix| t.row(ix).map(<[_]>::to_vec))
                .collect::<Vec<_>>()
        })
    };
    let columns = rows(pane.read_with(cx, |p, _| p.columns()), cx);
    assert_eq!(columns.len(), 3);
    assert_eq!(
        columns[0],
        ["id", "INTEGER", "NO", "", "PRIMARY"].map(SharedString::from)
    );
    let indexes = rows(pane.read_with(cx, |p, _| p.indexes()), cx);
    assert_eq!(
        indexes,
        [["(primary key)", "id", "PRIMARY"].map(SharedString::from)]
    );
    assert_eq!(
        rows(pane.read_with(cx, |p, _| p.foreign_keys()), cx),
        Vec::<Vec<SharedString>>::new()
    );
    assert_eq!(
        pane.read_with(cx, |p, _| p.summary()),
        "3 columns \u{b7} 1 index \u{b7} 0 foreign keys"
    );
}

#[gpui::test]
fn a_table_shows_placeholder_rows_until_its_first_page_arrives(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let id = users_item();
    workspace.update_in(cx, |w, window, cx| w.open_item(&id, window, cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("table-skeleton").is_some(), "loading");
    cx.run_until_parked();
    assert!(cx.debug_bounds("table-skeleton").is_none(), "the rows came");
}

/**
 * A session whose tables show no rows until filtered by `name`, as
 * Redis's `items` until a key is named.
 */
struct FilterFirst(Box<dyn Session>);

impl FilterFirst {
    fn named(request: &kagi_core::BrowseRequest) -> kagi_core::Result<()> {
        if request.filters.is_empty() {
            return Err(kagi_core::Error::FilterNeeded {
                column: "name".into(),
                message: "Type a name".into(),
            });
        }
        Ok(())
    }
}

impl Session for FilterFirst {
    fn canceller(&self) -> std::sync::Arc<dyn kagi_core::Canceller> {
        self.0.canceller()
    }
    fn catalog(&mut self) -> kagi_core::Result<Catalog> {
        self.0.catalog()
    }
    fn structure(
        &mut self,
        namespace: Option<&str>,
        table: &str,
    ) -> kagi_core::Result<kagi_core::TableStructure> {
        self.0.structure(namespace, table)
    }
    fn execute(&mut self, request: &QueryRequest) -> kagi_core::Result<kagi_core::ResultSet> {
        self.0.execute(request)
    }
    fn browse(
        &mut self,
        request: &kagi_core::BrowseRequest,
    ) -> kagi_core::Result<kagi_core::ResultSet> {
        Self::named(request)?;
        self.0.browse(request)
    }
    fn count(&mut self, request: &kagi_core::BrowseRequest) -> kagi_core::Result<u64> {
        Self::named(request)?;
        self.0.count(request)
    }
    fn apply(
        &mut self,
        target: &kagi_core::EditTarget,
        changes: &[kagi_core::RowChange],
    ) -> kagi_core::Result<u64> {
        self.0.apply(target, changes)
    }
}

#[gpui::test]
fn a_table_read_by_filter_only_asks_for_one(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_wrapped(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[],
        |session| Box::new(FilterFirst(session)),
        cx,
    );
    let tab = open_users(&workspace, cx);
    tab.read_with(cx, |tab, _| {
        assert!(tab.filter_open(), "the bar opens on the column");
        assert_eq!(tab.state(), &RunState::Idle, "not a failure");
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("table-filter-needed").is_some());

    filter(&tab, &[("name", FilterOp::Eq, "bo")], cx);
    assert_eq!(page(&tab, cx), vec![(2, "bo".to_owned())]);
}

#[gpui::test]
fn find_in_the_page_keeps_the_rows_holding_the_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    cx.simulate_keystrokes("secondary-alt-f");
    cx.run_until_parked();
    tab.update(cx, |tab, cx| {
        tab.page_find().expect("the bar opens").type_text("BO", cx);
        // Typed by hand, the box reports the change; set here, it doesn't.
        tab.apply_page_find(cx);
    });
    cx.run_until_parked();
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    let shown = |cx: &mut VisualTestContext| grid.read_with(cx, |grid, _| grid.visible_row_count());
    assert_eq!(shown(cx), 1, "only bo's row");
    tab.read_with(cx, |tab, _| {
        assert!(!tab.filter_open(), "not the database's filter");
    });

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| assert!(tab.page_find().is_none()));
    assert_eq!(shown(cx), 2, "closing shows every row");
}

#[gpui::test]
fn cmd_f_opens_the_filter_bar_and_closing_it_clears_the_filter(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    tab.read_with(cx, |tab, _| assert!(!tab.filter_open(), "hidden at first"));

    cx.dispatch_action(table_tab::ToggleFilter);
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| assert!(tab.filter_open()));
    filter(&tab, &[("name", FilterOp::Contains, "bo")], cx);
    assert_eq!(page(&tab, cx).len(), 1);

    cx.dispatch_action(table_tab::ToggleFilter);
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| assert!(!tab.filter_open()));
    assert_eq!(page(&tab, cx).len(), 2, "every row again");
}

#[gpui::test]
fn cmd_f_with_the_cursor_out_of_the_open_filter_bar_puts_it_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    cx.dispatch_action(table_tab::ToggleFilter);
    cx.run_until_parked();
    filter(&tab, &[("name", FilterOp::Contains, "bo")], cx);
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));

    cx.simulate_keystrokes("secondary-f");
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| assert!(tab.filter_open(), "still open"));
    assert_eq!(page(&tab, cx).len(), 1, "the filter is kept");
    cx.simulate_keystrokes("secondary-f");
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| assert!(!tab.filter_open()));
}

#[gpui::test]
fn the_filter_bar_stays_while_edits_wait_and_reopens_empty(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    cx.dispatch_action(table_tab::ToggleFilter);
    cx.run_until_parked();
    filter(&tab, &[("name", FilterOp::Contains, "bo")], cx);
    edit_cell(&tab, 0, 1, "bob", cx);

    cx.dispatch_action(table_tab::CloseFilter);
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| {
        assert!(tab.filter_open(), "the bar stays with its filter");
        assert!(tab.edit_error().is_some(), "and says why");
    });
    assert_eq!(page(&tab, cx).len(), 1);

    tab.update(cx, TableTab::test_discard);
    cx.dispatch_action(table_tab::CloseFilter);
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| assert!(!tab.filter_open()));
    cx.dispatch_action(table_tab::ToggleFilter);
    cx.run_until_parked();
    tab.read_with(cx, |tab, cx| {
        assert!(tab.filter_open());
        assert_eq!(tab.filter_conditions(cx), 0, "the old condition is gone");
    });
}

#[gpui::test]
fn esc_in_the_filter_bar_closes_it_and_clears_the_filter(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    cx.dispatch_action(table_tab::ToggleFilter);
    cx.run_until_parked();
    filter(&tab, &[("name", FilterOp::Contains, "bo")], cx);
    assert_eq!(page(&tab, cx).len(), 1);

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| assert!(!tab.filter_open()));
    assert_eq!(page(&tab, cx).len(), 2, "every row again");
}

#[gpui::test]
fn esc_in_the_rows_closes_the_panels_then_the_filter(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    cx.dispatch_action(table_tab::ToggleFilter);
    cx.run_until_parked();
    filter(&tab, &[("name", FilterOp::Contains, "bo")], cx);
    tab.update_in(cx, |tab, window, cx| {
        tab.toggle_rows(window, cx);
        tab.focus(window, cx);
    });
    cx.run_until_parked();

    // The row view, then the selected cell it needed, if any, then the filter.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| {
        assert!(tab.filter_open(), "the panel went first");
    });
    cx.simulate_keystrokes("escape escape");
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| assert!(!tab.filter_open()));
    assert_eq!(page(&tab, cx).len(), 2, "every row again");
}

#[gpui::test]
fn esc_in_the_structure_or_the_json_keeps_the_filter(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    cx.dispatch_action(table_tab::ToggleFilter);
    cx.run_until_parked();
    filter(&tab, &[("name", FilterOp::Contains, "bo")], cx);
    let kept = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("escape escape escape");
        cx.run_until_parked();
        tab.read_with(cx, |tab, _| assert!(tab.filter_open()));
        assert_eq!(page(&tab, cx).len(), 1);
    };

    tab.update_in(cx, |tab, window, cx| {
        let json = crate::views::workspace::panes::json_pane::DataView::Json;
        tab.set_data_view(json, window, cx);
        window.focus(&tab.focus_handle(cx), cx);
    });
    cx.run_until_parked();
    kept(cx);
    tab.update_in(cx, TableTab::test_show_structure);
    cx.run_until_parked();
    kept(cx);
}

fn filter(tab: &Entity<TableTab>, rows: &[(&str, FilterOp, &str)], cx: &mut VisualTestContext) {
    let rows: Vec<_> = rows
        .iter()
        .map(|&(column, op, value)| (Combinator::And, column, op, value))
        .collect();
    filter_joined(tab, &rows, cx);
}

fn filter_joined(
    tab: &Entity<TableTab>,
    rows: &[(Combinator, &str, FilterOp, &str)],
    cx: &mut VisualTestContext,
) {
    tab.update_in(cx, |tab, window, cx| {
        tab.test_apply_filter(rows, window, cx);
    });
    cx.run_until_parked();
}

fn table_labels(w: &Workspace, cx: &App) -> Vec<String> {
    w.catalog.read(cx).namespaces[0]
        .tables
        .iter()
        .map(|t| t.name.clone())
        .collect()
}

fn users_item() -> SharedString {
    super::schema::table_id("main", "users").into()
}

fn page(tab: &Entity<TableTab>, cx: &mut VisualTestContext) -> Vec<(i64, String)> {
    use kagi_core::Value;
    tab.read_with(cx, |tab, _| tab.page())
        .into_iter()
        .map(|row| match (&row[0], &row[1]) {
            (Value::Int(id), Value::Text(name)) => (*id, name.clone()),
            other => panic!("unexpected row {other:?}"),
        })
        .collect()
}

#[gpui::test]
fn back_and_forward_step_through_a_tables_filters(cx: &mut TestAppContext) {
    use kagi_core::Filter;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    filter(&tab, &[("name", FilterOp::Contains, "bo")], cx);
    filter_joined(
        &tab,
        &[
            (Combinator::And, "id", FilterOp::Between, "1..5"),
            (Combinator::And, "name", FilterOp::Contains, "zz"),
            (Combinator::Or, "name", FilterOp::Eq, "ana"),
        ],
        cx,
    );
    assert_eq!(page(&tab, cx), vec![(1, "ana".to_owned())]);
    let step = |back: bool, cx: &mut VisualTestContext| {
        workspace.update_in(cx, |w, window, cx| {
            if back {
                w.go_back(window, cx);
            } else {
                w.go_forward(window, cx);
            }
        });
        cx.run_until_parked();
    };

    step(true, cx);
    assert_eq!(page(&tab, cx), vec![(2, "bo".to_owned())]);
    tab.read_with(cx, |tab, _| {
        assert!(tab.filter_open(), "the bar shows the filter again");
        assert_eq!(
            tab.applied_filters(),
            [vec![("name".to_owned(), Filter::Contains("bo".into()))]]
        );
    });
    step(true, cx);
    assert_eq!(page(&tab, cx).len(), 2, "every row, as at first");
    tab.read_with(cx, |tab, _| assert!(!tab.filter_open()));
    tab.read_with(cx, |tab, _| {
        assert!(
            !tab.can_step_place(true),
            "nothing before: Back goes to the tab before"
        );
    });

    step(false, cx);
    step(false, cx);
    assert_eq!(
        page(&tab, cx),
        vec![(1, "ana".to_owned())],
        "the OR came back whole"
    );
    tab.read_with(cx, |tab, _| {
        let filters = tab.applied_filters();
        assert_eq!(filters.len(), 2, "two groups");
        assert_eq!(
            filters[0][0],
            ("id".to_owned(), Filter::Between("1".into(), "5".into())),
            "a range whole"
        );
    });
    let bar_filters = tab.read_with(cx, TableTab::bar_filters);
    assert_eq!(
        bar_filters,
        tab.read_with(cx, |tab, _| tab.applied_filters().to_vec())
    );
}

#[gpui::test]
fn back_and_forward_keep_a_filter_typed_but_not_applied(cx: &mut TestAppContext) {
    use kagi_core::Filter;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    filter(&tab, &[("name", FilterOp::Contains, "bo")], cx);
    tab.update_in(cx, |tab, window, cx| {
        tab.test_type_filter(
            &[(Combinator::And, "name", FilterOp::Eq, "ana")],
            window,
            cx,
        );
    });
    cx.run_until_parked();
    let typed = vec![vec![(
        "name".to_owned(),
        Filter::Compare(kagi_core::CompareOp::Eq, "ana".into()),
    )]];
    let step = |back: bool, cx: &mut VisualTestContext| {
        workspace.update_in(cx, |w, window, cx| {
            if back {
                w.go_back(window, cx);
            } else {
                w.go_forward(window, cx);
            }
        });
        cx.run_until_parked();
    };

    step(true, cx);
    assert_eq!(page(&tab, cx).len(), 2, "every row, as at first");
    step(false, cx);
    assert_eq!(
        page(&tab, cx),
        vec![(2, "bo".to_owned())],
        "the filter applied, still"
    );
    tab.read_with(cx, |tab, cx| {
        assert!(tab.filter_open());
        assert_eq!(tab.bar_filters(cx), typed, "the typing came back");
    });
}

#[gpui::test]
fn a_table_tab_pages_through_the_table(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(
        &workspace,
        "INSERT INTO users (name) WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1500) SELECT 'user ' || i FROM n",
        cx,
    );
    let tab = open_users(&workspace, cx);
    tab.read_with(cx, |tab, _| {
        assert_eq!(
            tab.rows_label().as_deref(),
            Some("Rows 1\u{2013}1,000 of 1,502")
        );
        assert!(tab.has_more());
    });
    assert_eq!(page(&tab, cx).len(), 1000);

    let next = cx.debug_bounds("pagination-next").expect("a pager");
    cx.simulate_click(next.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| {
        assert_eq!(
            tab.rows_label().as_deref(),
            Some("Rows 1,001\u{2013}1,502 of 1,502")
        );
        assert!(!tab.has_more());
        assert!(tab.is_editable(), "every page can be edited");
    });
    assert_eq!(page(&tab, cx)[0].0, 1001, "pages follow the primary key");
}

#[gpui::test]
fn shift_click_sorts_by_another_column_on_the_database(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(
        &workspace,
        "INSERT INTO users (name, note) VALUES ('cy', 'hi')",
        cx,
    );
    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));

    grid.update(cx, |t, cx| {
        t.sort_by(2, SortDirection::Ascending, cx);
        t.add_sort(1, SortDirection::Descending, cx);
    });
    cx.run_until_parked();
    let names: Vec<String> = page(&tab, cx).into_iter().map(|(_, n)| n).collect();
    assert_eq!(names, ["ana", "cy", "bo"]);
}

#[gpui::test]
fn sorting_and_filtering_ask_the_database(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(
        &workspace,
        "INSERT INTO users (name) VALUES ('Cy'), ('dana')",
        cx,
    );
    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));

    grid.update(cx, |t, cx| t.sort_by(1, SortDirection::Descending, cx));
    cx.run_until_parked();
    let names: Vec<String> = page(&tab, cx).into_iter().map(|(_, n)| n).collect();
    assert_eq!(names, ["dana", "bo", "ana", "Cy"]);

    filter(&tab, &[("name", FilterOp::Contains, "A")], cx);
    let names: Vec<String> = page(&tab, cx).into_iter().map(|(_, n)| n).collect();
    assert_eq!(
        names,
        ["dana", "ana"],
        "filtered on the database, still sorted"
    );
    tab.read_with(cx, |tab, _| {
        assert_eq!(tab.rows_label().as_deref(), Some("Rows 1\u{2013}2 of 2"));
    });

    filter(&tab, &[("id", FilterOp::Ge, "3")], cx);
    let ids: Vec<i64> = page(&tab, cx).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, [4, 3]);

    filter_joined(
        &tab,
        &[
            (Combinator::And, "name", FilterOp::StartsWith, "b"),
            (Combinator::Or, "id", FilterOp::Eq, "4"),
        ],
        cx,
    );
    let names: Vec<String> = page(&tab, cx).into_iter().map(|(_, n)| n).collect();
    assert_eq!(names, ["dana", "bo"]);

    filter_joined(
        &tab,
        &[
            (Combinator::And, "id", FilterOp::Ge, "3"),
            (Combinator::And, "name", FilterOp::Contains, "y"),
            (Combinator::Or, "name", FilterOp::Eq, "bo"),
        ],
        cx,
    );
    let names: Vec<String> = page(&tab, cx).into_iter().map(|(_, n)| n).collect();
    assert_eq!(names, ["bo", "Cy"]);
}

#[gpui::test]
fn pending_changes_hold_the_sort_and_the_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    edit_cell(&tab, 0, 1, "anna", cx);

    grid.update(cx, |t, cx| t.sort_by(1, SortDirection::Descending, cx));
    cx.run_until_parked();
    grid.read_with(cx, |t, _| assert_eq!(t.sorts(), [], "the sort is put back"));
    tab.read_with(cx, |tab, _| {
        assert_eq!(tab.pending(), 1, "the edit is kept");
        assert_eq!(
            tab.edit_error().as_deref(),
            Some("Apply or discard your changes first")
        );
    });
    filter(&tab, &[("name", FilterOp::Contains, "bo")], cx);
    assert_eq!(page(&tab, cx).len(), 2, "the filter is refused too");
}

#[gpui::test]
fn a_page_that_fails_keeps_the_grid_and_says_why(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    rows(&workspace, "ALTER TABLE users DROP COLUMN note", cx);
    filter(&tab, &[("note", FilterOp::Contains, "hi")], cx);
    tab.read_with(cx, |tab, _| {
        let error = tab.browse_error().expect("the failure is shown");
        assert!(error.contains("note"), "{error}");
        assert!(tab.grid().is_some(), "the grid stays");
        assert!(matches!(tab.state(), RunState::Failed(_)));
    });

    filter(&tab, &[], cx);
    tab.read_with(cx, |tab, _| assert_eq!(tab.browse_error(), None));
}

fn edit_cells(tab: &Entity<TableTab>, cells: &[(usize, usize, &str)], cx: &mut VisualTestContext) {
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    let edits = cells
        .iter()
        .map(|&(row, column, value)| CellEdit {
            row,
            column,
            value: value.to_owned().into(),
        })
        .collect();
    grid.update(cx, |_, cx| cx.emit(TableEvent::CellsEdited { edits }));
    cx.run_until_parked();
}

#[gpui::test]
fn the_value_viewer_follows_the_cell_in_front(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    workspace.update_in(cx, Workspace::toggle_values);
    let viewer = tab.read_with(cx, |tab, _| tab.values().expect("shown"));
    let shown = |cx: &mut VisualTestContext| viewer.read_with(cx, |v, _| v.current().to_owned());
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    cx.simulate_keystrokes("down right");
    cx.run_until_parked();
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    let cursor = grid.read_with(cx, |t, _| t.cursor_cell());
    let (row, column) = cursor.expect("a cell in front");
    let text = grid.read_with(cx, |t, _| t.row(row).unwrap()[column].to_string());
    assert_eq!(shown(cx), text, "{cursor:?}");

    edit_cell(&tab, row, column, "edited", cx);
    cx.simulate_keystrokes("left right");
    cx.run_until_parked();
    assert_eq!(shown(cx), "edited");

    workspace.update_in(cx, Workspace::toggle_values);
    assert!(tab.read_with(cx, |tab, _| tab.values().is_none()));
}

#[gpui::test]
fn a_table_s_page_shows_as_json(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    let json = |cx: &mut VisualTestContext| tab.read_with(cx, |tab, cx| tab.json().text(cx));
    assert_eq!(json(cx), None, "nothing written while the grid shows");
    tab.update_in(cx, |tab, window, cx| {
        tab.set_data_view(
            crate::views::workspace::panes::json_pane::DataView::Json,
            window,
            cx,
        );
    });
    cx.run_until_parked();
    let compact = |cx: &mut VisualTestContext| {
        json(cx)
            .expect("written")
            .split_whitespace()
            .collect::<String>()
    };
    assert_eq!(
        compact(cx),
        r#"[{"id":1,"name":"ana","note":null},{"id":2,"name":"bo","note":"hi"}]"#
    );

    tab.read_with(cx, |tab, cx| assert!(!tab.json().is_dirty(cx)));

    tab.update(cx, |tab, cx| {
        tab.json().type_text(
            r#"[{"id":3,"name":"cy"},{"id":1,"name":"anna","note":null}]"#,
            cx,
        );
    });
    tab.read_with(cx, |tab, cx| assert!(tab.json().is_dirty(cx), "typed: on"));
    tab.update_in(cx, TableTab::apply_json);
    cx.run_until_parked();
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.read_with(cx, |t, _| {
        assert_eq!(t.row(0).unwrap()[1].as_ref(), "anna");
        assert_eq!(t.row(2).unwrap()[1].as_ref(), "cy", "a new row");
    });
    tab.read_with(cx, |tab, _| {
        assert_eq!(tab.pending(), 3, "an edit, a deletion, a row");
    });
    assert!(
        compact(cx).starts_with(r#"[{"id":1,"name":"anna""#),
        "{}",
        compact(cx)
    );

    tab.update(cx, |tab, cx| {
        tab.json().type_text(r#"[{"id":1,"age":3}]"#, cx);
    });
    tab.update_in(cx, TableTab::apply_json);
    tab.read_with(cx, |tab, _| assert_eq!(tab.pending(), 3));

    tab.update(cx, TableTab::undo);
    cx.run_until_parked();
    assert_eq!(json(cx).as_deref(), Some(r#"[{"id":1,"age":3}]"#));
    tab.update_in(cx, TableTab::revert_json);
    let after = compact(cx);
    assert!(after.starts_with(r#"[{"id":1,"name":"ana""#), "{after}");
    assert!(!after.contains(r#""name":"bo""#), "{after}");
}

#[gpui::test]
fn the_row_view_shows_the_row_as_json(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    workspace.update_in(cx, Workspace::toggle_rows);
    let view = tab.read_with(cx, |tab, _| tab.row_view().expect("shown"));
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    view.update_in(cx, |v, window, cx| {
        v.set_mode(
            crate::views::workspace::panes::row_view::RowMode::Json,
            window,
            cx,
        );
    });
    cx.run_until_parked();
    let json = view
        .read_with(
            cx,
            crate::views::workspace::panes::row_view::RowView::json_text,
        )
        .expect("written");
    assert_eq!(
        json.split_whitespace().collect::<String>(),
        r#"{"id":1,"name":"ana","note":null}"#
    );
}

#[gpui::test]
fn the_row_view_shows_the_row_and_takes_edits_like_the_grid(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    workspace.update_in(cx, Workspace::toggle_rows);
    let view = tab.read_with(cx, |tab, _| tab.row_view().expect("shown"));
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    let (row, texts) = view
        .read_with(cx, crate::views::workspace::panes::row_view::RowView::shown)
        .expect("a row");
    assert_eq!(
        (row, texts[1].as_str(), texts[2].as_str()),
        (0, "ana", ""),
        "note is NULL"
    );

    let name = view.read_with(cx, |v, _| v.input(1).expect("a name box"));
    name.update_in(cx, |input, window, cx| {
        input.set_text("anna", cx);
        window.focus(&input.focus_handle(cx), cx);
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| assert_eq!(tab.pending(), 1));
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.read_with(cx, |t, _| assert_eq!(t.row(0).unwrap()[1].as_ref(), "anna"));

    let note = view.read_with(cx, |v, _| v.input(2).expect("a note box"));
    note.update_in(cx, |input, window, cx| {
        window.focus(&input.focus_handle(cx), cx);
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| assert_eq!(tab.pending(), 1));

    let note = view.read_with(cx, |v, _| v.input(2).expect("a note box"));
    note.update(cx, |input, cx| input.set_text("ring twice", cx));
    workspace.update_in(cx, Workspace::toggle_rows);
    cx.run_until_parked();
    tab.read_with(cx, |tab, _| {
        assert_eq!(tab.pending(), 2, "the note is kept");
    });
}

#[gpui::test]
fn the_selected_cells_are_summed_in_the_bottom_bar(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, TableTab::selection), None, "one cell");
    cx.simulate_keystrokes("shift-down");
    cx.run_until_parked();
    assert_eq!(
        tab.read_with(cx, TableTab::selection).as_deref(),
        Some("2 cells \u{b7} sum 3 \u{b7} avg 1.5 \u{b7} min 1 \u{b7} max 2")
    );
    edit_cell(&tab, 1, 0, "20", cx);
    let label = tab.read_with(cx, TableTab::selection).expect("a sum");
    assert!(label.contains("sum 21"), "{label}");
    cx.simulate_keystrokes("shift-right");
    cx.run_until_parked();
    let label = tab.read_with(cx, TableTab::selection).expect("a sum");
    assert!(label.starts_with("4 cells \u{b7} sum 21"), "{label}");
}

#[gpui::test]
fn a_structure_edit_runs_and_the_rows_follow(cx: &mut TestAppContext) {
    use crate::views::workspace::tabs::table_tab::structure::StructurePane;
    use kagi_core::ColumnField;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    tab.update_in(cx, TableTab::test_show_structure);
    cx.run_until_parked();
    let pane = tab.read_with(cx, |tab, _| tab.structure());

    pane.update(cx, |pane, cx| {
        pane.edit_draft(
            |draft| {
                draft.set(2, ColumnField::Name, "memo").unwrap();
                let age = draft.add_column("age", "INTEGER");
                draft.set(age, ColumnField::Default, "7").unwrap();
                draft.set(1, ColumnField::Type, "BLOB").unwrap();
            },
            cx,
        );
    });
    assert_eq!(pane.read_with(cx, |pane, _| pane.draft_changes()), 3);
    assert!(
        workspace.read_with(cx, Workspace::has_pending_changes),
        "closing asks first"
    );
    let refused = pane.update_in(cx, StructurePane::test_apply);
    assert!(
        refused.is_some_and(|why| why.starts_with("SQLite can't change a column's type")),
        "refused"
    );
    pane.update(cx, |pane, cx| {
        pane.edit_draft(|draft| draft.set(1, ColumnField::Type, "TEXT").unwrap(), cx);
    });
    assert_eq!(pane.update_in(cx, StructurePane::test_apply), None);
    cx.run_until_parked();

    assert_eq!(pane.read_with(cx, |pane, _| pane.draft_changes()), 0);
    let names = pane.read_with(cx, |pane, cx| {
        let grid = pane.columns().read(cx);
        (0..grid.row_count())
            .filter_map(|ix| Some(grid.row(ix)?.first()?.to_string()))
            .collect::<Vec<_>>()
    });
    assert_eq!(names, ["id", "name", "memo", "age"]);
    let rows_read = tab.read_with(cx, |tab, _| tab.page());
    assert_eq!(rows_read[0].len(), 4, "the rows were read again");
    assert_eq!(rows_read[0][3], kagi_core::Value::Int(7));
}

#[gpui::test]
fn a_primary_key_set_shows_in_the_columns_and_sqlite_refuses_it(cx: &mut TestAppContext) {
    use crate::views::workspace::tabs::table_tab::structure::StructurePane;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    tab.update_in(cx, TableTab::test_show_structure);
    cx.run_until_parked();
    let pane = tab.read_with(cx, |tab, _| tab.structure());
    let keys = |cx: &mut gpui::VisualTestContext| {
        pane.read_with(cx, |pane, cx| {
            let grid = pane.columns().read(cx);
            (0..grid.row_count())
                .filter_map(|ix| Some(grid.row(ix)?.get(4)?.to_string()))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(keys(cx), ["PRIMARY", "", ""]);
    pane.update(cx, |pane, cx| {
        pane.edit_draft(|draft| draft.set_primary_key("id, name").unwrap(), cx);
    });
    assert_eq!(keys(cx), ["PRIMARY", "PRIMARY", ""], "the draft's key");
    let refused = pane.update_in(cx, StructurePane::test_apply);
    assert!(
        refused.is_some_and(|why| why.starts_with("SQLite can't change a table's primary key")),
        "refused"
    );
}

#[gpui::test]
fn go_to_column_puts_the_cursor_on_the_column_picked(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    cx.simulate_keystrokes("secondary-j");
    cx.run_until_parked();
    cx.simulate_input("not");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let grid = tab.read_with(cx, |tab, _| tab.grid()).expect("rows shown");
    assert_eq!(
        grid.read_with(cx, |g, _| g.cursor_cell()),
        Some((0, 2)),
        "note"
    );
    assert!(
        cx.update(|window, cx| grid.focus_handle(cx).is_focused(window)),
        "the grid has the keys again"
    );
}

#[gpui::test]
fn a_tables_shapes_show_on_a_map_linked_to_the_rows(cx: &mut TestAppContext) {
    use crate::views::workspace::panes::map_pane::Layout;
    use ui::ShapeMapEvent;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_seeded(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[
            "CREATE TABLE zones (id INTEGER PRIMARY KEY, area geometry)",
            "INSERT INTO zones (area) VALUES ('SRID=4326;POINT(1 2)'), \
             ('POLYGON((0 0,4 0,4 4,0 0))'), ('POINT EMPTY'), (NULL)",
        ],
        cx,
    );
    let id: SharedString = super::schema::table_id("main", "zones").into();
    workspace.update_in(cx, |w, window, cx| w.open_item(&id, window, cx));
    cx.run_until_parked();
    let tab = active_table(&workspace, cx);
    assert!(tab.read_with(cx, |tab, _| tab.maps().has_shapes()));
    assert!(
        tab.read_with(cx, |tab, _| tab.maps().map().is_none()),
        "the grid alone at first"
    );

    tab.update_in(cx, |tab, window, cx| {
        tab.set_map_layout(Layout::Split, window, cx);
    });
    cx.run_until_parked();
    let map = tab
        .read_with(cx, |tab, _| tab.maps().map().cloned())
        .expect("a map");
    let ids: Vec<usize> = map.read_with(cx, |map, _| map.features().iter().map(|f| f.id).collect());
    assert_eq!(ids, [0, 1], "an empty shape and NULL draw nothing");

    let grid = tab.read_with(cx, |tab, _| tab.grid()).expect("rows");
    map.update(cx, |_, cx| {
        cx.emit(ShapeMapEvent::Picked {
            id: Some(1),
            extend: false,
        });
    });
    cx.run_until_parked();
    assert_eq!(grid.read_with(cx, |g, _| g.selected_rows()), [1]);
    grid.update(cx, |grid, cx| {
        grid.select_row(0, true, cx);
    });
    cx.run_until_parked();
    assert_eq!(grid.read_with(cx, |g, _| g.selected_rows()), [0, 1]);
    let picked = map.read_with(cx, |map, _| map.is_selected(0) && map.is_selected(1));
    assert!(picked, "both rows marked on the map");

    map.update(cx, |_, cx| {
        cx.emit(ShapeMapEvent::Picked {
            id: None,
            extend: false,
        });
    });
    cx.run_until_parked();
    assert_eq!(
        grid.read_with(cx, |g, _| g.selected_rows()),
        Vec::<usize>::new()
    );
    tab.update_in(cx, |tab, window, cx| {
        tab.set_map_layout(Layout::Grid, window, cx);
    });
    assert!(tab.read_with(cx, |tab, _| tab.maps().map().is_none()));

    let users = open_users(&workspace, cx);
    assert!(!users.read_with(cx, |tab, _| tab.maps().has_shapes()));
}

#[gpui::test]
fn shapes_in_degrees_get_land_and_the_street_map_follows_settings(cx: &mut TestAppContext) {
    use crate::views::workspace::panes::map_pane::Layout;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_seeded(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[
            "CREATE TABLE stops (id INTEGER PRIMARY KEY, place geometry)",
            "INSERT INTO stops (place) VALUES ('SRID=4326;POINT(106.8 -6.2)'), ('POINT(1 2)')",
            "CREATE TABLE plots (id INTEGER PRIMARY KEY, place geometry)",
            "INSERT INTO plots (place) VALUES ('SRID=3857;POINT(11890000 -690000)')",
            "CREATE TABLE lots (id INTEGER PRIMARY KEY, place geometry)",
            "INSERT INTO lots (place) VALUES ('SRID=3035;POINT(4321000 3210000)')",
        ],
        cx,
    );
    let tab = active(&workspace, cx);
    let map_of = |sql: &str, cx: &mut VisualTestContext| {
        tab.update_in(cx, |tab, window, cx| tab.run(sql.into(), window, cx));
        cx.run_until_parked();
        tab.update_in(cx, |tab, window, cx| {
            tab.set_map_layout(Layout::Map, window, cx);
        });
        cx.run_until_parked();
        tab.read_with(cx, |tab, _| tab.maps().map().cloned())
            .expect("a map")
    };
    let map = map_of("SELECT * FROM stops", cx);
    map.read_with(cx, |map, _| {
        assert!(map.is_geographic());
        assert!(
            !map.outlines().is_empty(),
            "the land, read off the UI thread"
        );
        assert!(map.tiles().is_none(), "no street map until asked for");
    });

    cx.update(|window, cx| {
        crate::state::app_settings::change(|s| s.map.street_map = true, window, cx);
    });
    cx.run_until_parked();
    assert!(map.read_with(cx, |map, _| map.tiles().is_some()));
    cx.update(|window, cx| {
        crate::state::app_settings::change(|s| s.map.street_map = false, window, cx);
    });
    cx.run_until_parked();
    assert!(map.read_with(cx, |map, _| map.tiles().is_none()));

    let metres = map_of("SELECT * FROM plots", cx);
    metres.read_with(cx, |map, _| {
        assert!(map.is_geographic(), "converted, so a map goes under");
        let ShapeViewPart::Point(lon, lat) = map.features()[0].parts[0] else {
            panic!("a point");
        };
        assert!(
            (106.7..106.9).contains(&lon) && (-6.3..-6.1).contains(&lat),
            "{lon} {lat}"
        );
    });
    let other = map_of("SELECT * FROM lots", cx);
    assert!(!other.read_with(cx, |map, _| map.is_geographic()));
}

#[gpui::test]
fn a_querys_shapes_show_on_a_map_and_a_result_without_drops_it(cx: &mut TestAppContext) {
    use crate::views::workspace::panes::map_pane::Layout;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_seeded(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[
            "CREATE TABLE stops (id INTEGER PRIMARY KEY, place geometry)",
            "INSERT INTO stops (place) VALUES ('POINT(1 2)'), ('POINT(3 4)')",
        ],
        cx,
    );
    let tab = active(&workspace, cx);
    tab.update_in(cx, |tab, window, cx| {
        tab.run("SELECT * FROM stops".into(), window, cx);
    });
    cx.run_until_parked();
    tab.update_in(cx, |tab, window, cx| {
        tab.set_map_layout(Layout::Map, window, cx);
    });
    let shapes = tab.read_with(cx, |tab, cx| {
        tab.maps().map().map(|map| map.read(cx).features().len())
    });
    assert_eq!(shapes, Some(2));
    tab.update_in(cx, |tab, window, cx| {
        tab.run("SELECT id FROM stops".into(), window, cx);
    });
    cx.run_until_parked();
    assert!(
        tab.read_with(cx, |tab, _| tab.maps().map().is_none()),
        "no shapes, the grid"
    );
}

#[gpui::test]
fn a_box_drawn_on_the_map_becomes_the_columns_one_area_filter(cx: &mut TestAppContext) {
    use kagi_core::{Area, Filter};
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_seeded(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[
            "CREATE TABLE zones (id INTEGER PRIMARY KEY, area geometry)",
            "INSERT INTO zones (area) VALUES ('POINT(1 2)')",
        ],
        cx,
    );
    let id: SharedString = super::schema::table_id("main", "zones").into();
    workspace.update_in(cx, |w, window, cx| w.open_item(&id, window, cx));
    cx.run_until_parked();
    let tab = active_table(&workspace, cx);
    for corners in [((0., 0.), (5., 5.)), ((1., 1.), (2., 3.))] {
        tab.update_in(cx, |tab, window, cx| {
            tab.test_draw_area("area", Area::between(corners.0, corners.1), window, cx);
        });
        cx.run_until_parked();
    }
    assert!(tab.read_with(cx, |tab, _| tab.filter_open()));
    assert_eq!(
        tab.read_with(cx, TableTab::filter_conditions),
        1,
        "the second box replaced the first"
    );
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.applied_filters().to_vec()),
        [vec![("area".to_owned(), Filter::InArea("1 1, 2 3".into()))]]
    );
}

#[gpui::test]
fn the_selected_cells_copy_as_each_format(cx: &mut TestAppContext) {
    use kagi_core::CopyFormat;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    cx.simulate_keystrokes("down right shift-down shift-right");
    cx.run_until_parked();
    edit_cell(&tab, 0, 1, "anna", cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    let mut copy = |format| {
        let source = tab.update(cx, |tab, cx| tab.copy_source(cx));
        cx.update(|_, cx| source.text(&grid, format, cx))
            .expect("text")
    };
    assert_eq!(copy(CopyFormat::Csv), "name,note\nanna,\nbo,hi\n");
    assert_eq!(
        copy(CopyFormat::Json),
        "[\n  {\"name\": \"anna\", \"note\": null},\n  {\"name\": \"bo\", \"note\": \"hi\"}\n]\n"
    );
    assert_eq!(
        copy(CopyFormat::Markdown),
        "| name | note |\n| --- | --- |\n| anna |  |\n| bo | hi |\n"
    );
    assert_eq!(
        copy(CopyFormat::Inserts),
        "INSERT INTO \"main\".\"users\" (\"name\", \"note\") VALUES\n  ('anna', NULL);\n\
         INSERT INTO \"main\".\"users\" (\"name\", \"note\") VALUES\n  ('bo', 'hi');\n"
    );
    assert_eq!(
        copy(CopyFormat::InList),
        r#"("name", "note") IN (('anna', NULL), ('bo', 'hi'))"#
    );
}

#[gpui::test]
fn the_shortcut_copies_the_selected_cells_as_a_picture(cx: &mut TestAppContext) {
    use gpui::{ClipboardEntry, ImageFormat};
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    tab.update_in(cx, |tab, window, cx| tab.focus(window, cx));
    cx.simulate_keystrokes("down right shift-down shift-right");
    cx.run_until_parked();
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    let source = tab.update(cx, |tab, cx| tab.copy_source(cx));
    let svg = cx
        .update(|_, cx| source.picture(&grid, cx))
        .expect("a picture");
    assert!(svg.contains(">bo<") && svg.contains(">hi<"), "{svg}");
    cx.simulate_keystrokes("secondary-alt-i");
    cx.run_until_parked();
    let copied = cx.read_from_clipboard().expect("on the clipboard");
    match copied.entries().first() {
        Some(ClipboardEntry::Image(image)) => {
            assert_eq!(image.format, ImageFormat::Png);
            assert!(image.bytes.starts_with(b"\x89PNG"));
        }
        other => panic!("not an image: {other:?}"),
    }
    let offered = workspace.read_with(cx, |w, cx| {
        w.palette_commands(cx)
            .iter()
            .any(|c| c.id().as_ref() == "do:copy-image")
    });
    assert!(offered);
}

#[gpui::test]
fn a_pasted_range_is_saved_like_single_edits(cx: &mut TestAppContext) {
    use kagi_core::Value;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.read_with(cx, |t, _| {
        assert!(t.selected_range().is_none(), "no cursor yet");
    });

    edit_cells(
        &tab,
        &[
            (0, 1, "anna"),
            (0, 2, "first"),
            (1, 1, "bob"),
            (1, 2, "second"),
        ],
        cx,
    );
    edit_cells(&tab, &[(1, 2, NULL_CELL)], cx);
    tab.read_with(cx, |tab, _| {
        assert_eq!(tab.pending(), 4, "NULL differs from 'hi'");
    });
    grid.read_with(cx, |t, _| {
        assert_eq!(
            t.row(0).map(<[_]>::to_vec),
            Some(vec!["1".into(), "anna".into(), "first".into()])
        );
    });

    tab.update_in(cx, TableTab::test_apply);
    cx.run_until_parked();
    assert_eq!(
        rows(&workspace, "SELECT name, note FROM users ORDER BY id", cx),
        [
            vec![Value::Text("anna".into()), Value::Text("first".into())],
            vec![Value::Text("bob".into()), Value::Null],
        ]
    );
}

#[gpui::test]
fn a_paste_skips_rows_marked_for_deletion_and_says_so(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    tab.update(cx, |tab, cx| tab.test_delete_rows(&[1], cx));
    edit_cells(&tab, &[(0, 1, "x"), (1, 1, "x")], cx);
    tab.read_with(cx, |tab, _| {
        assert_eq!(tab.pending(), 2, "the delete and the one edit");
        assert_eq!(
            tab.edit_error().as_deref(),
            Some(
                "1 cell was left as it was. This row is marked for deletion; press Delete again to keep it"
            )
        );
    });
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.read_with(cx, |t, _| {
        assert_eq!(
            t.row(1).and_then(|r| r.get(1)).map(ToString::to_string),
            Some("bo".into())
        );
    });
}

#[gpui::test]
fn the_appearance_setting_switches_light_and_dark(cx: &mut TestAppContext) {
    use kagi_core::Appearance;
    let dir = tempfile::tempdir().unwrap();
    let (_workspace, cx) = open(&dir.path().join("a.db"), cx);
    let mode = |cx: &mut VisualTestContext| cx.update(|_, cx| cx.theme().mode);
    for (appearance, expected) in [
        (Appearance::Light, ThemeMode::Light),
        (Appearance::Dark, ThemeMode::Dark),
        (Appearance::Light, ThemeMode::Light),
    ] {
        cx.update(|_, cx| {
            crate::state::app_settings::update(|settings| settings.appearance = appearance, cx)
                .unwrap();
        });
        assert_eq!(mode(cx), expected, "{appearance:?}");
    }
    cx.update(|_, cx| crate::theme::refresh(gpui::WindowAppearance::Dark, cx));
    assert_eq!(mode(cx), ThemeMode::Light);
}

#[gpui::test]
fn right_clicking_a_column_freezes_the_columns_up_to_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.read_with(cx, |t, _| {
        assert_eq!(t.frozen_column_count(), 0, "none at first");
    });

    let open_menu = |cx: &mut VisualTestContext| {
        let header = cx.debug_bounds("table-header-1").expect("a header");
        cx.simulate_mouse_down(
            header.center(),
            gpui::MouseButton::Right,
            gpui::Modifiers::none(),
        );
        cx.simulate_mouse_up(
            header.center(),
            gpui::MouseButton::Right,
            gpui::Modifiers::none(),
        );
        cx.run_until_parked();
    };
    /*
     * Enter is a click on key up. Freeze comes after the six "Copy as"
     * items (the text formats, then Image).
     */
    let choose_first = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("down down down down down down down enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        cx.run_until_parked();
    };
    open_menu(cx);
    choose_first(cx);
    grid.read_with(cx, |t, _| {
        assert_eq!(t.frozen_column_count(), 2, "id and name");
    });

    open_menu(cx);
    cx.simulate_keystrokes("down");
    choose_first(cx);
    grid.read_with(cx, |t, _| assert_eq!(t.frozen_column_count(), 0));
}

#[gpui::test]
fn binary_cells_cannot_be_edited(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    rows(
        &workspace,
        "UPDATE users SET note = x'00ff' WHERE id = 1",
        cx,
    );
    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));

    cx.update(|window, cx| grid.update(cx, |t, cx| t.edit_cell(0, 2, window, cx)));
    cx.run_until_parked();
    grid.read_with(cx, |t, _| assert_eq!(t.editing_cell(), None));

    edit_cells(&tab, &[(0, 2, "0x00ff")], cx);
    tab.read_with(cx, |tab, _| {
        assert_eq!(tab.pending(), 0);
        assert_eq!(
            tab.edit_error().as_deref(),
            Some("1 cell was left as it was. Binary values can't be edited in the grid yet")
        );
    });
}

#[gpui::test]
fn a_blob_holding_text_is_shown_and_edited_as_text(cx: &mut TestAppContext) {
    use kagi_core::Value;
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    rows(
        &workspace,
        "UPDATE users SET note = CAST('/Users/me/.config' AS BLOB) WHERE id = 1",
        cx,
    );
    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    grid.read_with(cx, |t, _| {
        assert_eq!(
            t.row(0).map(|r| r[2].to_string()),
            Some("/Users/me/.config".into())
        );
    });
    cx.update(|window, cx| grid.update(cx, |t, cx| t.edit_cell(0, 2, window, cx)));
    cx.run_until_parked();
    grid.read_with(cx, |t, _| {
        assert!(t.editing_cell().is_some(), "it opens an editor");
    });

    edit_cell(&tab, 0, 2, "/Users/me/.local", cx);
    tab.update_in(cx, TableTab::test_apply);
    cx.run_until_parked();
    assert_eq!(
        rows(
            &workspace,
            "SELECT typeof(note), CAST(note AS TEXT) FROM users WHERE id = 1",
            cx
        ),
        [vec![
            Value::Text("blob".into()),
            Value::Text("/Users/me/.local".into())
        ]]
    );
}

#[gpui::test]
fn runs_are_recorded_and_open_from_the_history_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(&workspace, "SELECT name FROM users", cx);
    run(&workspace, "SELECT * FROM nope", cx);
    let items = workspace.read_with(cx, |w, cx| w.history.read(cx).items().to_vec());
    let sqls: Vec<_> = items.iter().map(|item| item.sql.as_str()).collect();
    assert_eq!(sqls, ["SELECT name FROM users", "SELECT * FROM nope"]);
    assert_eq!(items[0].rows, Some(2));
    assert!(items[0].error.is_none());
    assert!(
        items[1]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("nope"))
    );

    cx.dispatch_action(OpenHistory);
    cx.dispatch_action(OpenHistory);
    assert_eq!(
        tab_labels(&workspace, cx),
        ["Query 1", "History"],
        "one History tab, reused"
    );

    let Some(TabView::History(history)) = workspace.read_with(cx, |w, _| w.active_tab().cloned())
    else {
        panic!("the History tab is in front");
    };
    history.update(cx, |_, cx| {
        cx.emit(HistoryTabEvent::Open {
            sql: "SELECT name FROM users".into(),
            run: false,
        });
    });
    cx.run_until_parked();
    assert_eq!(
        tab_labels(&workspace, cx),
        ["Query 1", "History", "Query 2"]
    );
    let opened = active(&workspace, cx);
    opened.read_with(cx, |tab, cx| {
        assert_eq!(tab.editor_text(cx), "SELECT name FROM users");
    });
    assert_eq!(state(&workspace, cx), RunState::Idle);

    history.update(cx, |_, cx| {
        cx.emit(HistoryTabEvent::Open {
            sql: "SELECT 1".into(),
            run: true,
        });
    });
    cx.run_until_parked();
    assert!(matches!(state(&workspace, cx), RunState::Done(_)));
    let last = workspace.read_with(cx, |w, cx| w.history.read(cx).items().last().cloned());
    assert_eq!(last.map(|item| item.sql), Some("SELECT 1".into()));
}

/// What a connection kept: no history, and these tabs.
pub(crate) fn kept_tabs(tabs: kagi_core::SavedTabs) -> Kept {
    use kagi_core::TabsStore as _;
    let store = kagi_core::MemoryTabs::default();
    store.save(&tabs).unwrap();
    Kept {
        tabs: kagi_core::OpenTabs::open(Box::new(store)).0,
        ..Kept::in_memory()
    }
}

#[gpui::test]
fn without_the_last_session_kept_tabs_start_fresh(cx: &mut TestAppContext) {
    use kagi_core::{SavedTab, SavedTabs, Settings, StartupSettings};
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        let settings = Settings {
            startup: StartupSettings {
                open_last_session: false,
            },
            ..Settings::default()
        };
        crate::state::app_settings::init_in_memory(settings, cx);
    });
    let kept = kept_tabs(SavedTabs {
        tabs: vec![SavedTab::Table {
            namespace: "main".into(),
            table: "users".into(),
        }],
        active: Some(0),
        split: None,
    });
    let (workspace, cx) = open_with(&dir.path().join("a.db"), kept, cx);
    cx.run_until_parked();
    assert_eq!(
        tab_labels(&workspace, cx),
        ["Query 1"],
        "one fresh query tab"
    );
}

#[gpui::test]
fn kept_tabs_come_back_and_changes_are_kept(cx: &mut TestAppContext) {
    use kagi_core::{SavedTab, SavedTabs};
    let dir = tempfile::tempdir().unwrap();
    let kept = kept_tabs(SavedTabs {
        tabs: vec![
            SavedTab::Query {
                text: "SELECT 1".into(),
                file: None,
            },
            SavedTab::Table {
                namespace: "main".into(),
                table: "gone".into(),
            },
            SavedTab::Table {
                namespace: "main".into(),
                table: "users".into(),
            },
        ],
        active: Some(2),
        split: None,
    });
    cx.update(|cx| {
        let mut settings = kagi_core::Settings::default();
        settings.startup.open_last_session = true;
        settings.confirm.save_edits = false;
        crate::state::app_settings::init_in_memory(settings, cx);
    });
    let (workspace, cx) = open_with(&dir.path().join("a.db"), kept, cx);
    cx.run_until_parked();
    assert_eq!(
        tab_labels(&workspace, cx),
        ["Query 1", "users"],
        "the gone table is skipped"
    );
    workspace.read_with(cx, |w, _| {
        assert_eq!(
            w.tabs
                .active_item()
                .map(|i| i.label().to_string())
                .as_deref(),
            Some("users")
        );
    });

    workspace.update_in(cx, |w, window, cx| {
        w.tabs.activate("query-1");
        w.focus_active(window, cx);
    });
    let query = active(&workspace, cx);
    query.update(cx, |tab, cx| tab.set_sql("SELECT 2", cx));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let saved = workspace.read_with(cx, |w, _| w.kept_tabs.saved().clone());
    assert_eq!(
        saved,
        SavedTabs {
            tabs: vec![
                SavedTab::Query {
                    text: "SELECT 2".into(),
                    file: None,
                },
                SavedTab::Table {
                    namespace: "main".into(),
                    table: "users".into(),
                },
            ],
            active: Some(0),
            split: None,
        }
    );
}

#[gpui::test]
fn a_sql_file_opens_shows_unsaved_changes_and_saves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let file = dir.path().join("report.sql");
    std::fs::write(&file, "SELECT * FROM users").unwrap();
    workspace.update_in(cx, |w, window, cx| {
        w.show_file(file.clone(), "SELECT * FROM users", window, cx);
    });
    cx.run_until_parked();
    assert_eq!(tab_labels(&workspace, cx), ["Query 1", "report.sql"]);
    let dirty = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |w, _| {
            w.tabs.active_item().is_some_and(TabBarItem::is_dirty)
        })
    };
    assert!(!dirty(cx));

    let tab = active(&workspace, cx);
    tab.update(cx, |tab, cx| tab.set_sql("SELECT 1", cx));
    cx.run_until_parked();
    assert!(dirty(cx), "the text differs from the file");
    let unsaved = workspace.read_with(cx, |w, cx| w.unsaved_among(&["query-2".into()], cx));
    assert_eq!(unsaved, ["report.sql"], "closing it would ask first");

    workspace.update_in(cx, |w, window, cx| {
        w.tabs.activate("query-1");
        w.show_file(file.clone(), "SELECT * FROM users", window, cx);
    });
    assert_eq!(tab_labels(&workspace, cx), ["Query 1", "report.sql"]);

    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "SELECT 1");
    assert!(!dirty(cx), "saved");
}

#[gpui::test]
fn the_diagram_draws_the_schema_and_opens_a_table(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    cx.dispatch_action(OpenDiagram);
    cx.dispatch_action(OpenDiagram);
    cx.run_until_parked();
    assert_eq!(
        tab_labels(&workspace, cx),
        ["Query 1", "Diagram"],
        "one Diagram tab, reused"
    );
    let Some(TabView::Diagram(diagram)) = workspace.read_with(cx, |w, _| w.active_tab().cloned())
    else {
        panic!("the Diagram tab is in front");
    };
    assert_eq!(
        diagram.read_with(cx, |tab, _| tab.summary()),
        "2 tables \u{b7} 0 relations"
    );

    diagram.update(cx, |_, cx| {
        cx.emit(DiagramTabEvent::OpenTable {
            namespace: "main".into(),
            table: "users".into(),
        });
    });
    cx.run_until_parked();
    assert_eq!(tab_labels(&workspace, cx), ["Query 1", "Diagram", "users"]);
}

#[gpui::test]
fn a_key_cell_opens_the_row_it_references(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_seeded(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[
            "CREATE TABLE notes (id INTEGER PRIMARY KEY, user_id INTEGER REFERENCES users (id))",
            "INSERT INTO notes (user_id) VALUES (2), (NULL)",
        ],
        cx,
    );
    workspace.update_in(cx, |w, window, cx| {
        w.open_item(&schema::table_id("main", "notes"), window, cx);
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("table-link-0-1").is_some(),
        "the key is a link"
    );
    assert!(
        cx.debug_bounds("table-link-1-1").is_none(),
        "NULL leads nowhere"
    );
    assert!(cx.debug_bounds("table-link-0-0").is_none());

    let arrow = cx.debug_bounds("table-link-0-1").unwrap().center();
    cx.simulate_click(arrow, gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(tab_labels(&workspace, cx), ["Query 1", "notes", "users"]);
    let users = active_table(&workspace, cx);
    assert_eq!(
        users.read_with(cx, |tab, _| tab.page()),
        [[
            kagi_core::Value::Int(2),
            kagi_core::Value::Text("bo".into()),
            kagi_core::Value::Text("hi".into())
        ]],
        "only the referenced row"
    );

    workspace.update_in(cx, |w, window, cx| {
        w.open_item(&schema::table_id("main", "notes"), window, cx);
    });
    cx.run_until_parked();
    let arrow = cx.debug_bounds("table-link-0-1").unwrap().center();
    cx.simulate_click(arrow, gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(tab_labels(&workspace, cx), ["Query 1", "notes", "users"]);
}

#[gpui::test]
fn a_column_named_for_a_table_links_there_as_a_guess(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_seeded(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[
            "CREATE TABLE remarks (id INTEGER PRIMARY KEY, user_id INTEGER, \
             note_id INTEGER REFERENCES users (id))",
            "INSERT INTO remarks (user_id, note_id) VALUES (2, 1)",
        ],
        cx,
    );
    workspace.update_in(cx, |w, window, cx| {
        w.open_item(&schema::table_id("main", "remarks"), window, cx);
    });
    cx.run_until_parked();
    let tab = active_table(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid()).expect("rows");
    let (guessed, declared) =
        grid.read_with(cx, |g, _| (g.is_guessed_link(1), g.is_guessed_link(2)));
    assert!(guessed, "user_id is a guess");
    assert!(!declared, "note_id is declared");
    assert!(cx.debug_bounds("table-link-0-1").is_some());

    let arrow = cx.debug_bounds("table-link-0-1").unwrap().center();
    cx.simulate_click(arrow, gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(tab_labels(&workspace, cx), ["Query 1", "remarks", "users"]);
    let users = active_table(&workspace, cx);
    assert_eq!(
        users.read_with(cx, |tab, _| tab.page())[0][0],
        kagi_core::Value::Int(2),
        "the row it likely means"
    );
}

#[gpui::test]
fn with_its_warning_off_an_unsaved_file_closes_without_asking(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let file = dir.path().join("report.sql");
    std::fs::write(&file, "SELECT 1").unwrap();
    workspace.update_in(cx, |w, window, cx| {
        w.show_file(file, "SELECT 1", window, cx);
    });
    active(&workspace, cx).update(cx, |tab, cx| tab.set_sql("SELECT 2", cx));
    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.close_unsaved = false, cx).unwrap();
    });
    cx.run_until_parked();

    workspace.update_in(cx, |w, window, cx| {
        w.on_tab_event(&TabBarEvent::Close(vec!["query-2".into()]), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(tab_labels(&workspace, cx), ["Query 1"], "closed, unasked");
}

fn relation_names(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |w, cx| {
        w.catalog()
            .read(cx)
            .namespaces
            .iter()
            .flat_map(|ns| ns.tables.iter().map(|t| t.name.clone()))
            .collect()
    })
}

#[gpui::test]
fn dropping_a_table_closes_its_tab_and_emptying_one_reloads_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.drop_objects = false, cx).unwrap();
    });
    let tab = open_users(&workspace, cx);
    assert_eq!(tab.read_with(cx, |tab, _| tab.page()).len(), 2);

    workspace.update_in(cx, |w, window, cx| {
        w.truncate_table("main", "users", window, cx);
    });
    cx.run_until_parked();
    assert!(
        tab.read_with(cx, |tab, _| tab.page()).is_empty(),
        "the open tab shows the table empty"
    );

    workspace.update_in(cx, |w, window, cx| {
        let target = kagi_core::SchemaTarget::Table {
            namespace: "main".into(),
            name: "users".into(),
        };
        w.drop_object(target, window, cx);
    });
    cx.run_until_parked();
    assert!(
        !tab_labels(&workspace, cx).contains(&"users".to_owned()),
        "its tab closed"
    );
    assert_eq!(relation_names(&workspace, cx), ["orders"]);
}

#[gpui::test]
fn a_table_with_unapplied_edits_is_neither_emptied_nor_dropped(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.drop_objects = false, cx).unwrap();
    });
    let tab = open_users(&workspace, cx);
    edit_cell(&tab, 0, 1, "zed", cx);
    workspace.update_in(cx, |w, window, cx| {
        w.truncate_table("main", "users", window, cx);
        let users = kagi_core::SchemaTarget::Table {
            namespace: "main".into(),
            name: "users".into(),
        };
        w.drop_object(users, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |tab, _| tab.page()).len(), 2, "rows kept");
    assert_eq!(relation_names(&workspace, cx), ["orders", "users"]);
}

#[gpui::test]
fn a_drop_waits_for_the_warning(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.update_in(cx, |w, window, cx| {
        let target = kagi_core::SchemaTarget::Table {
            namespace: "main".into(),
            name: "orders".into(),
        };
        w.drop_object(target, window, cx);
    });
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "it asks");
    assert_eq!(relation_names(&workspace, cx), ["orders", "users"]);
}

#[gpui::test]
fn a_new_table_is_created_and_opens(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.update_in(cx, |w, window, cx| w.new_table("main".into(), window, cx));
    cx.run_until_parked();
    cx.simulate_input("items");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(relation_names(&workspace, cx).contains(&"items".to_owned()));
    let tab = active_table(&workspace, cx);
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.table_name().1.to_owned()),
        "items"
    );
}

#[gpui::test]
fn cmd_f_in_the_results_finds_rows_and_esc_shows_them_all(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(&workspace, "SELECT name FROM users", cx);
    let tab = active(&workspace, cx);
    let shown = |cx: &mut VisualTestContext| {
        let grid = tab.read_with(cx, |tab, _| tab.results().expect("rows"));
        grid.read_with(cx, |grid, _| grid.visible_row_count())
    };
    let grid = tab.read_with(cx, |tab, _| tab.results().expect("rows"));
    grid.update_in(cx, |grid, window, cx| {
        grid.focus_handle(cx).focus(window, cx);
    });
    cx.simulate_keystrokes("secondary-f");
    cx.simulate_input("BO");
    cx.run_until_parked();
    assert_eq!(shown(cx), 1, "only bo's row, ignoring case");

    run(&workspace, "SELECT name, note FROM users", cx);
    assert_eq!(shown(cx), 1);

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(shown(cx), 2, "closing shows every row");
}

#[gpui::test]
fn numbers_in_the_results_show_as_a_chart(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    run(
        &workspace,
        "SELECT name, length(name) * 10 AS score FROM users",
        cx,
    );
    let tab = active(&workspace, cx);
    let kind = |cx: &mut VisualTestContext| tab.read_with(cx, |tab, _| tab.charts().shown_kind());
    assert_eq!(kind(cx), None, "the grid shows first");
    tab.update_in(cx, |tab, window, cx| {
        tab.set_chart_view(
            crate::views::workspace::panes::chart_pane::ChartView::Chart,
            window,
            cx,
        );
    });
    assert_eq!(kind(cx), Some(kagi_core::ChartKind::Bar));
    let labels = |cx: &mut VisualTestContext| {
        tab.read_with(cx, |tab, _| tab.charts().categories())
            .unwrap_or_default()
    };
    assert_eq!(labels(cx), ["ana", "bo"]);
    let grid = tab.read_with(cx, |tab, _| tab.results().expect("rows"));
    grid.update(cx, |grid, cx| {
        grid.sort_by(0, ui::SortDirection::Descending, cx);
    });
    cx.run_until_parked();
    assert_eq!(labels(cx), ["bo", "ana"]);
    grid.update(cx, |grid, cx| grid.set_filter("an", cx));
    cx.run_until_parked();
    assert_eq!(labels(cx), ["ana"]);
    grid.update(cx, |grid, cx| {
        grid.set_filter("", cx);
        grid.set_sorts(&[], cx);
    });
    cx.run_until_parked();
    assert_eq!(labels(cx), ["ana", "bo"], "as returned again");
    tab.update_in(cx, |tab, window, cx| {
        tab.set_chart_kind(kagi_core::ChartKind::Pie, window, cx);
    });
    cx.run_until_parked();

    run(&workspace, "SELECT note, id FROM users", cx);
    assert_eq!(kind(cx), Some(kagi_core::ChartKind::Pie));
    run(&workspace, "SELECT name FROM users", cx);
    assert_eq!(kind(cx), None);
}

fn count_users(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    run(workspace, "SELECT count(*) FROM users", cx);
    let tab = active(workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.results().expect("rows"));
    grid.read_with(cx, |grid, _| grid.row(0).expect("a row")[0].to_string())
}

#[gpui::test]
fn a_delete_without_where_waits_for_the_warning(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.update_in(cx, Workspace::new_query_tab);
    run(&workspace, "DELETE FROM users", cx);
    assert!(cx.has_pending_prompt(), "it asks");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(count_users(&workspace, cx), "2", "nothing ran");

    run(&workspace, "DELETE FROM users WHERE id = 1", cx);
    assert!(!cx.has_pending_prompt(), "a WHERE needs no question");

    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.unbounded_writes = false, cx).unwrap();
    });
    run(&workspace, "DELETE FROM users", cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(count_users(&workspace, cx), "0", "turned off, it just runs");
}

#[gpui::test]
fn a_typed_drop_waits_for_the_warning(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.update_in(cx, Workspace::new_query_tab);
    for statement in [
        "DROP TABLE orders",
        "TRUNCATE orders",
        "ALTER TABLE users DROP COLUMN name",
    ] {
        run(&workspace, statement, cx);
        assert!(cx.has_pending_prompt(), "{statement} asks");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
    }
    assert_eq!(relation_names(&workspace, cx), ["orders", "users"]);

    run(&workspace, "DROP TABLE orders", cx);
    cx.simulate_prompt_answer("Run anyway");
    cx.run_until_parked();
    assert_eq!(relation_names(&workspace, cx), ["users"], "agreed, it ran");

    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.drop_objects = false, cx).unwrap();
    });
    run(&workspace, "ALTER TABLE users DROP COLUMN note", cx);
    assert!(!cx.has_pending_prompt(), "turned off, it just runs");
}

#[gpui::test]
fn a_read_only_connection_refuses_changes_and_reads_on(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.read_with(cx, |w, cx| {
        w.session()
            .set_safe_mode(Engine::Sqlite, kagi_core::SafeMode::ReadOnly, cx);
    });
    cx.run_until_parked();
    workspace.update_in(cx, Workspace::new_query_tab);
    run(&workspace, "DELETE FROM users WHERE id = 1", cx);
    assert!(!cx.has_pending_prompt(), "refused, not asked");
    assert_eq!(count_users(&workspace, cx), "2", "reading still works");

    let tab = open_users(&workspace, cx);
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    assert_eq!(grid.read_with(cx, |grid, _| grid.row_count()), 2);
    assert!(!tab.read_with(cx, |tab, _| tab.is_editable()));

    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.drop_objects = false, cx).unwrap();
    });
    workspace.update_in(cx, |w, window, cx| {
        let orders = kagi_core::SchemaTarget::Table {
            namespace: "main".into(),
            name: "orders".into(),
        };
        w.drop_object(orders, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(relation_names(&workspace, cx), ["orders", "users"]);
}

#[gpui::test]
fn a_read_only_connection_refuses_a_restore_before_asking_for_the_file(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.read_with(cx, |w, cx| {
        w.session()
            .set_safe_mode(Engine::Sqlite, kagi_core::SafeMode::ReadOnly, cx);
    });
    workspace.update_in(cx, Workspace::start_restore);
    cx.run_until_parked();
    assert!(!cx.did_prompt_for_new_path() && !cx.has_pending_prompt());
    let titles = cx.update(|window, cx| {
        let root = window.root::<ui::Root>().flatten().expect("a ui Root");
        root.read(cx)
            .toasts()
            .map(|(_, toast)| toast.title().to_string())
            .collect::<Vec<_>>()
    });
    assert_eq!(titles, ["Nothing was restored"]);
}

#[gpui::test]
fn a_connection_that_asks_first_asks_before_any_change(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.read_with(cx, |w, cx| {
        w.session()
            .set_safe_mode(Engine::Sqlite, kagi_core::SafeMode::Ask, cx);
    });
    workspace.update_in(cx, Workspace::new_query_tab);
    run(&workspace, "SELECT * FROM users", cx);
    assert!(!cx.has_pending_prompt(), "reading never asks");
    run(&workspace, "DELETE FROM users WHERE id = 1", cx);
    assert!(cx.has_pending_prompt(), "a change asks");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(count_users(&workspace, cx), "2");
}

#[gpui::test]
fn a_connection_that_approves_runs_a_change_once_the_system_agrees(cx: &mut TestAppContext) {
    use crate::platform::approval::{Approver, Refusal};

    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    workspace.read_with(cx, |w, cx| {
        w.session()
            .set_safe_mode(Engine::Sqlite, kagi_core::SafeMode::Approve, cx);
    });
    workspace.update_in(cx, Workspace::new_query_tab);
    let approver = |answer: Result<(), Refusal>| Approver(std::rc::Rc::new(move || answer.clone()));

    cx.update(|_, cx| cx.set_global(approver(Err("The check was cancelled.".into()))));
    run(&workspace, "DELETE FROM users WHERE id = 1", cx);
    assert!(cx.has_pending_prompt(), "it asks first");
    cx.simulate_prompt_answer("Run");
    cx.run_until_parked();
    let left = if kagi_core::SYSTEM_APPROVAL { "2" } else { "1" };
    assert_eq!(
        count_users(&workspace, cx),
        left,
        "not approved, nothing ran"
    );

    cx.update(|_, cx| cx.set_global(approver(Ok(()))));
    run(&workspace, "DELETE FROM users WHERE id = 2", cx);
    cx.simulate_prompt_answer("Run");
    cx.run_until_parked();
    let left = if kagi_core::SYSTEM_APPROVAL { "1" } else { "0" };
    assert_eq!(count_users(&workspace, cx), left, "approved, it ran");
}

#[gpui::test]
fn a_view_s_definition_is_edited_and_saved_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_seeded(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &["CREATE VIEW names AS SELECT name FROM users"],
        cx,
    );
    let view = DbObject::View {
        namespace: "main".into(),
        name: "names".into(),
    };
    workspace.update_in(cx, |w, window, cx| w.open_object(view.clone(), window, cx));
    cx.run_until_parked();
    let tab = active(&workspace, cx);
    assert_eq!(
        tab.read_with(cx, QueryTab::editor_text),
        "CREATE VIEW names AS SELECT name FROM users;"
    );
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.definition().cloned()),
        Some(view)
    );

    tab.update(cx, |tab, cx| {
        tab.set_sql(
            "CREATE VIEW names AS SELECT upper(name) AS name FROM users;",
            cx,
        );
    });
    assert_eq!(tab.update_in(cx, QueryTab::test_save_definition), None);
    cx.run_until_parked();
    run(&workspace, "SELECT * FROM names ORDER BY name", cx);
    let grid = tab.read_with(cx, |tab, _| tab.results().expect("rows"));
    assert_eq!(
        grid.read_with(cx, |grid, _| grid.row(0).expect("a row")[0].to_string()),
        "ANA",
        "the view now says what was saved"
    );

    tab.update(cx, |tab, cx| {
        tab.set_sql("CREATE VIEW other AS SELECT 1;", cx);
    });
    let refused = tab.update_in(cx, QueryTab::test_save_definition);
    assert!(refused.is_some_and(|why| why.contains("\u{201c}other\u{201d}")));
}

#[gpui::test]
fn an_open_transaction_is_pending_until_committed_or_rolled_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workspace, cx) = open(&dir.path().join("a.db"), cx);
    let offers_commit = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |w, cx| {
            w.palette_commands(cx)
                .iter()
                .any(|c| c.id().as_ref() == "do:commit")
        })
    };
    let pending =
        |cx: &mut VisualTestContext| workspace.read_with(cx, Workspace::has_pending_changes);
    assert!(!offers_commit(cx));
    run(&workspace, "BEGIN", cx);
    run(&workspace, "UPDATE users SET name = 'zed' WHERE id = 1", cx);
    assert!(pending(cx), "closing would lose it");
    assert!(offers_commit(cx));

    cx.simulate_keystrokes("secondary-alt-z");
    cx.run_until_parked();
    assert!(!pending(cx));
    assert_eq!(
        rows(&workspace, "SELECT name FROM users WHERE id = 1", cx),
        [[kagi_core::Value::Text("ana".into())]]
    );

    workspace.update_in(cx, |w, window, cx| {
        w.run_palette_command("do:commit", window, cx);
    });
    cx.run_until_parked();
    assert!(!pending(cx));
}

/**
 * A session whose tables gain a row, put first, each time `arrived` goes
 * up, as a broker's messages arrive.
 */
struct Arriving {
    inner: Box<dyn Session>,
    arrived: std::sync::Arc<Arrived>,
}

#[derive(Default)]
struct Arrived(std::sync::atomic::AtomicU64);

impl kagi_core::Arrivals for Arrived {
    fn count(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Session for Arriving {
    fn canceller(&self) -> std::sync::Arc<dyn kagi_core::Canceller> {
        self.inner.canceller()
    }
    fn arrivals(&self) -> Option<std::sync::Arc<dyn kagi_core::Arrivals>> {
        Some(self.arrived.clone())
    }
    fn catalog(&mut self) -> kagi_core::Result<Catalog> {
        self.inner.catalog()
    }
    fn structure(
        &mut self,
        namespace: Option<&str>,
        table: &str,
    ) -> kagi_core::Result<kagi_core::TableStructure> {
        self.inner.structure(namespace, table)
    }
    fn execute(&mut self, request: &QueryRequest) -> kagi_core::Result<kagi_core::ResultSet> {
        self.inner.execute(request)
    }
    fn browse(
        &mut self,
        request: &kagi_core::BrowseRequest,
    ) -> kagi_core::Result<kagi_core::ResultSet> {
        use kagi_core::Arrivals as _;
        let mut page = self.inner.browse(request)?;
        let arrived = i64::try_from(self.arrived.count()).unwrap();
        for n in 1..=arrived {
            page.rows.insert(
                0,
                vec![
                    kagi_core::Value::Int(100 + n),
                    kagi_core::Value::Text(format!("new {n}")),
                ],
            );
        }
        Ok(page)
    }
    fn count(&mut self, request: &kagi_core::BrowseRequest) -> kagi_core::Result<u64> {
        self.inner.count(request)
    }
    fn apply(
        &mut self,
        target: &kagi_core::EditTarget,
        changes: &[kagi_core::RowChange],
    ) -> kagi_core::Result<u64> {
        self.inner.apply(target, changes)
    }
}

#[gpui::test]
fn a_live_table_follows_arrivals_keeping_the_selected_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let arrived = std::sync::Arc::new(Arrived::default());
    let counter = arrived.clone();
    let (workspace, cx) = open_wrapped(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[],
        move |inner| {
            Box::new(Arriving {
                inner,
                arrived: counter,
            })
        },
        cx,
    );
    let tab = open_users(&workspace, cx);
    let before = page(&tab, cx);
    tab.update(cx, |tab, cx| tab.select_page_row(1, cx));
    assert!(before.len() >= 2, "a few users to pick from");
    // Its value selected in the viewer stays so as the row moves.
    tab.update(cx, TableTab::toggle_values);
    cx.run_until_parked();
    let value = cx.debug_bounds("value-text-0").expect("the value");
    cx.simulate_click(value.center(), gpui::Modifiers::none());
    cx.simulate_keystrokes("secondary-a");
    let picked = before[1].clone();

    let arrive = |cx: &mut VisualTestContext| {
        arrived.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    };
    arrive(cx);
    let after = page(&tab, cx);
    assert_eq!(after.len(), before.len() + 1, "read again");
    assert_eq!(after[0], (101, "new 1".to_owned()));
    assert_eq!(
        tab.read_with(cx, TableTab::selected_page_row),
        Some(2),
        "the same row stays selected, one further down"
    );
    cx.simulate_keystrokes("secondary-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(picked.0.to_string()));
    assert_eq!(after[2], picked);

    tab.update(cx, |tab, _| tab.pause_live());
    arrive(cx);
    assert_eq!(page(&tab, cx).len(), after.len());
    tab.update_in(cx, TableTab::resume_live);
    cx.run_until_parked();
    assert_eq!(page(&tab, cx).len(), after.len() + 1);
}

/**
 * A SQLite session answering a cluster's way: every request gives rows or
 * fails, and it counts how often the schema is read.
 */
struct Cluster(
    Box<dyn Session>,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
);

impl Session for Cluster {
    fn canceller(&self) -> std::sync::Arc<dyn kagi_core::Canceller> {
        self.0.canceller()
    }
    fn catalog(&mut self) -> kagi_core::Result<Catalog> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.0.catalog()
    }
    fn structure(
        &mut self,
        namespace: Option<&str>,
        table: &str,
    ) -> kagi_core::Result<kagi_core::TableStructure> {
        self.0.structure(namespace, table)
    }
    fn execute(&mut self, request: &QueryRequest) -> kagi_core::Result<kagi_core::ResultSet> {
        if request.text.contains("/missing") {
            return Err(kagi_core::Error::Query("no such index".into()));
        }
        self.0.execute(&QueryRequest {
            text: "SELECT 1 AS acknowledged".into(),
            row_limit: None,
        })
    }
    fn browse(
        &mut self,
        request: &kagi_core::BrowseRequest,
    ) -> kagi_core::Result<kagi_core::ResultSet> {
        self.0.browse(request)
    }
    fn count(&mut self, request: &kagi_core::BrowseRequest) -> kagi_core::Result<u64> {
        self.0.count(request)
    }
    fn apply(
        &mut self,
        target: &kagi_core::EditTarget,
        changes: &[kagi_core::RowChange],
    ) -> kagi_core::Result<u64> {
        self.0.apply(target, changes)
    }
}

#[gpui::test]
fn requests_that_change_indices_refresh_the_sidebar_whatever_they_answer(cx: &mut TestAppContext) {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let dir = tempfile::tempdir().unwrap();
    let reads = Arc::new(AtomicUsize::new(0));
    let counted = reads.clone();
    let (workspace, cx) = open_wrapped(
        &dir.path().join("a.db"),
        Kept::in_memory(),
        &[],
        move |session| Box::new(Cluster(session, counted)),
        cx,
    );
    workspace.update_in(cx, |w, window, cx| {
        w.profile.engine = Engine::Elastic;
        w.new_query_tab(window, cx);
    });
    cx.run_until_parked();
    let before = reads.load(Ordering::SeqCst);

    run(&workspace, "GET /orders/_search", cx);
    assert_eq!(
        reads.load(Ordering::SeqCst),
        before,
        "a read changes nothing"
    );

    run(&workspace, "PUT /orders\n\nGET /orders/_search", cx);
    assert_eq!(
        reads.load(Ordering::SeqCst),
        before + 1,
        "rows came back too"
    );

    run(&workspace, "PUT /orders\n\nGET /missing/_search", cx);
    assert!(matches!(state(&workspace, cx), RunState::Failed(_)));
    assert_eq!(
        reads.load(Ordering::SeqCst),
        before + 2,
        "the first stays done"
    );
}
