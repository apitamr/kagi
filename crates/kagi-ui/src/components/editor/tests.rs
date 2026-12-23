use std::{cell::RefCell, rc::Rc};

use gpui::{Entity, TestAppContext, VisualTestContext, div};

use super::lsp::{CompletionItem, CompletionKind, Diagnostic, DiagnosticSeverity, Position};
use super::lsp_actions::{CodeAction, SignatureHelp, TextEdit};

use super::*;

// The keys that differ on a Mac by more than Cmd for Ctrl: to the text's start and end, and folding.
#[cfg(target_os = "macos")]
const KEYS: [&str; 4] = ["cmd-up", "cmd-down", "cmd-alt-[", "cmd-alt-]"];
#[cfg(not(target_os = "macos"))]
const KEYS: [&str; 4] = ["ctrl-home", "ctrl-end", "ctrl-shift-[", "ctrl-shift-]"];
const TEXT_START: &str = KEYS[0];
const TEXT_END: &str = KEYS[1];
const FOLD: &str = KEYS[2];
const UNFOLD: &str = KEYS[3];

fn setup(
    cx: &mut TestAppContext,
    build: impl FnOnce(Editor) -> Editor + 'static,
) -> (Entity<Editor>, &mut VisualTestContext) {
    cx.update(crate::init);
    let (editor, cx) = cx.add_window_view(|window, cx| build(Editor::new(window, cx)));
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    (editor, cx)
}

fn text(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |e, _| e.text().to_owned())
}

#[gpui::test]
fn plain_typing_pairs_and_indents(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.language(Language::Rust));
    cx.simulate_input("fn main(");
    assert_eq!(text(&editor, cx), "fn main()");
    cx.simulate_input(") {");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("x");
    assert_eq!(text(&editor, cx), "fn main() {\n    x\n}");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(text(&editor, cx), "fn main() {\n    \n}");
}

#[gpui::test]
fn plain_selection_and_clipboard(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("one two"));
    cx.simulate_keystrokes("shift-end secondary-x");
    assert_eq!(text(&editor, cx), "");
    cx.simulate_keystrokes("secondary-v secondary-v");
    assert_eq!(text(&editor, cx), "one twoone two");
}

#[gpui::test]
fn select_all_takes_the_whole_text(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("one\ntwo"));
    cx.simulate_keystrokes("secondary-a backspace");
    assert_eq!(text(&editor, cx), "");
}

// Elsewhere Ctrl+A is left to Vim.
#[cfg(target_os = "macos")]
#[gpui::test]
fn select_all_works_with_vim(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e);
    editor.update(cx, |e, cx| {
        e.set_vim_mode(true, cx);
        e.set_text("one\ntwo", cx);
    });
    cx.simulate_keystrokes("secondary-a");
    assert_eq!(editor.read_with(cx, |e, _| e.mode()), Some(VimMode::Visual));
    cx.simulate_keystrokes("secondary-c");
    let clipboard = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(clipboard.as_deref(), Some("one\ntwo"));
    cx.simulate_keystrokes("secondary-a d");
    assert_eq!(text(&editor, cx), "");
    cx.simulate_keystrokes("secondary-a");
}

#[gpui::test]
fn tab_indents_instead_of_moving_focus(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e);
    cx.simulate_keystrokes("tab");
    cx.simulate_input("x");
    assert_eq!(text(&editor, cx), "    x");
    let focused = cx.update(|window, cx| editor.focus_handle(cx).is_focused(window));
    assert!(focused);
}

#[gpui::test]
fn vim_keys_route_to_the_engine(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.vim_mode(true).default_text("foo bar\nbaz"));
    cx.simulate_keystrokes("d w");
    assert_eq!(text(&editor, cx), "bar\nbaz");
    cx.simulate_keystrokes("c i w");
    assert_eq!(editor.read_with(cx, |e, _| e.mode()), Some(VimMode::Insert));
    cx.simulate_input("qux");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&editor, cx), "qux\nbaz");
    assert_eq!(editor.read_with(cx, |e, _| e.mode()), Some(VimMode::Normal));
    cx.simulate_keystrokes("j . u");
    assert_eq!(text(&editor, cx), "qux\nbaz");
    cx.simulate_keystrokes("ctrl-r");
    assert_eq!(text(&editor, cx), "qux\nqux");
}

#[gpui::test]
fn vim_surround_and_visual_block(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.vim_mode(true).default_text("word\nline"));
    cx.simulate_keystrokes("y s i w )");
    assert_eq!(text(&editor, cx), "(word)\nline");
    cx.simulate_keystrokes("c s ) \"");
    assert_eq!(text(&editor, cx), "\"word\"\nline");
    cx.simulate_keystrokes("d s \"");
    assert_eq!(text(&editor, cx), "word\nline");
    cx.simulate_keystrokes("ctrl-v j I");
    cx.simulate_input("> ");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&editor, cx), "> word\n> line");
}

#[gpui::test]
fn vim_command_line_emits_save_and_quit(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.vim_mode(true).default_text("a"));
    let events = Rc::new(RefCell::new(Vec::new()));
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
    });
    cx.simulate_keystrokes(": w q enter");
    let events = events.borrow();
    assert!(events.contains(&EditorEvent::Save));
    assert!(events.contains(&EditorEvent::Quit { force: false }));
}

#[gpui::test]
fn escape_in_vim_insert_does_not_propagate(cx: &mut TestAppContext) {
    let dismissed = Rc::new(RefCell::new(false));
    cx.update(|cx| {
        crate::init(cx);
        cx.bind_keys([KeyBinding::new("escape", Dismiss, Some("Outer"))]);
    });
    let flag = dismissed.clone();
    let (editor, cx) = cx.add_window_view(move |window, cx| {
        let editor = cx.new(|cx| Editor::new(window, cx).vim_mode(true));
        Wrapper {
            editor,
            dismissed: flag,
        }
    });
    let editor = editor.read_with(cx, |w, _| w.editor.clone());
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_keystrokes("i escape escape");
    assert!(!*dismissed.borrow(), "Vim keeps Escape");
    assert_eq!(editor.read_with(cx, |e, _| e.mode()), Some(VimMode::Normal));
}

#[gpui::test]
fn escape_closes_completions_and_leaves_vim_insert(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("").vim_mode(true));
    let complete = |cx: &mut VisualTestContext| {
        editor.update(cx, |e, cx| {
            e.show_completions(vec![CompletionItem::new("select")], cx);
        });
        assert!(editor.read_with(cx, |e, _| e.is_completing()));
    };
    let state =
        |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| (e.is_completing(), e.mode()));
    cx.simulate_keystrokes("i");
    cx.simulate_input("se");
    complete(cx);
    cx.simulate_keystrokes("ctrl-e");
    assert_eq!(
        state(cx),
        (false, Some(VimMode::Insert)),
        "Ctrl-E only closes"
    );
    complete(cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(state(cx), (false, Some(VimMode::Normal)));
    assert_eq!(text(&editor, cx), "se");
}

#[gpui::test]
fn escape_only_closes_completions_without_vim(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("se"));
    cx.simulate_keystrokes("secondary-a");
    editor.update(cx, |e, cx| {
        e.show_completions_from(vec![CompletionItem::new("select")], Position::new(0, 0), cx);
    });
    assert!(editor.read_with(cx, |e, _| e.is_completing()));
    cx.simulate_keystrokes("escape");
    editor.read_with(cx, |e, _| {
        assert!(!e.is_completing());
        assert!(!e.doc.sel.is_empty(), "the selection stays");
    });
}

gpui::actions!(editor_test, [Dismiss]);

struct Wrapper {
    editor: Entity<Editor>,
    dismissed: Rc<RefCell<bool>>,
}

impl Render for Wrapper {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let dismissed = self.dismissed.clone();
        div()
            .key_context("Outer")
            .size_full()
            .on_action(move |_: &Dismiss, _, _| *dismissed.borrow_mut() = true)
            .child(self.editor.clone())
    }
}

fn events(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Rc<RefCell<Vec<EditorEvent>>> {
    let events = Rc::new(RefCell::new(Vec::new()));
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(editor, move |_, event: &EditorEvent, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
    });
    events
}

#[gpui::test]
fn multiple_cursors_type_together(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("a\nb\nc"));
    cx.simulate_keystrokes("secondary-alt-down secondary-alt-down");
    assert_eq!(editor.read_with(cx, |e, _| e.selections().len()), 3);
    cx.simulate_input("-");
    assert_eq!(text(&editor, cx), "-a\n-b\n-c");
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&editor, cx), "a\nb\nc");
    cx.simulate_keystrokes("escape");
    assert_eq!(editor.read_with(cx, |e, _| e.selections().len()), 1);
}

#[gpui::test]
fn select_next_occurrence_edits_each(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("foo bar foo baz foo"));
    cx.simulate_keystrokes("secondary-d secondary-d secondary-d");
    assert_eq!(editor.read_with(cx, |e, _| e.selections().len()), 3);
    cx.simulate_input("x");
    assert_eq!(text(&editor, cx), "x bar x baz x");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(text(&editor, cx), "foo bar foo baz foo");
}

#[gpui::test]
fn completion_round_trip(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("let x = ve"));
    let events = events(&editor, cx);
    cx.simulate_keystrokes(TEXT_END);
    cx.simulate_keystrokes("ctrl-space");
    let position = Position::new(0, 10);
    assert_eq!(
        events.borrow().last(),
        Some(&EditorEvent::CompletionRequested {
            position,
            trigger: None
        })
    );
    editor.update(cx, |e, cx| {
        e.show_completions(
            vec![
                CompletionItem::new("vec!").insert_text("vec![]"),
                CompletionItem::new("verbose"),
                CompletionItem::new("other"),
            ],
            cx,
        );
    });
    assert!(editor.read_with(cx, |e, _| e.is_completing()));
    cx.simulate_input("r");
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&editor, cx), "let x = verbose");
    assert!(!editor.read_with(cx, |e, _| e.is_completing()));
}

#[gpui::test]
fn a_completion_from_a_given_start_replaces_the_whole_token(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("CONSUME orders.v"));
    cx.simulate_keystrokes(TEXT_END);
    editor.update(cx, |e, cx| {
        e.show_completions_from(
            vec![
                CompletionItem::new("orders.v1"),
                CompletionItem::new("orders.v2"),
                CompletionItem::new("payments"),
            ],
            Position::new(0, 8),
            cx,
        );
    });
    assert!(editor.read_with(cx, |e, _| e.is_completing()));
    cx.simulate_input("2");
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&editor, cx), "CONSUME orders.v2");
    editor.update(cx, |e, cx| {
        e.show_completions_from(vec![CompletionItem::new("LIMIT")], Position::new(0, 17), cx);
    });
    cx.simulate_input(" ");
    assert!(!editor.read_with(cx, |e, _| e.is_completing()));
}

#[gpui::test]
fn auto_complete_asks_on_trigger_chars(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.auto_complete(true));
    let events = events(&editor, cx);
    cx.simulate_input("a.");
    let requests: Vec<_> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            EditorEvent::CompletionRequested { trigger, .. } => Some(*trigger),
            _ => None,
        })
        .collect();
    assert_eq!(requests, vec![None, Some('.')]);
}

#[gpui::test]
fn diagnostics_navigation_and_definition(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("one\ntwo\nthree"));
    let events = events(&editor, cx);
    editor.update(cx, |e, cx| {
        e.set_diagnostics(
            [
                Diagnostic::new(
                    Position::new(1, 0),
                    Position::new(1, 3),
                    DiagnosticSeverity::Error,
                    "bad",
                ),
                Diagnostic::new(
                    Position::new(2, 1),
                    Position::new(2, 2),
                    DiagnosticSeverity::Warning,
                    "meh",
                ),
            ],
            cx,
        );
    });
    assert_eq!(
        editor.read_with(cx, |e, _| e.diagnostic_counts()),
        (1, 1, 0)
    );
    cx.simulate_keystrokes("f8");
    assert_eq!(editor.read_with(cx, |e, _| e.cursor_position()), (1, 0));
    cx.simulate_keystrokes("f8");
    assert_eq!(editor.read_with(cx, |e, _| e.cursor_position()), (2, 1));
    cx.simulate_keystrokes(TEXT_START);
    cx.simulate_input("new\n");
    cx.simulate_keystrokes("shift-f8");
    assert_eq!(editor.read_with(cx, |e, _| e.cursor_position()), (3, 1));
    cx.simulate_keystrokes("f12");
    assert!(events.borrow().contains(&EditorEvent::DefinitionRequested {
        position: Position::new(3, 1)
    }));
}

#[gpui::test]
fn folding_keys(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("a\n    b\n    c\nd"));
    cx.simulate_keystrokes(FOLD);
    let folds = editor.read_with(cx, |e, _| e.doc.folds());
    assert_eq!(folds, vec![(0, 2, true)]);
    cx.simulate_keystrokes("down");
    assert_eq!(editor.read_with(cx, |e, _| e.cursor_position()), (3, 0));
    cx.simulate_keystrokes("up");
    cx.simulate_keystrokes(UNFOLD);
    let folds = editor.read_with(cx, |e, _| e.doc.folds());
    assert_eq!(folds, vec![(0, 2, false)]);
}

#[gpui::test]
fn soft_wrap_moves_by_display_line(cx: &mut TestAppContext) {
    let long = "word ".repeat(60);
    let (editor, cx) = setup(cx, move |e| e.soft_wrap(true).default_text(long.clone()));
    cx.run_until_parked();
    // Draw once so the wrap width is known.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let wrapped = editor.read_with(cx, |e, _| e.display.lines.len());
    assert!(wrapped > 1, "a 300-column line wraps");
    cx.simulate_keystrokes("down");
    let (row, col) = editor.read_with(cx, |e, _| e.cursor_position());
    assert_eq!(row, 0, "down stays on the same row, one display line lower");
    assert!(col > 0);
}

#[gpui::test]
fn vim_yank_keys_through_gpui(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.vim_mode(true).default_text("one two\nthree"));
    cx.simulate_keystrokes("y y p");
    assert_eq!(text(&editor, cx), "one two\none two\nthree");
    cx.simulate_keystrokes("u g g y i w w P");
    assert_eq!(text(&editor, cx), "one onetwo\nthree");
}

#[gpui::test]
fn vim_yank_flashes_and_copies(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.vim_mode(true).default_text("one two"));
    cx.simulate_keystrokes("y i w");
    assert_eq!(
        editor.read_with(cx, |e, _| e.flash_ranges_now()),
        vec![0..3]
    );
    let clipboard = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(clipboard.as_deref(), Some("one"));
    cx.executor().advance_clock(YANK_FLASH * 2);
    cx.run_until_parked();
    assert!(editor.read_with(cx, |e, _| e.flash_ranges_now()).is_empty());
    cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("X".into())));
    cx.simulate_keystrokes("$ p");
    assert_eq!(text(&editor, cx), "one twoX");
}

#[gpui::test]
fn find_bar_searches_and_replaces(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("foo Foo foo\nbar foo"));
    cx.simulate_keystrokes("secondary-f");
    cx.simulate_input("foo");
    assert_eq!(editor.read_with(cx, |e, _| e.selection()), 0..3);
    assert_eq!(editor.update(cx, |e, _| e.find_matches().len()), 4);
    cx.simulate_keystrokes("enter");
    assert_eq!(editor.read_with(cx, |e, _| e.selection()), 4..7);
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(editor.read_with(cx, |e, _| e.selection()), 0..3);
    editor.update(cx, |e, cx| e.toggle_option(cx, |f| f.case_sensitive = true));
    assert_eq!(editor.update(cx, |e, _| e.find_matches().len()), 3);
    cx.simulate_keystrokes("secondary-alt-f");
    let replacement = editor.read_with(cx, |e, _| e.find.as_ref().unwrap().replacement_input());
    replacement.update(cx, |input, cx| input.set_text("X", cx));
    cx.update(|window, cx| editor.update(cx, |e, cx| e.replace_one(window, cx)));
    assert_eq!(text(&editor, cx), "X Foo foo\nbar foo");
    editor.update(cx, Editor::replace_all);
    assert_eq!(text(&editor, cx), "X Foo X\nbar X");
    cx.simulate_keystrokes("escape");
    assert!(editor.read_with(cx, |e, _| e.find.is_none()));
    let focused = cx.update(|window, cx| editor.focus_handle(cx).is_focused(window));
    assert!(focused, "closing returns focus to the text");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(text(&editor, cx), "X Foo foo\nbar foo");
}

#[gpui::test]
fn find_seeds_from_selection_and_regex(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("a1 b22 c333"));
    cx.simulate_keystrokes("shift-right secondary-f");
    let query = editor.read_with(cx, |e, _| e.find.as_ref().unwrap().query_input());
    assert_eq!(query.read_with(cx, |q, _| q.text().to_string()), "a");
    query.update(cx, |q, cx| q.set_text("", cx));
    editor.update(cx, |e, cx| e.toggle_option(cx, |f| f.regex = true));
    cx.simulate_input(r"\d+");
    assert_eq!(editor.update(cx, |e, _| e.find_matches().len()), 3);
}

#[gpui::test]
fn line_commands_and_go_to_line(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("a\nb\nc"));
    cx.simulate_keystrokes("alt-down");
    assert_eq!(text(&editor, cx), "b\na\nc");
    cx.simulate_keystrokes("alt-shift-down");
    assert_eq!(text(&editor, cx), "b\na\na\nc");
    cx.simulate_keystrokes("secondary-shift-k");
    assert_eq!(text(&editor, cx), "b\na\nc");
    cx.simulate_keystrokes("secondary-l");
    assert_eq!(editor.read_with(cx, |e, _| e.selection()), 4..5);
    cx.simulate_keystrokes("ctrl-g");
    cx.simulate_input("3");
    cx.simulate_keystrokes("enter");
    assert_eq!(editor.read_with(cx, |e, _| e.cursor_position()), (2, 0));
    let focused = cx.update(|window, cx| editor.focus_handle(cx).is_focused(window));
    assert!(focused);
}

/// Inside `Root`, whose own Tab moves focus: the editor's must win.
#[gpui::test]
fn completion_tab_beats_root_focus_cycling(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let editor = Rc::new(RefCell::new(None));
    let slot = editor.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let editor = cx.new(|cx| Editor::new(window, cx).vim_mode(true).default_text("x = a"));
        *slot.borrow_mut() = Some(editor.clone());
        crate::Root::new(editor, window, cx)
    });
    let editor = editor.borrow().clone().unwrap();
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_keystrokes("A");
    editor.update(cx, |e, cx| {
        e.show_completions(
            vec![CompletionItem::new("alpha"), CompletionItem::new("apex")],
            cx,
        );
    });
    cx.simulate_keystrokes("tab");
    let focused = cx.update(|window, cx| editor.focus_handle(cx).is_focused(window));
    assert!(focused, "Tab stayed in the editor");
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&editor, cx), "x = apex");
}

#[gpui::test]
fn completion_tab_cycles_and_enter_accepts(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("x = a"));
    cx.simulate_keystrokes(TEXT_END);
    editor.update(cx, |e, cx| {
        e.show_completions(
            vec![
                CompletionItem::new("alpha"),
                CompletionItem::new("apex"),
                CompletionItem::new("atom"),
            ],
            cx,
        );
    });
    cx.simulate_keystrokes("tab tab shift-tab enter");
    assert_eq!(text(&editor, cx), "x = apex");
}

#[gpui::test]
fn hover_popup_stays_while_pinned(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("one"));
    editor.update(cx, |e, cx| {
        e.set_diagnostics(
            [Diagnostic::new(
                Position::new(0, 0),
                Position::new(0, 3),
                DiagnosticSeverity::Error,
                "bad",
            )],
            cx,
        );
        e.hover_at(0, cx);
        e.hover_pinned = true;
        e.schedule_hover_hide(cx);
    });
    cx.executor().advance_clock(HOVER_HIDE_DELAY * 2);
    cx.run_until_parked();
    assert!(
        editor.read_with(cx, |e, _| e.hover.is_some()),
        "pinned: kept"
    );
    editor.update(cx, |e, cx| {
        e.hover_pinned = false;
        e.schedule_hover_hide(cx);
    });
    cx.executor().advance_clock(HOVER_HIDE_DELAY * 2);
    cx.run_until_parked();
    assert!(
        editor.read_with(cx, |e, _| e.hover.is_none()),
        "unpinned, mouse away: closed"
    );
}

#[gpui::test]
fn signature_help_opens_on_paren_and_closes_on_close_paren(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text(""));
    let events = events(&editor, cx);
    cx.simulate_input("f(");
    assert!(
        events
            .borrow()
            .contains(&EditorEvent::SignatureHelpRequested {
                position: Position::new(0, 2),
                trigger: Some('('),
            })
    );
    let help = SignatureHelp::new("fn f(a: u8, b: u8)")
        .parameter_named("a: u8")
        .parameter_named("b: u8")
        .active_parameter(1);
    assert_eq!(help.parameters, vec![5..10, 12..17]);
    editor.update(cx, |e, cx| e.show_signature_help(help, cx));
    cx.simulate_input("1, 2");
    assert!(editor.read_with(cx, |e, _| e.signature.is_some()));
    cx.simulate_input(")");
    assert!(editor.read_with(cx, |e, _| e.signature.is_none()));

    editor.update(cx, |e, cx| {
        e.show_signature_help(SignatureHelp::new("f()"), cx);
    });
    cx.simulate_keystrokes("escape");
    assert!(editor.read_with(cx, |e, _| e.signature.is_none()));
    assert_eq!(text(&editor, cx), "f(1, 2)");
}

#[gpui::test]
fn signature_help_closes_when_the_cursor_leaves(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("a\nf("));
    cx.simulate_keystrokes(TEXT_END);
    editor.update(cx, |e, cx| {
        e.show_signature_help(SignatureHelp::new("f()"), cx);
    });
    cx.run_until_parked();
    assert!(editor.read_with(cx, |e, _| e.signature.is_some()));
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert!(editor.read_with(cx, |e, _| e.signature.is_none()));
}

#[gpui::test]
fn rename_box_emits_the_new_name(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("let foo = foo + 1;"));
    let events = events(&editor, cx);
    cx.simulate_keystrokes("right right right right right f2");
    let input = editor.read_with(cx, |e, _| e.rename.as_ref().map(|r| r.input.clone()));
    let input = input.expect("rename box open");
    assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..3);
    cx.simulate_input("bar");
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().contains(&EditorEvent::RenameRequested {
        position: Position::new(0, 4),
        new_name: "bar".into(),
    }));
    let focused = cx.update(|window, cx| editor.focus_handle(cx).is_focused(window));
    assert!(focused, "focus returns to the text");
    assert!(editor.read_with(cx, |e, _| e.rename.is_none()));
    assert_eq!(text(&editor, cx), "let foo = foo + 1;");
}

#[gpui::test]
fn rename_box_escape_cancels(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("foo"));
    let events = events(&editor, cx);
    cx.simulate_keystrokes("f2");
    assert!(editor.read_with(cx, |e, _| e.rename.is_some()));
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape");
    assert!(editor.read_with(cx, |e, _| e.rename.is_none()));
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| matches!(e, EditorEvent::RenameRequested { .. }))
    );
    let focused = cx.update(|window, cx| editor.focus_handle(cx).is_focused(window));
    assert!(focused);
    assert_eq!(text(&editor, cx), "foo");
}

#[gpui::test]
fn apply_edits_is_one_undo_step(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("let foo = foo + 1;\nfoo"));
    editor.update(cx, |e, cx| {
        let edit = |line, col| {
            TextEdit::new(
                Position::new(line, col),
                Position::new(line, col + 3),
                "bar",
            )
        };
        e.apply_edits(
            vec![
                edit(1, 0),
                edit(0, 4),
                edit(0, 10),
                TextEdit::new(Position::new(0, 0), Position::new(0, 0), "a"),
                TextEdit::new(Position::new(0, 0), Position::new(0, 0), "b"),
            ],
            cx,
        );
    });
    assert_eq!(text(&editor, cx), "ablet bar = bar + 1;\nbar");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(text(&editor, cx), "let foo = foo + 1;\nfoo");
}

#[gpui::test]
fn code_action_menu_picks_with_keys(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("x"));
    let events = events(&editor, cx);
    cx.simulate_keystrokes("secondary-.");
    assert!(
        events
            .borrow()
            .contains(&EditorEvent::CodeActionsRequested {
                start: Position::new(0, 0),
                end: Position::new(0, 0),
            })
    );
    editor.update(cx, |e, cx| {
        e.show_code_actions(
            vec![
                CodeAction::new("a", "First"),
                CodeAction::new("b", "Preferred").preferred(true),
                CodeAction::new("c", "Third"),
            ],
            cx,
        );
    });
    cx.simulate_keystrokes("tab down");
    cx.simulate_keystrokes("enter");
    assert!(
        events
            .borrow()
            .contains(&EditorEvent::CodeActionChosen { id: "a".into() })
    );
    assert!(editor.read_with(cx, |e, _| e.code_actions.is_none()));
    assert_eq!(text(&editor, cx), "x");

    editor.update(cx, |e, cx| e.show_code_actions(vec![], cx));
    cx.simulate_keystrokes("escape");
    assert!(editor.read_with(cx, |e, _| e.code_actions.is_none()));
}

#[gpui::test]
fn vim_lsp_keys(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.vim_mode(true).default_text("foo(1)"));
    let events = events(&editor, cx);
    cx.simulate_keystrokes("g r a");
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| matches!(e, EditorEvent::CodeActionsRequested { .. }))
    );
    editor.update(cx, |e, cx| {
        e.show_code_actions(vec![CodeAction::new("a", "A")], cx);
    });
    cx.simulate_keystrokes("l");
    assert!(editor.read_with(cx, |e, _| e.code_actions.is_none()));
    assert_eq!(editor.read_with(cx, |e, _| e.cursor_position()), (0, 1));

    cx.simulate_keystrokes("0 g r n");
    assert!(editor.read_with(cx, |e, _| e.rename.is_some()));
    cx.simulate_keystrokes("escape");

    cx.simulate_keystrokes("A ctrl-s");
    assert!(
        events
            .borrow()
            .contains(&EditorEvent::SignatureHelpRequested {
                position: Position::new(0, 6),
                trigger: None,
            })
    );
    editor.update(cx, |e, cx| {
        e.show_signature_help(SignatureHelp::new("foo()"), cx);
    });
    assert!(editor.read_with(cx, |e, _| e.signature.is_some()));
    cx.simulate_keystrokes("escape");
    assert!(editor.read_with(cx, |e, _| e.signature.is_none()));
}

#[gpui::test]
fn vim_multiple_cursors(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.vim_mode(true).default_text("a\nb\nc"));
    cx.simulate_keystrokes("secondary-alt-down secondary-alt-down");
    assert_eq!(editor.read_with(cx, |e, _| e.doc.others.len()), 2);
    cx.simulate_keystrokes("i");
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&editor, cx), "xa\nxb\nxc");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&editor, cx), "a\nb\nc", "one undo step");
    cx.simulate_keystrokes("escape");
    assert!(editor.read_with(cx, |e, _| e.doc.others.is_empty()));
    editor.update(cx, |e, cx| e.set_text("foo bar foo", cx));
    cx.simulate_keystrokes("g l c i w");
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&editor, cx), "x bar x");
}

fn wheel_down(cx: &mut VisualTestContext) {
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: gpui::point(gpui::px(200.), gpui::px(100.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-300.))),
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn short_documents_do_not_scroll(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("one\ntwo\nthree"));
    cx.run_until_parked();
    wheel_down(cx);
    assert_eq!(editor.read_with(cx, |e, _| e.scroll.y), Pixels::ZERO);
}

#[gpui::test]
fn long_documents_scroll(cx: &mut TestAppContext) {
    let long = (0..500)
        .map(|ix| ix.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let (editor, cx) = setup(cx, move |e| e.default_text(long));
    cx.run_until_parked();
    wheel_down(cx);
    assert_eq!(editor.read_with(cx, |e, _| e.scroll.y), gpui::px(300.));
}

#[cfg(feature = "lang-sql")]
#[gpui::test]
fn syntax_context_at_an_lsp_position(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| {
        e.language(Language::Sql)
            .default_text("-- é\nSELECT o. FROM orders")
    });
    editor.update(cx, |editor, cx| {
        let context = editor.syntax_context(Position::new(1, 9)).unwrap();
        let token = context.token.unwrap();
        assert_eq!(token.kind.as_ref(), ".");
        assert_eq!(
            (token.start, token.end),
            (Position::new(1, 8), Position::new(1, 9))
        );
        assert_eq!(context.previous.unwrap().kind.as_ref(), "identifier");

        editor.set_text("SELECT * FROM customers JOIN ord", cx);
        let context = editor.syntax_context(Position::new(0, 32)).unwrap();
        assert_eq!(context.token.as_ref().unwrap().kind.as_ref(), "identifier");
        assert_eq!(
            context.previous.as_ref().unwrap().kind.as_ref(),
            "keyword_join"
        );
        assert!(context.ancestor("relation").is_some());
    });
}

#[gpui::test]
fn no_syntax_context_without_a_grammar(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("hello"));
    editor.update(cx, |editor, _| {
        assert_eq!(editor.syntax_context(Position::new(0, 3)), None);
    });
}

#[gpui::test]
fn app_highlights_follow_edits(cx: &mut TestAppContext) {
    use super::language::Highlight;

    let (editor, cx) = setup(cx, |e| e.default_text("from users join nope"));
    let ranges = |editor: &Entity<Editor>, cx: &mut VisualTestContext| {
        editor.read_with(cx, |e, _| {
            e.doc
                .highlights_in(0..e.text().len())
                .map(|span| (e.text()[span.range.clone()].to_owned(), span.highlight))
                .collect::<Vec<_>>()
        })
    };
    editor.update(cx, |editor, cx| {
        editor.set_highlights(
            [
                TextHighlight::new(
                    Position::new(0, 16),
                    Position::new(0, 20),
                    HighlightStyle::Dimmed,
                ),
                TextHighlight::new(
                    Position::new(0, 5),
                    Position::new(0, 10),
                    HighlightStyle::Type,
                ),
                TextHighlight::new(
                    Position::new(0, 3),
                    Position::new(0, 3),
                    HighlightStyle::Type,
                ),
            ],
            cx,
        );
    });
    let expected = vec![
        ("users".to_owned(), Highlight::Type),
        ("nope".to_owned(), Highlight::Dimmed),
    ];
    assert_eq!(ranges(&editor, cx), expected, "sorted, empty ones dropped");

    cx.simulate_input("x ");
    assert_eq!(ranges(&editor, cx), expected);
    cx.simulate_keystrokes("end backspace backspace backspace backspace");
    assert_eq!(ranges(&editor, cx), expected[..1]);

    editor.update(cx, |editor, cx| editor.set_text("other", cx));
    assert!(ranges(&editor, cx).is_empty(), "new text clears them");
}

#[test]
fn completion_kinds_from_lsp_numbers() {
    assert_eq!(CompletionKind::from_lsp(1), Some(CompletionKind::Text));
    assert_eq!(CompletionKind::from_lsp(3), Some(CompletionKind::Function));
    assert_eq!(
        CompletionKind::from_lsp(25),
        Some(CompletionKind::TypeParameter)
    );
    assert_eq!(CompletionKind::from_lsp(0), None);
    assert_eq!(CompletionKind::from_lsp(26), None);
}

#[gpui::test]
fn vim_mappings_from_the_app(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("abc").vim_leader(","));
    let events = Rc::new(RefCell::new(Vec::new()));
    editor.update(cx, |editor, cx| {
        editor.vim_map(VimMapMode::Normal, "<leader>d", "x");
        editor.vim_map_action(VimMapMode::Normal, "<leader>t", "toggle-terminal");
        editor.set_vim_mode(true, cx);
    });
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
    });
    cx.simulate_keystrokes(", d");
    assert_eq!(text(&editor, cx), "bc");
    cx.simulate_keystrokes(", t");
    assert!(events.borrow().contains(&EditorEvent::MappedAction {
        action: "toggle-terminal".into()
    }));

    /*
     * A lone leader waits, then runs as itself after the timeout (`,`
     * repeats the last `f`/`t`, of which there's none).
     */
    cx.simulate_keystrokes("f c ,");
    let pending = editor.read_with(cx, |e, _| e.vim.as_ref().unwrap().map_waiting());
    assert!(pending);
    cx.executor().advance_clock(MAP_TIMEOUT * 2);
    cx.run_until_parked();
    let pending = editor.read_with(cx, |e, _| e.vim.as_ref().unwrap().map_waiting());
    assert!(!pending);

    editor.update(cx, |editor, cx| {
        editor.set_vim_mode(false, cx);
        editor.set_vim_mode(true, cx);
    });
    cx.simulate_keystrokes("0 , d");
    assert_eq!(text(&editor, cx), "c");
}

#[gpui::test]
fn format_requests_and_answers(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("a  =1\nb=2\nc=3"));
    let formats = Rc::new(RefCell::new(Vec::new()));
    cx.update(|_, cx| {
        let formats = formats.clone();
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
            if let EditorEvent::FormatRequested {
                range,
                tab_size,
                insert_spaces,
            } = event
            {
                formats
                    .borrow_mut()
                    .push((range.clone(), *tab_size, *insert_spaces));
            }
        })
        .detach();
    });
    cx.simulate_keystrokes("secondary-shift-i");
    cx.simulate_keystrokes("shift-down secondary-shift-i");
    assert_eq!(
        *formats.borrow(),
        vec![
            (None, 4, true),
            (Some(Position::new(0, 0)..Position::new(1, 0)), 4, true),
        ]
    );

    editor.update(cx, |editor, cx| {
        editor.apply_edits(
            vec![
                TextEdit::new(Position::new(0, 1), Position::new(0, 3), " "),
                TextEdit::new(Position::new(0, 4), Position::new(0, 4), " "),
            ],
            cx,
        );
    });
    assert_eq!(text(&editor, cx), "a = 1\nb=2\nc=3");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(text(&editor, cx), "a  =1\nb=2\nc=3");

    formats.borrow_mut().clear();
    editor.update(cx, |editor, cx| editor.set_vim_mode(true, cx));
    cx.simulate_keystrokes("g g j V j space c f");
    cx.simulate_keystrokes(": F o r m a t enter");
    assert_eq!(
        *formats.borrow(),
        vec![
            (Some(Position::new(1, 0)..Position::new(2, 3)), 4, true),
            (None, 4, true),
        ]
    );
}

#[gpui::test]
fn a_long_completion_detail_stays_on_one_line(cx: &mut TestAppContext) {
    /*
     * A wrapped detail made its row taller than the others, so the menu
     * stopped lining up and pushed the next rows away.
     */
    let (editor, cx) = setup(cx, |e| e.default_text("b"));
    editor.update(cx, |e, cx| {
        e.show_completions(
            vec![
                CompletionItem::new("business_code")
                    .detail("attendance_log_correction_requests \u{b7} character varying(64)"),
                CompletionItem::new("bool_and").detail("(expr)"),
            ],
            cx,
        );
    });
    cx.run_until_parked();
    cx.update(gpui::Window::simulate_next_frame);
    let long = cx.debug_bounds("completion-row-0").expect("long row drawn");
    let short = cx
        .debug_bounds("completion-row-1")
        .expect("short row drawn");
    assert_eq!(long.size.height, short.size.height);
}

#[gpui::test]
fn popups_follow_the_scroll_in_the_same_frame(cx: &mut TestAppContext) {
    /*
     * Typing at the end of a long line scrolls sideways during paint, but
     * the menu, opened by the same keystroke, was placed from the layout
     * before it: it must be placed again at once, not on the next blink.
     */
    let (editor, cx) = setup(cx, |e| e.default_text("x".repeat(400)).auto_complete(true));
    cx.update(|_, cx| {
        cx.subscribe(&editor, |editor, event: &EditorEvent, cx| {
            if let EditorEvent::CompletionRequested { .. } = event {
                editor.update(cx, |editor, cx| {
                    editor.show_completions(vec![CompletionItem::new("wordy")], cx);
                });
            }
        })
        .detach();
    });
    cx.simulate_keystrokes("secondary-right");
    cx.run_until_parked();
    let scroll = editor.read_with(cx, |e, _| e.scroll.x);
    cx.simulate_input(" wo");
    cx.run_until_parked();
    cx.update(gpui::Window::simulate_next_frame);
    cx.run_until_parked();
    editor.read_with(cx, |editor, _| {
        assert!(editor.scroll.x > scroll, "typing scrolled sideways");
        assert!(editor.completion.is_some(), "the menu is open");
        assert!(!editor.popups_moved(), "placed with the final layout");
    });
}

#[gpui::test]
fn deleting_the_trigger_closes_completions(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("users"));
    let open = |editor: &Entity<Editor>, cx: &mut VisualTestContext| {
        editor.read_with(cx, |e, _| e.completion.is_some())
    };
    cx.simulate_keystrokes("secondary-right");
    cx.simulate_input(".");
    editor.update(cx, |editor, cx| {
        editor.show_completions(vec![CompletionItem::new("name")], cx);
    });
    assert!(open(&editor, cx));
    cx.simulate_input("n");
    assert!(open(&editor, cx), "typing after the dot filters");
    cx.simulate_keystrokes("backspace");
    assert!(open(&editor, cx), "deleting typed chars keeps it");
    cx.simulate_keystrokes("backspace");
    assert!(!open(&editor, cx), "deleting the dot closes it");
    assert_eq!(text(&editor, cx), "users");
}

#[gpui::test]
fn reindent_edits_fix_indentation(cx: &mut TestAppContext) {
    let start = "fn main() {\n    let a = 1;\n            let b = 2;\n  \n}\n";
    let (editor, cx) = setup(cx, move |e| e.language(Language::Rust).default_text(start));
    editor.update(cx, |editor, cx| {
        let edits = editor.reindent_edits(None);
        assert_eq!(edits.len(), 2);
        editor.apply_edits(edits, cx);
    });
    assert_eq!(
        text(&editor, cx),
        "fn main() {\n    let a = 1;\n    let b = 2;\n\n}\n"
    );
    editor.update(cx, |editor, _| {
        assert!(editor.reindent_edits(None).is_empty());
    });
    editor.update(cx, |editor, cx| {
        editor.set_text("fn f() {\nx();\ny();\n}\n", cx);
    });
    editor.update(cx, |editor, cx| {
        let edits = editor.reindent_edits(Some(Position::new(1, 0)..Position::new(2, 0)));
        editor.apply_edits(edits, cx);
    });
    assert_eq!(text(&editor, cx), "fn f() {\n    x();\ny();\n}\n");
}

#[gpui::test]
fn leaving_the_text_cancels_hover(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.vim_mode(true).default_text("hello world"));
    let hovers = Rc::new(RefCell::new(0));
    cx.update(|_, cx| {
        let hovers = hovers.clone();
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
            if let EditorEvent::HoverRequested { .. } = event {
                *hovers.borrow_mut() += 1;
            }
        })
        .detach();
    });
    cx.run_until_parked();
    let (on_word, below_text) = editor.read_with(cx, |e, _| {
        let layout = e.last_layout.as_ref().unwrap();
        let word = layout
            .bounds_for_offset(&e.doc, &e.display, 1, e.scroll)
            .unwrap();
        let below = gpui::point(word.left(), layout.text_bounds.bottom() + px(4.));
        (word.center(), below)
    });
    let modifiers = gpui::Modifiers::none();

    cx.simulate_mouse_move(on_word, None, modifiers);
    cx.executor().advance_clock(HOVER_DELAY * 2);
    cx.run_until_parked();
    assert_eq!(*hovers.borrow(), 1);

    editor.update(cx, |e, _| e.hide_hover());
    cx.simulate_mouse_move(below_text, None, modifiers);
    cx.simulate_mouse_move(on_word, None, modifiers);
    cx.simulate_mouse_move(below_text, None, modifiers);
    cx.executor().advance_clock(HOVER_DELAY * 2);
    cx.run_until_parked();
    assert_eq!(*hovers.borrow(), 1, "no hover after the mouse left");
}

fn runs(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Rc<RefCell<Vec<(String, bool)>>> {
    let runs = Rc::new(RefCell::new(Vec::new()));
    let sink = runs.clone();
    cx.update(|_, cx| {
        cx.subscribe(editor, move |_, event: &EditorEvent, _| {
            if let EditorEvent::RunRequested {
                text, selection, ..
            } = event
            {
                sink.borrow_mut().push((text.to_string(), *selection));
            }
        })
        .detach();
    });
    runs
}

#[gpui::test]
fn run_sends_the_statement_at_the_cursor(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| {
        e.default_text("SELECT 1;\nSELECT 'a;b'\nFROM t;\nSELECT 3")
    });
    let runs = runs(&editor, cx);
    cx.simulate_keystrokes(TEXT_END);
    cx.simulate_keystrokes("secondary-enter");
    cx.simulate_keystrokes("up secondary-enter");
    assert_eq!(
        *runs.borrow(),
        [
            ("SELECT 3".to_owned(), false),
            ("SELECT 'a;b'\nFROM t".to_owned(), false),
        ]
    );
}

#[gpui::test]
fn run_prefers_the_selection(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("SELECT 1; SELECT 2"));
    let runs = runs(&editor, cx);
    cx.simulate_keystrokes(TEXT_END);
    cx.simulate_keystrokes("shift-left shift-left secondary-enter");
    assert_eq!(*runs.borrow(), [(" 2".to_owned(), true)]);
}

#[gpui::test]
fn run_does_nothing_without_a_statement(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("-- just a comment\n  "));
    let runs = runs(&editor, cx);
    cx.simulate_keystrokes("secondary-enter");
    assert_eq!(*runs.borrow(), []);
}

#[gpui::test]
fn tab_after_a_trigger_expands_the_snippet(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| {
        e.snippets(vec![Snippet::new("sel", "SELECT *\nFROM $0\nWHERE 1")])
    });
    cx.simulate_input("    sel");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("users");
    assert_eq!(
        text(&editor, cx),
        "    SELECT *\n    FROM users\n    WHERE 1"
    );
}

#[gpui::test]
fn tab_without_a_trigger_still_indents(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.snippets(vec![Snippet::new("sel", "SELECT")]));
    cx.simulate_input("sele");
    cx.simulate_keystrokes("tab");
    assert_eq!(text(&editor, cx), "sele    ");
    let (editor, cx) = setup(cx, |e| e.snippets(vec![Snippet::new("sel", "SELECT")]));
    cx.simulate_keystrokes("tab");
    assert_eq!(text(&editor, cx), "    ");
}

#[gpui::test]
fn snippets_join_the_completions_and_expand_when_picked(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| {
        e.default_text("x")
            .snippets(vec![Snippet::new("sel", "SELECT $0;").label("Select rows")])
    });
    cx.simulate_keystrokes(TEXT_END);
    cx.simulate_keystrokes("backspace");
    cx.simulate_input("se");
    editor.update(cx, |e, cx| {
        e.show_completions(vec![CompletionItem::new("seq")], cx);
    });
    cx.simulate_keystrokes("tab enter");
    cx.simulate_input("1");
    assert_eq!(text(&editor, cx), "SELECT 1;");
    cx.simulate_keystrokes("secondary-a backspace");
    cx.simulate_input("sel");
    editor.update(cx, |e, cx| {
        e.show_completions(vec![CompletionItem::new("self")], cx);
    });
    cx.simulate_keystrokes("tab");
    cx.simulate_input("2");
    assert_eq!(text(&editor, cx), "SELECT 2;");
    cx.simulate_keystrokes("secondary-a backspace");
    cx.simulate_input("t.se");
    editor.update(cx, |e, cx| e.show_completions(Vec::new(), cx));
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&editor, cx), "t.se\n");
    cx.simulate_keystrokes("secondary-a backspace");
    cx.simulate_input("se");
    editor.update(cx, |e, cx| {
        e.show_completions(
            vec![
                CompletionItem::new("sel")
                    .kind(CompletionKind::Snippet)
                    .insert_text("select"),
            ],
            cx,
        );
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&editor, cx), "select");
}

#[gpui::test]
fn insert_snippet_replaces_the_selection(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.default_text("a TODO b"));
    cx.simulate_keystrokes("home right right shift-right shift-right shift-right shift-right");
    editor.update(cx, |e, cx| {
        e.insert_snippet(&Snippet::new("x", "[$0]"), cx);
    });
    assert_eq!(text(&editor, cx), "a [] b");
    cx.simulate_input("1");
    assert_eq!(text(&editor, cx), "a [1] b");
}

#[gpui::test]
fn the_status_bar_names_the_label_given(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.language(Language::Sql).language_label("MySQL"));
    assert_eq!(editor.read_with(cx, |e, _| e.status_language()), "MySQL");
}

#[gpui::test]
fn the_status_bar_names_the_language_without_a_label(cx: &mut TestAppContext) {
    let (editor, cx) = setup(cx, |e| e.language(Language::Rust));
    assert_eq!(editor.read_with(cx, |e, _| e.status_language()), "Rust");
}
