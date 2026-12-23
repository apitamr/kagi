use gpui::{Modifiers, TestAppContext, VisualTestContext};

use super::*;

fn viewer(cx: &mut TestAppContext) -> (gpui::Entity<ValueView>, &mut VisualTestContext) {
    cx.update(crate::init);
    let (view, cx) = cx.add_window_view(|_, cx| ValueView::new(cx));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (view, cx)
}

fn show(view: &gpui::Entity<ValueView>, cx: &mut VisualTestContext, value: &str) {
    view.update(cx, |v, cx| v.set_value(value.to_owned(), cx));
    cx.run_until_parked();
    cx.simulate_mouse_move(
        gpui::point(gpui::px(5.), gpui::px(5.)),
        None,
        Modifiers::none(),
    );
}

#[gpui::test]
fn values_are_shown_as_the_kind_they_are(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    let cases = [
        (NULL_CELL, ValueKind::Null, 0),
        ("", ValueKind::Text, 0),
        ("hello\nworld", ValueKind::Text, 2),
        ("42", ValueKind::Number, 1),
        ("true", ValueKind::Boolean, 1),
        ("\\x0102030405060708090a0b0c0d0e0f1011", ValueKind::Bytes, 2),
        (r#"{"a":1,"b":[2,3]}"#, ValueKind::Json, 7),
    ];
    for (text, kind, lines) in cases {
        show(&view, cx, text);
        view.read_with(cx, |v, _| {
            assert_eq!((v.kind(), v.line_count()), (kind, lines), "{text:?}");
        });
    }
}

#[gpui::test]
fn json_can_be_shown_as_written(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    show(&view, cx, r#"{"a":1}"#);
    view.read_with(cx, |v, _| assert_eq!(v.line_count(), 3));
    view.update(cx, |v, cx| v.set_pretty(false, cx));
    view.read_with(cx, |v, _| {
        assert_eq!((v.line_count(), v.is_pretty()), (1, false));
    });
}

#[gpui::test]
fn the_kind_can_be_forced(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    show(&view, cx, r#"{"a":1}"#);
    view.update(cx, |v, cx| v.set_kind(Some(ValueKind::Text), cx));
    view.read_with(cx, |v, _| {
        assert_eq!((v.kind(), v.line_count()), (ValueKind::Text, 1));
    });
    view.update(cx, |v, cx| v.set_kind(None, cx));
    view.read_with(cx, |v, _| assert_eq!(v.kind(), ValueKind::Json));
    view.update(cx, |v, cx| v.set_kind(Some(ValueKind::Bytes), cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.line_count(), 1, "not hex, so shown as text instead");
    });
}

#[gpui::test]
fn lines_paint_and_hex_rows_paint(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    show(&view, cx, "one\ntwo");
    assert!(cx.debug_bounds("value-line-0").is_some());
    show(&view, cx, "\\x00ff");
    assert!(cx.debug_bounds("value-row-0").is_some());
    show(&view, cx, NULL_CELL);
    assert!(cx.debug_bounds("value-line-0").is_none() && cx.debug_bounds("value-row-0").is_none());
    view.update(cx, |v, cx| v.set_wrap(false, cx));
    show(&view, cx, "one");
    assert!(
        cx.debug_bounds("value-line-0").is_some(),
        "unwrapped lines paint too"
    );
}

#[gpui::test]
fn a_wrapped_line_without_spaces_stays_in_the_view(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    let long = format!(
        r#"{{"payload": "{}"}}"#,
        r#"{\"checksum\":\"81c865a7\"}"#.repeat(40)
    );
    show(&view, cx, &long);
    let header = cx.debug_bounds("value-header").expect("header");
    let text = cx.debug_bounds("value-text-1").expect("the long line");
    assert!(
        text.right() <= header.right(),
        "{:?} wraps inside {:?}",
        text.right(),
        header.right()
    );
}

#[gpui::test]
fn an_unwrapped_line_runs_on_past_the_view_to_scroll_to(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    view.update(cx, |v, cx| v.set_wrap(false, cx));
    let long = format!(
        "short\n{}",
        "SRID=4326;MULTIPOINT(106.8272 -6.1754) ".repeat(40)
    );
    show(&view, cx, &long);
    let header = cx.debug_bounds("value-header").expect("header");
    let line = cx.debug_bounds("value-line-1").expect("the long line");
    assert!(
        line.size.width > header.size.width,
        "{:?} runs past {:?}, whole, for the list to scroll to",
        line.size.width,
        header.size.width
    );
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: gpui::point(header.center().x, line.center().y),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(-300.), gpui::px(0.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let scrolled = cx.debug_bounds("value-line-1").expect("still shown");
    assert!(
        scrolled.left() < line.left(),
        "{:?} moved left of {:?}",
        scrolled.left(),
        line.left()
    );
}

#[gpui::test]
fn the_copy_button_copies_the_raw_value(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    show(&view, cx, r#"{"a":1}"#);
    let header = cx.debug_bounds("value-header").expect("header");
    cx.simulate_click(
        gpui::point(header.right() - gpui::px(16.), header.center().y),
        Modifiers::none(),
    );
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(
        copied.as_deref(),
        Some(r#"{"a":1}"#),
        "as written, not re-indented"
    );
    show(&view, cx, NULL_CELL);
    let header = cx.debug_bounds("value-header").expect("header");
    cx.simulate_click(
        gpui::point(header.right() - gpui::px(16.), header.center().y),
        Modifiers::none(),
    );
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("NULL")
    );
}

#[gpui::test]
fn huge_values_are_cut(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    let text = "x".repeat(MAX_SHOWN + 1000);
    view.update(cx, |v, cx| v.set_value(text, cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.cut, 1000);
        assert!(v.line_count() <= MAX_SHOWN / MAX_LINE_CHARS + 1);
    });
    let hex = format!("\\x{}", "ab".repeat(MAX_BYTES + 10));
    view.update(cx, |v, cx| v.set_value(hex, cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.cut, 10);
        assert_eq!(v.line_count(), row_count(MAX_BYTES));
    });
}

#[test]
fn long_lines_split_on_character_boundaries() {
    assert_eq!(split_long("short"), ["short"]);
    let line = "é".repeat(MAX_LINE_CHARS * 2 + 5);
    let parts = split_long(&line);
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0].chars().count(), MAX_LINE_CHARS);
    assert_eq!(parts[2].chars().count(), 5);
    assert_eq!(parts.concat(), line);
    assert_eq!(split_long(""), [""]);
}

#[test]
fn text_is_cut_at_a_character_boundary() {
    let text = format!("{}é", "x".repeat(MAX_SHOWN - 1));
    let (shown_text, cut) = shown(&text);
    assert_eq!(
        shown_text.len(),
        MAX_SHOWN - 1,
        "the é would straddle the limit"
    );
    assert_eq!(cut, 2);
    assert_eq!(shown("abc"), ("abc", 0));
}

#[gpui::test]
fn text_is_never_taken_for_bytes_and_bytes_come_as_they_are(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    view.update(cx, |v, cx| v.set_text("\\xdeadbeef", cx));
    view.read_with(cx, |v, _| assert_eq!(v.kind(), ValueKind::Text));
    view.update(cx, |v, cx| v.set_text("{\"a\": 1}", cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.kind(), ValueKind::Json, "still told");
    });

    view.update(cx, |v, cx| v.set_bytes(vec![0xde, 0xad], cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.kind(), ValueKind::Bytes);
        assert_eq!(v.current(), "\\xdead", "what Copy gives");
        assert_eq!(v.line_count(), 1);
    });
    view.update(cx, |v, cx| v.set_value("\\xdeadbeef", cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.kind(), ValueKind::Bytes, "guessed again");
    });
}

#[gpui::test]
fn json_folds_by_its_blocks_from_the_chevrons(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    /*
     * {        0
     *   "a": { 1
     *     "b": 1
     *   },     3
     *   "c": [ 4
     *     2    5
     *   ]      6
     * }        7
     */
    show(&view, cx, r#"{"a":{"b":1},"c":[2]}"#);
    view.read_with(cx, |v, _| assert_eq!(v.line_count(), 8));
    let chevron = cx
        .debug_bounds("value-fold-1")
        .expect("a chevron on `\"a\": {`");
    cx.simulate_click(chevron.center(), Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.is_folded(1));
        assert_eq!(v.line_count(), 6, "`\"b\": 1` and `}},` hidden");
        assert_eq!(v.list.item_count(), 6, "the list was spliced to match");
    });
    view.update(cx, |v, cx| v.toggle_fold(0, cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.line_count(), 1, "the whole document");
        assert_eq!(v.list.item_count(), 1);
    });
    view.update(cx, |v, cx| v.toggle_fold(2, cx));
    view.read_with(cx, |v, _| {
        assert!(!v.is_folded(2), "a line opening nothing");
    });

    show(&view, cx, r#"{"a":{"b":1},"c":[2]}"#);
    view.read_with(cx, |v, _| assert_eq!(v.line_count(), 8));
    show(&view, cx, "plain {\ntext ]");
    assert!(cx.debug_bounds("value-fold-0").is_none());

    show(&view, cx, r#"{"a":{"b":1},"c":[2]}"#);
    view.update(cx, |v, cx| v.toggle_fold(4, cx));
    view.read_with(cx, |v, _| {
        assert_eq!((v.line_count(), v.list.item_count()), (6, 6));
    });
    view.update(cx, |v, cx| v.toggle_fold(4, cx));
    view.read_with(cx, |v, _| {
        assert_eq!((v.line_count(), v.list.item_count()), (8, 8));
    });
}

#[gpui::test]
fn a_long_line_keeps_the_blocks_folding(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    let long = "x".repeat(MAX_LINE_CHARS + 10);
    // `{`, `"a": "xxx…"` split in two rows, `"b": [`, `1`, `]`, `}`.
    show(&view, cx, &format!(r#"{{"a":"{long}","b":[1]}}"#));
    view.read_with(cx, |v, _| assert_eq!(v.line_count(), 7));
    view.update(cx, |v, cx| v.toggle_fold(3, cx));
    view.read_with(cx, |v, _| {
        assert!(v.is_folded(3), "`\"b\": [` still folds");
        assert_eq!((v.line_count(), v.list.item_count()), (5, 5));
    });
    view.update(cx, |v, cx| v.toggle_fold(0, cx));
    view.read_with(cx, |v, _| assert_eq!(v.line_count(), 1));
    view.update(cx, |v, cx| v.toggle_fold(0, cx));
    view.read_with(cx, |v, _| {
        assert_eq!((v.line_count(), v.list.item_count()), (5, 5));
    });
}

#[gpui::test]
fn a_string_split_over_rows_is_colored_as_one(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    let long = "7".repeat(MAX_LINE_CHARS + 10);
    show(&view, cx, &format!(r#"{{"a":"{long}"}}"#));
    view.read_with(cx, |v, _| {
        let Content::Lines(lines) = &v.content else {
            panic!("lines");
        };
        // `{`, then `"a": "777…` and its rest, then `}`.
        let rest = &lines[2];
        assert!(
            rest.tokens
                .iter()
                .all(|(_, token)| *token == json::Token::String),
            "{:?}",
            rest.tokens
        );
    });
}

#[test]
fn finds_every_place_ignoring_case() {
    use super::found_ranges;
    assert_eq!(found_ranges("Ana and ana", "AN"), [0..2, 4..6, 8..10]);
    assert_eq!(found_ranges("aaaa", "aa"), [0..2, 2..4], "not overlapping");
    assert_eq!(found_ranges("Straße STRASSE", "straße"), vec![0..7]);
    assert_eq!(found_ranges("ÉCOLE école", "éc"), [0..3, 7..10]);
    assert!(found_ranges("abc", "").is_empty());
    assert!(found_ranges("ab", "abc").is_empty(), "past the end");
}

#[gpui::test]
fn a_wrapped_value_scrolls_down(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    let rows: Vec<String> = (0..300).map(|n| format!("{{\"n\": {n}}}")).collect();
    show(&view, cx, &format!("[{}]", rows.join(",")));
    let header = cx.debug_bounds("value-header").expect("header");
    let top = cx.debug_bounds("value-line-3").expect("an early line");
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: gpui::point(header.center().x, top.center().y),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-300.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let moved = cx.debug_bounds("value-line-3").map(|b| b.top());
    assert!(
        moved.is_none_or(|t| t < top.top()),
        "{moved:?} moved up from {:?}",
        top.top()
    );
}

#[gpui::test]
fn a_replaced_value_keeps_its_place_and_folds(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    let page = |first: usize| {
        let rows: Vec<String> = (first..first + 300)
            .map(|n| format!("{{\"n\": {n}}}"))
            .collect();
        format!("[{}]", rows.join(","))
    };
    show(&view, cx, &page(0));
    view.update(cx, |v, cx| v.toggle_fold(1, cx));
    let header = cx.debug_bounds("value-header").expect("header");
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: gpui::point(header.center().x, header.bottom() + gpui::px(50.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-300.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let before = view.update(cx, |v, _| v.list.first_visible_item());
    assert!(before > 0, "scrolled");

    view.update(cx, |v, cx| v.replace_value(page(0), cx));
    view.update(cx, |v, cx| v.replace_value(page(1), cx));
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(v.list.first_visible_item(), before);
        assert!(v.folded.contains(&1));
    });

    show(&view, cx, &page(2));
    view.update(cx, |v, _| {
        assert_eq!(v.list.first_visible_item(), 0);
        assert!(v.folded.is_empty());
    });
}

fn copied(cx: &mut VisualTestContext) -> Option<String> {
    cx.simulate_keystrokes("secondary-c");
    cx.read_from_clipboard().and_then(|item| item.text())
}

#[gpui::test]
fn text_is_selected_and_copied(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    show(&view, cx, r#"{"a":{"b":1},"c":2}"#);
    let line = |cx: &mut VisualTestContext, ix: usize| {
        let name: &'static str = ["value-text-0", "value-text-1", "value-text-2"][ix];
        cx.debug_bounds(name).expect("the line")
    };
    let (from, to) = (line(cx, 1), line(cx, 2));
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_down(
        from.origin + gpui::point(px(1.), px(5.)),
        left,
        Modifiers::none(),
    );
    let end = gpui::point(to.right() + px(50.), to.center().y);
    cx.simulate_mouse_move(end, left, Modifiers::none());
    cx.simulate_mouse_up(end, left, Modifiers::none());
    assert_eq!(copied(cx).as_deref(), Some("  \"a\": {\n    \"b\": 1"));

    // Folded lines are part of what is selected.
    view.update(cx, |v, cx| v.toggle_fold(1, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-a");
    let whole = pretty_json(r#"{"a":{"b":1},"c":2}"#);
    assert_eq!(copied(cx), whole);

    // A new value drops the selection, and copying nothing leaves the clipboard.
    show(&view, cx, "other");
    assert_eq!(copied(cx), whole);
}

#[gpui::test]
fn a_long_line_is_copied_as_one(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    let long = "é".repeat(MAX_LINE_CHARS + 10);
    show(&view, cx, &long);
    let at = cx.debug_bounds("value-text-0").expect("the line").origin;
    cx.simulate_click(at + gpui::point(px(1.), px(5.)), Modifiers::none());
    cx.simulate_keystrokes("secondary-a");
    assert_eq!(copied(cx), Some(long));
}

fn at(cx: &mut VisualTestContext, name: &'static str) -> gpui::Point<gpui::Pixels> {
    cx.debug_bounds(name).expect("drawn").origin + gpui::point(px(1.), px(5.))
}

#[gpui::test]
fn a_drag_held_outside_scrolls_on(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    let text: Vec<String> = (0..500).map(|line| format!("line {line}")).collect();
    let left = gpui::MouseButton::Left;
    for wrap in [true, false] {
        view.update(cx, |v, cx| v.set_wrap(wrap, cx));
        show(&view, cx, &text.join("\n"));
        let from = at(cx, "value-line-0");
        cx.simulate_mouse_down(from, left, Modifiers::none());
        let below = cx.update(|window, _| window.viewport_size().height) + px(100.);
        cx.simulate_mouse_move(gpui::point(px(60.), below), left, Modifiers::none());
        for _ in 0..100 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(30));
            cx.run_until_parked();
        }
        let lines = copied(cx).expect("copied").lines().count();
        assert!(lines > 150 && lines < 300, "{wrap}: {lines}");
        cx.simulate_mouse_up(gpui::point(px(60.), below), left, Modifiers::none());
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(copied(cx).expect("copied").lines().count(), lines, "let go");
    }
}

#[gpui::test]
fn a_selection_follows_its_text_as_a_live_page_grows(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    let page = |ids: std::ops::Range<u32>| {
        let rows: Vec<_> = ids
            .rev()
            .map(|id| format!(r#"{{"id":{id},"q":0}}"#))
            .collect();
        format!("[{}]", rows.join(","))
    };
    show(&view, cx, &page(0..5));
    // The first record's `"q": 0`, the same in every record.
    let from = at(cx, "value-text-3");
    cx.simulate_event(gpui::MouseDownEvent {
        position: from,
        click_count: 3,
        ..Default::default()
    });
    let selected = |view: &ValueView, cx: &gpui::App| {
        let (_, ends, _) = view.selection.read(cx).held();
        ends.map(|(start, _)| start.0)
    };
    view.read_with(cx, |v, cx| assert_eq!(selected(v, cx), Some(3)));
    view.update(cx, |v, cx| v.replace_value(page(0..7), cx));
    view.read_with(cx, |v, cx| {
        assert_eq!(selected(v, cx), Some(11), "two records down");
    });
    // The record beside changes, and the last ones drop off: it stays.
    let changed = page(2..8).replace(r#""id":5"#, r#""id":55"#);
    view.update(cx, |v, cx| v.replace_value(changed, cx));
    view.read_with(cx, |v, cx| {
        assert_eq!(selected(v, cx), Some(15), "found by its own record");
    });
    // Its own record changes beside it: the text is where it was.
    let changed = page(2..8).replace(r#""id":4"#, r#""id":44"#);
    view.update(cx, |v, cx| v.replace_value(changed, cx));
    view.read_with(cx, |v, cx| assert_eq!(selected(v, cx), Some(15)));
    view.update(cx, |v, cx| v.replace_value(page(2..3), cx));
    view.read_with(cx, |v, cx| {
        assert_eq!(selected(v, cx), None, "gone with its record");
    });
}

#[gpui::test]
fn a_dump_is_copied_as_hex(cx: &mut TestAppContext) {
    let (view, cx) = viewer(cx);
    show(&view, cx, "\\x0102030405060708090a0b0c0d0e0f1011");
    let from = at(cx, "value-row-0");
    cx.simulate_click(from, Modifiers::none());
    cx.simulate_keystrokes("secondary-a");
    let hex = "01 02 03 04 05 06 07 08  09 0a 0b 0c 0d 0e 0f 10\n11";
    assert_eq!(copied(cx).as_deref(), Some(hex));
}
