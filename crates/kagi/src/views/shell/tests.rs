use std::{cell::RefCell, path::Path, rc::Rc};

use gpui::{TestAppContext, VisualTestContext};
use kagi_core::{Engine, MemorySecrets, MemoryStore, QueryRequest, Role};
use kagi_drivers::driver_for;

use super::*;
use crate::views::workspace::Kept;

fn profile(path: &Path, id: &str) -> ConnectionProfile {
    ConnectionProfile {
        group: None,
        id: ConnectionId(id.into()),
        name: id.into(),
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
    }
}

/// A shell knowing the saved profiles `ids` (on one SQLite file holding `orders` and `users`), none connected yet, and the events it emits.
pub(super) fn open<'a>(
    path: &Path,
    ids: &[&str],
    cx: &'a mut TestAppContext,
) -> (
    Entity<Shell>,
    Rc<RefCell<Vec<ShellEvent>>>,
    &'a mut VisualTestContext,
) {
    std::fs::write(path, b"").unwrap();
    let mut session = driver_for(Engine::Sqlite)
        .unwrap()
        .connect(&profile(path, "setup"), None)
        .unwrap();
    for sql in [
        "CREATE TABLE orders (id INTEGER PRIMARY KEY)",
        "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)",
    ] {
        session
            .execute(&QueryRequest {
                text: sql.into(),
                row_limit: None,
            })
            .unwrap();
    }
    let saved: Vec<_> = ids.iter().map(|id| profile(path, id)).collect();
    cx.update(|cx| {
        ui::init(cx);
        // The sidebar's slide has a test of its own.
        cx.set_reduce_motion(true);
        crate::views::workspace::init(cx);
        init(cx);
        crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let (shell, cx) = cx.add_window_view(move |window, cx| {
        let profiles = cx.new(|_| {
            Profiles::open(
                Box::new(MemoryStore::with(saved)),
                Box::new(MemorySecrets::default()),
            )
            .unwrap()
        });
        Shell::new(profiles, window, cx)
    });
    cx.update(|_, cx| {
        cx.subscribe(&shell, move |_, event: &ShellEvent, _| {
            // What the user asked for; the open connections are checked on their own.
            if !matches!(event, ShellEvent::OpenConnections(_)) {
                seen.borrow_mut().push(event.clone());
            }
        })
        .detach();
    });
    (shell, events, cx)
}

fn add(
    shell: &Entity<Shell>,
    path: &Path,
    id: &str,
    database: Option<&str>,
    databases: Option<Databases>,
    roles: Vec<Role>,
    cx: &mut VisualTestContext,
) {
    let mut opened = opened(path, id, Kept::in_memory());
    opened.database = database.map(str::to_owned);
    opened.databases = databases;
    opened.catalog.roles = roles;
    shell.update_in(cx, |shell, window, cx| shell.add(opened, window, cx));
    cx.run_until_parked();
}

/// A session with the file at `path`, as connecting hands it over.
fn opened(path: &Path, id: &str, kept: Kept) -> Opened {
    let profile = profile(path, id);
    let mut session = driver_for(Engine::Sqlite)
        .unwrap()
        .connect(&profile, None)
        .unwrap();
    let catalog = session.catalog().unwrap();
    Opened {
        profile,
        database: None,
        session: LiveSession::new(session),
        catalog,
        databases: None,
        kept,
    }
}

/// Connects with profile `id` and adds its session.
pub(super) fn connect(shell: &Entity<Shell>, path: &Path, id: &str, cx: &mut VisualTestContext) {
    add(shell, path, id, None, None, Vec::new(), cx);
}

/// The connected connections, in the order connected, and the front one.
pub(super) fn connections(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> (Vec<String>, String) {
    shell.read_with(cx, |shell, _| {
        let ids = shell.connected().into_iter().map(|id| id.0).collect();
        let front = shell
            .front
            .as_ref()
            .map_or_default(|front| front.profile.0.clone());
        (ids, front)
    })
}

fn rows(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    shell.read_with(cx, |shell, cx| {
        let tree = shell.tree.read(cx);
        tree.visible_ids()
            .iter()
            .filter_map(|id| tree.item(id).map(|item| item.label().to_string()))
            .collect()
    })
}

/// The strip's tabs as "label (detail)", and the one in front.
fn strip(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> (Vec<String>, String) {
    shell.read_with(cx, |shell, cx| {
        let items = shell
            .front
            .as_ref()
            .map_or_default(|front| shell.strip_items(&front.profile, cx));
        let active = shell.active_tab(cx);
        let front = items
            .iter()
            .find(|item| Some(item.id().to_string()) == active)
            .map_or_default(|item| item.label().to_string());
        let labels = items
            .iter()
            .map(|item| match item.detail_text() {
                Some(detail) => format!("{} ({detail})", item.label()),
                None => item.label().to_string(),
            })
            .collect();
        (labels, front)
    })
}

fn users_item(id: &str) -> String {
    NavId::Session {
        key: WorkspaceKey::primary(ConnectionId(id.into())),
        local: crate::views::workspace::schema::table_id("main", "users"),
    }
    .to_id()
}

#[gpui::test]
fn the_sidebar_lists_every_connection_and_asks_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["shop", "logs"], cx);
    assert_eq!(rows(&shell, cx), ["shop", "logs"], "none open yet");

    let shop = ConnectionId("shop".into());
    let ask = ShellEvent::Connect {
        profile: shop.clone(),
        database: None,
        attempt: 1,
    };
    shell.update(cx, |shell, cx| shell.start_connecting(&shop, cx));
    shell.update(cx, |shell, cx| shell.start_connecting(&shop, cx));
    assert_eq!(*events.borrow(), std::slice::from_ref(&ask), "asked once");
    cx.run_until_parked();
    assert!(cx.debug_bounds("connecting-page").is_some());

    let item = NavId::Connection(shop.clone()).to_id();
    shell.update(cx, |shell, cx| {
        shell
            .tree
            .update(cx, |tree, cx| tree.set_expanded(&item, false, cx));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("connecting-page").is_none(), "given up on");
    shell.update(cx, |shell, cx| {
        assert!(!shell.awaits(1));
        shell.start_connecting(&shop, cx);
        assert!(
            !shell.awaits(1),
            "the first one's late result isn't this one's"
        );
        assert!(shell.awaits(2));
    });

    connect(&shell, &path, "shop", cx);
    assert_eq!(
        rows(&shell, cx),
        ["shop", "Tables", "logs"],
        "open to its folders, which stay closed"
    );
    shell.update(cx, |shell, cx| {
        shell.only_open = true;
        shell.rebuild_tree(cx);
    });
    assert_eq!(rows(&shell, cx), ["shop", "Tables"], "the open ones only");
    shell.update_in(cx, |shell, window, cx| shell.disconnect(&shop, window, cx));
    assert_eq!(
        rows(&shell, cx),
        ["shop", "logs"],
        "none open: every one again"
    );
}

#[gpui::test]
fn home_shows_with_none_open_and_over_a_session_until_closed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    cx.run_until_parked();
    assert!(cx.debug_bounds("home").is_some());
    let closes =
        |shell: &Entity<Shell>, cx: &mut VisualTestContext| shell.update_in(cx, Shell::close_page);
    assert!(!closes(&shell, cx), "nothing under it");

    connect(&shell, &path, "shop", cx);
    assert!(cx.debug_bounds("home").is_none());
    let home = cx.debug_bounds("title-home").expect("Home").center();
    cx.simulate_click(home, gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("home").is_some());
    assert!(closes(&shell, cx), "back to the session");
    cx.run_until_parked();
    assert!(cx.debug_bounds("home").is_none());
}

#[gpui::test]
fn home_lists_every_connection_those_opened_lately_first(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        let mut session = kagi_core::LastSession::default();
        session.opened(&ConnectionId("shop".into()), 1);
        crate::state::last_session::init_in_memory(session, cx);
    });
    let (_, events, cx) = open(&dir.path().join("a.db"), &["logs", "shop"], cx);
    cx.run_until_parked();
    let shop = cx.debug_bounds("home-card-shop").expect("listed");
    let logs = cx.debug_bounds("home-card-logs").expect("listed too");
    assert!(
        shop.left() < logs.left(),
        "the one opened lately comes first"
    );
    let start = cx.debug_bounds("home-start").expect("a new one");
    assert!(start.bottom() < shop.top(), "over the saved ones");
    cx.simulate_click(shop.center(), gpui::Modifiers::none());
    assert_eq!(
        *events.borrow(),
        [ShellEvent::Connect {
            profile: ConnectionId("shop".into()),
            database: None,
            attempt: 1,
        }]
    );
}

#[gpui::test]
fn home_search_narrows_the_connections_and_opens_the_first(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (_, events, cx) = open(&dir.path().join("a.db"), &["shop", "logs"], cx);
    cx.run_until_parked();
    let search = cx.debug_bounds("home-search").expect("shown");
    cx.simulate_click(search.center(), gpui::Modifiers::none());
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().is_empty(), "nothing typed names none");
    cx.simulate_input("LOG");
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-card-logs").is_some());
    assert!(cx.debug_bounds("home-card-shop").is_none());
    assert_eq!(cx.debug_bounds("home-search"), Some(search), "stays put");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("home-card-shop").is_some(), "emptied");
    cx.simulate_input("log");
    cx.simulate_keystrokes("enter");
    assert!(matches!(
        &events.borrow()[..],
        [ShellEvent::Connect { profile, .. }] if profile.0 == "logs"
    ));
}

#[gpui::test]
fn recent_work_on_a_closed_connection_opens_once_it_connects(cx: &mut TestAppContext) {
    use kagi_core::{HistoryItem, SavedTab};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["shop"], cx);
    let shop = ConnectionId("shop".into());
    let key = WorkspaceKey::primary(shop.clone());
    let sql = "select\n 1";
    let run = HistoryItem {
        id: 1,
        sql: sql.into(),
        at: 1,
        duration_ms: None,
        rows: None,
        error: None,
        favourite: false,
        name: None,
    };
    shell.update(cx, |shell, cx| {
        shell.set_recent_work(shop.clone(), vec![run], cx);
    });
    cx.run_until_parked();
    let row = cx.debug_bounds("home-query-select 1").expect("listed");
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    assert_eq!(events.borrow().len(), 1, "connects first");

    connect(&shell, &path, "shop", cx);
    let kept = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, cx| {
            shell
                .workspace(&key)
                .unwrap()
                .read(cx)
                .tabs_to_keep(cx)
                .tabs
        })
    };
    let query = SavedTab::Query {
        text: sql.into(),
        file: None,
    };
    assert_eq!(kept(cx), [query], "in the empty tab, not beside it");

    // Open now, so nothing connects again; the same query isn't opened twice.
    for (sql, tabs) in [(sql, 1), ("select 2", 2)] {
        shell.update_in(cx, |shell, window, cx| {
            shell.open_work(key.clone(), sql.into(), window, cx);
        });
        cx.run_until_parked();
        assert_eq!(kept(cx).len(), tabs);
    }
    assert_eq!(events.borrow().len(), 1);
}

#[gpui::test]
fn a_query_asked_for_waits_for_its_own_session_only(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["shop", "logs"], cx);
    let [shop, logs] = ["shop", "logs"].map(|id| WorkspaceKey::primary(ConnectionId(id.into())));
    let ask = |key: &WorkspaceKey, cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| {
            shell.open_work(key.clone(), "select 1".into(), window, cx);
        });
        cx.run_until_parked();
    };
    let waits = |id: &WorkspaceKey, cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, _| shell.waits_for_work(id))
    };
    ask(&shop, cx);
    ask(&logs, cx);
    shell.update_in(cx, |shell, _, cx| shell.cancel_attempt(&logs, cx));
    cx.run_until_parked();
    assert!(waits(&shop, cx) && !waits(&logs, cx));

    // Tried again from its page it still opens; connected later, for itself, it doesn't.
    let fail = |cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| {
            shell.connect_failed(&shop.profile, None, Some("no".into()), window, cx);
        });
        cx.run_until_parked();
    };
    shell.update_in(cx, |shell, _, cx| shell.start_connecting(&shop.profile, cx));
    fail(cx);
    shell.update_in(cx, |shell, _, cx| shell.start_connecting(&shop.profile, cx));
    assert!(waits(&shop, cx));
    fail(cx);
    shell.update_in(cx, Shell::show_home);
    shell.update_in(cx, |shell, _, cx| shell.start_connecting(&shop.profile, cx));
    assert!(!waits(&shop, cx));

    // On another database: the connection first, then the database's own session.
    let analytics = WorkspaceKey {
        database: Some("analytics".into()),
        ..shop.clone()
    };
    fail(cx);
    events.borrow_mut().clear();
    ask(&analytics, cx);
    connect(&shell, &path, "shop", cx);
    let asked: Vec<_> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Connect { database, .. } => Some(database.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(asked, [None, Some("analytics".into())]);
    // Another of its databases connecting meanwhile takes nothing from it.
    let other = WorkspaceKey {
        database: Some("reporting".into()),
        ..shop.clone()
    };
    shell.update_in(cx, |shell, _, cx| shell.request_connect(other, cx));
    assert!(waits(&analytics, cx), "until the database opens");
}

#[gpui::test]
fn a_form_left_for_another_page_waits_on_the_home_page(cx: &mut TestAppContext) {
    use crate::views::connection_dialog::ConnectionDialog;
    let dir = tempfile::tempdir().unwrap();
    let (shell, _, cx) = open(&dir.path().join("a.db"), &["shop"], cx);
    let form = cx.update(|window, cx| {
        cx.new(|cx| {
            let mut dialog =
                ConnectionDialog::choose_engine(kagi_core::Engine::Postgres, window, cx);
            let url = kagi_core::UrlDraft::parse("postgres://ada@db/shop").unwrap();
            dialog.fill_from_url(&url, window, cx);
            dialog
        })
    });
    shell.update_in(cx, |shell, window, cx| {
        shell.show_form(form.clone(), window, cx);
        shell.show_home(window, cx);
    });
    cx.run_until_parked();
    let row = cx
        .debug_bounds("home-card-New PostgreSQL connection")
        .expect("kept");
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    shell.read_with(cx, |shell, _| {
        assert!(matches!(&shell.page, Page::Form(shown) if *shown == form));
    });
    shell.update_in(cx, |shell, window, cx| {
        assert!(
            !shell.may_quit(|_, _| {}, window, cx),
            "quitting would lose it"
        );
    });
    cx.run_until_parked();
    let (_, why) = cx.pending_prompt().expect("asked");
    assert_eq!(why, "A connection form is not saved. Quitting discards it.");
    cx.simulate_prompt_answer("Cancel");
    shell.update_in(cx, |shell, window, cx| {
        shell.show_home(window, cx);
        assert!(
            !shell.may_quit(|_, _| {}, window, cx),
            "waiting on Home too"
        );
    });
    cx.run_until_parked();
    cx.simulate_prompt_answer("Cancel");
    shell.update_in(cx, |shell, window, cx| {
        shell.show_form(form.clone(), window, cx);
        assert!(shell.close_page(window, cx), "taken by the question");
    });
    cx.run_until_parked();
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    shell.update_in(cx, |shell, window, cx| {
        assert!(matches!(shell.page, Page::Form(_)), "kept");
        shell.close_page(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_prompt_answer("Discard and close");
    cx.run_until_parked();
    shell.update_in(cx, |shell, window, cx| {
        assert!(!matches!(shell.page, Page::Form(_)));
        assert!(shell.left_forms.is_empty(), "closed, it is given up on");
        assert!(shell.may_quit(|_, _| {}, window, cx));
    });

    // Told to discard, it goes on with what asked: an update restarts, not only quits.
    let went_on = std::rc::Rc::new(std::cell::Cell::new(false));
    shell.update_in(cx, |shell, window, cx| {
        shell.show_form(form.clone(), window, cx);
        let went_on = went_on.clone();
        assert!(!shell.may_quit(move |_, _| went_on.set(true), window, cx));
    });
    cx.run_until_parked();
    assert!(!went_on.get());
    cx.simulate_prompt_answer("Discard and close");
    cx.run_until_parked();
    assert!(went_on.get());

    // With the warning off, nothing asks.
    cx.update(|_, cx| {
        crate::state::app_settings::update(|s| s.confirm.discard_form = false, cx).unwrap();
    });
    shell.update_in(cx, |shell, window, cx| {
        shell.show_form(form.clone(), window, cx);
        assert!(shell.may_quit(|_, _| {}, window, cx));
        shell.close_page(window, cx);
        assert!(!matches!(shell.page, Page::Form(_)));
    });
}

#[gpui::test]
fn closing_a_page_goes_back_to_where_it_was_opened(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop", "logs"], cx);
    connect(&shell, &path, "shop", cx);
    let logs = WorkspaceKey::primary(ConnectionId("logs".into()));
    let picker = |window: &mut Window, cx: &mut gpui::Context<Shell>| {
        cx.new(|cx| ConnectionDialog::choose_engine(Engine::Postgres, window, cx))
    };
    shell.update_in(cx, |shell, window, cx| {
        let form = picker(window, cx);
        shell.show_form(form, window, cx);
        shell.close_page(window, cx);
        assert!(matches!(shell.page, Page::Session), "opened over the tabs");

        shell.show_home(window, cx);
        let form = picker(window, cx);
        shell.show_form(form, window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    shell.update_in(cx, |shell, window, cx| {
        assert!(matches!(shell.page, Page::Home), "opened from Home");
        shell.show_settings(None, window, cx);
        shell.close_page(window, cx);
        assert!(matches!(shell.page, Page::Home));
        shell.start_connecting(&logs.profile, cx);
    });
    cx.run_until_parked();
    assert!(shell.read_with(cx, |shell, _| shell.is_connecting(&logs.profile)));
    let cancel = cx.debug_bounds("cancel-connect").expect("Cancel");
    cx.simulate_click(cancel.center(), gpui::Modifiers::none());
    assert!(!shell.read_with(cx, |shell, _| shell.is_connecting(&logs.profile)));
    shell.update_in(cx, |shell, window, cx| {
        assert!(matches!(shell.page, Page::Home), "given up on");
        shell.close_page(window, cx);
        assert!(matches!(shell.page, Page::Session), "Home itself closes");
    });
}

#[gpui::test]
fn the_sessions_shortcuts_work_from_the_home_page(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    connect(&shell, &path, "shop", cx);
    let before = strip(&shell, cx).0.len();
    shell.update_in(cx, Shell::show_home);
    cx.run_until_parked();
    assert!(cx.debug_bounds("home").is_some());
    cx.simulate_keystrokes("secondary-t");
    cx.run_until_parked();
    assert_eq!(strip(&shell, cx).0.len(), before + 1);
    shell.read_with(cx, |shell, _| assert!(shell.shows_session()));

    shell.update_in(cx, Shell::show_home);
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-shift-a");
    cx.run_until_parked();
    shell.read_with(cx, |shell, cx| {
        assert!(shell.shows_session());
        let front = shell.active_workspace().expect("the session").read(cx);
        assert!(front.assistant_pane().is_some());
    });

    let shown = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds("delete-chat").is_some()
    };
    assert!(shown(cx));
    shell.update_in(cx, Shell::show_home);
    assert!(!shown(cx));
    cx.simulate_keystrokes("secondary-shift-a");
    assert!(shown(cx), "not hidden while no one saw it");
    cx.simulate_keystrokes("secondary-shift-a");
    assert!(!shown(cx));
}

#[gpui::test]
fn the_open_only_filter_leaves_groups_as_they_were(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    let filter = |on: bool, cx: &mut VisualTestContext| {
        shell.update(cx, |shell, cx| {
            shell.only_open = on;
            shell.rebuild_tree(cx);
        });
        rows(&shell, cx)
    };
    shell.update(cx, |shell, cx| {
        shell.profiles.update(cx, |profiles, cx| {
            let mut b = profiles.get(&ConnectionId("b".into())).unwrap().clone();
            b.group = Some("Prod".into());
            profiles.save(b, None).unwrap();
            cx.notify();
        });
    });
    cx.run_until_parked();
    let all = rows(&shell, cx);
    assert_eq!(all, ["Prod", "b", "No group", "a", "Tables"]);
    assert_eq!(filter(true, cx), ["a", "Tables"]);
    assert_eq!(filter(false, cx), all, "still open");
    shell.update(cx, |shell, cx| {
        let prod = NavId::Group("Prod".into()).to_id();
        shell
            .tree
            .update(cx, |tree, cx| tree.set_expanded(&prod, false, cx));
    });
    filter(true, cx);
    assert_eq!(filter(false, cx), ["Prod", "No group", "a", "Tables"]);
}

#[gpui::test]
fn closing_a_connection_ends_the_page_of_its_other_database(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    connect(&shell, &path, "shop", cx);
    let key = WorkspaceKey {
        profile: ConnectionId("shop".into()),
        database: Some("analytics".into()),
    };
    shell.update_in(cx, |shell, window, cx| {
        shell.request_connect(key.clone(), cx);
        shell.disconnect(&key.profile, window, cx);
    });
    shell.read_with(cx, |shell, _| assert!(shell.page_attempt().is_none()));
}

#[gpui::test]
fn a_tab_opened_from_behind_a_page_comes_forward(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    connect(&shell, &path, "shop", cx);
    let workspace = shell.read_with(cx, |shell, _| shell.active_workspace().unwrap().clone());
    shell.update_in(cx, Shell::show_home);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.new_query_tab(window, cx);
    });
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| assert!(shell.shows_session()));

    // One already open too.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_history(window, cx);
    });
    shell.update_in(cx, Shell::show_home);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_history(window, cx);
    });
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| assert!(shell.shows_session()));
}

#[gpui::test]
fn escape_closes_settings(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, _, cx) = open(&dir.path().join("a.db"), &["shop"], cx);
    cx.update(|_, cx| crate::views::settings::init(cx));
    shell.update_in(cx, |shell, window, cx| {
        shell.show_settings(None, window, cx);
    });
    cx.run_until_parked();
    // What is searched for first, then the page.
    cx.simulate_input("font");
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |shell, _| {
        assert!(matches!(shell.page, Page::Settings(_)));
    });
    cx.simulate_keystrokes("escape");
    shell.read_with(cx, |shell, _| assert!(matches!(shell.page, Page::Session)));
}

#[gpui::test]
fn settings_takes_the_sidebars_place_until_it_is_asked_for(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, _, cx) = open(&dir.path().join("a.db"), &["shop"], cx);
    cx.update(|_, cx| crate::views::settings::init(cx));
    let show = |cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| {
            shell.show_settings(None, window, cx);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("title-home").is_none(), "no sidebar");
    };
    show(cx);
    cx.simulate_keystrokes("secondary-b");
    cx.run_until_parked();
    assert!(cx.debug_bounds("title-home").is_some(), "the sidebar shows");
    shell.read_with(cx, |shell, _| assert!(matches!(shell.page, Page::Session)));

    show(cx);
    let back = cx.debug_bounds("settings-back").expect("Back");
    cx.simulate_click(back.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| assert!(matches!(shell.page, Page::Session)));
}

#[gpui::test]
fn a_session_opening_meanwhile_leaves_settings_open(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.show_settings(None, window, cx);
    });
    connect(&shell, &path, "shop", cx);
    shell.read_with(cx, |shell, _| {
        assert!(matches!(shell.page, Page::Settings(_)));
    });
    // Asking for something of the session goes back to it.
    shell.update_in(cx, |shell, window, cx| {
        shell.open_nav(&users_item("shop"), window, cx);
    });
    shell.read_with(cx, |shell, _| assert!(shell.shows_session()));
}

#[gpui::test]
fn a_failed_connect_says_why_and_trying_again_asks_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["shop"], cx);
    let shop = ConnectionId("shop".into());
    let key = WorkspaceKey::primary(shop.clone());
    shell.update(cx, |shell, cx| shell.start_connecting(&shop, cx));
    shell.update_in(cx, |shell, window, cx| {
        shell.connect_failed(&shop, None, Some("refused".into()), window, cx);
    });
    shell.read_with(cx, |shell, _| {
        assert_eq!(shell.failed.get(&key).map(String::as_str), Some("refused"));
        assert_eq!(
            shell.page_attempt(),
            Some(&key),
            "its page stays, to say so"
        );
    });
    shell.update(cx, |shell, cx| shell.start_connecting(&shop, cx));
    assert_eq!(events.borrow().len(), 2, "asked again");
    shell.read_with(cx, |shell, _| assert!(shell.failed.is_empty()));
}

#[gpui::test]
fn a_new_connection_comes_to_the_front(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop", "logs"], cx);
    connect(&shell, &path, "shop", cx);
    connect(&shell, &path, "logs", cx);
    assert_eq!(
        connections(&shell, cx),
        (vec!["shop".into(), "logs".into()], "logs".into())
    );
}

#[gpui::test]
fn connecting_again_brings_the_open_one_forward(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop", "logs"], cx);
    connect(&shell, &path, "shop", cx);
    connect(&shell, &path, "logs", cx);
    connect(&shell, &path, "shop", cx);
    assert_eq!(
        connections(&shell, cx),
        (vec!["shop".into(), "logs".into()], "shop".into())
    );
}

#[gpui::test]
fn shortcuts_cycle_through_connections(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b", "c"], cx);
    for id in ["a", "b", "c"] {
        connect(&shell, &path, id, cx);
    }
    // Their keys differ off a Mac.
    let (next, previous) = cx.update(|_, cx| {
        let keys = |id| crate::state::keymap::keys(id, cx).unwrap();
        (keys("next-connection"), keys("previous-connection"))
    });
    cx.simulate_keystrokes(&next);
    assert_eq!(connections(&shell, cx).1, "a", "wraps around");
    cx.simulate_keystrokes(&format!("{previous} {previous}"));
    assert_eq!(connections(&shell, cx).1, "b");
}

#[gpui::test]
fn disconnecting_brings_another_forward_and_the_last_shows_home(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    cx.simulate_keystrokes("secondary-shift-w");
    assert_eq!(connections(&shell, cx), (vec!["a".into()], "a".into()));
    assert_eq!(strip(&shell, cx).0, ["Query 1"], "b's tabs went with it");

    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-shift-w");
    assert_eq!(connections(&shell, cx), (Vec::new(), String::new()));
    assert_eq!(rows(&shell, cx), ["a", "b"], "closed, they stay listed");
    assert!(events.borrow().is_empty());
    cx.run_until_parked();
    assert!(cx.debug_bounds("home").is_some());
}

#[gpui::test]
fn the_open_connections_are_told_as_they_open_and_close(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    let told = Rc::new(RefCell::new(Vec::new()));
    let seen = told.clone();
    cx.update(|_, cx| {
        cx.subscribe(&shell, move |_, event: &ShellEvent, _| {
            if let ShellEvent::OpenConnections(open) = event {
                seen.borrow_mut()
                    .push(open.iter().map(|id| id.0.clone()).collect::<Vec<_>>());
            }
        })
        .detach();
    });
    connect(&shell, &path, "a", cx);
    shell.update(cx, |shell, cx| {
        shell.start_connecting(&ConnectionId("b".into()), cx);
    });
    shell.update_in(cx, |shell, window, cx| {
        shell.connect_failed(&ConnectionId("b".into()), None, None, window, cx);
    });
    connect(&shell, &path, "b", cx);
    connect(&shell, &path, "a", cx);
    cx.simulate_keystrokes("secondary-shift-w");
    cx.run_until_parked();
    assert_eq!(
        *told.borrow(),
        [
            vec!["a"],
            vec!["a", "b"],
            vec!["a"],
            vec!["a", "b"],
            vec!["b"]
        ],
        "a was in front, so a closed"
    );
}

#[gpui::test]
fn opening_a_table_in_the_sidebar_opens_it_in_its_connection(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.open_nav(&users_item("a"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(connections(&shell, cx).1, "a");
    assert_eq!(
        strip(&shell, cx),
        (vec!["Query 1".into(), "users".into()], "users".into()),
        "in a's own strip"
    );
}

#[gpui::test]
fn right_clicking_a_table_offers_to_open_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a"], cx);
    connect(&shell, &path, "a", cx);
    shell.update(cx, |shell, cx| {
        shell
            .tree
            .update(cx, |tree, cx| tree.select(&users_item("a"), cx));
    });
    let row = rows(&shell, cx)
        .iter()
        .position(|label| label == "users")
        .expect("users is shown");
    let selector: &'static str = ["tree-row-0", "tree-row-1", "tree-row-2", "tree-row-3"][row];
    let at = cx.debug_bounds(selector).expect("a tree row").center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.run_until_parked();
    // Enter is a click on key up.
    cx.simulate_keystrokes("down enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    cx.run_until_parked();
    assert_eq!(strip(&shell, cx).1, "users");
}

#[gpui::test]
fn the_search_narrows_the_tree(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a"], cx);
    connect(&shell, &path, "a", cx);
    let search = shell.read_with(cx, |shell, _| shell.search.clone());
    cx.update(|window, cx| {
        let handle = gpui::Focusable::focus_handle(search.read(cx), cx);
        window.focus(&handle, cx);
    });
    cx.simulate_input("ord");
    cx.run_until_parked();
    assert_eq!(rows(&shell, cx), ["a", "Tables", "orders"]);
}

#[gpui::test]
fn locate_selects_the_front_table_and_clears_a_search_that_hides_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a"], cx);
    connect(&shell, &path, "a", cx);
    shell.update(cx, |shell, cx| {
        assert_eq!(shell.front_table_item(cx), None, "a query tab is in front");
    });
    shell.update_in(cx, |shell, window, cx| {
        shell.open_nav(&users_item("a"), window, cx);
        shell.tree.update(cx, |tree, cx| {
            tree.set_filter("ord", cx);
            tree.collapse_all(cx);
        });
    });
    cx.run_until_parked();
    shell.update_in(cx, |shell, window, cx| {
        shell.sidebar_hidden = true;
        shell.run_command("locate-table", window, cx);
        assert!(!shell.sidebar_hidden, "the sidebar shows");
    });
    shell.read_with(cx, |shell, cx| {
        let tree = shell.tree.read(cx);
        let users = users_item("a");
        assert_eq!(tree.current_id().map(AsRef::as_ref), Some(users.as_str()));
        assert!(
            tree.visible_ids().iter().any(|id| id.as_ref() == users),
            "the search is cleared"
        );
    });
}

#[gpui::test]
fn a_server_s_databases_open_their_own_sessions(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["pg"], cx);
    let databases = Databases {
        current: "main".into(),
        names: vec!["main".into(), "other".into()],
    };
    let roles = vec![Role {
        name: "app".into(),
        can_login: true,
        superuser: false,
    }];
    add(&shell, &path, "pg", None, Some(databases), roles, cx);
    assert_eq!(
        rows(&shell, cx),
        ["pg", "main", "other", "Users & roles"],
        "connected, it opens to its databases, which stay closed"
    );
    let pg = ConnectionId("pg".into());
    let main = NavId::Database {
        profile: pg.clone(),
        name: "main".into(),
    }
    .to_id();
    let connection = NavId::Connection(pg).to_id();
    shell.update(cx, |shell, cx| {
        shell.tree.update(cx, |tree, cx| {
            tree.set_expanded(&connection, true, cx);
            tree.set_expanded(&main, true, cx);
        });
    });
    assert_eq!(
        rows(&shell, cx),
        ["pg", "main", "Tables", "other", "Users & roles"]
    );

    let other = NavId::Database {
        profile: ConnectionId("pg".into()),
        name: "other".into(),
    }
    .to_id();
    shell.update(cx, |shell, cx| {
        shell
            .tree
            .update(cx, |tree, cx| tree.set_expanded(&other, true, cx));
    });
    assert_eq!(
        *events.borrow(),
        [ShellEvent::Connect {
            profile: ConnectionId("pg".into()),
            database: Some("other".into()),
            attempt: 1,
        }]
    );
    add(&shell, &path, "pg", Some("other"), None, Vec::new(), cx);
    let shown = rows(&shell, cx);
    assert_eq!(
        shown.iter().filter(|label| *label == "Tables").count(),
        2,
        "both databases' folders: {shown:?}"
    );
    assert_eq!(
        strip(&shell, cx).0,
        ["Query 1 (main)", "Query 1 (other)"],
        "one connection's strip, each tab marked with its database"
    );
    shell.read_with(cx, |shell, _| {
        assert_eq!(
            shell.front,
            Some(WorkspaceKey {
                profile: ConnectionId("pg".into()),
                database: Some("other".into())
            })
        );
    });
    assert_eq!(connections(&shell, cx).0, ["pg"], "one connection");
}

#[gpui::test]
fn the_palette_switches_to_open_connections_and_asks_for_others(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["a", "b", "c"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    let run = |id: &str, cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| shell.run_command(id, window, cx));
    };
    run("connection:a", cx);
    assert_eq!(connections(&shell, cx).1, "a");
    assert!(events.borrow().is_empty());
    run("connection:c", cx);
    run(NEW_CONNECTION, cx);
    assert_eq!(
        *events.borrow(),
        vec![
            ShellEvent::Connect {
                profile: ConnectionId("c".into()),
                database: None,
                attempt: 1,
            },
            ShellEvent::NewConnection(NewFrom::Picker)
        ]
    );
}

#[gpui::test]
fn the_palette_opens_tables_switches_tabs_and_runs_actions(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    connect(&shell, &path, "shop", cx);
    let commands: Vec<String> = shell.read_with(cx, |shell, cx| {
        shell
            .active_workspace()
            .unwrap()
            .read(cx)
            .palette_commands(cx)
            .iter()
            .map(|c| c.id().to_string())
            .collect()
    });
    let table = commands
        .iter()
        .find(|id| id.starts_with("table:"))
        .expect("the table is listed")
        .clone();
    assert!(commands.iter().any(|id| id == "tab:query-1"));
    assert!(commands.iter().any(|id| id == "do:history"));

    let run = |id: &str, cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| shell.run_command(id, window, cx));
        cx.run_until_parked();
    };
    run(&table, cx);
    assert_eq!(
        strip(&shell, cx),
        (vec!["Query 1".into(), "orders".into()], "orders".into())
    );
    run("tab:query-1", cx);
    assert_eq!(strip(&shell, cx).1, "Query 1");
    run("do:history", cx);
    assert_eq!(strip(&shell, cx).1, "History");
}

#[gpui::test]
fn a_session_arriving_after_its_connection_closed_is_dropped(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["pg"], cx);
    let databases = Databases {
        current: "main".into(),
        names: vec!["main".into(), "other".into()],
    };
    add(&shell, &path, "pg", None, Some(databases), Vec::new(), cx);
    cx.simulate_keystrokes("secondary-shift-w");
    add(&shell, &path, "pg", Some("other"), None, Vec::new(), cx);
    assert_eq!(connections(&shell, cx), (Vec::new(), String::new()));
    shell.read_with(cx, |shell, _| assert!(shell.sessions.is_empty()));
    assert!(events.borrow().is_empty(), "nothing reconnects");
}

#[gpui::test]
fn moving_a_tab_in_the_strip_moves_it_in_its_session(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a"], cx);
    connect(&shell, &path, "a", cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.open_nav(&users_item("a"), window, cx);
    });
    cx.run_until_parked();
    let users = shell.read_with(cx, |shell, _| shell.tab_order[1].clone());
    shell.update_in(cx, |shell, window, cx| {
        shell.on_tab_event(
            &TabBarEvent::Move {
                id: users.into(),
                to: 0,
            },
            window,
            cx,
        );
    });
    let own: Vec<String> = shell.read_with(cx, |shell, cx| {
        shell
            .active_workspace()
            .unwrap()
            .read(cx)
            .tab_list()
            .items()
            .iter()
            .map(|item| item.label().to_string())
            .collect()
    });
    assert_eq!(own, ["users", "Query 1"], "saved in this order");
    assert_eq!(strip(&shell, cx).0, ["users", "Query 1"]);
}

#[gpui::test]
fn a_new_group_holds_its_connections_and_starts_open(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    shell.update(cx, |shell, cx| {
        shell.profiles.update(cx, |profiles, cx| {
            let mut a = profiles.get(&ConnectionId("a".into())).unwrap().clone();
            a.group = Some("Prod".into());
            profiles.save(a, None).unwrap();
            cx.notify();
        });
    });
    cx.run_until_parked();
    assert_eq!(
        rows(&shell, cx),
        ["Prod", "a", "Tables", "No group", "b", "Tables"]
    );
}

#[gpui::test]
fn cmd_e_and_cmd_backspace_ask_to_edit_and_delete_the_current_connection(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["a"], cx);
    connect(&shell, &path, "a", cx);
    let tree = shell.read_with(cx, |shell, _| shell.tree.clone());
    let a = NavId::Connection(ConnectionId("a".into())).to_id();
    tree.update_in(cx, |tree, window, cx| {
        tree.select(&a, cx);
        window.focus(&gpui::Focusable::focus_handle(tree, cx), cx);
    });
    cx.simulate_keystrokes("secondary-e secondary-backspace");
    assert_eq!(
        *events.borrow(),
        [
            ShellEvent::EditConnection(ConnectionId("a".into())),
            ShellEvent::DeleteConnection(ConnectionId("a".into()))
        ]
    );
}

#[gpui::test]
fn deleting_disconnects_first(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    let a = ConnectionId("a".into());
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.connected_state(&a, cx), Connected::No);
    });
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    shell.read_with(cx, |shell, cx| {
        assert_eq!(shell.connected_state(&a, cx), Connected::Yes);
    });
    shell.update_in(cx, |shell, window, cx| shell.disconnect(&a, window, cx));
    assert_eq!(connections(&shell, cx), (vec!["b".into()], "b".into()));
    assert_eq!(strip(&shell, cx).0, ["Query 1"], "a's tabs went with it");
}

#[gpui::test]
fn each_connection_keeps_its_own_tabs(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.open_nav(&users_item("a"), window, cx);
    });
    connect(&shell, &path, "b", cx);
    assert_eq!(
        strip(&shell, cx),
        (vec!["Query 1".into()], "Query 1".into())
    );

    shell.update_in(cx, |shell, window, cx| {
        shell.activate_profile(&ConnectionId("a".into()), window, cx);
    });
    assert_eq!(connections(&shell, cx).1, "a");
    assert_eq!(
        strip(&shell, cx),
        (vec!["Query 1".into(), "users".into()], "users".into())
    );
}

#[gpui::test]
fn closing_a_connection_s_last_tab_keeps_it_in_front(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    let b_tab = shell.read_with(cx, |shell, _| shell.tab_order[1].clone());
    shell.update_in(cx, |shell, window, cx| {
        shell.on_tab_event(&TabBarEvent::Close(vec![b_tab.into()]), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(connections(&shell, cx).1, "b", "a's tabs aren't b's");
    assert_eq!(strip(&shell, cx), (Vec::new(), String::new()));

    shell.update_in(cx, |shell, window, cx| {
        shell.activate_profile(&ConnectionId("a".into()), window, cx);
    });
    assert_eq!(strip(&shell, cx).0, ["Query 1"]);
}

#[gpui::test]
fn double_clicking_a_connection_brings_it_forward_without_opening_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["a", "b", "c"], cx);
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    let confirm = |id: &str, cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| shell.open_nav(id, window, cx));
    };
    confirm(&NavId::Connection(ConnectionId("a".into())).to_id(), cx);
    assert_eq!(connections(&shell, cx).1, "a", "a comes forward");
    assert_eq!(
        rows(&shell, cx),
        ["a", "Tables", "b", "Tables", "c"],
        "nothing more opens"
    );

    confirm(&NavId::Connection(ConnectionId("c".into())).to_id(), cx);
    assert_eq!(
        *events.borrow(),
        [ShellEvent::Connect {
            profile: ConnectionId("c".into()),
            database: None,
            attempt: 1,
        }]
    );
    assert_eq!(rows(&shell, cx), ["a", "Tables", "b", "Tables", "c"]);
}

#[gpui::test]
fn the_sidebar_marks_the_connection_in_front(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    let strong = |cx: &mut VisualTestContext| -> Vec<String> {
        shell.read_with(cx, |shell, cx| {
            let tree = shell.tree.read(cx);
            tree.visible_ids()
                .iter()
                .filter_map(|id| tree.item(id))
                .filter(|item| item.is_strong())
                .map(|item| item.label().to_string())
                .collect()
        })
    };
    assert_eq!(strong(cx), Vec::<String>::new());
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    assert_eq!(strong(cx), ["b"]);
    shell.update_in(cx, |shell, window, cx| {
        shell.activate_profile(&ConnectionId("a".into()), window, cx);
    });
    assert_eq!(strong(cx), ["a"]);
    cx.simulate_keystrokes("secondary-shift-w");
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-shift-w");
    assert_eq!(strong(cx), Vec::<String>::new(), "none once all are closed");
}

#[gpui::test]
fn a_colored_connection_marks_its_sidebar_row(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a", "b"], cx);
    shell.update(cx, |shell, cx| {
        shell.profiles.update(cx, |profiles, cx| {
            let red = ConnectionProfile {
                color: Some(kagi_core::ConnectionColor::Red),
                ..profile(&path, "b")
            };
            profiles.save(red, None).unwrap();
            cx.notify();
        });
    });
    connect(&shell, &path, "a", cx);
    connect(&shell, &path, "b", cx);
    let accents = shell.read_with(cx, |shell, cx| {
        let tree = shell.tree.read(cx);
        tree.visible_ids()
            .iter()
            .filter_map(|id| tree.item(id))
            .filter_map(|item| {
                item.accent_color()
                    .map(|color| (item.label().to_string(), color))
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(accents, [("b".to_owned(), ui::theme::LabelColor::Red)]);
}

#[gpui::test]
fn cmd_shift_r_reads_the_front_schema_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    // Nothing in front: nothing to read, and no harm.
    cx.simulate_keystrokes("secondary-shift-r");
    connect(&shell, &path, "shop", cx);
    let tables = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |shell, cx| {
            let workspace = shell.active_workspace().expect("shop in front").read(cx);
            workspace.catalog().read(cx).namespaces[0].tables.len()
        })
    };
    assert_eq!(tables(cx), 2);
    // Another client adds a table.
    driver_for(Engine::Sqlite)
        .unwrap()
        .connect(&profile(&path, "other"), None)
        .unwrap()
        .execute(&QueryRequest {
            text: "CREATE TABLE notes (id INTEGER PRIMARY KEY)".into(),
            row_limit: None,
        })
        .unwrap();
    cx.simulate_keystrokes("secondary-shift-r");
    cx.run_until_parked();
    assert_eq!(tables(cx), 3, "the new table is read");
}

/**
 * The title bar is a drag area: its controls, even disabled ones, keep presses and double-clicks to themselves.
 * The test window panics on a window move or zoom, so reaching the bar would fail the test.
 */
#[gpui::test]
fn the_title_bar_s_controls_neither_drag_nor_zoom_the_window(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (_shell, _, cx) = open(&dir.path().join("a.db"), &["a"], cx);
    let center = |selector: &'static str, cx: &mut VisualTestContext| {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
            .center()
    };
    for selector in ["title-actions", "title-end"] {
        // The last button of each does nothing here; Find would open the palette.
        let bounds = cx.debug_bounds(selector).expect("drawn");
        let at = gpui::point(bounds.right() - gpui::px(8.), bounds.center().y);
        for click_count in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent {
                position: at,
                button: gpui::MouseButton::Left,
                modifiers: gpui::Modifiers::none(),
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                position: at,
                button: gpui::MouseButton::Left,
                modifiers: gpui::Modifiers::none(),
                click_count,
            });
        }
    }
    // A click on the pill opens the palette; pressing and moving is enough.
    for selector in ["title-actions", "title-end", "title-connection"] {
        let at = center(selector, cx);
        cx.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(
            at + gpui::point(gpui::px(4.), gpui::px(0.)),
            Some(gpui::MouseButton::Left),
            gpui::Modifiers::none(),
        );
        cx.simulate_event(gpui::MouseUpEvent {
            position: gpui::point(gpui::px(-10.), gpui::px(-10.)),
            button: gpui::MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
        });
    }
}

#[gpui::test]
fn the_sidebar_comes_back_as_wide_as_it_was_dragged(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point, px};
    let dir = tempfile::tempdir().unwrap();
    let (shell, _, cx) = open(&dir.path().join("a.db"), &["shop"], cx);
    cx.run_until_parked();
    let handle = "resizable-handle-0";
    let start = cx.debug_bounds(handle).expect("a handle").center();
    let (button, none) = (MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_down(start, button, none);
    for dx in [20., 60., 100.] {
        cx.simulate_mouse_move(start + point(px(dx), px(0.)), button, none);
    }
    cx.simulate_mouse_up(start + point(px(100.), px(0.)), button, none);
    cx.run_until_parked();
    let dragged = cx.debug_bounds(handle).expect("a handle").center().x;

    shell.update_in(cx, Shell::toggle_sidebar);
    cx.run_until_parked();
    assert!(cx.debug_bounds(handle).is_none(), "hidden");
    shell.update_in(cx, Shell::toggle_sidebar);
    cx.run_until_parked();
    let shown = cx.debug_bounds(handle).expect("shown again").center().x;
    assert!(
        (shown - dragged).abs() < px(1.),
        "as wide as dragged ({dragged:?}), not the default ({shown:?})"
    );
}

#[gpui::test]
fn the_title_bar_s_safe_mode_menu_asks_for_another_mode(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, events, cx) = open(&path, &["shop"], cx);
    connect(&shell, &path, "shop", cx);
    cx.run_until_parked();
    events.borrow_mut().clear();
    let at = cx
        .debug_bounds("title-safe-mode")
        .expect("the front connection's safe mode is shown")
        .center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    // Off is checked and can't be picked again; the next one is Ask.
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(
        *events.borrow(),
        [ShellEvent::SetSafeMode {
            id: ConnectionId("shop".into()),
            mode: SafeMode::Ask,
        }]
    );
}

#[gpui::test]
fn the_title_bar_s_more_menu_opens_the_history(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    connect(&shell, &path, "shop", cx);
    cx.run_until_parked();
    let at = cx.debug_bounds("title-more").expect("drawn").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    let tab = shell.read_with(cx, Shell::active_tab);
    let tab = tab.expect("a tab in front");
    assert!(tab.ends_with("history"), "{tab}");
}

#[gpui::test]
fn the_title_bar_offers_an_update_once_one_is_found(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (_, _, cx) = open(&dir.path().join("a.db"), &["shop"], cx);
    cx.run_until_parked();
    assert!(cx.debug_bounds("title-update").is_none(), "none found yet");
    cx.update(|_, cx| crate::platform::updater::preview_offer(cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("title-update").is_some());
}

#[gpui::test]
fn cmd_b_shows_the_sidebar_again_after_hiding_it_from_the_tree(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    connect(&shell, &path, "shop", cx);
    cx.run_until_parked();
    // The cursor is in the sidebar's tree, which hiding removes.
    shell.update_in(cx, |shell, window, cx| {
        gpui::Focusable::focus_handle(shell.tree.read(cx), cx).focus(window, cx);
    });
    cx.simulate_keystrokes("secondary-b");
    cx.run_until_parked();
    assert!(shell.read_with(cx, |shell, _| shell.sidebar_hidden()));
    cx.simulate_keystrokes("secondary-b");
    cx.run_until_parked();
    assert!(
        !shell.read_with(cx, |shell, _| shell.sidebar_hidden()),
        "shown again"
    );
}

/// The system draws them on macOS, so this only bites where the bar does.
#[gpui::test]
fn hiding_the_sidebar_keeps_the_window_s_buttons(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, _, cx) = open(&dir.path().join("a.db"), &["a"], cx);
    let drawn = |cx: &mut VisualTestContext| {
        [
            "ui-window-minimize",
            "ui-window-maximize",
            "ui-window-close",
        ]
        .map(|button| cx.debug_bounds(button).is_some())
    };
    let beside = drawn(cx);
    if cfg!(target_os = "windows") {
        assert_eq!(beside, [true; 3]);
    }
    shell.update_in(cx, Shell::toggle_sidebar);
    cx.run_until_parked();
    assert!(shell.read_with(cx, |shell, _| shell.sidebar_hidden()));
    assert_eq!(drawn(cx), beside);
}

#[gpui::test]
fn the_sidebar_slides_away_and_home_has_a_key(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    connect(&shell, &path, "shop", cx);
    cx.update(|_, cx| cx.set_reduce_motion(false));
    cx.simulate_keystrokes("secondary-b");
    cx.run_until_parked();
    assert!(shell.read_with(cx, |shell, _| shell.sidebar_hidden()));
    assert!(cx.debug_bounds("sidebar-slide").is_some(), "on its way");
    assert!(cx.debug_bounds("title-home").is_some(), "its buttons stay");

    std::thread::sleep(std::time::Duration::from_millis(250));
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(cx.debug_bounds("sidebar-slide").is_none(), "gone");
    assert!(cx.debug_bounds("title-home").is_some());

    let home = cx.update(|_, cx| crate::state::keymap::keys("home", cx).unwrap());
    cx.simulate_keystrokes(&home);
    shell.read_with(cx, |shell, _| assert!(matches!(shell.page, Page::Home)));
}

#[gpui::test]
fn cmd_b_works_before_any_connection_opens(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (shell, _, cx) = open(&dir.path().join("a.db"), &["shop"], cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-b");
    cx.run_until_parked();
    assert!(shell.read_with(cx, |shell, _| shell.sidebar_hidden()));
}

#[gpui::test]
fn double_clicking_a_folder_opens_and_closes_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["a"], cx);
    connect(&shell, &path, "a", cx);
    let tables = shell.read_with(cx, |shell, cx| {
        let tree = shell.tree.read(cx);
        tree.visible_ids()
            .into_iter()
            .find(|id| tree.item(id).is_some_and(|item| item.label() == "Tables"))
            .expect("a Tables folder")
    });
    let confirm = |cx: &mut VisualTestContext| {
        shell.update_in(cx, |shell, window, cx| shell.open_nav(&tables, window, cx));
        cx.run_until_parked();
    };
    confirm(cx);
    assert_eq!(
        rows(&shell, cx),
        ["a", "Tables", "orders", "users"],
        "opened"
    );
    confirm(cx);
    assert_eq!(rows(&shell, cx), ["a", "Tables"], "closed again");
}

#[gpui::test]
fn a_connection_opened_again_brings_its_tabs_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    let connect = |cx: &mut VisualTestContext| {
        let tabs = ["SELECT 1", "SELECT 2"].map(|text| kagi_core::SavedTab::Query {
            text: text.into(),
            file: None,
        });
        let kept = crate::views::workspace::tests::kept_tabs(kagi_core::SavedTabs {
            tabs: tabs.into(),
            ..kagi_core::SavedTabs::default()
        });
        let opened = opened(&path, "shop", kept);
        shell.update_in(cx, |shell, window, cx| shell.add(opened, window, cx));
        cx.run_until_parked();
        strip(&shell, cx).0.len()
    };
    assert_eq!(connect(cx), 1, "a run starts afresh");
    shell.update_in(cx, |shell, window, cx| {
        shell.disconnect(&ConnectionId("shop".into()), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(connect(cx), 2, "closed in this run, they come back");
}

#[gpui::test]
fn a_connection_opening_leaves_the_keyboard_to_settings(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.db");
    let (shell, _, cx) = open(&path, &["shop"], cx);
    shell.update_in(cx, |shell, window, cx| {
        shell.show_settings(None, window, cx);
    });
    cx.run_until_parked();
    let before = cx.update(|window, cx| window.focused(cx)).expect("focused");
    connect(&shell, &path, "shop", cx);
    assert_eq!(cx.update(|window, cx| window.focused(cx)), Some(before));
}
