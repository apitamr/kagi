/*!
 * Text input: single-line (optionally masked, for passwords) or
 * multi-line with soft wrapping.
 *
 * Split in five parts:
 * - this module: state, editing commands and the `EntityInputHandler`
 *   implementation (IME / platform text input),
 * - [`element`] shapes, scrolls and paints the text,
 * - [`layout`] holds the shaped text and maps offsets to positions,
 * - [`history`] records undo/redo steps,
 * - [`text`] has pure string helpers (grapheme/word/line boundaries, UTF-16).
 */

mod element;
mod history;
mod layout;
pub(super) mod text;

use std::{ops::Range, rc::Rc, time::Duration};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, IntoElement, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, ScrollWheelEvent, SharedString, Subscription, Task,
    UTF16Selection, Window, actions, div, point, prelude::*, px,
};

use crate::edit::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use crate::{
    icon::{Icon, IconName},
    styled::{DISABLED_OPACITY, Sizable, StyledExt, contain_wheel},
    theme::{ActiveTheme, Radius, Size},
};
use element::TextElement;
use history::{EditKind, History, Snapshot};
use layout::TextLayout;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        Up,
        Down,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectToHome,
        SelectToEnd,
        MoveToDocStart,
        MoveToDocEnd,
        SelectToDocStart,
        SelectToDocEnd,
        /**
         * Starts a new line in a multi-line input (Enter). Exported as
         * `InputNewLine`, so an app can rebind it, e.g. to Shift+Enter
         * under `TableCellEditor > TextInput`.
         */
        Enter,
        /**
         * Emits [`InputEvent::Submit`] (Cmd+Enter on macOS, Ctrl+Enter
         * elsewhere). Exported as `InputSubmit` for rebinding.
         */
        Submit,
        ShowCharacterPalette,
    ]
);

pub(crate) const KEY_CONTEXT: &str = "TextInput";
const BLINK_INTERVAL: Duration = Duration::from_millis(500);
/// Line height as a multiple of the font size.
const LINE_HEIGHT: f32 = 1.4;

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectToHome, ctx),
        KeyBinding::new("shift-end", SelectToEnd, ctx),
        KeyBinding::new("secondary-a", SelectAll, ctx),
        KeyBinding::new("secondary-c", Copy, ctx),
        KeyBinding::new("secondary-x", Cut, ctx),
        KeyBinding::new("secondary-v", Paste, ctx),
        KeyBinding::new("secondary-z", Undo, ctx),
        KeyBinding::new("secondary-shift-z", Redo, ctx),
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("enter", Enter, ctx),
        KeyBinding::new("secondary-enter", Submit, ctx),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("alt-left", WordLeft, ctx),
        KeyBinding::new("alt-right", WordRight, ctx),
        KeyBinding::new("alt-shift-left", SelectWordLeft, ctx),
        KeyBinding::new("alt-shift-right", SelectWordRight, ctx),
        KeyBinding::new("alt-backspace", DeleteWordLeft, ctx),
        KeyBinding::new("cmd-left", Home, ctx),
        KeyBinding::new("cmd-right", End, ctx),
        KeyBinding::new("cmd-shift-left", SelectToHome, ctx),
        KeyBinding::new("cmd-shift-right", SelectToEnd, ctx),
        KeyBinding::new("cmd-up", MoveToDocStart, ctx),
        KeyBinding::new("cmd-down", MoveToDocEnd, ctx),
        KeyBinding::new("cmd-shift-up", SelectToDocStart, ctx),
        KeyBinding::new("cmd-shift-down", SelectToDocEnd, ctx),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, ctx),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-left", WordLeft, ctx),
        KeyBinding::new("ctrl-right", WordRight, ctx),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, ctx),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, ctx),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, ctx),
        KeyBinding::new("ctrl-home", MoveToDocStart, ctx),
        KeyBinding::new("ctrl-end", MoveToDocEnd, ctx),
        KeyBinding::new("ctrl-shift-home", SelectToDocStart, ctx),
        KeyBinding::new("ctrl-shift-end", SelectToDocEnd, ctx),
        KeyBinding::new("ctrl-y", Redo, ctx),
    ]);
}

/// Decides whether an edit may produce the given text.
pub(crate) type TextFilter = Rc<dyn Fn(&str) -> bool>;

/// Emitted by [`TextInput`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    /// The text changed (typing, paste, cut, undo, IME commit).
    Change(SharedString),
    /// Enter was pressed (Cmd/Ctrl+Enter in a multi-line input).
    Submit(SharedString),
    /// The input gained focus.
    Focus,
    /// The input lost focus.
    Blur,
}

/// A text input. Stateful: create with `cx.new` and subscribe to
/// [`InputEvent`].
///
/// Single-line by default. [`Self::masked`] hides the text (passwords) and
/// [`Self::multi_line`] turns it into a soft-wrapping text area, where
/// Enter inserts a newline and Cmd/Ctrl+Enter submits. Every input has
/// undo/redo (Cmd/Ctrl+Z, Cmd/Ctrl+Shift+Z).
///
/// ```ignore
/// let email = cx.new(|cx| TextInput::new(window, cx).placeholder("you@example.com"));
/// let password = cx.new(|cx| TextInput::new(window, cx).masked(true));
/// let notes = cx.new(|cx| TextInput::new(window, cx).multi_line(4));
/// cx.subscribe(&email, |this, input, event: &InputEvent, cx| { /* ... */ }).detach();
/// ```
#[allow(clippy::struct_excessive_bools)] // Independent UI flags, not a state machine.
pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    stand_in: Option<SharedString>,
    prefix_icon: Option<IconName>,
    size: Size,
    disabled: bool,
    masked: bool,
    revealable: bool,
    read_only: bool,
    plain: bool,
    /// Drawn inside an `InputGroup`: plain, and the group shows the disabled look.
    embedded: bool,
    invalid: bool,
    filter: Option<TextFilter>,
    /// `None` for single-line.
    rows: Option<usize>,

    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    is_selecting: bool,
    /// Column kept while moving up and down through shorter rows.
    goal_x: Option<Pixels>,
    history: History,

    // Written by the element during paint, read for hit-testing and IME.
    last_layout: Option<TextLayout>,
    last_bounds: Option<Bounds<Pixels>>,
    scroll: Point<Pixels>,
    /// Scroll the caret into view on the next paint (set when it moves).
    autoscroll: bool,

    cursor_visible: bool,
    blink_epoch: usize,
    blink_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl TextInput {
    /// Creates an empty input.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let subscriptions = vec![
            cx.on_focus(&focus_handle, window, |this, _, cx| {
                this.restart_blink(cx);
                cx.emit(InputEvent::Focus);
            }),
            cx.on_blur(&focus_handle, window, |this, _, cx| {
                this.blink_task = None;
                this.is_selecting = false;
                cx.emit(InputEvent::Blur);
                cx.notify();
            }),
        ];
        Self {
            focus_handle,
            content: SharedString::default(),
            placeholder: SharedString::default(),
            stand_in: None,
            prefix_icon: None,
            size: Size::default(),
            disabled: false,
            masked: false,
            revealable: false,
            read_only: false,
            plain: false,
            invalid: false,
            embedded: false,
            filter: None,
            rows: None,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            is_selecting: false,
            goal_x: None,
            history: History::default(),
            last_layout: None,
            last_bounds: None,
            scroll: Point::default(),
            autoscroll: true,
            cursor_visible: true,
            blink_epoch: 0,
            blink_task: None,
            _subscriptions: subscriptions,
        }
    }

    /// Sets the placeholder shown while empty.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Changes the placeholder after creation.
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /**
     * Shows `stand_in` while the field is empty, in place of the placeholder and drawn as text:
     * for a value kept elsewhere, as a saved key's `ky123*****`. It is never the input's text.
     */
    pub fn set_stand_in(&mut self, stand_in: Option<SharedString>, cx: &mut Context<Self>) {
        self.stand_in = stand_in;
        cx.notify();
    }

    /**
     * Makes this a multi-line text area showing `rows` lines. Long lines
     * wrap, extra lines scroll. Set this before [`Self::default_text`] so
     * newlines in the initial text are kept.
     */
    #[must_use]
    pub fn multi_line(mut self, rows: usize) -> Self {
        self.rows = Some(rows.max(1));
        self
    }

    /**
     * Hides the text behind `•` characters (password fields). Copy and
     * cut are disabled while masked. Ignored for multi-line inputs.
     */
    #[must_use]
    pub fn masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    /// Lets the text be selected and copied but not changed (no caret).
    #[must_use]
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /**
     * Drops the border, background and padding, for text shown inside
     * another surface (a popup, a card).
     */
    #[must_use]
    pub fn plain(mut self, plain: bool) -> Self {
        self.plain = plain;
        self
    }

    /**
     * Marks the value as wrong with a destructive border, which stays
     * while focused so the problem remains visible as it is fixed. For
     * one input among several in a [`crate::Field`], where the field's
     * own outline would cover them all.
     */
    pub fn set_invalid(&mut self, invalid: bool, cx: &mut Context<Self>) {
        if self.invalid != invalid {
            self.invalid = invalid;
            cx.notify();
        }
    }

    /// Whether the value is marked as wrong.
    #[must_use]
    pub fn is_invalid(&self) -> bool {
        self.invalid
    }

    /**
     * Adds an eye button inside the input that shows or hides the text,
     * for password fields. Use with [`Self::masked`].
     */
    #[must_use]
    pub fn revealable(mut self, revealable: bool) -> Self {
        self.revealable = revealable;
        self
    }

    /// Sets the initial text.
    #[must_use]
    pub fn default_text(mut self, text: impl Into<SharedString>) -> Self {
        self.content = self.sanitize(text.into());
        self.selected_range = self.content.len()..self.content.len();
        self
    }

    /// Shows an icon before the text.
    #[must_use]
    pub fn prefix_icon(mut self, icon: IconName) -> Self {
        self.prefix_icon = Some(icon);
        self
    }

    /// Current text.
    #[must_use]
    pub fn text(&self) -> &SharedString {
        &self.content
    }

    /**
     * Replaces the text and moves the cursor to the end. Does not emit
     * [`InputEvent::Change`], and clears the undo history.
     */
    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.content = self.sanitize(text.into());
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.history.clear();
        self.autoscroll = true;
        cx.notify();
    }

    /// Shows or hides the text (e.g. from a "show password" toggle).
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        self.masked = masked;
        cx.notify();
    }

    /// Whether the text is hidden.
    #[must_use]
    pub fn is_masked(&self) -> bool {
        self.masked && !self.is_multi_line()
    }

    /// Whether this is a multi-line text area.
    #[must_use]
    pub fn is_multi_line(&self) -> bool {
        self.rows.is_some()
    }

    /// Whether the input is disabled.
    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    pub(crate) fn size(&self) -> Size {
        self.size
    }

    pub(crate) fn set_size(&mut self, size: Size) {
        self.size = size;
    }

    /**
     * Rejects typing, pasting or IME edits whose result `filter` turns
     * down. `set_text` is not filtered.
     */
    pub(crate) fn set_filter(&mut self, filter: TextFilter) {
        self.filter = Some(filter);
    }

    fn accepts(&self, text: &str) -> bool {
        self.filter.as_ref().is_none_or(|filter| filter(text))
    }

    /**
     * Marks the input as drawn inside an `InputGroup`. Takes effect from
     * the input's next render, which follows the group's in the same frame.
     */
    pub(crate) fn set_embedded(&mut self) {
        self.embedded = true;
    }

    /// Enables or disables the input.
    pub fn set_disabled(&mut self, disabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.disabled = disabled;
        if disabled && self.focus_handle.is_focused(window) {
            window.blur(cx);
        }
        cx.notify();
    }

    /// Selected byte range (UTF-8).
    #[must_use]
    pub fn selection(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    /**
     * Selects a byte range (UTF-8), clamped to the text and to char
     * boundaries; the cursor goes to its end.
     */
    pub fn set_selection(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let clamp = |mut offset: usize| {
            offset = offset.min(self.content.len());
            while !self.content.is_char_boundary(offset) {
                offset -= 1;
            }
            offset
        };
        let start = clamp(range.start);
        self.selected_range = start..clamp(range.end).max(start);
        self.selection_reversed = false;
        self.autoscroll = true;
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.goal_x = None;
        self.restart_blink(cx);
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.goal_x = None;
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.restart_blink(cx);
    }

    /// Called on every edit and movement so the cursor never disappears while typing.
    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_visible = true;
        self.autoscroll = true;
        self.blink_epoch += 1;
        let epoch = self.blink_epoch;
        self.blink_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK_INTERVAL).await;
                let alive = this.update(cx, |this, cx| {
                    if this.blink_epoch != epoch {
                        return false;
                    }
                    this.cursor_visible = !this.cursor_visible;
                    cx.notify();
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn replace_selection(&mut self, new_text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, new_text, window, cx);
    }

    /**
     * Newlines become spaces in single-line inputs; multi-line inputs
     * keep them, normalized to `\n`.
     */
    fn sanitize(&self, text: SharedString) -> SharedString {
        if !text.contains(['\n', '\r']) {
            return text;
        }
        let newline = if self.is_multi_line() { "\n" } else { " " };
        text.replace("\r\n", newline)
            .replace(['\n', '\r'], newline)
            .into()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.content.clone(),
            selection: self.selected_range.clone(),
            reversed: self.selection_reversed,
        }
    }

    fn restore(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.content = snapshot.text;
        self.selected_range = snapshot.selection;
        self.selection_reversed = snapshot.reversed;
        self.marked_range = None;
        self.goal_x = None;
        self.restart_blink(cx);
        cx.emit(InputEvent::Change(self.content.clone()));
    }

    /// Start of the line the caret is on (the whole text if single-line).
    fn line_start(&self) -> usize {
        if self.is_multi_line() {
            text::line_start(&self.content, self.cursor_offset())
        } else {
            0
        }
    }

    fn line_end(&self) -> usize {
        if self.is_multi_line() {
            text::line_end(&self.content, self.cursor_offset())
        } else {
            self.content.len()
        }
    }

    /**
     * Offset one row above or below the caret, keeping its column.
     * `None` in single-line inputs, so the key can reach other handlers.
     */
    fn vertical_target(&mut self, down: bool) -> Option<usize> {
        if !self.is_multi_line() {
            return None;
        }
        let layout = self.last_layout.as_ref()?;
        let line_height = layout.line_height();
        let caret = layout.position_for_offset(self.cursor_offset());
        let x = *self.goal_x.get_or_insert(caret.x);
        let y = if down {
            caret.y + line_height
        } else {
            caret.y - line_height
        };
        Some(if y < Pixels::ZERO {
            0
        } else if y >= layout.height() {
            self.content.len()
        } else {
            layout.offset_for_position(point(x, y + line_height / 2.))
        })
    }

    fn move_vertically(&mut self, down: bool, select: bool, cx: &mut Context<Self>) {
        let Some(target) = self.vertical_target(down) else {
            cx.propagate();
            return;
        };
        let goal_x = self.goal_x;
        if select {
            self.select_to(target, cx);
        } else {
            self.move_to(target, cx);
        }
        self.goal_x = goal_x;
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(text::prev_grapheme(&self.content, self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(text::next_grapheme(&self.content, self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(text::prev_word(&self.content, self.cursor_offset()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(text::next_word(&self.content, self.cursor_offset()), cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(text::prev_grapheme(&self.content, self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(text::next_grapheme(&self.content, self.cursor_offset()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(text::prev_word(&self.content, self.cursor_offset()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(text::next_word(&self.content, self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertically(false, false, cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertically(true, false, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertically(false, true, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertically(true, true, cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_start(), cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_end(), cx);
    }

    fn select_to_home(&mut self, _: &SelectToHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_start(), cx);
    }

    fn select_to_end(&mut self, _: &SelectToEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_end(), cx);
    }

    fn move_to_doc_start(&mut self, _: &MoveToDocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn move_to_doc_end(&mut self, _: &MoveToDocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn select_to_doc_start(
        &mut self,
        _: &SelectToDocStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_to(0, cx);
    }

    fn select_to_doc_end(&mut self, _: &SelectToDocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = text::prev_grapheme(&self.content, self.cursor_offset());
            if prev == self.cursor_offset() {
                return;
            }
            self.select_to(prev, cx);
        }
        self.replace_selection("", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = text::next_grapheme(&self.content, self.cursor_offset());
            if next == self.cursor_offset() {
                return;
            }
            self.select_to(next, cx);
        }
        self.replace_selection("", window, cx);
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            self.select_to(text::prev_word(&self.content, self.cursor_offset()), cx);
        }
        self.replace_selection("", window, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.is_masked() {
            let selected = self.content[self.selected_range.clone()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.is_masked() {
            let selected = self.content[self.selected_range.clone()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
            self.replace_selection("", window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_selection(&text, window, cx);
        }
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(snapshot) = self.history.undo(self.snapshot()) {
            self.restore(snapshot, cx);
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(snapshot) = self.history.redo(self.snapshot()) {
            self.restore(snapshot, cx);
        }
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_multi_line() {
            self.replace_selection("\n", window, cx);
        } else {
            cx.emit(InputEvent::Submit(self.content.clone()));
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Submit(self.content.clone()));
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn index_for_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(layout)) = (self.last_bounds, self.last_layout.as_ref()) else {
            return 0;
        };
        if self.content.is_empty() {
            return 0;
        }
        layout.offset_for_position(position - bounds.origin + self.scroll)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let offset = self.index_for_position(event.position);
        match event.click_count {
            // Word boundaries would reveal masked text, so select it all.
            2 if !self.is_masked() => {
                let range = text::word_range(&self.content, offset);
                self.move_to(range.start, cx);
                self.select_to(range.end, cx);
            }
            2 => {
                self.move_to(0, cx);
                self.select_to(self.content.len(), cx);
            }
            n if n >= 3 => {
                self.move_to(self.line_start_at(offset), cx);
                self.select_to(self.line_end_at(offset), cx);
            }
            _ => {
                self.is_selecting = true;
                if event.modifiers.shift {
                    self.select_to(offset, cx);
                } else {
                    self.move_to(offset, cx);
                }
            }
        }
    }

    fn line_start_at(&self, offset: usize) -> usize {
        if self.is_multi_line() {
            text::line_start(&self.content, offset)
        } else {
            0
        }
    }

    fn line_end_at(&self, offset: usize) -> usize {
        if self.is_multi_line() {
            text::line_end(&self.content, offset)
        } else {
            self.content.len()
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Clamped to the text height when painting.
        self.scroll.y -= event.delta.pixel_delta(window.line_height()).y;
        self.scroll.y = self.scroll.y.max(Pixels::ZERO);
        let max_y = match (&self.last_layout, self.last_bounds) {
            (Some(layout), Some(bounds)) => layout.height() - bounds.size.height,
            _ => Pixels::ZERO,
        };
        contain_wheel(event, point(Pixels::ZERO, max_y), window, cx);
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_position(event.position), cx);
        }
    }
}

impl Sizable for TextInput {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TextInput {
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        !self.disabled && !self.read_only
    }

    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = text::range_from_utf16(&self.content, &range_utf16);
        actual_range.replace(text::range_to_utf16(&self.content, &range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: text::range_to_utf16(&self.content, &self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| text::range_to_utf16(&self.content, range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled || self.read_only {
            return;
        }
        let new_text = self.sanitize(new_text.to_string().into());
        let range = range_utf16
            .map(|r| text::range_from_utf16(&self.content, &r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        if range.is_empty() && new_text.is_empty() {
            return;
        }
        let content = format!(
            "{}{new_text}{}",
            &self.content[..range.start],
            &self.content[range.end..]
        );
        if !self.accepts(&content) {
            return;
        }

        // Committing IME text finishes an edit recorded when it started.
        if self.marked_range.is_none() {
            let kind = match (range.is_empty(), new_text.is_empty()) {
                (true, false) => EditKind::Insert,
                (false, true) => EditKind::Delete,
                _ => EditKind::Other,
            };
            let caret_after = range.start + new_text.len();
            self.history
                .record(self.snapshot(), kind, &range, caret_after);
        }

        self.content = content.into();
        let cursor = range.start + new_text.len();
        self.marked_range = None;
        self.move_to(cursor, cx);
        cx.emit(InputEvent::Change(self.content.clone()));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled || self.read_only {
            return;
        }
        let range = range_utf16
            .map(|r| text::range_from_utf16(&self.content, &r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let content = format!(
            "{}{new_text}{}",
            &self.content[..range.start],
            &self.content[range.end..]
        );
        if !self.accepts(&content) {
            return;
        }

        if self.marked_range.is_none() {
            self.history
                .record(self.snapshot(), EditKind::Other, &range, range.start);
        }
        self.content = content.into();
        self.marked_range =
            (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        // The new selection is relative to the inserted text.
        self.selected_range = new_selected_range_utf16
            .map(|r| text::range_from_utf16(new_text, &r))
            .map_or_else(
                || {
                    let end = range.start + new_text.len();
                    end..end
                },
                |r| range.start + r.start..range.start + r.end,
            );
        self.selection_reversed = false;
        self.restart_blink(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.last_layout.as_ref()?;
        let range = text::range_from_utf16(&self.content, &range_utf16);
        let origin = bounds.origin - self.scroll;
        let start = layout.position_for_offset(range.start);
        let mut end = layout.position_for_offset(range.end);
        if end.y != start.y {
            /*
             * Spans rows: report the first one, which is where IME
             * candidate windows anchor.
             */
            end = point(bounds.size.width, start.y);
        }
        Some(Bounds::from_corners(
            origin + start,
            origin + end + point(Pixels::ZERO, layout.line_height()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let layout = self.last_layout.as_ref()?;
        let index = layout.exact_offset_for_position(point - bounds.origin + self.scroll)?;
        Some(text::offset_to_utf16(&self.content, index))
    }
}

impl TextInput {
    fn render_reveal_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = cx.theme().colors;
        let (masked, size) = (self.masked, self.size);
        div()
            .id("reveal")
            .debug_selector(|| "text-input-reveal".into())
            .flex_none()
            .cursor_pointer()
            .text_color(c.muted_foreground)
            .hover(|s| s.text_color(c.foreground))
            /*
             * Keep the caret where it is: the input's own
             * mouse-down would move it.
             */
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(!self.disabled, |this| {
                this.on_click(cx.listener(|this, _, _, cx| {
                    let masked = this.masked;
                    this.set_masked(!masked, cx);
                }))
            })
            .child(
                Icon::new(if masked {
                    IconName::Eye
                } else {
                    IconName::EyeOff
                })
                .with_size(size),
            )
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let size = self.size;
        let focused = self.focus_handle.is_focused(window);
        /*
         * Caret and selection are one line tall, so keep the line close to
         * the glyph height; a single-line row centers it vertically.
         */
        let line_height = size.text_size() * LINE_HEIGHT;

        div()
            .id(("text-input", cx.entity_id()))
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle.clone().tab_stop(!self.disabled))
            .flex()
            // Keep the control height when a flex column runs out of room.
            .flex_shrink_0()
            .gap(size.gap())
            .w_full()
            .map(|this| match self.rows {
                /*
                 * Same vertical padding as the single-line text gets from
                 * centering, so a one-row text area matches an input.
                 */
                Some(rows) => {
                    let padding_y = (size.control_height() - line_height) / 2. - px(1.);
                    this.items_start()
                        .h(line_height * rows as f32 + padding_y * 2. + px(2.))
                        .px(size.padding_x())
                        .py(padding_y)
                        .text_size(size.text_size())
                }
                None => this.items_center().control_size(size),
            })
            .line_height(line_height)
            .border_1()
            .radius(Radius::Md, cx)
            .border_color(if self.plain || self.embedded {
                gpui::transparent_black()
            } else if self.invalid {
                c.destructive
            } else if focused {
                c.ring
            } else {
                c.input
            })
            .when(self.plain || self.embedded, gpui::Styled::px_0)
            .text_color(c.foreground)
            .overflow_hidden()
            .when(self.disabled && !self.embedded, |this| {
                this.opacity(DISABLED_OPACITY).bg(c.muted)
            })
            .when(!self.disabled, |this| {
                this.cursor(CursorStyle::IBeam)
                    .on_action(cx.listener(Self::backspace))
                    .on_action(cx.listener(Self::delete))
                    .on_action(cx.listener(Self::delete_word_left))
                    .on_action(cx.listener(Self::left))
                    .on_action(cx.listener(Self::right))
                    .on_action(cx.listener(Self::word_left))
                    .on_action(cx.listener(Self::word_right))
                    .on_action(cx.listener(Self::select_left))
                    .on_action(cx.listener(Self::select_right))
                    .on_action(cx.listener(Self::select_word_left))
                    .on_action(cx.listener(Self::select_word_right))
                    .on_action(cx.listener(Self::select_all))
                    .on_action(cx.listener(Self::home))
                    .on_action(cx.listener(Self::end))
                    .on_action(cx.listener(Self::select_to_home))
                    .on_action(cx.listener(Self::select_to_end))
                    .on_action(cx.listener(Self::up))
                    .on_action(cx.listener(Self::down))
                    .on_action(cx.listener(Self::select_up))
                    .on_action(cx.listener(Self::select_down))
                    .on_action(cx.listener(Self::move_to_doc_start))
                    .on_action(cx.listener(Self::move_to_doc_end))
                    .on_action(cx.listener(Self::select_to_doc_start))
                    .on_action(cx.listener(Self::select_to_doc_end))
                    .on_action(cx.listener(Self::undo))
                    .on_action(cx.listener(Self::redo))
                    .on_action(cx.listener(Self::enter))
                    .on_action(cx.listener(Self::copy))
                    .on_action(cx.listener(Self::cut))
                    .on_action(cx.listener(Self::paste))
                    .on_action(cx.listener(Self::submit))
                    .on_action(cx.listener(Self::show_character_palette))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
                    .when(self.is_multi_line(), |this| {
                        this.on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
                    })
            })
            .children(
                self.prefix_icon
                    .map(|icon| Icon::new(icon).with_size(size).color(c.muted_foreground)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(self.is_multi_line(), gpui::Styled::h_full)
                    .child(TextElement::new(cx.entity())),
            )
            .when(self.revealable && !self.is_multi_line(), |this| {
                this.child(self.render_reveal_button(cx))
            })
    }
}

#[cfg(test)]
mod tests;
