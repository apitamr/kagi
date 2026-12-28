//! Interaction, model and Markdown round-trip tests for the rich-text editor.

use std::{cell::RefCell, rc::Rc};

use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

use super::*;

fn setup<'a>(
    cx: &'a mut TestAppContext,
    markdown: &str,
) -> (
    Entity<RichTextEditor>,
    &'a mut VisualTestContext,
    Rc<RefCell<Vec<RichTextEvent>>>,
) {
    cx.update(crate::init);
    let markdown = markdown.to_string();
    let (editor, cx) =
        cx.add_window_view(move |window, cx| RichTextEditor::new(window, cx).markdown(&markdown));
    let events = Rc::new(RefCell::new(Vec::new()));
    cx.update(|window, cx| {
        let events = events.clone();
        cx.subscribe(&editor, move |_, event: &RichTextEvent, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
        window.focus(&editor.focus_handle(cx), cx);
    });
    cx.run_until_parked();
    (editor, cx, events)
}

fn md(editor: &Entity<RichTextEditor>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |e, _| e.to_markdown().trim_end().to_string())
}

fn select(editor: &Entity<RichTextEditor>, cx: &mut VisualTestContext, a: Pos, b: Pos) {
    editor.update(cx, |e, cx| {
        e.set_selection(Selection { anchor: a, head: b }, cx);
    });
}

#[gpui::test]
fn markdown_block_shortcuts(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "");
    cx.simulate_input("# Title");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("- one");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("two");
    cx.simulate_keystrokes("enter enter");
    cx.simulate_input("[] task");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("1. first");
    assert_eq!(
        md(&editor, cx),
        "# Title\n\n- one\n- two\n- [ ] task\n1. first"
    );
}

#[gpui::test]
fn inline_shortcuts_and_typing_style(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "");
    cx.simulate_input("a **b** c `d` *e*");
    assert_eq!(md(&editor, cx), "a **b** c `d` _e_");
    cx.simulate_input("f");
    assert_eq!(md(&editor, cx), "a **b** c `d` _e_f");

    cx.simulate_keystrokes("secondary-b");
    cx.simulate_input("X");
    cx.simulate_keystrokes("secondary-b");
    cx.simulate_input("y");
    assert_eq!(md(&editor, cx), "a **b** c `d` _e_f**X**y");
}

#[gpui::test]
fn toggling_marks_on_a_selection(cx: &mut TestAppContext) {
    let (editor, cx, events) = setup(cx, "hello world");
    select(&editor, cx, Pos::new(0, 6), Pos::new(0, 11));
    cx.simulate_keystrokes("secondary-b");
    assert_eq!(md(&editor, cx), "hello **world**");
    editor.read_with(cx, |e, _| assert!(e.mark_active(Mark::Bold)));
    cx.simulate_keystrokes("secondary-i secondary-b");
    assert_eq!(md(&editor, cx), "hello _world_");
    cx.simulate_keystrokes("secondary-shift-x");
    assert_eq!(md(&editor, cx), "hello _~~world~~_");
    assert!(events.borrow().contains(&RichTextEvent::Change));
}

#[gpui::test]
fn backspace_unwinds_blocks(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "intro\n\n- a\n  - b");
    select(&editor, cx, Pos::new(2, 0), Pos::new(2, 0));
    cx.simulate_keystrokes("backspace");
    assert_eq!(md(&editor, cx), "intro\n\n- a\n- b");
    cx.simulate_keystrokes("backspace");
    assert_eq!(md(&editor, cx), "intro\n\n- a\n\nb");
    cx.simulate_keystrokes("backspace");
    assert_eq!(md(&editor, cx), "intro\n\n- ab");
    editor.read_with(cx, |e, _| {
        assert_eq!(e.selection().head, Pos::new(1, 1));
    });
}

#[gpui::test]
fn tab_nests_list_items(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "- a\n- b");
    select(&editor, cx, Pos::new(1, 1), Pos::new(1, 1));
    cx.simulate_keystrokes("tab");
    assert_eq!(md(&editor, cx), "- a\n  - b");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(md(&editor, cx), "- a\n- b");
}

#[gpui::test]
fn undo_and_redo(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "");
    cx.simulate_input("abc");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("def");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(md(&editor, cx), "abc\n\n<br>");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(md(&editor, cx), "abc");
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(md(&editor, cx), "<br>");
    cx.simulate_keystrokes("secondary-shift-z secondary-shift-z secondary-shift-z");
    assert_eq!(md(&editor, cx), "abc\n\ndef");
}

#[gpui::test]
fn copy_and_paste_keep_formatting(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "a **bold** word\n\n- item");
    select(&editor, cx, Pos::new(0, 2), Pos::new(1, 4));
    cx.simulate_keystrokes("secondary-c");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-down"
    } else {
        "ctrl-end"
    });
    cx.simulate_keystrokes("enter enter");
    cx.simulate_keystrokes("secondary-v");
    assert_eq!(
        md(&editor, cx),
        "a **bold** word\n\n- item\n\n**bold** word\n\n- item"
    );
}

#[gpui::test]
fn code_blocks_keep_newlines(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "");
    cx.simulate_input("```");
    cx.simulate_input("fn a()");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("**x**");
    cx.simulate_keystrokes("enter enter");
    cx.simulate_input("after");
    assert_eq!(md(&editor, cx), "```\nfn a()\n**x**\n```\n\nafter");
}

#[gpui::test]
fn dividers(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "");
    cx.simulate_input("top");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("---");
    cx.simulate_input("bottom");
    assert_eq!(md(&editor, cx), "top\n\n---\n\nbottom");
    select(&editor, cx, Pos::new(2, 0), Pos::new(2, 0));
    cx.simulate_keystrokes("backspace");
    assert_eq!(md(&editor, cx), "top\n\nbottom");
}

#[gpui::test]
fn checklist_toggle(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "- [ ] a\n- [ ] b");
    select(&editor, cx, Pos::new(0, 0), Pos::new(1, 1));
    cx.simulate_keystrokes("secondary-enter");
    assert_eq!(md(&editor, cx), "- [x] a\n- [x] b");
    cx.simulate_keystrokes("secondary-enter");
    assert_eq!(md(&editor, cx), "- [ ] a\n- [ ] b");
}

#[gpui::test]
fn links(cx: &mut TestAppContext) {
    let (editor, cx, events) = setup(cx, "see docs");
    select(&editor, cx, Pos::new(0, 4), Pos::new(0, 8));
    cx.simulate_keystrokes("secondary-k");
    cx.simulate_input("https://x.dev");
    cx.simulate_keystrokes("enter");
    assert_eq!(md(&editor, cx), "see [docs](https://x.dev)");
    select(&editor, cx, Pos::new(0, 8), Pos::new(0, 8));
    cx.simulate_input("!");
    assert_eq!(md(&editor, cx), "see [docs](https://x.dev)!");

    let at = editor.read_with(cx, |e, _| match e.row(0) {
        Some(RowLayout::Text(layout)) => layout.position_for_index(5).unwrap(),
        _ => panic!("not laid out"),
    });
    let secondary = cx.update(|_, cx| Modifiers::secondary_key(cx));
    cx.simulate_click(at + point(px(1.), px(4.)), secondary);
    assert_eq!(
        events.borrow().last(),
        Some(&RichTextEvent::LinkClicked("https://x.dev".into()))
    );
}

#[gpui::test]
fn clicking_and_dragging_select(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "first line\n\nsecond line");
    let (a, b) = editor.read_with(cx, |e, _| {
        let at = |ix: usize, offset: usize| match e.row(ix) {
            Some(RowLayout::Text(layout)) => layout.position_for_index(offset).unwrap(),
            _ => panic!("not laid out"),
        };
        (at(0, 6), at(1, 6))
    });
    let nudge = point(px(1.), px(4.));
    cx.simulate_click(a + nudge, Modifiers::none());
    editor.read_with(cx, |e, _| {
        assert_eq!(e.selection(), Selection::caret(Pos::new(0, 6)));
    });
    cx.simulate_mouse_down(a + nudge, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(b + nudge, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(b + nudge, MouseButton::Left, Modifiers::none());
    editor.read_with(cx, |e, _| {
        assert_eq!(e.selection().range(), Pos::new(0, 6)..Pos::new(1, 6));
    });
    cx.simulate_keystrokes("shift-left shift-left");
    editor.read_with(cx, |e, _| assert_eq!(e.selection().head, Pos::new(1, 4)));
    cx.simulate_keystrokes("up");
    editor.read_with(cx, |e, _| assert_eq!(e.selection().head, Pos::new(0, 4)));
    cx.simulate_keystrokes("down");
    editor.read_with(cx, |e, _| assert_eq!(e.selection().head, Pos::new(1, 4)));
}

#[gpui::test]
fn read_only_ignores_edits(cx: &mut TestAppContext) {
    let (editor, cx, _) = setup(cx, "fixed");
    editor.update(cx, |e, cx| e.set_read_only(true, cx));
    cx.simulate_input("x");
    cx.simulate_keystrokes("backspace secondary-b enter");
    assert_eq!(md(&editor, cx), "fixed");
}

const SAMPLE: &str = "# Title

Some **bold _both_** and ~~gone~~ `co*de` with a [link](https://a.b) and <u>under</u>.\\
Second line, 3 \\* 4 and snake\\_case.

- one
  - nested
- two

1. first
2. second

- [x] done
- [ ] open

> quoted

---

<br>

```
let x = 1;

x * 2
```
";

#[test]
fn markdown_round_trip() {
    let doc = RichDocument::from_markdown(SAMPLE);
    let again = RichDocument::from_markdown(&doc.to_markdown());
    assert_eq!(doc, again);
    assert_eq!(doc.to_markdown(), again.to_markdown());

    let kinds: Vec<_> = doc.blocks().iter().map(|b| (b.kind, b.indent)).collect();
    assert_eq!(
        kinds,
        [
            (BlockKind::Heading(1), 0),
            (BlockKind::Paragraph, 0),
            (BlockKind::Bullet, 0),
            (BlockKind::Bullet, 1),
            (BlockKind::Bullet, 0),
            (BlockKind::Numbered, 0),
            (BlockKind::Numbered, 0),
            (BlockKind::Todo { checked: true }, 0),
            (BlockKind::Todo { checked: false }, 0),
            (BlockKind::Quote, 0),
            (BlockKind::Divider, 0),
            (BlockKind::Paragraph, 0),
            (BlockKind::Code, 0),
        ]
    );
    let para = &doc.blocks()[1];
    assert_eq!(
        para.text,
        "Some bold both and gone co*de with a link and under.\nSecond line, 3 * 4 and snake_case."
    );
    let styled: Vec<_> = para
        .runs()
        .filter(|(_, s)| **s != InlineStyle::default())
        .map(|(r, _)| &para.text[r])
        .collect();
    assert_eq!(styled, ["bold ", "both", "gone", "co*de", "link", "under"]);
    assert_eq!(doc.blocks()[12].text, "let x = 1;\n\nx * 2");
}

#[test]
fn stray_markers_stay_text() {
    let doc = RichDocument::from_markdown("2 * 3 = 6, a_b and **open");
    assert_eq!(doc.blocks()[0].text, "2 * 3 = 6, a_b and **open");
    assert_eq!(doc.blocks()[0].spans.len(), 1);
}

#[test]
fn paragraphs_that_look_like_markup_are_escaped() {
    let doc = RichDocument::from_blocks(vec![
        Block::new(BlockKind::Paragraph, "# not a heading"),
        Block::new(BlockKind::Paragraph, "1. not a list"),
        Block::new(BlockKind::Paragraph, "- nor this"),
    ]);
    let again = RichDocument::from_markdown(&doc.to_markdown());
    assert_eq!(doc, again);
}

#[test]
fn list_numbers_restart_after_other_blocks() {
    let doc = RichDocument::from_markdown("1. a\n2. b\n   \n  - x\n3. c\n\ntext\n\n1. d");
    let numbers: Vec<_> = (0..doc.blocks().len())
        .filter(|&ix| doc.blocks()[ix].kind == BlockKind::Numbered)
        .map(|ix| doc.list_number(ix))
        .collect();
    assert_eq!(numbers, [1, 2, 3, 1]);
}

#[test]
fn delete_across_blocks_joins_them() {
    let mut doc = RichDocument::from_markdown("# Head\n\n**bold** tail");
    let at = doc.delete(Pos::new(0, 2)..Pos::new(1, 2));
    assert_eq!(at, Pos::new(0, 2));
    assert_eq!(doc.to_markdown().trim_end(), "# He**ld** tail");
}

#[test]
fn a_list_keeps_the_number_it_starts_at() {
    let doc = RichDocument::from_markdown("2. two\n3. three\n\ntext\n\n1. one\n7. two");
    let numbers: Vec<_> = [0, 1, 3, 4].map(|ix| doc.list_number(ix)).into();
    assert_eq!(numbers, [2, 3, 1, 2]);
    assert_eq!(RichDocument::from_markdown(&doc.to_markdown()), doc);
}

#[gpui::test]
fn bare_code_is_as_tall_as_its_lines_and_still_copies(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        RichTextEditor::new(window, cx)
            .read_only(true)
            .bare(true)
            .code_language(Language::Redis)
            .markdown("```\nGET a\nGET b\n```")
    });
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_keystrokes("secondary-a secondary-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("GET a\nGET b"));
    cx.simulate_input("x");
    editor.read_with(cx, |editor, _| {
        assert_eq!(editor.plain_text(), "GET a\nGET b");
    });
}
