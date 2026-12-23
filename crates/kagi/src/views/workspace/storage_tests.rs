//! A workspace on object storage, over the made-up endpoint.

use gpui::{TestAppContext, VisualTestContext};
use kagi_core::{ConnectionId, Engine, ObjectStore};

use super::*;
use crate::dev::fake_s3::{BUCKET, FakeS3};
use crate::views::workspace::tabs::table_tab::TableTab;

fn open<'a>(
    keys: &[&str],
    cx: &'a mut TestAppContext,
) -> (FakeS3, Entity<TableTab>, &'a mut VisualTestContext) {
    let (fake, _, tab, cx) = open_in(keys, cx);
    (fake, tab, cx)
}

fn open_in<'a>(
    keys: &[&str],
    cx: &'a mut TestAppContext,
) -> (
    FakeS3,
    Entity<Workspace>,
    Entity<TableTab>,
    &'a mut VisualTestContext,
) {
    let objects = keys
        .iter()
        .map(|key| ((*key).to_owned(), b"x".to_vec()))
        .collect();
    open_with(objects, cx)
}

fn open_with(
    objects: Vec<(String, Vec<u8>)>,
    cx: &mut TestAppContext,
) -> (
    FakeS3,
    Entity<Workspace>,
    Entity<TableTab>,
    &mut VisualTestContext,
) {
    let fake = FakeS3::serve(objects).unwrap();
    let profile = ConnectionProfile {
        group: None,
        id: ConnectionId("s3".into()),
        name: "storage".into(),
        engine: Engine::S3,
        host: fake.url().to_owned(),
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
        database_type: Some("MinIO".into()),
        mqtt: None,
        nats: None,
        kafka: None,
        object_store: Some(ObjectStore {
            region: "us-east-1".into(),
            path_style: true,
        }),
    };
    let mut session = kagi_drivers::connect(&profile, None).unwrap();
    let catalog = session.catalog().unwrap();
    let live = LiveSession::new(session);
    cx.update(|cx| {
        ui::init(cx);
        init(cx);
        // Saving edits doesn't ask, so the deletes run at once.
        let mut settings = kagi_core::Settings::default();
        settings.confirm.save_edits = false;
        crate::state::app_settings::init_in_memory(settings, cx);
    });
    let mut workspace = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view =
            cx.new(|cx| Workspace::new(profile, live, &catalog, Kept::in_memory(), window, cx));
        workspace = Some(view.clone());
        ui::Root::new(view, window, cx)
    });
    let workspace = workspace.expect("the window opened");
    let id = schema::table_id(BUCKET, "objects");
    workspace.update_in(cx, |w, window, cx| w.open_item(&id, window, cx));
    cx.run_until_parked();
    let Some(TabView::Table(tab)) = workspace.read_with(cx, |w, _| w.active_tab().cloned()) else {
        panic!("the objects are in front");
    };
    (fake, workspace, tab, cx)
}

fn title(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |w, _| {
        let id = w.tabs.active().expect("a tab in front").to_string();
        w.tabs
            .items()
            .iter()
            .find(|item| item.id().as_ref() == id)
            .map_or_default(|item| item.label().to_string())
    })
}

#[gpui::test]
fn a_bucket_browses_as_folders_named_in_its_tab(cx: &mut TestAppContext) {
    let (_fake, workspace, tab, cx) = open_in(&["a.txt", "docs/one.txt", "docs/deep/two.txt"], cx);
    assert_eq!(title(&workspace, cx), BUCKET);
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.page_summary()).as_deref(),
        Some("1 folder \u{b7} 1 file \u{b7} 1 B")
    );
    tab.update_in(cx, |tab, window, cx| tab.test_open_row(0, window, cx));
    cx.run_until_parked();
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.column_texts("path")),
        ["docs/deep/", "docs/one.txt"]
    );
    assert_eq!(title(&workspace, cx), format!("{BUCKET}/docs/"));
    assert!(!tab.read_with(cx, |tab, _| tab.filter_is_open()));
    tab.update_in(cx, |tab, window, cx| tab.test_open_row(0, window, cx));
    cx.run_until_parked();
    assert_eq!(title(&workspace, cx), format!("{BUCKET}/docs/deep/"));
    tab.update_in(cx, |tab, window, cx| tab.test_open_folder("", window, cx));
    cx.run_until_parked();
    assert_eq!(title(&workspace, cx), BUCKET);
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.column_texts("path")),
        ["docs/", "a.txt"]
    );
    assert_eq!(
        workspace.read_with(cx, |w, cx| crate::views::workspace::relation_count(
            w.catalog().read(cx),
            Engine::S3
        )),
        "2 buckets",
        "the made-up endpoint's two"
    );
}

#[gpui::test]
fn objects_are_only_deleted_and_a_folder_asks_first(cx: &mut TestAppContext) {
    let (fake, tab, cx) = open(&["a.txt", "docs/one.txt", "docs/two.txt"], cx);
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.column_texts("path")),
        ["docs/", "a.txt"]
    );
    assert_eq!(tab.read_with(cx, |tab, _| tab.edits_cells()), Some(false));

    tab.update(cx, |tab, cx| tab.test_delete_rows(&[0], cx));
    tab.update_in(cx, TableTab::test_apply);
    assert!(cx.has_pending_prompt(), "a folder's delete asks");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(fake.keys(), ["a.txt", "docs/one.txt", "docs/two.txt"]);

    tab.update_in(cx, TableTab::test_apply);
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert_eq!(fake.keys(), ["a.txt"], "everything in the folder");
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.column_texts("path")),
        ["a.txt"],
        "read again"
    );

    tab.update(cx, |tab, cx| tab.test_delete_rows(&[0], cx));
    tab.update_in(cx, TableTab::test_apply);
    assert!(!cx.has_pending_prompt());
    cx.run_until_parked();
    assert_eq!(fake.keys(), Vec::<String>::new());
}

#[gpui::test]
fn a_delete_refused_part_way_shows_what_is_left(cx: &mut TestAppContext) {
    let (fake, tab, cx) = open(&["a/x.txt", "locked/y.txt"], cx);
    tab.update(cx, |tab, cx| tab.test_delete_rows(&[0, 1], cx));
    tab.update_in(cx, TableTab::test_apply);
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert_eq!(fake.keys(), ["locked/y.txt"], "a/ went before the refusal");
    assert_eq!(
        tab.read_with(cx, |tab, _| (
            tab.column_texts("path"),
            tab.has_pending_changes()
        )),
        (vec!["locked/".to_owned()], false),
        "read again, nothing pending"
    );
}

#[gpui::test]
fn a_folder_downloads_into_the_folder_picked(cx: &mut TestAppContext) {
    let (_fake, tab, cx) = open(&["a.txt", "docs/one.txt", "docs/deep/two.txt"], cx);
    let dir = tempfile::tempdir().unwrap();
    let place = dir.path().to_path_buf();
    tab.update_in(cx, |tab, window, cx| tab.test_download(&[0, 1], window, cx));
    cx.simulate_path_prompt_response(move |_| Some(vec![place]));
    cx.run_until_parked();
    // The dialog polls the transfer on a timer until it ends.
    for _ in 0..50 {
        if dir.path().join("docs/deep/two.txt").exists() && dir.path().join("a.txt").exists() {
            break;
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
    }
    assert_eq!(std::fs::read(dir.path().join("a.txt")).unwrap(), b"x");
    assert_eq!(
        std::fs::read(dir.path().join("docs/one.txt")).unwrap(),
        b"x"
    );
    assert!(dir.path().join("docs/deep/two.txt").exists());

    let file = dir.path().join("renamed.txt");
    let chosen = file.clone();
    tab.update_in(cx, |tab, window, cx| tab.test_download(&[1], window, cx));
    cx.simulate_new_path_selection(move |_| Some(chosen));
    for _ in 0..50 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
        if file.exists() {
            break;
        }
    }
    assert_eq!(std::fs::read(&file).unwrap(), b"x");
}

#[gpui::test]
fn files_upload_into_the_folder_shown_asking_before_replacing(cx: &mut TestAppContext) {
    let (fake, tab, cx) = open(&["a.txt", "docs/one.txt"], cx);
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    std::fs::write(&old, b"again").unwrap();
    std::fs::write(&new, b"new").unwrap();
    let picked = vec![old, new];

    tab.update_in(cx, TableTab::test_upload);
    cx.simulate_path_prompt_response(move |_| Some(picked));
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "a.txt is there: asked");
    cx.simulate_prompt_answer("Replace");
    for _ in 0..50 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(100));
        cx.run_until_parked();
        if fake.keys().contains(&"b.txt".to_owned()) {
            break;
        }
    }
    assert_eq!(fake.keys(), ["a.txt", "b.txt", "docs/one.txt"]);
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.column_texts("path")),
        ["docs/", "a.txt", "b.txt"],
        "read again"
    );
}

#[gpui::test]
fn a_new_folder_is_made_in_the_folder_shown(cx: &mut TestAppContext) {
    let (fake, tab, cx) = open(&["a.txt"], cx);
    tab.update_in(cx, TableTab::test_new_folder);
    cx.run_until_parked();
    cx.simulate_input("drafts");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(fake.keys(), ["a.txt", "drafts/"]);
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.column_texts("path")),
        ["drafts/", "a.txt"],
        "read again"
    );
}

#[gpui::test]
fn stop_ends_a_folder_delete_between_batches(cx: &mut TestAppContext) {
    let keys: Vec<String> = (0..2500).map(|n| format!("big/{n:04}.txt")).collect();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    let (fake, tab, cx) = open(&keys, cx);
    /*
     * Stop, as its button does, once the first batch went and before the
     * next is listed: the save holds the session then.
     */
    let session = tab.read_with(cx, |tab, _| tab.live_session());
    fake.after_delete(move || {
        let run = session.running().expect("the save runs");
        session.cancel_blocking(run).unwrap();
    });
    tab.update(cx, |tab, cx| tab.test_delete_rows(&[0], cx));
    tab.update_in(cx, TableTab::test_apply);
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    assert_eq!(fake.keys().len(), 1500, "one batch went, then it stopped");
    assert_eq!(
        tab.read_with(cx, |tab, _| (
            tab.column_texts("path"),
            tab.has_pending_changes(),
            tab.is_saving()
        )),
        (vec!["big/".to_owned()], false, false),
        "read again: the folder, with what is left"
    );
}

#[gpui::test]
fn a_file_double_clicked_previews_and_esc_closes_it(cx: &mut TestAppContext) {
    let (_fake, _workspace, tab, cx) = open_in(&["a.txt", "docs/one.txt"], cx);
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.column_texts("path")),
        ["docs/", "a.txt"]
    );
    tab.update_in(cx, |tab, window, cx| {
        tab.focus(window, cx);
        tab.test_open_row(1, window, cx);
    });
    let viewer = tab.read_with(cx, |tab, _| tab.values().expect("opened"));
    let shown = |cx: &mut VisualTestContext| viewer.read_with(cx, |v, _| v.current().to_owned());
    cx.simulate_keystrokes("down down");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(shown(cx), "x", "the file's bytes, read in the folder");
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert_eq!(
        tab.read_with(cx, |tab, _| tab.test_card()),
        Some(("docs".into(), "Folder".into(), Some("Open folder")))
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(tab.read_with(cx, |tab, _| tab.values().is_none()));
    let grid = tab.read_with(cx, |tab, _| tab.grid().expect("a grid"));
    assert!(grid.read_with(cx, |t, _| t.cursor_cell().is_some()));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(grid.read_with(cx, |t, _| t.cursor_cell()), None);
}

#[gpui::test]
fn media_and_big_files_say_they_open_in_their_app(cx: &mut TestAppContext) {
    let big = vec![0; usize::try_from(kagi_core::PREVIEW_CAP).unwrap() + 1];
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 1 1'/>".to_vec();
    let objects = vec![
        ("dump.bin".into(), big),
        ("film.mp4".into(), b"x".to_vec()),
        ("logo.svg".into(), svg),
    ];
    let (_fake, _workspace, tab, cx) = open_with(objects, cx);
    tab.update_in(cx, |tab, window, cx| {
        tab.focus(window, cx);
        tab.toggle_values(cx);
    });
    let viewer = tab.read_with(cx, |tab, _| tab.values().expect("opened"));
    let next = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("down");
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        tab.read_with(cx, |tab, _| tab.test_card())
    };
    let open = if crate::platform::quick_look::AVAILABLE {
        "Open in Quick Look"
    } else {
        "Open"
    };
    assert_eq!(
        next(cx),
        Some((
            "dump.bin".into(),
            "Too big to preview here (over 8.0 MB)".into(),
            Some(open)
        ))
    );
    assert_eq!(
        next(cx),
        Some(("film.mp4".into(), "MP4 video".into(), Some(open)))
    );
    assert_eq!(next(cx), None);
    assert_eq!(viewer.read_with(cx, |v, _| v.kind()), ui::ValueKind::Bytes);
}

#[gpui::test]
fn a_bucket_double_clicked_opens_its_files(cx: &mut TestAppContext) {
    let (_fake, workspace, tab, cx) = open_in(&["a.txt"], cx);
    let bucket = schema::namespace_id(BUCKET);
    assert!(workspace.read_with(cx, |w, _| w.opens_item(&bucket)));
    workspace.update_in(cx, |w, window, cx| w.open_item(&bucket, window, cx));
    cx.run_until_parked();
    let front = workspace.read_with(cx, |w, _| w.active_tab().cloned());
    let Some(TabView::Table(front)) = front else {
        panic!("the bucket's files are in front");
    };
    assert_eq!(front, tab);
    assert_eq!(workspace.read_with(cx, |w, _| w.tabs.items().len()), 1);
    assert_eq!(
        workspace.read_with(cx, |w, _| w.front_table_item()),
        Some(bucket)
    );
}
