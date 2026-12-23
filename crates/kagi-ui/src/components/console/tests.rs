use gpui::{KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext};

use super::{
    history::CommandHistory,
    log::{Levels, Log, LogLevel, LogLine, segments},
    *,
};
use crate::theme::Theme;

fn line(level: LogLevel, text: &str) -> LogLine {
    LogLine::new(level, text.to_owned())
}

fn texts(log: &Log) -> Vec<String> {
    (0..log.visible_len())
        .filter_map(|ix| log.visible(ix).map(|row| row.text.to_string()))
        .collect()
}

#[test]
fn multi_line_text_becomes_rows_of_one_entry() {
    let mut log = Log::new(100);
    log.push(line(
        LogLevel::Error,
        "syntax error\nLINE 1: selct\r\n\nend",
    ));
    assert_eq!(texts(&log), ["syntax error", "LINE 1: selct", "", "end"]);
    let first: Vec<bool> = (0..4)
        .filter_map(|i| log.visible(i).map(|r| r.first))
        .collect();
    assert_eq!(first, [true, false, false, false]);
    assert!((0..4).all(|i| log.visible(i).is_some_and(|r| r.entry == 0)));
}

#[test]
fn links_are_cut_at_line_breaks_and_rebased() {
    let mut log = Log::new(100);
    log.push(line(LogLevel::Info, "see users\nand orders").link(4..20, "x"));
    let second = log.visible(1).map_or_default(|r| r.links.clone());
    assert_eq!(second.len(), 1);
    assert_eq!(
        second[0].range,
        0..10,
        "cut to the second row's own offsets"
    );
    let first = log.visible(0).map(|r| r.links[0].range.clone());
    assert_eq!(first, Some(4..9));
}

#[test]
fn bad_or_overlapping_links_are_ignored() {
    let l = line(LogLevel::Info, "héllo wörld")
        .link(0..99, "past the end")
        .link(2..3, "inside é")
        .link(3..3, "empty")
        .link(0..1, "ok")
        .link(0..1, "overlap");
    assert_eq!(l.links.len(), 1);
    assert_eq!(l.links[0].target, "ok");
    let all = line(LogLevel::Info, "a b a")
        .link_all("a", "t")
        .link_all("", "t");
    assert_eq!(all.links.len(), 2);
}

#[test]
fn segments_cover_the_text() {
    let l = line(LogLevel::Info, "go to users now").link(6..11, "users");
    let parts = segments(&l.text, &l.links);
    let ranges: Vec<_> = parts.iter().map(|p| (p.range.clone(), p.link)).collect();
    assert_eq!(ranges, [(0..6, None), (6..11, Some(0)), (11..15, None)]);
    assert!(segments("", &[]).is_empty());
}

#[test]
fn capacity_drops_the_oldest_rows() {
    let mut log = Log::new(3);
    for i in 0..5 {
        let pushed = log.push(line(LogLevel::Info, &format!("m{i}")));
        assert_eq!(pushed.added, 1);
        assert_eq!(pushed.removed, usize::from(i >= 3));
    }
    assert_eq!(texts(&log), ["m2", "m3", "m4"]);
    assert_eq!(log.set_capacity(1), 2);
    assert_eq!(texts(&log), ["m4"]);
    let mut none = Log::new(0);
    none.push(line(LogLevel::Info, "x"));
    assert!(none.is_empty() && none.visible_len() == 0);
}

#[test]
fn level_filter_hides_and_restores() {
    let mut log = Log::new(100);
    log.push(line(LogLevel::Debug, "d"));
    log.push(line(LogLevel::Error, "e"));
    log.push(line(LogLevel::Warn, "w"));
    log.set_levels(Levels::at_least(LogLevel::Warn));
    assert_eq!(texts(&log), ["e", "w"]);
    log.push(line(LogLevel::Info, "hidden"));
    log.push(line(LogLevel::Error, "e2"));
    assert_eq!(texts(&log), ["e", "w", "e2"]);
    log.set_levels(Levels::ALL);
    assert_eq!(texts(&log), ["d", "e", "w", "hidden", "e2"]);
    log.set_levels(Levels::NONE);
    assert_eq!(log.visible_len(), 0);
    assert_eq!(
        Levels::NONE.with(LogLevel::Info, true),
        Levels::of([LogLevel::Info])
    );
}

#[test]
fn text_filter_keeps_whole_entries() {
    let mut log = Log::new(100);
    log.push(line(
        LogLevel::Error,
        "ERROR: relation missing\nLINE 1: from Users",
    ));
    log.push(line(LogLevel::Info, "ok"));
    log.set_query("users");
    assert_eq!(
        texts(&log),
        ["ERROR: relation missing", "LINE 1: from Users"]
    );
    log.push(line(LogLevel::Info, "more USERS"));
    log.push(line(LogLevel::Info, "nothing"));
    assert_eq!(log.visible_len(), 3);
    log.set_query("");
    assert_eq!(log.visible_len(), 5);
}

#[test]
fn trimming_keeps_filtered_rows_in_step() {
    let mut log = Log::new(3);
    log.set_query("a");
    let mut seen = 0usize;
    for text in ["a1", "b", "a2", "b", "a3", "a4"] {
        let p = log.push(line(LogLevel::Info, text));
        seen = seen + p.added - p.removed;
        assert_eq!(seen, log.visible_len());
    }
    assert_eq!(texts(&log), ["a3", "a4"]);
}

#[test]
fn visible_text_joins_rows() {
    let mut log = Log::new(10);
    log.push(line(LogLevel::Info, "a\nb"));
    log.push(line(LogLevel::Info, "c"));
    assert_eq!(log.visible_text(), "a\nb\nc");
    assert_eq!(Log::new(1).visible_text(), "");
}

#[test]
fn history_walks_back_and_forth_with_the_draft() {
    let mut h = CommandHistory::new(10);
    assert_eq!(h.previous("draft"), None);
    assert_eq!(h.next(), None);
    h.record("one");
    h.record("two");
    h.record("two");
    h.record("  ");
    assert_eq!(h.entries(), ["one", "two"]);
    assert_eq!(h.previous("typing"), Some("two"));
    assert_eq!(h.previous("ignored"), Some("one"));
    assert_eq!(h.previous("ignored"), Some("one"), "stays on the oldest");
    assert_eq!(h.next(), Some("two"));
    assert_eq!(h.next(), Some("typing"), "back to the draft");
    assert_eq!(h.next(), None);
}

#[test]
fn history_is_bounded_and_stop_ends_browsing() {
    let mut h = CommandHistory::new(2);
    for c in ["a", "b", "c"] {
        h.record(c);
    }
    assert_eq!(h.entries(), ["b", "c"]);
    h.previous("x");
    h.stop();
    assert_eq!(h.next(), None);
    assert_eq!(h.previous("y"), Some("c"));
    h.record("d");
    assert_eq!(h.next(), None, "recording stops browsing");
}

fn setup(cx: &mut TestAppContext) -> (Entity<Console>, &mut VisualTestContext) {
    cx.update(|cx| {
        Theme::init(cx);
        crate::components::init(cx);
    });
    let (console, cx) = cx.add_window_view(Console::new);
    cx.update(|window, _| window.activate_window());
    (console, cx)
}

fn type_command(console: &Entity<Console>, cx: &mut VisualTestContext, text: &str) {
    let input = console.read_with(cx, |c, _| c.input.clone());
    cx.update(|window, cx| window.focus(&input.focus_handle(cx), cx));
    cx.simulate_input(text);
}

fn press_enter(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("enter");
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
}

#[gpui::test]
fn push_extend_and_clear_keep_the_list_in_step(cx: &mut TestAppContext) {
    let (console, cx) = setup(cx);
    console.update(cx, |c, cx| {
        c.push(LogLine::new(LogLevel::Info, "a\nb"), cx);
        c.extend([LogLine::new(LogLevel::Error, "c")], cx);
        assert_eq!((c.len(), c.list.item_count()), (3, 3));
        c.set_levels(Levels::at_least(LogLevel::Error), cx);
        assert_eq!(c.list.item_count(), 1);
        c.set_levels(Levels::ALL, cx);
        c.set_query("b", cx);
        assert_eq!(
            (c.list.item_count(), c.query()),
            (2, "b"),
            "the whole entry stays"
        );
        c.clear(cx);
        assert_eq!((c.len(), c.list.item_count()), (0, 0));
    });
}

#[gpui::test]
fn capacity_keeps_the_list_count_right(cx: &mut TestAppContext) {
    cx.update(|cx| {
        Theme::init(cx);
        crate::components::init(cx);
    });
    let (console, cx) = cx.add_window_view(|window, cx| Console::new(window, cx).capacity(2));
    console.update(cx, |c, cx| {
        for i in 0..5 {
            c.push(LogLine::new(LogLevel::Info, format!("m{i}")), cx);
        }
        assert_eq!((c.len(), c.list.item_count()), (2, 2));
    });
}

#[gpui::test]
fn enter_submits_records_and_empties_the_input(cx: &mut TestAppContext) {
    let (console, cx) = setup(cx);
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&console, move |_, event: &ConsoleEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    type_command(&console, cx, "select 1");
    press_enter(cx);
    assert_eq!(*events.borrow(), [ConsoleEvent::Submit("select 1".into())]);
    console.read_with(cx, |c, cx| {
        assert_eq!(c.history(), ["select 1"]);
        assert!(c.input.read(cx).text().is_empty());
    });
    press_enter(cx);
    assert_eq!(events.borrow().len(), 1, "an empty command is not sent");
}

#[gpui::test]
fn up_and_down_walk_the_history(cx: &mut TestAppContext) {
    let (console, cx) = setup(cx);
    for cmd in ["one", "two"] {
        type_command(&console, cx, cmd);
        press_enter(cx);
    }
    type_command(&console, cx, "dra");
    let text = |cx: &mut VisualTestContext| {
        console.read_with(cx, |c, cx| c.input.read(cx).text().to_string())
    };
    cx.simulate_keystrokes("up");
    assert_eq!(text(cx), "two");
    cx.simulate_keystrokes("up");
    assert_eq!(text(cx), "one");
    cx.simulate_keystrokes("down");
    assert_eq!(text(cx), "two");
    cx.simulate_keystrokes("down");
    assert_eq!(text(cx), "dra", "the draft comes back");
}

#[gpui::test]
fn escape_clears_the_input_only_when_it_has_text(cx: &mut TestAppContext) {
    let (console, cx) = setup(cx);
    type_command(&console, cx, "abc");
    cx.simulate_keystrokes("escape");
    console.read_with(cx, |c, cx| assert!(c.input.read(cx).text().is_empty()));
}

#[gpui::test]
fn clicking_a_link_reports_its_target(cx: &mut TestAppContext) {
    let (console, cx) = setup(cx);
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&console, move |_, event: &ConsoleEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    console.update(cx, |c, cx| {
        c.push(
            LogLine::new(LogLevel::Error, "no such table users").link(14..19, "table:users"),
            cx,
        );
    });
    cx.run_until_parked();
    let link = cx.debug_bounds("console-link-0-1").expect("link painted");
    cx.simulate_click(link.center(), Modifiers::none());
    assert_eq!(*events.borrow(), [ConsoleEvent::Link("table:users".into())]);
}

fn with_completer(cx: &mut TestAppContext) -> (Entity<Console>, &mut VisualTestContext) {
    cx.update(|cx| {
        Theme::init(cx);
        crate::components::init(cx);
    });
    let (console, cx) = cx.add_window_view(|window, cx| {
        Console::new(window, cx).completer(|typed| {
            ["select", "set", "show columns", "show tables"]
                .into_iter()
                .filter(|word| word.starts_with(typed))
                .map(str::to_owned)
                .collect()
        })
    });
    cx.update(|window, _| window.activate_window());
    (console, cx)
}

fn typed(console: &Entity<Console>, cx: &VisualTestContext) -> String {
    console.read_with(cx, |c, cx| c.input.read(cx).text().to_string())
}

#[gpui::test]
fn tab_completes_the_command_line_and_then_steps_through_the_candidates(cx: &mut TestAppContext) {
    let (console, cx) = with_completer(cx);
    type_command(&console, cx, "sel");
    cx.simulate_keystrokes("tab");
    assert_eq!(typed(&console, cx), "select");
    // "sh" has two candidates sharing "show ": Tab extends, then cycles.
    cx.simulate_keystrokes("backspace backspace backspace backspace backspace backspace");
    cx.simulate_input("sh");
    cx.simulate_keystrokes("tab");
    assert_eq!(typed(&console, cx), "show ");
    cx.simulate_keystrokes("tab");
    assert_eq!(typed(&console, cx), "show columns");
    cx.simulate_keystrokes("tab");
    assert_eq!(typed(&console, cx), "show tables");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(typed(&console, cx), "show columns");
}

#[gpui::test]
fn tab_with_nothing_to_complete_leaves_the_text_alone(cx: &mut TestAppContext) {
    let (console, cx) = with_completer(cx);
    type_command(&console, cx, "zzz");
    cx.simulate_keystrokes("tab");
    /*
     * Nothing completed. (A test window has no `Root` to move focus, so the
     * key falls through to the input as a tab character.)
     */
    assert_eq!(typed(&console, cx).trim_end_matches('\t'), "zzz");
}

#[gpui::test]
fn without_a_completer_tab_is_not_taken(cx: &mut TestAppContext) {
    let (console, cx) = setup(cx);
    type_command(&console, cx, "sel");
    cx.simulate_keystrokes("tab");
    assert_eq!(
        typed(&console, cx).trim_end_matches('\t'),
        "sel",
        "not completed"
    );
}

fn log_of_entries() -> Log {
    let mut log = Log::new(100);
    log.push(line(LogLevel::Info, "a"));
    log.push(line(LogLevel::Error, "b1\nb2"));
    log.push(line(LogLevel::Debug, "c"));
    log.push(line(LogLevel::Info, "d"));
    log
}

#[test]
fn entries_are_found_by_a_search_over_the_visible_rows() {
    let log = log_of_entries();
    // Rows: a(0) b1(1) b2(1) c(2) d(3) -> visible 0..5.
    assert_eq!(log.first_visible_from(0), 0);
    assert_eq!(log.first_visible_from(1), 1);
    assert_eq!(log.first_visible_from(2), 3);
    assert_eq!(log.first_visible_from(4), 5, "past the last");
    assert_eq!(log.entry_at(2), Some(1));
    assert_eq!(log.neighbor_entry(1, true), Some(2));
    assert_eq!(log.neighbor_entry(1, false), Some(0));
    assert_eq!(log.neighbor_entry(0, false), None);
    assert_eq!(log.neighbor_entry(3, true), None);
}

#[test]
fn rows_of_an_entry_range_keep_multi_row_entries_whole() {
    let log = log_of_entries();
    let texts: Vec<_> = log.rows_of(1, 2).map(|r| r.text.to_string()).collect();
    assert_eq!(texts, ["b1", "b2", "c"]);
    assert_eq!(log.rows_of(3, 9).count(), 1);
    assert_eq!(log.rows_of(5, 9).count(), 0);
}

#[test]
fn neighbors_skip_entries_the_filter_hides() {
    let mut log = log_of_entries();
    log.set_levels(Levels::at_least(LogLevel::Info));
    // c (Debug, entry 2) is hidden.
    assert_eq!(log.neighbor_entry(1, true), Some(3));
    assert_eq!(log.neighbor_entry(3, false), Some(1));
}

fn lines_console(cx: &mut TestAppContext) -> (Entity<Console>, &mut VisualTestContext) {
    let (console, cx) = setup(cx);
    console.update(cx, |c, cx| {
        c.push(LogLine::new(LogLevel::Info, "connected").time(0), cx);
        c.push(
            LogLine::new(LogLevel::Error, "syntax error\n  LINE 1: selct"),
            cx,
        );
        c.push(LogLine::new(LogLevel::Debug, "noise"), cx);
        c.push(LogLine::new(LogLevel::Success, "done"), cx);
    });
    cx.run_until_parked();
    cx.update(|_, _| {});
    (console, cx)
}

fn click_row(cx: &mut VisualTestContext, selector: &'static str, modifiers: Modifiers) {
    let bounds = cx.debug_bounds(selector).expect("row painted");
    cx.simulate_click(bounds.center(), modifiers);
}

fn selected(console: &Entity<Console>, cx: &VisualTestContext) -> Option<String> {
    console.read_with(cx, |c, _| c.selected_text())
}

#[gpui::test]
fn clicking_a_line_selects_its_whole_entry(cx: &mut TestAppContext) {
    let (console, cx) = lines_console(cx);
    // Rows: 0 connected, 1 syntax error, 2 LINE 1, 3 noise, 4 done.
    click_row(cx, "console-row-0", Modifiers::none());
    assert_eq!(
        selected(&console, cx).as_deref(),
        Some("00:00:00 INFO  connected")
    );
    click_row(cx, "console-row-2", Modifiers::none());
    assert_eq!(
        selected(&console, cx).as_deref(),
        Some("ERROR syntax error\n        LINE 1: selct"),
        "both rows of the entry; the second is indented past the level column"
    );
}

#[gpui::test]
fn shift_click_extends_from_the_anchor(cx: &mut TestAppContext) {
    let (console, cx) = lines_console(cx);
    click_row(cx, "console-row-0", Modifiers::none());
    click_row(cx, "console-row-4", Modifiers::shift());
    let text = selected(&console, cx).unwrap();
    assert_eq!(text.lines().count(), 5);
    assert!(text.starts_with("00:00:00 INFO  connected") && text.ends_with("OK    done"));
    click_row(cx, "console-row-3", Modifiers::shift());
    assert!(selected(&console, cx).unwrap().ends_with("DEBUG noise"));
}

#[gpui::test]
fn the_keys_copy_move_extend_select_all_and_clear(cx: &mut TestAppContext) {
    let (console, cx) = lines_console(cx);
    click_row(cx, "console-row-1", Modifiers::none());
    cx.simulate_keystrokes("secondary-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert!(
        copied
            .as_deref()
            .is_some_and(|t| t.starts_with("ERROR syntax error"))
    );
    cx.simulate_keystrokes("down");
    assert_eq!(selected(&console, cx).as_deref(), Some("DEBUG noise"));
    cx.simulate_keystrokes("shift-down");
    assert_eq!(
        selected(&console, cx).as_deref(),
        Some("DEBUG noise\nOK    done")
    );
    cx.simulate_keystrokes("up up up");
    assert_eq!(
        selected(&console, cx).as_deref(),
        Some("00:00:00 INFO  connected")
    );
    cx.simulate_keystrokes("up");
    assert_eq!(
        selected(&console, cx).as_deref(),
        Some("00:00:00 INFO  connected"),
        "stays on the first"
    );
    cx.simulate_keystrokes("secondary-a");
    assert_eq!(selected(&console, cx).unwrap().lines().count(), 5);
    cx.simulate_keystrokes("escape");
    assert_eq!(selected(&console, cx), None);
}

#[gpui::test]
fn lines_the_filter_hides_are_left_out_and_clearing_forgets_the_selection(cx: &mut TestAppContext) {
    let (console, cx) = lines_console(cx);
    click_row(cx, "console-row-0", Modifiers::none());
    click_row(cx, "console-row-4", Modifiers::shift());
    console.update(cx, |c, cx| {
        c.set_levels(Levels::at_least(LogLevel::Info), cx);
    });
    let text = selected(&console, cx).unwrap();
    assert!(!text.contains("noise"), "{text}");
    console.update(cx, Console::clear);
    assert_eq!(selected(&console, cx), None);
}

#[gpui::test]
fn up_with_nothing_selected_starts_at_the_newest_line(cx: &mut TestAppContext) {
    let (console, cx) = lines_console(cx);
    let log = console.read_with(cx, |c, _| c.log_focus.clone());
    cx.update(|window, cx| window.focus(&log, cx));
    cx.simulate_keystrokes("up");
    assert_eq!(selected(&console, cx).as_deref(), Some("OK    done"));
}

#[gpui::test]
fn hidden_columns_start_the_text_at_the_left(cx: &mut TestAppContext) {
    cx.update(|cx| {
        Theme::init(cx);
        crate::components::init(cx);
    });
    let text_left = |cx: &mut TestAppContext, columns: bool| {
        let (console, cx) =
            cx.add_window_view(move |window, cx| Console::new(window, cx).columns(columns));
        console.update(cx, |c, cx| {
            c.push(LogLine::new(LogLevel::Info, "dumped"), cx);
        });
        cx.run_until_parked();
        let row = cx.debug_bounds("console-row-0").expect("the row");
        let text = cx.debug_bounds("console-text-0").expect("its text");
        text.left() - row.left()
    };
    let shown = text_left(cx, true);
    let hidden = text_left(cx, false);
    assert!(hidden < shown / 4., "{hidden:?} against {shown:?}");
}

#[gpui::test]
fn a_long_line_stays_one_row_and_the_log_scrolls_sideways_to_it(cx: &mut TestAppContext) {
    let (console, cx) = setup(cx);
    console.update(cx, |c, cx| {
        c.push(LogLine::new(LogLevel::Info, "short"), cx);
        c.push(LogLine::new(LogLevel::Info, "word ".repeat(200)), cx);
    });
    cx.run_until_parked();
    let short = cx.debug_bounds("console-row-0").expect("the short row");
    let long = cx.debug_bounds("console-row-1").expect("the long row");
    let view = cx.debug_bounds("console-sideways").expect("the log");
    assert_eq!(long.size.height, short.size.height, "one row, not wrapped");
    assert!(
        long.size.width > view.size.width * 2.,
        "{long:?} is as wide as its line, past the log's {view:?}"
    );
    console.update(cx, super::Console::clear);
    cx.run_until_parked();
    console.update(cx, |c, cx| c.push(LogLine::new(LogLevel::Info, "x"), cx));
    cx.run_until_parked();
    let row = cx.debug_bounds("console-row-0").expect("a row");
    let view = cx.debug_bounds("console-sideways").expect("the log");
    assert_eq!(
        row.size.width, view.size.width,
        "cleared, as wide as the log"
    );
}

#[gpui::test]
fn a_batch_past_the_capacity_lands_as_one_change(cx: &mut TestAppContext) {
    cx.update(|cx| {
        Theme::init(cx);
        crate::components::init(cx);
    });
    let (console, cx) = cx.add_window_view(|window, cx| Console::new(window, cx).capacity(3));
    console.update(cx, |c, cx| {
        c.push(LogLine::new(LogLevel::Info, "first"), cx);
        c.extend(
            (0..50).map(|i| LogLine::new(LogLevel::Info, format!("m{i}"))),
            cx,
        );
        assert_eq!((c.len(), c.list.item_count()), (3, 3));
        c.extend([], cx);
        assert_eq!(c.list.item_count(), 3);
    });
}

#[gpui::test]
fn a_sideways_swipe_scrolls_and_the_wheel_stays_up_and_down(cx: &mut TestAppContext) {
    use gpui::{ScrollDelta, ScrollWheelEvent, point};

    let (console, cx) = setup(cx);
    console.update(cx, |c, cx| {
        for _ in 0..3 {
            c.push(LogLine::new(LogLevel::Info, "word ".repeat(200)), cx);
        }
    });
    cx.run_until_parked();
    let view = cx.debug_bounds("console-sideways").expect("the log");
    let offset = |cx: &mut VisualTestContext| console.read_with(cx, |c, _| c.sideways.offset().x);
    let wheel = |cx: &mut VisualTestContext, x: f32, y: f32| {
        cx.simulate_event(ScrollWheelEvent {
            position: view.center(),
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            ..Default::default()
        });
        cx.run_until_parked();
    };
    wheel(cx, 0., -40.);
    assert_eq!(offset(cx), px(0.), "the wheel doesn't move it sideways");
    wheel(cx, -120., 0.);
    assert!(offset(cx) < px(0.), "a sideways swipe does");
}
