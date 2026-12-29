use std::{cell::Cell, rc::Rc};

use gpui::{Entity, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};

use super::*;

fn open(cx: &mut TestAppContext) -> (Entity<SettingsView>, &mut VisualTestContext) {
    cx.update(|cx| {
        ui::init(cx);
        init(cx);
        crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
    });
    // In a `Root`, which moves focus on Tab.
    let mut view = None;
    let window = cx.add_window(|window, cx| {
        let settings = cx.new(|cx| SettingsView::new(window, cx));
        view = Some(settings.clone());
        Root::new(settings, window, cx)
    });
    let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
    cx.run_until_parked();
    (view.expect("the window built the view"), cx)
}

/**
 * A key pressed and released: GPUI clicks the focused element on Space's
 * key up, which `simulate_keystrokes` doesn't send.
 */
fn tap(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).expect("valid keystroke"),
    });
}

#[gpui::test]
fn the_vim_switch_turns_vim_mode_on_and_off(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    assert_eq!(view.read_with(cx, |view, _| view.section), Section::General);
    view.update(cx, |view, cx| view.show(Section::Editor, cx));
    cx.run_until_parked();
    // From the search back past Back, round to the last field.
    cx.simulate_keystrokes("shift-tab shift-tab");
    tap(cx, "space");
    assert!(cx.update(|_, cx| app_settings::vim_mode(cx)));
    tap(cx, "space");
    assert!(!cx.update(|_, cx| app_settings::vim_mode(cx)));
}

#[gpui::test]
fn the_startup_switch_turns_the_last_session_on_and_off(cx: &mut TestAppContext) {
    let (_view, cx) = open(cx);
    let open_last = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| app_settings::current(cx).startup.open_last_session)
    };
    assert!(!open_last(cx), "off by default");
    // General, shown first: past the sections (one tab stop) to its first switch.
    cx.simulate_keystrokes("tab tab");
    tap(cx, "space");
    assert!(open_last(cx));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("field-reset").is_some(),
        "on differs from the default"
    );
    tap(cx, "space");
    assert!(!open_last(cx));
}

#[gpui::test]
fn about_turns_updates_off_and_check_now_asks_for_a_check(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let checks = std::rc::Rc::new(std::cell::Cell::new(0));
    cx.update(|_, cx| {
        let checks = checks.clone();
        cx.on_action(move |_: &crate::platform::updater::CheckForUpdates, _| {
            checks.set(checks.get() + 1);
        });
    });
    view.update(cx, |view, cx| view.show(Section::About, cx));
    cx.run_until_parked();
    // Back round past Sponsor to what's new, then Check now and the switch before it.
    cx.simulate_keystrokes("shift-tab shift-tab shift-tab");
    tap(cx, "space");
    assert!(!cx.update(|_, cx| app_settings::current(cx).updates.whats_new));
    // Past the reset button that turning it off brought.
    cx.simulate_keystrokes("shift-tab shift-tab");
    tap(cx, "space");
    assert_eq!(checks.get(), 1);
    cx.simulate_keystrokes("shift-tab");
    tap(cx, "space");
    assert!(!cx.update(|_, cx| app_settings::current(cx).updates.check));
}

#[gpui::test]
fn the_named_theme_of_the_shown_mode_colors_the_app(cx: &mut TestAppContext) {
    let (_view, cx) = open(cx);
    let shown = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| (cx.theme().mode, cx.theme().terminal.map(|theme| theme.id)))
    };
    cx.update(|_, cx| {
        app_settings::update(
            |settings| {
                settings.appearance = Appearance::Dark;
                settings.themes.light = Some("solarized-light".into());
                settings.themes.dark = Some("dracula-default".into());
            },
            cx,
        )
        .unwrap();
    });
    assert_eq!(shown(cx), (ThemeMode::Dark, Some("dracula-default")));
    cx.update(|_, cx| {
        app_settings::update(|settings| settings.appearance = Appearance::Light, cx).unwrap();
    });
    assert_eq!(shown(cx), (ThemeMode::Light, Some("solarized-light")));
    cx.update(|_, cx| {
        app_settings::update(
            |settings| settings.themes.light = Some(kagi_core::NamedThemes::BASE.into()),
            cx,
        )
        .unwrap();
    });
    assert_eq!(shown(cx), (ThemeMode::Light, None));
    cx.update(|_, cx| {
        app_settings::update(|settings| settings.themes.light = None, cx).unwrap();
    });
    assert_eq!(shown(cx), (ThemeMode::Light, Some("kagi-light")));
}

#[gpui::test]
fn a_shortcut_records_the_next_keys_and_refuses_one_in_use(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.show(Section::Keymap, cx));
    cx.run_until_parked();
    // Narrowed, so both rows are in the part of the table that shows.
    let search = view.read_with(cx, |view, _| view.keymap_search.clone());
    cx.update(|window, cx| search.read(cx).focus_handle(cx).focus(window, cx));
    cx.simulate_input("new ");
    cx.run_until_parked();
    let click = |selector: &'static str, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    };
    let changes = |cx: &mut VisualTestContext| cx.update(|_, cx| app_settings::keymap(cx));

    click("shortcut-new-query", cx);
    cx.simulate_keystrokes("secondary-shift-n");
    assert_eq!(
        changes(cx).get("new-query"),
        Some(&kagi_core::keymap::canonical("secondary-shift-n")),
        "kept as this platform's keys"
    );

    click("shortcut-new-connection", cx);
    cx.simulate_keystrokes("secondary-shift-n");
    assert_eq!(changes(cx).get("new-connection"), None);
    let note = view.read_with(cx, |view, _| view.keymap_note.clone());
    assert!(note.is_some_and(|note| note.contains("New query tab")));

    // A plain letter would get in the way of typing.
    click("shortcut-new-connection", cx);
    cx.simulate_keystrokes("h");
    assert_eq!(changes(cx).get("new-connection"), None);

    click("shortcut-new-connection", cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(changes(cx).get("new-connection"), None);
    click("shortcut-new-connection", cx);
    cx.simulate_keystrokes("backspace");
    assert_eq!(
        changes(cx).get("new-connection").map(String::as_str),
        Some("")
    );
}

#[gpui::test]
fn a_cells_keys_move_and_clash_only_with_each_other(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.show(Section::Keymap, cx));
    cx.run_until_parked();
    let search = view.read_with(cx, |view, _| view.keymap_search.clone());
    cx.update(|window, cx| search.read(cx).focus_handle(cx).focus(window, cx));
    cx.simulate_input("cell being edited");
    cx.run_until_parked();
    let record = |selector: &'static str, keys: &str, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.simulate_keystrokes(keys);
    };
    let changes = |cx: &mut VisualTestContext| cx.update(|_, cx| app_settings::keymap(cx));
    let note = |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.keymap_note.clone());

    // Shift+Enter is still the cell's new line.
    record("shortcut-save-cell", "shift-enter", cx);
    assert_eq!(changes(cx).get("save-cell"), None);
    assert!(note(cx).is_some_and(|note| note.contains("New line in the cell")));

    // Back to the text field's keys: Enter breaks the line, Cmd/Ctrl+Enter saves.
    record("shortcut-new-line-in-cell", "enter", cx);
    assert_eq!(changes(cx).get("new-line-in-cell"), None, "Save has it");
    record("shortcut-save-cell", "secondary-enter", cx);
    assert_eq!(
        changes(cx).get("save-cell"),
        Some(&kagi_core::keymap::canonical("secondary-enter"))
    );
    record("shortcut-new-line-in-cell", "enter", cx);
    assert_eq!(
        changes(cx).get("new-line-in-cell").map(String::as_str),
        Some("enter"),
        "a key that types nothing will do in the cell's editor"
    );
}

#[gpui::test]
fn the_keymap_searches_by_text_and_by_recorded_keys(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.show(Section::Keymap, cx));
    cx.run_until_parked();
    let shown = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, cx| view.shortcuts.read(cx).visible_row_count())
    };
    let all = shown(cx);
    let search = view.read_with(cx, |view, _| view.keymap_search.clone());

    cx.update(|window, cx| search.read(cx).focus_handle(cx).focus(window, cx));
    cx.simulate_input("connection");
    cx.run_until_parked();
    assert!(shown(cx) < all && shown(cx) >= 5, "{}", shown(cx));

    // Not Cmd+Shift+S's "Save as".
    view.update(cx, SettingsView::toggle_search_recording);
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert_eq!(
        search.read_with(cx, |input, _| input.text().clone()),
        kagi_core::keymap::label("secondary-s")
    );
    assert_eq!(shown(cx), 2);

    view.update(cx, SettingsView::toggle_search_recording);
    cx.simulate_keystrokes("escape");
    assert_eq!(shown(cx), 2);
    cx.update(|window, cx| search.read(cx).focus_handle(cx).focus(window, cx));
    cx.simulate_keystrokes("secondary-a backspace");
    cx.run_until_parked();
    assert_eq!(shown(cx), all);
}

#[gpui::test]
fn a_changed_setting_offers_its_default_back(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.show(Section::Appearance, cx));
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("field-reset").is_none(),
        "everything is at its default"
    );

    cx.update(|_, cx| {
        app_settings::update(
            |settings| settings.ui_size = kagi_core::UiSize::Comfortable,
            cx,
        )
        .unwrap();
    });
    cx.run_until_parked();
    let reset = cx
        .debug_bounds("field-reset")
        .expect("the changed size offers a reset");
    cx.simulate_click(reset.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| app_settings::ui_size(cx)),
        kagi_core::UiSize::default()
    );
    assert!(cx.debug_bounds("field-reset").is_none());
}

#[gpui::test]
fn a_typed_custom_size_scales_the_ui(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.show(Section::Appearance, cx));
    cx.update(|_, cx| {
        app_settings::update(|settings| settings.ui_size = kagi_core::UiSize::Custom, cx).unwrap();
    });
    cx.run_until_parked();
    let input = view.read_with(cx, |view, _| view.ui_text_size.clone());
    cx.update(|window, cx| window.focus(&input.focus_handle(cx), cx));
    cx.simulate_keystrokes("secondary-a 1 5 enter");
    cx.run_until_parked();
    let settings = cx.update(|_, cx| app_settings::current(cx).clone());
    assert_eq!(
        (settings.ui_size, settings.ui_text_size),
        (kagi_core::UiSize::Custom, Some(15))
    );
    assert!(
        (ui::theme::ui_scale() - 1.25).abs() < 0.001,
        "the UI follows"
    );
}

#[gpui::test]
fn a_snippet_is_listed_and_deleted(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    cx.update(|_, cx| {
        let snippet = kagi_core::SqlSnippet {
            trigger: "big".into(),
            label: "Big orders".into(),
            body: "SELECT * FROM orders WHERE total > 100$0".into(),
        };
        crate::state::snippets::save(snippet, cx).unwrap();
    });
    view.update(cx, |view, cx| view.show(Section::Snippets, cx));
    cx.run_until_parked();
    let delete = cx
        .debug_bounds("delete-snippet-big")
        .expect("its Delete button");
    cx.simulate_click(delete.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| crate::state::snippets::own(cx).is_empty()));
}

#[gpui::test]
fn a_snippet_is_written_then_renamed_in_its_dialog(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.show(Section::Snippets, cx));
    cx.run_until_parked();
    let new = cx.debug_bounds("new-snippet").expect("New snippet");
    cx.simulate_click(new.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    // The trigger box has the cursor; Tab goes on to the label, then the SQL.
    cx.simulate_input("big");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("Big orders");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("SELECT * FROM orders WHERE total > $0");
    // Enter there breaks the line, so the editor's Run key saves.
    cx.simulate_keystrokes("secondary-enter");
    cx.run_until_parked();
    let own = cx.update(|_, cx| crate::state::snippets::own(cx).to_vec());
    assert_eq!(
        own,
        [kagi_core::SqlSnippet {
            trigger: "big".into(),
            label: "Big orders".into(),
            body: "SELECT * FROM orders WHERE total > $0".into(),
        }]
    );

    let edit = cx
        .debug_bounds("edit-snippet-big")
        .expect("its Edit button");
    cx.simulate_click(edit.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("large");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let triggers: Vec<String> = cx.update(|_, cx| {
        crate::state::snippets::own(cx)
            .iter()
            .map(|s| s.trigger.clone())
            .collect()
    });
    assert_eq!(triggers, ["large"]);

    // A trigger only recased is the same snippet, not a second one.
    cx.update(|_, cx| {
        let snippet = kagi_core::SqlSnippet::from_form("LARGE", "", "SELECT 2").unwrap();
        crate::state::snippets::save(snippet, cx).unwrap();
    });
    let own = cx.update(|_, cx| crate::state::snippets::own(cx).to_vec());
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].trigger, "LARGE");
}

#[gpui::test]
fn the_search_finds_settings_in_every_section(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    // The cursor starts in the search.
    cx.simulate_input("quit");
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-found").is_some());
    let show = cx
        .debug_bounds("show-shortcuts")
        .expect("the shortcuts it names");
    cx.simulate_click(show.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |view, cx| {
        assert_eq!(view.section, Section::Keymap);
        assert_eq!(view.query(cx), None, "the search ends");
        assert_eq!(view.keymap_search.read(cx).text(), "quit");
    });
    assert!(cx.debug_bounds("settings-found").is_none());

    let search = view.read_with(cx, |view, _| view.search.clone());
    cx.update(|window, cx| search.read(cx).focus_handle(cx).focus(window, cx));
    cx.simulate_input("no such setting");
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-found").is_none());
}

#[gpui::test]
fn a_picture_picks_the_style_and_the_mode(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.show(Section::Appearance, cx));
    cx.run_until_parked();
    for selector in ["style-console", "appearance-light"] {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    }
    let settings = cx.update(|_, cx| app_settings::current(cx).clone());
    assert_eq!(settings.style, DesignStyle::Console);
    assert_eq!(settings.appearance, Appearance::Light);
}

#[gpui::test]
fn the_search_finds_shortcuts_by_the_sections_name_and_words_in_any_order(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    for (query, filter) in [("keyboard shortcuts", ""), ("tab new", "new")] {
        view.update(cx, |view, cx| {
            view.search
                .update(cx, |search, cx| search.set_text(query, cx));
            cx.notify();
        });
        cx.run_until_parked();
        let show = cx.debug_bounds("show-shortcuts").expect(query);
        cx.simulate_click(show.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        view.read_with(cx, |view, cx| {
            assert_eq!(view.keymap_search.read(cx).text(), filter);
            assert!(view.shortcuts.read(cx).visible_row_count() > 0);
        });
        let search = view.read_with(cx, |view, _| view.keymap_search.clone());
        assert!(
            cx.update(|window, cx| search.read(cx).focus_handle(cx).is_focused(window)),
            "the focus stays in Settings, so Escape closes it"
        );
    }
}

#[gpui::test]
fn ending_a_search_from_a_result_keeps_the_focus_in_settings(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    cx.simulate_input("vim");
    cx.run_until_parked();
    // Past the sections, to the found switch.
    cx.simulate_keystrokes("tab tab");
    let search = view.read_with(cx, |view, _| view.search.clone());
    let focused = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| search.read(cx).focus_handle(cx).is_focused(window))
    };
    assert!(!focused(cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(focused(cx));
    assert!(cx.debug_bounds("settings-found").is_none());
}

#[gpui::test]
fn the_page_scrolls_over_the_editors_sample(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    cx.simulate_resize(gpui::size(px(820.), px(400.)));
    view.update(cx, |view, cx| view.show(Section::Editor, cx));
    cx.run_until_parked();
    let before = cx.debug_bounds("editor-sample").expect("the sample");
    cx.simulate_event(gpui::ScrollEvent {
        position: before.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-40.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let after = cx.debug_bounds("editor-sample").expect("the sample");
    assert!(after.top() < before.top());
}

#[gpui::test]
fn an_api_key_is_kept_for_its_address_and_never_in_the_settings(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.show(Section::Assistant, cx));
    cx.run_until_parked();
    let set_url = |cx: &mut VisualTestContext, url: &str| {
        let url = url.to_owned();
        cx.update(|_, cx| {
            app_settings::update(|settings| settings.assistant.url = url, cx).unwrap();
        });
        cx.run_until_parked();
    };
    let saved_key =
        |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.assistant.saved_key());
    // From the search back past Back, round to the last field: the key, its Save off while empty.
    set_url(cx, "https://one.example.com/v1");
    cx.simulate_keystrokes("shift-tab shift-tab");
    cx.simulate_input("s3cret-of-one");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(saved_key(cx).as_deref(), Some("s3c*****"));
    let saved = cx.update(|_, cx| format!("{:?}", app_settings::current(cx)));
    assert!(!saved.contains("s3cret"), "{saved}");

    set_url(cx, "https://two.example.com/v1");
    assert_eq!(saved_key(cx), None, "another service's");
    set_url(cx, "https://one.example.com/v2");
    assert_eq!(
        saved_key(cx).as_deref(),
        Some("s3c*****"),
        "the same service"
    );
}

#[gpui::test]
fn the_eye_shows_the_saved_key_until_it_closes(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    cx.update(|_, cx| {
        app_settings::update(
            |settings| settings.assistant.url = "https://one.example.com/v1".into(),
            cx,
        )
        .unwrap();
        let entry = app_settings::current(cx).assistant.key_entry().unwrap();
        crate::state::assistant::set_key(entry, Some("s3cret-of-one".into()), cx).detach();
    });
    cx.run_until_parked();
    // The address given again looks for the key again.
    let set_url = |cx: &mut VisualTestContext, url: &'static str| {
        cx.update(|_, cx| {
            app_settings::update(|settings| settings.assistant.url = url.into(), cx).unwrap();
        });
        cx.run_until_parked();
    };
    set_url(cx, "");
    set_url(cx, "https://one.example.com/v1");
    view.update(cx, |view, cx| view.show(Section::Assistant, cx));
    cx.run_until_parked();
    let field = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, cx| view.assistant.key_field_text(cx))
    };
    let eye = |cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds("text-input-reveal").expect("the eye");
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    };
    let hidden = (String::new(), true);
    let shown = ("s3cret-of-one".to_owned(), false);
    assert_eq!(field(cx), hidden);
    eye(cx);
    assert_eq!(field(cx), shown);
    eye(cx);
    assert_eq!(field(cx), hidden);

    eye(cx);
    view.update(cx, |view, cx| view.show(Section::General, cx));
    assert_eq!(field(cx), hidden, "another section");
    view.update(cx, |view, cx| view.show(Section::Assistant, cx));
    cx.run_until_parked();
    eye(cx);
    assert_eq!(field(cx), shown);
    set_url(cx, "https://two.example.com/v1");
    assert_eq!(field(cx), hidden, "never there to be saved for another");

    // Escape hides it and leaves the field, and only then closes Settings.
    set_url(cx, "https://one.example.com/v1");
    let closed = Rc::new(Cell::new(0));
    cx.update(|_, cx| {
        let closed = closed.clone();
        cx.on_action(move |_: &CloseSettings, _| closed.set(closed.get() + 1));
    });
    eye(cx);
    assert_eq!(field(cx), shown);
    cx.simulate_keystrokes("escape");
    assert_eq!((field(cx), closed.get()), (hidden, 0));
    cx.simulate_keystrokes("escape");
    assert_eq!(closed.get(), 1);

    // What is typed is the user's: the eye only hides it.
    eye(cx);
    let left_of_the_eye = cx
        .debug_bounds("text-input-reveal")
        .expect("the eye")
        .left()
        - px(20.);
    let middle = cx
        .debug_bounds("text-input-reveal")
        .expect("the eye")
        .center()
        .y;
    cx.simulate_click(
        gpui::point(left_of_the_eye, middle),
        gpui::Modifiers::none(),
    );
    cx.simulate_input("-2");
    cx.simulate_keystrokes("escape");
    assert_eq!(field(cx), ("s3cret-of-one-2".to_owned(), true));
    assert_eq!(closed.get(), 1, "it only left the field");
}

#[gpui::test]
fn a_service_is_picked_by_name_and_another_by_its_address(cx: &mut TestAppContext) {
    use kagi_core::AssistantService::{Off, Ollama, OpenRouter, Other};
    let (view, cx) = open(cx);
    view.update(cx, |view, cx| view.show(Section::Assistant, cx));
    let pick = |cx: &mut VisualTestContext, service| {
        view.update_in(cx, |view, window, cx| {
            view.pick_service(service, window, cx);
        });
        cx.run_until_parked();
        let url = cx.update(|_, cx| app_settings::current(cx).assistant.url.clone());
        let shown = view.read_with(cx, |view, cx| view.assistant.service(cx));
        let has_key_box = cx.debug_bounds("text-input-reveal").is_some();
        (shown, url, has_key_box)
    };
    let router = "https://openrouter.ai/api/v1".to_owned();
    assert_eq!(pick(cx, OpenRouter), (OpenRouter, router.clone(), true));
    // The address it had is a start for the new one, and typed text is no other service's key.
    view.update(cx, |view, cx| view.assistant.type_key("for-the-router", cx));
    assert_eq!(pick(cx, Other), (Other, router, true));
    let typed = view.read_with(cx, |view, cx| view.assistant.key_field_text(cx));
    assert_eq!(typed, (String::new(), true));
    let ollama = "http://localhost:11434/v1".to_owned();
    assert_eq!(pick(cx, Ollama), (Ollama, ollama, false));
    assert_eq!(pick(cx, Off), (Off, String::new(), false));
}

#[gpui::test]
fn the_models_are_asked_for_when_their_list_opens(cx: &mut TestAppContext) {
    use crate::platform::assistant::fake;
    let (view, cx) = open(cx);
    cx.executor().allow_parking();
    let (url, served) = fake::answering(
        "200 OK",
        "{\"data\":[{\"id\":\"b/two\"},{\"id\":\"a/one\"}]}",
    );
    cx.update(|_, cx| {
        app_settings::update(|settings| settings.assistant.url = url, cx).unwrap();
    });
    view.update(cx, |view, cx| view.show(Section::Assistant, cx));
    cx.run_until_parked();
    assert!(!served.is_finished(), "a visit alone asks for nothing");
    let toggle = |cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds("assistant-model").expect("the list");
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    };
    toggle(cx);
    let (head, _) = served.join().unwrap();
    assert!(head.starts_with("GET /v1/models "), "{head}");
    cx.simulate_input("two");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let model = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| app_settings::current(cx).assistant.model.clone())
    };
    assert_eq!(model(cx), "b/two");

    // The service is gone by now: the list is known, and any name can be typed.
    toggle(cx);
    cx.simulate_input("c/three");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(model(cx), "c/three");
}
