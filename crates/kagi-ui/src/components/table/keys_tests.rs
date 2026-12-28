/*!
 * A long value's editor keys: rebinding them changes both what they do
 * and the hint under the editor.
 */

use std::{cell::RefCell, rc::Rc};

use gpui::{
    Entity, Focusable, KeyBinding, KeybindingKeystroke, Keystroke, NoAction, TestAppContext,
    VisualTestContext,
};

use super::*;
use crate::components::{InputNewLine, InputSubmit, keys_label};

type Edits = Rc<RefCell<Vec<SharedString>>>;

fn notes(cx: &mut TestAppContext) -> (Entity<Table>, &mut VisualTestContext, Edits) {
    cx.update(crate::init);
    let (table, cx) = cx.add_window_view(|_, cx| {
        Table::new(vec![Column::new("Note").editable()], cx)
            .expand_editor(true)
            .rows(vec![vec!["hi".into()]])
    });
    let edits = Edits::default();
    let sink = edits.clone();
    cx.update(|window, cx| {
        cx.subscribe(&table, move |_, event: &TableEvent, _| {
            if let TableEvent::CellEdited { value, .. } = event {
                sink.borrow_mut().push(value.clone());
            }
        })
        .detach();
        window.focus(&table.focus_handle(cx), cx);
    });
    cx.run_until_parked();
    (table, cx, edits)
}

fn label(keys: &'static str) -> String {
    let keystroke = Keystroke::parse(keys).expect("parses");
    keys_label(&[KeybindingKeystroke::from_keystroke(keystroke)])
}

#[gpui::test]
fn the_hint_names_the_default_keys(cx: &mut TestAppContext) {
    let (_, cx, _) = notes(cx);
    let hint = cx.update(|_, cx| edit::editor_hint(cx));
    assert_eq!(
        hint,
        format!(
            "{} save \u{b7} {} cancel \u{b7} {} new line",
            label(secondary!("enter")),
            label("escape"),
            label("enter"),
        )
    );
}

#[gpui::test]
fn enter_saves_and_shift_enter_breaks_the_line_once_rebound(cx: &mut TestAppContext) {
    let (table, cx, edits) = notes(cx);
    let editor = Some("TableCellEditor > TextInput");
    cx.update(|_, cx| {
        cx.bind_keys([
            KeyBinding::new(secondary!("enter"), NoAction, editor),
            KeyBinding::new("enter", InputSubmit, editor),
            KeyBinding::new("shift-enter", InputNewLine, editor),
        ]);
    });
    let hint = cx.update(|_, cx| edit::editor_hint(cx));
    assert_eq!(
        hint,
        format!(
            "{} save \u{b7} {} cancel \u{b7} {} new line",
            label("enter"),
            label("escape"),
            label("shift-enter"),
        )
    );

    table.update(cx, |t, cx| t.select_display(0, false, false, cx));
    cx.simulate_keystrokes("f2");
    table.read_with(cx, |t, _| assert_eq!(t.editing_cell(), Some((0, 0))));
    cx.simulate_input("a");
    cx.simulate_keystrokes("shift-enter");
    cx.simulate_input("b");
    cx.simulate_keystrokes("enter");
    assert_eq!(edits.borrow().as_slice(), ["hia\nb"]);
}
