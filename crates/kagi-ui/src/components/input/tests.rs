use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;

fn setup(cx: &mut TestAppContext) -> (Entity<TextInput>, &mut VisualTestContext) {
    cx.update(crate::init);
    let (input, cx) = cx.add_window_view(TextInput::new);
    cx.update(|window, cx| window.focus(&input.focus_handle(cx), cx));
    (input, cx)
}

#[gpui::test]
fn typing_and_editing(cx: &mut TestAppContext) {
    let (input, cx) = setup(cx);

    cx.simulate_input("hello world");
    input.read_with(cx, |i, _| assert_eq!(i.text(), "hello world"));

    cx.simulate_keystrokes("backspace backspace");
    input.read_with(cx, |i, _| assert_eq!(i.text(), "hello wor"));

    cx.simulate_keystrokes("home delete");
    input.read_with(cx, |i, _| assert_eq!(i.text(), "ello wor"));
}

#[gpui::test]
fn selection_replaces_text(cx: &mut TestAppContext) {
    let (input, cx) = setup(cx);
    cx.simulate_input("abc");

    cx.simulate_keystrokes("shift-left shift-left");
    input.read_with(cx, |i, _| assert_eq!(i.selection(), 1..3));

    cx.simulate_input("Z");
    input.read_with(cx, |i, _| {
        assert_eq!(i.text(), "aZ");
        assert_eq!(i.selection(), 2..2);
    });

    cx.simulate_keystrokes("secondary-a");
    input.read_with(cx, |i, _| assert_eq!(i.selection(), 0..2));
}

#[gpui::test]
fn clipboard_roundtrip(cx: &mut TestAppContext) {
    let (input, cx) = setup(cx);
    cx.simulate_input("copy me");
    cx.simulate_keystrokes("secondary-a secondary-x");
    input.read_with(cx, |i, _| assert_eq!(i.text(), ""));
    cx.simulate_keystrokes("secondary-v secondary-v");
    input.read_with(cx, |i, _| assert_eq!(i.text(), "copy mecopy me"));
}

#[gpui::test]
fn emits_change_and_submit(cx: &mut TestAppContext) {
    let (input, cx) = setup(cx);
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&input, move |_, event: &InputEvent, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
    });

    cx.simulate_input("ok");
    cx.simulate_keystrokes("enter");

    let events = events.borrow();
    assert!(events.contains(&InputEvent::Change("ok".into())));
    assert_eq!(events.last(), Some(&InputEvent::Submit("ok".into())));
}

#[gpui::test]
fn newlines_are_flattened(cx: &mut TestAppContext) {
    let (input, cx) = setup(cx);
    input.update(cx, |i, cx| i.set_text("a\nb\r\nc", cx));
    input.read_with(cx, |i, _| assert_eq!(i.text(), "a b c"));
}

fn setup_with(
    cx: &mut TestAppContext,
    build: impl FnOnce(TextInput) -> TextInput + 'static,
) -> (Entity<TextInput>, &mut VisualTestContext) {
    cx.update(crate::init);
    let (input, cx) = cx.add_window_view(|window, cx| build(TextInput::new(window, cx)));
    cx.update(|window, cx| window.focus(&input.focus_handle(cx), cx));
    (input, cx)
}

#[gpui::test]
fn undo_and_redo_group_typing(cx: &mut TestAppContext) {
    let (input, cx) = setup(cx);
    cx.simulate_input("hello");
    cx.simulate_keystrokes("home");
    cx.simulate_input(">");
    input.read_with(cx, |i, _| assert_eq!(i.text(), ">hello"));

    cx.simulate_keystrokes("secondary-z");
    input.read_with(cx, |i, _| assert_eq!(i.text(), "hello"));
    cx.simulate_keystrokes("secondary-z");
    input.read_with(cx, |i, _| assert_eq!(i.text(), "", "typing is one step"));

    cx.simulate_keystrokes("secondary-shift-z secondary-shift-z");
    input.read_with(cx, |i, _| assert_eq!(i.text(), ">hello"));

    cx.simulate_keystrokes("backspace backspace secondary-z");
    input.read_with(cx, |i, _| assert_eq!(i.text(), ">hello"));
}

#[gpui::test]
fn masked_input_hides_and_protects_text(cx: &mut TestAppContext) {
    let (input, cx) = setup_with(cx, |i| i.masked(true));
    cx.simulate_input("s3cr😀t");
    input.read_with(cx, |i, _| {
        assert_eq!(i.text(), "s3cr😀t");
        assert!(i.is_masked());
    });

    cx.simulate_keystrokes("left left");
    input.read_with(cx, |i, _| {
        assert_eq!(i.selection(), 4..4);
        let layout = i.last_layout.as_ref().unwrap();
        for offset in [0, 1, 4, 8, 9] {
            let position = layout.position_for_offset(offset);
            assert_eq!(layout.offset_for_position(position), offset);
        }
    });

    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("old".into())));
    cx.simulate_keystrokes("secondary-a secondary-c secondary-x");
    input.read_with(cx, |i, _| {
        assert_eq!(i.text(), "s3cr😀t", "cut is disabled");
    });
    cx.update(|_, cx| {
        let clip = cx.read_from_clipboard().and_then(|c| c.text());
        assert_eq!(clip.as_deref(), Some("old"), "copy is disabled");
    });
}

#[gpui::test]
fn multi_line_keeps_newlines_and_moves_by_row(cx: &mut TestAppContext) {
    let (input, cx) = setup_with(cx, |i| i.multi_line(3));
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&input, move |_, event: &InputEvent, _| {
            events.borrow_mut().push(event.clone());
        })
        .detach();
    });

    cx.simulate_input("first");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("2nd");
    input.read_with(cx, |i, _| assert_eq!(i.text(), "first\n2nd"));
    assert!(
        !events
            .borrow()
            .iter()
            .any(|e| matches!(e, InputEvent::Submit(_))),
        "enter inserts a newline"
    );

    cx.simulate_keystrokes("up");
    input.read_with(cx, |i, _| assert_eq!(i.selection(), 3..3));
    cx.simulate_keystrokes("end down");
    input.read_with(cx, |i, _| assert_eq!(i.selection(), 9..9));

    cx.simulate_keystrokes("home");
    input.read_with(cx, |i, _| assert_eq!(i.selection(), 6..6));
    cx.simulate_keystrokes("shift-up");
    input.read_with(cx, |i, _| assert_eq!(i.selection(), 0..6));

    cx.simulate_keystrokes("secondary-enter");
    assert_eq!(
        events.borrow().last(),
        Some(&InputEvent::Submit("first\n2nd".into()))
    );

    input.update(cx, |i, cx| i.set_text("a\r\nb", cx));
    input.read_with(cx, |i, _| assert_eq!(i.text(), "a\nb"));
}

#[gpui::test]
fn reveal_button_toggles_masking(cx: &mut TestAppContext) {
    let (input, cx) = setup_with(cx, |i| i.masked(true).revealable(true));
    cx.simulate_input("pw");
    let button = cx.debug_bounds("text-input-reveal").expect("reveal button");

    cx.simulate_click(button.center(), gpui::Modifiers::default());
    input.read_with(cx, |i, _| {
        assert!(!i.is_masked());
        assert_eq!(i.selection(), 2..2, "the caret stays put");
    });
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    input.read_with(cx, |i, _| assert!(i.is_masked()));
}

#[gpui::test]
fn read_only_selects_and_copies_but_does_not_edit(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (input, cx) = cx.add_window_view(|window, cx| {
        TextInput::new(window, cx)
            .read_only(true)
            .default_text("fixed")
    });
    cx.update(|window, cx| window.focus(&input.focus_handle(cx), cx));
    cx.simulate_input("x");
    cx.simulate_keystrokes("backspace secondary-a secondary-x secondary-v");
    input.read_with(cx, |i, _| assert_eq!(i.text(), "fixed"));
    cx.simulate_keystrokes("secondary-a secondary-c");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("fixed"));
}

#[gpui::test]
fn invalid_state_is_owned_by_the_caller(cx: &mut TestAppContext) {
    let (input, cx) = setup(cx);
    input.update(cx, |i, cx| i.set_invalid(true, cx));
    // Typing does not clear it: the caller decides when the value is valid.
    cx.simulate_input("x");
    input.read_with(cx, |i, _| assert!(i.is_invalid()));
    input.update(cx, |i, cx| i.set_invalid(false, cx));
    input.read_with(cx, |i, _| assert!(!i.is_invalid()));
}
