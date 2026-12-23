use std::{cell::RefCell, rc::Rc};

use gpui::{TestAppContext, VisualTestContext};

use super::*;

type Events = Rc<RefCell<Vec<ConnectionFormEvent>>>;

fn open(
    engine: Engine,
    cx: &mut TestAppContext,
) -> (Entity<ConnectionForm>, Events, &mut VisualTestContext) {
    cx.update(ui::init);
    let (form, cx) = cx.add_window_view(|window, cx| ConnectionForm::new(engine, window, cx));
    let events = Events::default();
    cx.update(|window, cx| {
        form.update(cx, |form, cx| form.focus(window, cx));
        let events = events.clone();
        cx.subscribe(&form, move |_, event: &ConnectionFormEvent, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
    });
    (form, events, cx)
}

#[gpui::test]
fn a_url_fills_the_form_and_saves_its_password(cx: &mut TestAppContext) {
    cx.update(ui::init);
    let url = UrlDraft::parse(
        "postgres://app:s3cret@db.local:6543/shop?sslmode=verify-full&sslrootcert=ca.pem",
    )
    .unwrap();
    let (form, cx) = cx.add_window_view(|window, cx| ConnectionForm::from_url(&url, window, cx));
    form.read_with(cx, |form, cx| {
        assert_eq!(form.title(), "New PostgreSQL connection");
        assert_eq!(
            form.draft(cx),
            ProfileDraft {
                name: String::new(),
                ..url.draft.clone()
            }
        );
        assert_eq!(form.typed_password(cx).as_deref(), Some("s3cret"));
    });
}

#[gpui::test]
fn a_seed_list_url_saves_without_a_port_until_unticked(cx: &mut TestAppContext) {
    cx.update(ui::init);
    let url = UrlDraft::parse("mongodb+srv://app:pw@cluster0.example.net/shop").unwrap();
    let (form, cx) = cx.add_window_view(|window, cx| ConnectionForm::from_url(&url, window, cx));
    cx.run_until_parked();
    assert!(form.read_with(cx, |f, _| f.srv), "the URL ticks the box");
    let built = form.update(cx, ConnectionForm::build).expect("valid");
    assert!(built.srv);
    assert_eq!(built.port, None);

    form.update(cx, |f, cx| {
        f.srv = false;
        cx.notify();
    });
    let built = form.update(cx, ConnectionForm::build).expect("valid");
    assert!(!built.srv);
    assert_eq!(built.port, Some(27017));
}

fn type_into(
    form: &Entity<ConnectionForm>,
    pick: fn(&Inputs) -> &Entity<TextInput>,
    text: &str,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        let handle = pick(&form.read(cx).inputs).read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input(text);
}

fn invalid(form: &Entity<ConnectionForm>, checked: DraftField, cx: &mut VisualTestContext) -> bool {
    form.read_with(cx, |f, cx| f.input_for(checked).read(cx).is_invalid())
}

#[gpui::test]
fn enter_with_a_missing_file_marks_only_the_file_input(cx: &mut TestAppContext) {
    let (form, events, cx) = open(Engine::Sqlite, cx);
    cx.simulate_keystrokes("enter");
    form.read_with(cx, |f, cx| {
        assert_eq!(f.errors.host, Some("Choose a database file"));
        assert!(f.inputs.host.read(cx).is_invalid());
        assert!(!f.inputs.port.read(cx).is_invalid());
    });
    assert!(events.borrow().is_empty());

    type_into(&form, |i| &i.host, "/x.db", cx);
    form.read_with(cx, |f, cx| {
        assert_eq!(f.errors, DraftErrors::default());
        assert!(!f.inputs.host.read(cx).is_invalid());
    });
}

#[gpui::test]
fn each_missing_required_field_is_flagged_and_cleared_on_its_own(cx: &mut TestAppContext) {
    let (form, events, cx) = open(Engine::Postgres, cx);
    form.read_with(cx, |f, cx| assert_eq!(f.draft(cx).port, "5432"));
    cx.simulate_keystrokes("enter");
    form.read_with(cx, |f, _| {
        assert_eq!(f.errors.host, Some("Enter a host"));
        assert_eq!(f.errors.port, None);
        assert_eq!(f.errors.username, Some("Enter a user"));
    });
    assert!(invalid(&form, DraftField::Host, cx));
    assert!(!invalid(&form, DraftField::Port, cx));
    assert!(invalid(&form, DraftField::Username, cx));
    assert!(events.borrow().is_empty());

    type_into(&form, |i| &i.host, "db", cx);
    assert!(!invalid(&form, DraftField::Host, cx));
    assert!(invalid(&form, DraftField::Username, cx));
    form.read_with(cx, |f, _| {
        assert_eq!(f.errors.username, Some("Enter a user"));
    });
}

#[gpui::test]
fn test_checks_required_fields_before_calling_the_driver(cx: &mut TestAppContext) {
    let (form, _, cx) = open(Engine::Postgres, cx);
    form.update(cx, ConnectionForm::test);
    form.read_with(cx, |f, _| {
        assert_eq!(
            f.test,
            TestState::Idle,
            "no driver call with missing fields"
        );
        assert_eq!(f.errors.host, Some("Enter a host"));
    });
}

#[gpui::test]
fn enter_saves_a_valid_profile(cx: &mut TestAppContext) {
    let (form, events, cx) = open(Engine::Postgres, cx);
    type_into(&form, |i| &i.host, "db.local", cx);
    type_into(&form, |i| &i.port, "6543", cx);
    type_into(&form, |i| &i.username, "app", cx);
    cx.simulate_keystrokes("enter");

    let events = events.borrow();
    let [
        ConnectionFormEvent::Saved {
            profile,
            password: None,
            registry_secret: None,
        },
    ] = events.as_slice()
    else {
        panic!("expected one Saved event, got {events:?}");
    };
    assert_eq!(profile.name, "db.local");
    assert_eq!(profile.port, Some(6543));
    assert_eq!(profile.engine, Engine::Postgres);
}

#[gpui::test]
fn an_ssh_tunnel_is_checked_saved_and_filled_back_in(cx: &mut TestAppContext) {
    let (form, events, cx) = open(Engine::Postgres, cx);
    type_into(&form, |i| &i.host, "db.internal", cx);
    type_into(&form, |i| &i.username, "app", cx);
    form.update(cx, |f, cx| {
        f.use_ssh = true;
        cx.notify();
    });
    cx.simulate_keystrokes("enter");
    form.read_with(cx, |f, _| {
        assert_eq!(
            f.section,
            FormSection::Connection,
            "the tunnel is beside the address"
        );
        assert_eq!(f.errors.ssh_host, Some("Enter the SSH server"));
    });
    assert!(events.borrow().is_empty());

    form.update(cx, |f, cx| {
        f.ssh.host.update(cx, |i, cx| i.set_text("bastion", cx));
        f.ssh.user.update(cx, |i, cx| i.set_text("ops", cx));
        f.ssh
            .jump
            .update(cx, |i, cx| i.set_text("edge, me@inner:2222", cx));
    });
    let profile = form.update(cx, ConnectionForm::build).expect("valid");
    let tunnel = profile.ssh.clone().expect("a tunnel");
    assert_eq!(
        (tunnel.host.as_str(), tunnel.user.as_deref(), tunnel.port),
        ("bastion", Some("ops"), None)
    );
    assert_eq!(tunnel.jump.as_deref(), Some("edge,me@inner:2222"));

    let (edited, cx) =
        cx.add_window_view(|window, cx| ConnectionForm::edit(&profile, None, window, cx));
    edited.read_with(cx, |f, cx| {
        assert!(f.use_ssh);
        assert_eq!(f.ssh.draft(cx).host, "bastion");
        assert_eq!(f.ssh.draft(cx).jump, "edge,me@inner:2222");
    });
}

#[gpui::test]
fn a_sqlite_file_can_be_on_an_ssh_server(cx: &mut TestAppContext) {
    let (form, _, cx) = open(Engine::Sqlite, cx);
    type_into(&form, |i| &i.host, "~/shop.db", cx);
    assert!(cx.debug_bounds("connection-route").is_none());
    form.update(cx, |f, cx| {
        f.use_ssh = true;
        f.ssh.host.update(cx, |i, cx| i.set_text("box", cx));
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("connection-route").is_some());
    let profile = form.update(cx, ConnectionForm::build).expect("valid");
    assert_eq!(profile.address(), "box:~/shop.db");
    assert_eq!(profile.name, "shop.db");

    form.update(cx, |f, _| f.use_ssh = false);
    let profile = form.update(cx, ConnectionForm::build).expect("valid");
    assert_eq!(profile.address(), "~/shop.db");
}

#[gpui::test]
fn tls_options_are_checked_saved_and_filled_back_in(cx: &mut TestAppContext) {
    let (form, events, cx) = open(Engine::Postgres, cx);
    type_into(&form, |i| &i.host, "db.example.com", cx);
    type_into(&form, |i| &i.username, "app", cx);
    form.update(cx, |f, cx| {
        f.tls_mode = TlsMode::VerifyFull;
        f.tls.cert.update(cx, |i, cx| i.set_text("~/me.pem", cx));
    });
    cx.simulate_keystrokes("enter");
    form.read_with(cx, |f, _| {
        assert_eq!(
            f.section,
            FormSection::Tls,
            "the problem is in the TLS section"
        );
        assert!(f.errors.tls_client.is_some());
    });
    assert!(events.borrow().is_empty());

    form.update(cx, |f, cx| {
        f.tls.cert.update(cx, |i, cx| i.set_text("", cx));
        f.tls.ca.update(cx, |i, cx| i.set_text("~/ca.pem", cx));
    });
    let profile = form.update(cx, ConnectionForm::build).expect("valid");
    assert_eq!(profile.tls.mode, TlsMode::VerifyFull);
    assert_eq!(profile.tls.ca_file.as_deref(), Some("~/ca.pem"));
    assert_eq!(profile.tls.client_cert, None, "blank is none");

    let (edited, cx) =
        cx.add_window_view(|window, cx| ConnectionForm::edit(&profile, None, window, cx));
    edited.read_with(cx, |f, cx| {
        assert_eq!(f.tls_mode, TlsMode::VerifyFull);
        assert_eq!(
            f.tls.draft(f.tls_mode, cx).ca_file.as_deref(),
            Some("~/ca.pem")
        );
    });
}

#[gpui::test]
fn bad_port_is_reported(cx: &mut TestAppContext) {
    let (form, events, cx) = open(Engine::Redis, cx);
    type_into(&form, |i| &i.host, "cache", cx);
    type_into(&form, |i| &i.port, "99999", cx);
    cx.simulate_keystrokes("enter");
    form.read_with(cx, |f, cx| {
        assert_eq!(f.errors.port, Some("Use 1-65535"));
        assert!(f.inputs.port.read(cx).is_invalid());
        assert!(
            !f.inputs.host.read(cx).is_invalid(),
            "only the port is wrong"
        );
    });
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn test_connection_reports_the_driver_result(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // A zero-length file is a valid, empty SQLite database.
    let real = dir.path().join("empty.db");
    std::fs::write(&real, b"").unwrap();
    let missing = dir.path().join("missing.db");

    let (form, _, cx) = open(Engine::Sqlite, cx);
    type_into(&form, |i| &i.host, &real.to_string_lossy(), cx);
    form.update(cx, ConnectionForm::test);
    form.read_with(cx, |f, _| assert_eq!(f.test, TestState::Running));
    cx.run_until_parked();
    form.read_with(cx, |f, _| {
        let TestState::Passed { version, .. } = &f.test else {
            panic!("an existing file connects, got {:?}", f.test);
        };
        assert!(
            version.as_deref().is_some_and(|v| v.starts_with('3')),
            "SQLite's version: {version:?}"
        );
    });

    type_into(&form, |i| &i.host, &missing.to_string_lossy(), cx);
    form.update(cx, ConnectionForm::test);
    cx.run_until_parked();
    form.read_with(cx, |f, _| {
        let TestState::Failed(message) = &f.test else {
            panic!("a missing file must fail, got {:?}", f.test);
        };
        assert!(message.contains("missing.db"), "{message}");
    });
    assert!(!missing.exists(), "testing must not create the file");
}

#[gpui::test]
fn editing_keeps_the_id_and_a_blank_password_keeps_the_saved_one(cx: &mut TestAppContext) {
    cx.update(ui::init);
    let profile = ConnectionProfile {
        group: None,
        id: ConnectionId("keep-me".into()),
        name: "orders".into(),
        engine: Engine::Postgres,
        host: "db".into(),
        port: Some(6543),
        database: Some("orders".into()),
        username: Some("app".into()),
        password: None,
        color: Some(ConnectionColor::Red),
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
    let (form, cx) = cx.add_window_view(|window, cx| {
        ConnectionForm::edit(&profile, Some("old".into()), window, cx)
    });
    form.update(cx, |f, cx| {
        assert!(f.is_editing());
        assert_eq!(f.draft(cx).port, "6543");
        let built = f.build(cx).expect("prefilled form is valid");
        assert_eq!(built.id, profile.id);
        assert_eq!(built.database.as_deref(), Some("orders"));
        assert_eq!(built.color, Some(ConnectionColor::Red));
        assert_eq!(
            f.inputs.password.read(cx).text().as_ref(),
            "old",
            "the saved password shows, masked, for its eye to reveal"
        );
        assert_eq!(f.typed_password(cx), None, "it isn't a new one");
        assert!(!f.has_changes(cx));
    });
    form.update(cx, |f, cx| {
        f.inputs
            .password
            .update(cx, |input, cx| input.set_text("new", cx));
        assert_eq!(f.typed_password(cx).as_deref(), Some("new"));
    });
}

#[gpui::test]
fn a_swatch_picks_the_color_and_the_first_clears_it(cx: &mut TestAppContext) {
    cx.update(ui::init);
    let (form, cx) =
        cx.add_window_view(|window, cx| ConnectionForm::new(Engine::Sqlite, window, cx));
    cx.run_until_parked();
    let click = |selector: &'static str, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect("a swatch");
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    };
    // Swatch 0 is "no color", then the colors in order.
    click("color-5", cx);
    assert_eq!(
        form.read_with(cx, |f, _| f.color),
        Some(ConnectionColor::Blue)
    );
    click("color-0", cx);
    assert_eq!(form.read_with(cx, |f, _| f.color), None);
}

#[gpui::test]
fn tab_walks_the_fields_inside_a_dialog(cx: &mut TestAppContext) {
    cx.update(ui::init);
    let (_, cx) = cx.add_window_view(|window, cx| {
        let blank = cx.new(|_| gpui::Empty);
        Root::new(blank, window, cx)
    });
    let form = cx.update(|window, cx| {
        let form = cx.new(|cx| ConnectionForm::new(Engine::Postgres, window, cx));
        let content = form.clone();
        window.open_dialog(cx, move |dialog, _, _| dialog.child(content.clone()));
        form.update(cx, |form, cx| form.focus(window, cx));
        form
    });
    cx.run_until_parked();
    let focused_input = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let inputs = &form.read(cx).inputs;
            [
                &inputs.name,
                &inputs.group,
                &inputs.host,
                &inputs.port,
                &inputs.username,
            ]
            .iter()
            .position(|input| input.read(cx).focus_handle(cx).is_focused(window))
        })
    };
    assert_eq!(focused_input(cx), Some(0));
    // The color swatches are one stop between the name and the group.
    cx.simulate_keystrokes("tab");
    assert_eq!(focused_input(cx), None);
    for next in 1..=4 {
        cx.simulate_keystrokes("tab");
        assert_eq!(focused_input(cx), Some(next));
    }
}

#[gpui::test]
fn the_url_box_fills_the_form_or_says_why_not(cx: &mut TestAppContext) {
    let (form, events, cx) = open(Engine::Postgres, cx);
    let apply = |text: &str, cx: &mut VisualTestContext| {
        form.update(cx, |form, cx| {
            form.inputs
                .url
                .update(cx, |input, cx| input.set_text(text.to_owned(), cx));
            form.apply_url(cx);
        });
    };
    apply("mongodb://h/db", cx);
    form.read_with(cx, |f, _| {
        assert!(f.url_error.as_ref().is_some_and(|e| e.contains("MongoDB")));
    });
    apply("postgres://app:pw@db.local:6543/shop", cx);
    form.read_with(cx, |f, cx| {
        assert_eq!(f.url_error, None);
        let draft = f.draft(cx);
        assert_eq!(
            (
                draft.host.as_str(),
                draft.port.as_str(),
                draft.database.as_str()
            ),
            ("db.local", "6543", "shop")
        );
        assert_eq!(f.typed_password(cx).as_deref(), Some("pw"));
    });
    apply(
        "postgres://db.local/shop?sslmode=verify-ca&sslrootcert=ca.pem",
        cx,
    );
    let tls = |cx: &mut VisualTestContext| form.read_with(cx, |f, cx| f.tls.draft(f.tls_mode, cx));
    assert_eq!(tls(cx).mode, TlsMode::VerifyCa);
    assert_eq!(tls(cx).ca_file.as_deref(), Some("ca.pem"));
    apply("postgres://db.local/shop", cx);
    assert_eq!(
        tls(cx).mode,
        TlsMode::VerifyCa,
        "a URL without TLS keeps it"
    );
    apply("postgres://db.local/shop?sslmode=require", cx);
    assert_eq!(tls(cx).mode, TlsMode::Require);
    assert_eq!(
        tls(cx).ca_file.as_deref(),
        Some("ca.pem"),
        "a file not named stays"
    );
    assert!(events.borrow().is_empty(), "filling is not saving");
}

#[gpui::test]
fn starts_with_the_engine_defaults_and_titles_itself(cx: &mut TestAppContext) {
    for (engine, port) in [
        (Engine::Postgres, "5432"),
        (Engine::Redis, "6379"),
        (Engine::Mongo, "27017"),
        (Engine::Sqlite, ""),
    ] {
        let (form, _, cx) = open(engine, cx);
        form.read_with(cx, |f, cx| {
            assert_eq!(f.draft(cx).port, port);
            assert_eq!(f.title(), format!("New {} connection", engine.label()));
        });
    }
}

#[gpui::test]
fn a_wide_page_shows_every_section_at_once(cx: &mut TestAppContext) {
    let (form, _, cx) = open(Engine::Postgres, cx);
    assert!(cx.debug_bounds("all-sections").is_none(), "a tab each");
    form.update(cx, |f, cx| {
        assert!(
            f.fit(wide(COLUMN_MIN_WIDTH) * 2.5).is_none(),
            "too narrow for three"
        );
        assert!(f.fit(wide(COLUMN_MIN_WIDTH) * 4.).is_some());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("all-sections").is_some());
}

#[gpui::test]
fn saving_from_another_section_shows_the_one_with_the_problem(cx: &mut TestAppContext) {
    let (form, events, cx) = open(Engine::Postgres, cx);
    form.update(cx, |f, cx| {
        f.section = FormSection::Tls;
        cx.notify();
    });
    form.update(cx, ConnectionForm::save);
    form.read_with(cx, |f, _| {
        assert_eq!(f.section, FormSection::Connection, "the host is missing");
    });
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn a_red_connection_asks_first_unless_a_safe_mode_was_chosen(cx: &mut TestAppContext) {
    let (form, _, cx) = open(Engine::Postgres, cx);
    let mode = |form: &Entity<ConnectionForm>, cx: &mut VisualTestContext| {
        form.read_with(cx, |form, cx| form.draft(cx).safe_mode)
    };
    assert_eq!(mode(&form, cx), SafeMode::Off);
    form.update(cx, |form, _| form.color = Some(ConnectionColor::Red));
    assert_eq!(mode(&form, cx), SafeMode::Ask, "production asks first");
    form.update(cx, |form, _| {
        form.safe_mode = Some(SafeMode::Off);
        form.color = Some(ConnectionColor::Green);
        form.color = Some(ConnectionColor::Red);
    });
    assert_eq!(mode(&form, cx), SafeMode::Off, "a choice is kept");
}

#[gpui::test]
fn manual_commit_is_saved_with_the_connection(cx: &mut TestAppContext) {
    let (form, _, cx) = open(Engine::Postgres, cx);
    let commit = |form: &Entity<ConnectionForm>, cx: &mut VisualTestContext| {
        form.read_with(cx, |form, cx| form.draft(cx).commit)
    };
    assert_eq!(commit(&form, cx), kagi_core::CommitMode::Auto);
    form.update(cx, |form, _| form.commit = kagi_core::CommitMode::Manual);
    assert_eq!(commit(&form, cx), kagi_core::CommitMode::Manual);
}

#[gpui::test]
fn an_engine_without_transactions_saves_auto_commit(cx: &mut TestAppContext) {
    let (form, _, cx) = open(Engine::Redis, cx);
    form.update(cx, |form, _| form.commit = kagi_core::CommitMode::Manual);
    let commit = form.read_with(cx, |form, cx| form.draft(cx).commit);
    assert_eq!(commit, kagi_core::CommitMode::Auto);
}

#[gpui::test]
fn crate_and_doris_save_auto_commit(cx: &mut TestAppContext) {
    cx.update(ui::init);
    for name in [kagi_core::CRATEDB, kagi_core::DORIS] {
        let kind = kagi_core::DATABASE_TYPES
            .iter()
            .find(|t| t.name == name)
            .expect("listed");
        let engine = kind.engine;
        let (form, cx) = cx.add_window_view(|window, cx| {
            ConnectionForm::new(engine, window, cx).for_type(kind, cx)
        });
        form.update(cx, |form, _| form.commit = kagi_core::CommitMode::Manual);
        let commit = form.read_with(cx, |form, cx| form.draft(cx).commit);
        assert_eq!(commit, kagi_core::CommitMode::Auto, "{name}");
    }
}

#[gpui::test]
fn a_service_type_starts_on_its_port_and_is_kept_on_the_profile(cx: &mut TestAppContext) {
    cx.update(ui::init);
    let cockroach = kagi_core::DATABASE_TYPES
        .iter()
        .find(|t| t.name == "CockroachDB")
        .expect("listed");
    assert_eq!(cockroach.engine, Engine::Postgres);
    let (form, cx) = cx.add_window_view(|window, cx| {
        ConnectionForm::new(Engine::Postgres, window, cx).for_type(cockroach, cx)
    });
    form.read_with(cx, |f, cx| {
        assert_eq!(f.draft(cx).port, "26257");
        assert_eq!(f.title(), "New CockroachDB connection");
    });
    form.update(cx, |f, cx| {
        f.inputs.host.update(cx, |i, cx| i.set_text("db", cx));
        f.inputs.username.update(cx, |i, cx| i.set_text("root", cx));
    });
    let profile = form.update(cx, ConnectionForm::build).expect("valid");
    assert_eq!(profile.database_type.as_deref(), Some("CockroachDB"));

    let (edited, cx) =
        cx.add_window_view(|window, cx| ConnectionForm::edit(&profile, None, window, cx));
    assert_eq!(
        edited.read_with(cx, |f, _| f.title()),
        "Edit CockroachDB connection"
    );
    let postgres = kagi_core::database_type_of(Engine::Postgres).expect("listed");
    let (plain, cx) = cx.add_window_view(|window, cx| {
        ConnectionForm::new(Engine::Postgres, window, cx).for_type(postgres, cx)
    });
    plain.read_with(cx, |f, cx| assert_eq!(f.draft(cx).database_type, None));
}

#[gpui::test]
fn object_storage_starts_where_each_service_is(cx: &mut TestAppContext) {
    cx.update(ui::init);
    let of = |name: &str| {
        kagi_core::DATABASE_TYPES
            .iter()
            .find(|t| t.name == name)
            .expect("listed")
    };
    let (minio, cx) = cx.add_window_view(|window, cx| {
        ConnectionForm::new(Engine::S3, window, cx).for_type(of("MinIO"), cx)
    });
    minio.read_with(cx, |f, cx| {
        let draft = f.draft(cx);
        assert_eq!(draft.host, "http://localhost:9000");
        assert_eq!(draft.region, "us-east-1");
        assert!(draft.path_style);
        assert_eq!(f.title(), "New MinIO connection");
    });
    minio.update(cx, |f, cx| {
        f.inputs.username.update(cx, |i, cx| i.set_text("kagi", cx));
        f.inputs
            .database
            .update(cx, |i, cx| i.set_text("photos", cx));
    });
    let profile = minio.update(cx, ConnectionForm::build).expect("valid");
    assert_eq!(profile.name, "localhost");
    assert_eq!(profile.port, None, "the endpoint brings its port");
    assert_eq!(profile.database.as_deref(), Some("photos"));
    assert_eq!(
        profile.object_store,
        Some(kagi_core::ObjectStore {
            region: "us-east-1".into(),
            path_style: true,
        })
    );

    let (edited, cx) =
        cx.add_window_view(|window, cx| ConnectionForm::edit(&profile, None, window, cx));
    edited.read_with(cx, |f, cx| {
        assert_eq!(f.title(), "Edit MinIO connection");
        assert!(!f.has_changes(cx));
        assert!(f.draft(cx).path_style);
    });

    let (r2, cx) = cx.add_window_view(|window, cx| {
        ConnectionForm::new(Engine::S3, window, cx).for_type(of("Cloudflare R2"), cx)
    });
    r2.update(cx, |f, cx| {
        assert_eq!(f.draft(cx).region, "auto");
        f.inputs.region.update(cx, |i, cx| i.set_text("", cx));
    });
    assert!(r2.update(cx, ConnectionForm::build).is_none());
    r2.read_with(cx, |f, _| {
        assert_eq!(f.errors.host, Some("Enter the endpoint"));
        assert!(f.errors.region.is_some());
    });
}

#[gpui::test]
fn a_turso_connection_asks_only_for_a_token(cx: &mut TestAppContext) {
    let (form, _, cx) = open(Engine::Turso, cx);
    form.update(cx, |f, cx| {
        f.inputs
            .host
            .update(cx, |i, cx| i.set_text("shop-acme.turso.io", cx));
        f.inputs
            .username
            .update(cx, |i, cx| i.set_text("left over", cx));
        f.inputs
            .database
            .update(cx, |i, cx| i.set_text("left over", cx));
    });
    let profile = form.update(cx, ConnectionForm::build).expect("valid");
    assert_eq!(profile.username, None);
    assert_eq!(profile.database, None);
    assert_eq!(profile.port, Some(443));
}

#[gpui::test]
fn a_turso_port_follows_tls_until_typed(cx: &mut TestAppContext) {
    let (form, _, cx) = open(Engine::Turso, cx);
    let port = |form: &Entity<ConnectionForm>, cx: &mut VisualTestContext| {
        form.read_with(cx, |f, cx| f.draft(cx).port)
    };
    form.update(cx, |f, cx| f.follow_tls_port(TlsMode::Disable, cx));
    assert_eq!(port(&form, cx), "8080");
    form.update(cx, |f, cx| {
        f.tls_mode = TlsMode::Disable;
        f.inputs.port.update(cx, |i, cx| i.set_text("9000", cx));
        f.follow_tls_port(TlsMode::VerifyFull, cx);
    });
    assert_eq!(port(&form, cx), "9000", "a typed port stays");
}

#[gpui::test]
fn a_broker_keeps_its_session_settings(cx: &mut TestAppContext) {
    let (form, _, cx) = open(Engine::Mqtt, cx);
    form.update(cx, |f, cx| {
        f.inputs
            .host
            .update(cx, |i, cx| i.set_text("broker.local", cx));
        f.session.keep_session = true;
        f.session.will = true;
    });
    form.update(cx, |f, cx| {
        assert!(f.build(cx).is_none());
        assert_eq!(f.section, FormSection::Session);
        assert!(f.errors.mqtt.client_id.is_some());
        assert!(f.errors.mqtt.will_topic.is_some());
        f.session
            .client_id
            .update(cx, |i, cx| i.set_text("plant-ops", cx));
        f.session
            .will_topic
            .update(cx, |i, cx| i.set_text("clients/plant-ops", cx));
        f.session.version = kagi_core::MqttVersion::V311;
        f.session.will_qos = 1;
    });
    let profile = form.update(cx, ConnectionForm::build).expect("valid");
    let options = profile.mqtt.clone().expect("kept");
    assert_eq!(options.client_id.as_deref(), Some("plant-ops"));
    assert!(options.keep_session);
    assert_eq!(options.version, kagi_core::MqttVersion::V311);
    assert_eq!(options.will.as_ref().map(|w| w.qos), Some(1));

    let (edited, cx) =
        cx.add_window_view(|window, cx| ConnectionForm::edit(&profile, None, window, cx));
    edited.read_with(cx, |f, cx| {
        assert!(!f.has_changes(cx));
        assert_eq!(f.draft(cx).mqtt.client_id, "plant-ops");
    });
}

#[gpui::test]
fn a_nats_server_keeps_its_credentials_file_and_domain(cx: &mut TestAppContext) {
    let (form, _, cx) = open(Engine::Nats, cx);
    form.update(cx, |f, cx| {
        f.inputs
            .host
            .update(cx, |i, cx| i.set_text("nats.local", cx));
        f.inputs
            .nats_domain
            .update(cx, |i, cx| i.set_text("hub.east", cx));
    });
    form.update(cx, |f, cx| {
        assert!(f.build(cx).is_none(), "a domain is one word");
        assert!(f.errors.nats_domain.is_some());
        assert_eq!(f.section, FormSection::Connection);
        f.inputs
            .nats_domain
            .update(cx, |i, cx| i.set_text("hub", cx));
        f.inputs
            .nats_credentials
            .update(cx, |i, cx| i.set_text("~/.nkeys/kagi.creds", cx));
    });
    let profile = form.update(cx, ConnectionForm::build).expect("valid");
    let options = profile.nats.clone().expect("kept");
    assert_eq!(options.domain.as_deref(), Some("hub"));
    assert_eq!(options.credentials.as_deref(), Some("~/.nkeys/kagi.creds"));
    let (edited, cx) =
        cx.add_window_view(|window, cx| ConnectionForm::edit(&profile, None, window, cx));
    edited.read_with(cx, |f, cx| {
        assert!(!f.has_changes(cx), "it opens as saved");
    });
}
