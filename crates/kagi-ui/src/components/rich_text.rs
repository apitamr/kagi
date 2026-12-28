/*!
 * Rich-text editor: a block document (paragraphs, headings, lists,
 * checklists, quotes, code blocks, dividers) with inline marks (bold,
 * italic, underline, strikethrough, code, links).
 *
 * Each block is a GPUI `StyledText`; the `TextLayout`s of the last paint
 * are kept for hit testing, caret placement and vertical movement.
 */

mod doc;
mod editing;
mod markdown;
#[cfg(test)]
mod tests;
mod view;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
    time::Duration,
};

use gpui::{
    App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, Pixels,
    ScrollHandle, SharedString, Subscription, Task, TextLayout, Window, actions,
};

pub use doc::{Block, BlockKind, InlineStyle, Mark, Pos, RichDocument, Selection, Span};
pub(crate) use view::selection_rects;

use crate::components::{Language, TextInput, editor::CodeColors};
use crate::edit::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use doc::{EditKind, History, Snapshot};

actions!(
    rich_text,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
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
        DocStart,
        DocEnd,
        SelectToDocStart,
        SelectToDocEnd,
        Enter,
        LineBreak,
        Indent,
        Outdent,
        ToggleBold,
        ToggleItalic,
        ToggleUnderline,
        ToggleStrike,
        ToggleCode,
        EditLink,
        CloseLink,
        Paragraph,
        Heading1,
        Heading2,
        Heading3,
        BulletList,
        NumberedList,
        TodoList,
        Quote,
        CodeBlock,
        ToggleChecked,
        ShowCharacterPalette,
    ]
);

const KEY_CONTEXT: &str = "RichText";
const LINK_CONTEXT: &str = "RichTextLink";
const BLINK_INTERVAL: Duration = Duration::from_millis(500);
/// Clipboard metadata prefix marking our own copies (the rest is Markdown).
const CLIPBOARD_TAG: &str = "kagi-ui/rich-text\n";

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("shift-backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectToHome, ctx),
        KeyBinding::new("shift-end", SelectToEnd, ctx),
        KeyBinding::new(secondary!("a"), SelectAll, ctx),
        KeyBinding::new("enter", Enter, ctx),
        KeyBinding::new("shift-enter", LineBreak, ctx),
        KeyBinding::new("tab", Indent, ctx),
        KeyBinding::new("shift-tab", Outdent, ctx),
        KeyBinding::new(secondary!("c"), Copy, ctx),
        KeyBinding::new(secondary!("x"), Cut, ctx),
        KeyBinding::new(secondary!("v"), Paste, ctx),
        KeyBinding::new(secondary!("z"), Undo, ctx),
        KeyBinding::new(secondary!("shift-z"), Redo, ctx),
        KeyBinding::new(secondary!("b"), ToggleBold, ctx),
        KeyBinding::new(secondary!("i"), ToggleItalic, ctx),
        KeyBinding::new(secondary!("u"), ToggleUnderline, ctx),
        KeyBinding::new(secondary!("shift-x"), ToggleStrike, ctx),
        KeyBinding::new(secondary!("e"), ToggleCode, ctx),
        KeyBinding::new(secondary!("k"), EditLink, ctx),
        KeyBinding::new(secondary!("alt-0"), Paragraph, ctx),
        KeyBinding::new(secondary!("alt-1"), Heading1, ctx),
        KeyBinding::new(secondary!("alt-2"), Heading2, ctx),
        KeyBinding::new(secondary!("alt-3"), Heading3, ctx),
        KeyBinding::new(secondary!("shift-8"), BulletList, ctx),
        KeyBinding::new(secondary!("shift-7"), NumberedList, ctx),
        KeyBinding::new(secondary!("shift-9"), TodoList, ctx),
        KeyBinding::new(secondary!("shift-."), Quote, ctx),
        KeyBinding::new(secondary!("alt-c"), CodeBlock, ctx),
        KeyBinding::new(secondary!("enter"), ToggleChecked, ctx),
        KeyBinding::new("escape", CloseLink, Some(LINK_CONTEXT)),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("alt-left", WordLeft, ctx),
        KeyBinding::new("alt-right", WordRight, ctx),
        KeyBinding::new("alt-shift-left", SelectWordLeft, ctx),
        KeyBinding::new("alt-shift-right", SelectWordRight, ctx),
        KeyBinding::new("alt-backspace", DeleteWordLeft, ctx),
        KeyBinding::new("alt-delete", DeleteWordRight, ctx),
        KeyBinding::new("cmd-left", Home, ctx),
        KeyBinding::new("cmd-right", End, ctx),
        KeyBinding::new("cmd-shift-left", SelectToHome, ctx),
        KeyBinding::new("cmd-shift-right", SelectToEnd, ctx),
        KeyBinding::new("cmd-up", DocStart, ctx),
        KeyBinding::new("cmd-down", DocEnd, ctx),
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
        KeyBinding::new("ctrl-delete", DeleteWordRight, ctx),
        KeyBinding::new("ctrl-home", DocStart, ctx),
        KeyBinding::new("ctrl-end", DocEnd, ctx),
        KeyBinding::new("ctrl-shift-home", SelectToDocStart, ctx),
        KeyBinding::new("ctrl-shift-end", SelectToDocEnd, ctx),
        KeyBinding::new("ctrl-y", Redo, ctx),
    ]);
}

/// Emitted by [`RichTextEditor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RichTextEvent {
    /// The document changed (typing, formatting, paste, undo...).
    Change,
    /// The editor gained focus.
    Focus,
    /// The editor lost focus.
    Blur,
    /**
     * A link was Cmd/Ctrl-clicked (or clicked while read-only). The editor
     * doesn't open it; the app decides (e.g. `cx.open_url`).
     */
    LinkClicked(SharedString),
}

#[derive(Clone)]
pub(crate) enum RowLayout {
    Text(TextLayout),
    Divider(Bounds<Pixels>),
}

struct LinkEditor {
    input: Entity<TextInput>,
    range: Range<Pos>,
    _subscription: Subscription,
}

/**
 * A rich-text editor.
 *
 * ```ignore
 * let editor = cx.new(|cx| {
 *     RichTextEditor::new(window, cx)
 *         .placeholder("Write something…")
 *         .markdown("# Notes\n\nSome **bold** text.")
 * });
 * cx.subscribe(&editor, |_, editor, event: &RichTextEvent, cx| {
 *     if *event == RichTextEvent::Change {
 *         save(editor.read(cx).to_markdown());
 *     }
 * });
 * ```
 */
#[allow(clippy::struct_excessive_bools)] // Independent UI flags, not a state machine.
pub struct RichTextEditor {
    focus_handle: FocusHandle,
    doc: RichDocument,
    selection: Selection,
    /**
     * Formatting for the next typed text when it differs from the text
     * around the caret (a mark toggled with nothing selected).
     */
    typing_style: Option<InlineStyle>,
    goal_x: Option<Pixels>,
    history: History,
    /// IME composition, as offsets into the plain text.
    marked: Option<Range<usize>>,
    rows: Rc<RefCell<Vec<Option<RowLayout>>>>,
    scroll: ScrollHandle,
    autoscroll: Rc<Cell<bool>>,
    selecting: bool,
    link_editor: Option<LinkEditor>,
    placeholder: SharedString,
    toolbar: bool,
    read_only: bool,
    bare: bool,
    code_language: Language,
    /// The colors of the code blocks drawn last, by block.
    code_colors: RefCell<HashMap<usize, CodeColors>>,
    height: Option<Pixels>,
    max_height: Option<Pixels>,
    cursor_visible: bool,
    blink_epoch: usize,
    blink_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<RichTextEvent> for RichTextEditor {}

impl Focusable for RichTextEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl RichTextEditor {
    /// Creates an empty editor with a toolbar.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let subscriptions = vec![
            cx.on_focus(&focus_handle, window, |this, _, cx| {
                this.restart_blink(cx);
                cx.emit(RichTextEvent::Focus);
            }),
            cx.on_blur(&focus_handle, window, |this, _, cx| {
                this.blink_task = None;
                this.selecting = false;
                cx.emit(RichTextEvent::Blur);
                cx.notify();
            }),
        ];
        Self {
            focus_handle,
            doc: RichDocument::new(),
            selection: Selection::default(),
            typing_style: None,
            goal_x: None,
            history: History::default(),
            marked: None,
            rows: Rc::default(),
            scroll: ScrollHandle::new(),
            autoscroll: Rc::new(Cell::new(false)),
            selecting: false,
            link_editor: None,
            placeholder: SharedString::default(),
            toolbar: true,
            read_only: false,
            bare: false,
            code_language: Language::PlainText,
            code_colors: RefCell::default(),
            height: None,
            max_height: None,
            cursor_visible: true,
            blink_epoch: 0,
            blink_task: None,
            _subscriptions: subscriptions,
        }
    }

    /// Text shown while the document is empty.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Shows the formatting toolbar (on by default).
    #[must_use]
    pub fn toolbar(mut self, toolbar: bool) -> Self {
        self.toolbar = toolbar;
        self
    }

    /**
     * Read-only: no caret or editing (selection and copy still work);
     * checkboxes stay clickable only when editable. Clicking a link emits
     * [`RichTextEvent::LinkClicked`].
     */
    #[must_use]
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Drops the frame and the padding, and the box of code, for text that is part of what is around it.
    #[must_use]
    pub fn bare(mut self, bare: bool) -> Self {
        self.bare = bare;
        self
    }

    /// Colors code blocks as this language (plain at first).
    #[must_use]
    pub fn code_language(mut self, language: Language) -> Self {
        self.code_language = language;
        self
    }

    /**
     * A fixed height for the text area (it scrolls). Without one the
     * editor grows with its content, up to [`Self::max_height`].
     */
    #[must_use]
    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    /// The tallest the text area grows before it scrolls.
    #[must_use]
    pub fn max_height(mut self, height: Pixels) -> Self {
        self.max_height = Some(height);
        self
    }

    /// Starts with this document.
    #[must_use]
    pub fn document(mut self, doc: RichDocument) -> Self {
        self.doc = doc;
        self.selection = Selection::default();
        self
    }

    /// Starts with this Markdown.
    #[must_use]
    pub fn markdown(self, markdown: &str) -> Self {
        self.document(RichDocument::from_markdown(markdown))
    }

    /// The document.
    #[must_use]
    pub fn doc(&self) -> &RichDocument {
        &self.doc
    }

    /// The document as Markdown.
    #[must_use]
    pub fn to_markdown(&self) -> String {
        self.doc.to_markdown()
    }

    /// The text without formatting, one block per line.
    #[must_use]
    pub fn plain_text(&self) -> String {
        self.doc.plain_text()
    }

    /// Whether the document is a single empty paragraph.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.doc.is_empty()
    }

    /// The selection.
    #[must_use]
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Whether the editor is read-only.
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /**
     * Replaces the document, puts the caret at its start and clears undo.
     * Doesn't emit [`RichTextEvent::Change`].
     */
    pub fn set_document(&mut self, doc: RichDocument, cx: &mut Context<Self>) {
        self.doc = doc;
        self.selection = Selection::default();
        self.typing_style = None;
        self.marked = None;
        self.history.clear();
        self.rows.borrow_mut().clear();
        cx.notify();
    }

    /// Replaces the document with parsed Markdown (see [`Self::set_document`]).
    pub fn set_markdown(&mut self, markdown: &str, cx: &mut Context<Self>) {
        self.set_document(RichDocument::from_markdown(markdown), cx);
    }

    /// Moves the selection (clamped into the document).
    pub fn set_selection(&mut self, selection: Selection, cx: &mut Context<Self>) {
        self.selection = Selection {
            anchor: self.doc.clamp(selection.anchor),
            head: self.doc.clamp(selection.head),
        };
        self.after_move(cx);
    }

    /// Turns read-only on or off.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.read_only = read_only;
        self.link_editor = None;
        cx.notify();
    }

    /**
     * Whether the mark is on for the selection (or for the next typed
     * text, with nothing selected).
     */
    #[must_use]
    pub fn mark_active(&self, mark: Mark) -> bool {
        let range = self.selection.range();
        if range.is_empty() {
            self.caret_style().has(mark)
        } else {
            self.doc.mark_active(&range, mark)
        }
    }

    /// The kind of the block holding the caret.
    #[must_use]
    pub fn current_kind(&self) -> BlockKind {
        self.doc.blocks()[self.selection.head.block].kind
    }

    fn caret_style(&self) -> InlineStyle {
        self.typing_style.clone().unwrap_or_else(|| {
            let head = self.selection.head;
            self.doc.blocks()[head.block].style_at(head.offset)
        })
    }

    fn selected_blocks(&self) -> Range<usize> {
        let range = self.selection.range();
        range.start.block..range.end.block + 1
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            doc: self.doc.clone(),
            selection: self.selection,
        }
    }

    fn edit(
        &mut self,
        kind: EditKind,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self) -> Selection,
    ) {
        if self.read_only {
            return;
        }
        let before = self.snapshot();
        self.selection = apply(self);
        if self.doc == before.doc {
            self.after_move(cx);
            return;
        }
        self.history.record(kind, before);
        self.marked = None;
        self.goal_x = None;
        if kind != EditKind::Typing {
            self.history.break_group();
        }
        self.restart_blink(cx);
        cx.emit(RichTextEvent::Change);
    }

    fn replace_selection(&mut self, text: &str, kind: EditKind, cx: &mut Context<Self>) {
        let style = self.caret_style();
        self.edit(kind, cx, |this| {
            let start = this.doc.delete(this.selection.range());
            Selection::caret(this.doc.insert_text(start, text, &style))
        });
        // The typed text took the pending style; later typing follows it.
        self.typing_style = None;
    }

    fn after_move(&mut self, cx: &mut Context<Self>) {
        self.typing_style = None;
        self.history.break_group();
        self.restart_blink(cx);
    }

    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_visible = true;
        self.autoscroll.set(true);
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

    fn row(&self, ix: usize) -> Option<RowLayout> {
        self.rows.borrow().get(ix).cloned().flatten()
    }
}
