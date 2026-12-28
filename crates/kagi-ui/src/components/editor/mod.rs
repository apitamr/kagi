//! Code editor with syntax highlighting and an optional Vim mode.

mod actions;
mod buffer;
mod code_colors;
mod display;
mod doc;
mod element;
mod find;
mod hooks;
mod language;
mod lines;
mod lsp;
mod lsp_actions;
mod run;
mod snippets;
mod sql;
mod statement_trees;
mod syntax;
mod text;
mod vim;

use std::{ops::Range, time::Duration};

use gpui::{
    App, Axis, ClipboardItem, Context, CursorStyle, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, IntoElement, KeyBinding, KeyContext, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollWheelEvent, SharedString,
    Subscription, Task, UTF16Selection, Window, actions, div, prelude::*, px,
};

use super::input::text::{offset_from_utf16, offset_to_utf16, range_from_utf16, range_to_utf16};
use crate::edit::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use crate::{
    styled::{StyledExt, SwipeAxis, contain_axis},
    theme::{ActiveTheme, Radius, Size},
};
pub(crate) use code_colors::CodeColors;
use display::DisplayMap;
use doc::Doc;
use element::{EditorElement, EditorLayout};
pub use hooks::{HighlightStyle, SyntaxContext, SyntaxNode, TextHighlight};
pub use language::Language;
pub use lsp::{CompletionItem, CompletionKind, Diagnostic, DiagnosticSeverity, Position};
use lsp::{CompletionMenu, HoverPopup, StoredDiagnostic};
pub use lsp_actions::{CodeAction, SignatureHelp, TextEdit};
use lsp_actions::{CodeActionMenu, RenameBox, SignaturePopup};
pub use snippets::Snippet;
pub use sql::{statement_at as sql_statement_at, statements as sql_statements};
use vim::{Align, CursorShape, Host, Input, Key, Scroll, Vim, VimEvent};
pub use vim::{VimMapMode, VimMode};

actions!(
    editor,
    [
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectToHome,
        SelectToEnd,
        MoveToDocStart,
        MoveToDocEnd,
        SelectToDocStart,
        SelectToDocEnd,
        PageUp,
        PageDown,
        Backspace,
        Delete,
        DeleteWordLeft,
        Newline,
        Tab,
        Outdent,
        ToggleComment,
        Escape,
        Fold,
        Unfold,
        FoldAll,
        UnfoldAll,
        AddCursorAbove,
        AddCursorBelow,
        SelectNextOccurrence,
        SelectAllOccurrences,
        TriggerCompletion,
        CompletionNext,
        CompletionTab,
        CompletionPrev,
        ConfirmCompletion,
        CancelCompletion,
        GoToDefinition,
        Hover,
        NextDiagnostic,
        PrevDiagnostic,
        Find,
        ToggleReplace,
        FindNext,
        FindPrev,
        FindPrevFromInput,
        CloseFind,
        MoveLineUp,
        MoveLineDown,
        DuplicateLineUp,
        DuplicateLineDown,
        DeleteLine,
        SelectLine,
        ExpandSelection,
        ShrinkSelection,
        GoToLine,
        CloseGoToLine,
        Rename,
        CancelRename,
        CodeActions,
        ShowSignatureHelp,
        /**
         * Asks the app to format the document (or the selection):
         * Cmd+Shift+I on macOS, Ctrl+Shift+I elsewhere. Rebind it (or
         * bind the default keys to `gpui::NoAction`) in the `Editor` key
         * context.
         */
        FormatDocument,
        /**
         * Asks the app to run the selection, or the SQL statement at the
         * cursor (Cmd+Enter on macOS, Ctrl+Enter elsewhere).
         */
        RunStatement,
    ]
);

const KEY_CONTEXT: &str = "Editor";
const PLAIN_CONTEXT: &str = "Editor && !vim";
const MENU_CONTEXT: &str = "Editor && menu";
const BLINK_INTERVAL: Duration = Duration::from_millis(500);
const HOVER_DELAY: Duration = Duration::from_millis(500);
/// Long enough for the mouse to reach the popup.
const HOVER_HIDE_DELAY: Duration = Duration::from_millis(300);
/// Vim's `timeoutlen`.
const MAP_TIMEOUT: Duration = Duration::from_millis(1000);
const YANK_FLASH: Duration = Duration::from_millis(200);
/// A multiple of the font size.
const LINE_HEIGHT: f32 = 1.5;
const SCROLL_OFF: usize = 3;

#[allow(clippy::too_many_lines)] // One binding per line.
pub(crate) fn init(cx: &mut App) {
    let plain = Some(PLAIN_CONTEXT);
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        /*
         * Also bound in Vim mode: they'd otherwise go to `Root` (Tab
         * focus cycling) or a dialog (Escape).
         */
        KeyBinding::new("escape", Escape, ctx),
        KeyBinding::new("tab", Tab, ctx),
        KeyBinding::new("shift-tab", Outdent, ctx),
        KeyBinding::new("left", MoveLeft, plain),
        KeyBinding::new("right", MoveRight, plain),
        KeyBinding::new("up", MoveUp, plain),
        KeyBinding::new("down", MoveDown, plain),
        KeyBinding::new("shift-left", SelectLeft, plain),
        KeyBinding::new("shift-right", SelectRight, plain),
        KeyBinding::new("shift-up", SelectUp, plain),
        KeyBinding::new("shift-down", SelectDown, plain),
        KeyBinding::new("home", Home, plain),
        KeyBinding::new("end", End, plain),
        KeyBinding::new("shift-home", SelectToHome, plain),
        KeyBinding::new("shift-end", SelectToEnd, plain),
        KeyBinding::new("pageup", PageUp, plain),
        KeyBinding::new("pagedown", PageDown, plain),
        KeyBinding::new("backspace", Backspace, plain),
        KeyBinding::new("shift-backspace", Backspace, plain),
        KeyBinding::new("delete", Delete, plain),
        KeyBinding::new("enter", Newline, plain),
        KeyBinding::new("shift-enter", Newline, plain),
        // Language-server actions work in every mode.
        KeyBinding::new("ctrl-space", TriggerCompletion, ctx),
        KeyBinding::new("f12", GoToDefinition, ctx),
        KeyBinding::new("f8", NextDiagnostic, ctx),
        KeyBinding::new("shift-f8", PrevDiagnostic, ctx),
        KeyBinding::new("f2", Rename, ctx),
        KeyBinding::new("escape", CancelRename, Some("EditorRename")),
    ]);
    /*
     * Cmd shortcuts don't collide with Vim's Ctrl keys, so on macOS they
     * work in Vim mode too.
     */
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-a", SelectAll, ctx),
        KeyBinding::new("cmd-c", Copy, ctx),
        KeyBinding::new("cmd-x", Cut, ctx),
        KeyBinding::new("cmd-v", Paste, ctx),
        KeyBinding::new("cmd-z", Undo, ctx),
        KeyBinding::new("cmd-shift-z", Redo, ctx),
        KeyBinding::new("cmd-/", ToggleComment, ctx),
        KeyBinding::new("alt-left", WordLeft, plain),
        KeyBinding::new("alt-right", WordRight, plain),
        KeyBinding::new("alt-shift-left", SelectWordLeft, plain),
        KeyBinding::new("alt-shift-right", SelectWordRight, plain),
        KeyBinding::new("alt-backspace", DeleteWordLeft, plain),
        KeyBinding::new("cmd-left", Home, plain),
        KeyBinding::new("cmd-right", End, plain),
        KeyBinding::new("cmd-shift-left", SelectToHome, plain),
        KeyBinding::new("cmd-shift-right", SelectToEnd, plain),
        KeyBinding::new("cmd-up", MoveToDocStart, plain),
        KeyBinding::new("cmd-down", MoveToDocEnd, plain),
        KeyBinding::new("cmd-shift-up", SelectToDocStart, plain),
        KeyBinding::new("cmd-shift-down", SelectToDocEnd, plain),
        KeyBinding::new("cmd-alt-[", Fold, ctx),
        KeyBinding::new("cmd-alt-]", Unfold, ctx),
        KeyBinding::new("cmd-k cmd-0", FoldAll, ctx),
        KeyBinding::new("cmd-k cmd-j", UnfoldAll, ctx),
        KeyBinding::new("cmd-alt-up", AddCursorAbove, ctx),
        KeyBinding::new("cmd-alt-down", AddCursorBelow, ctx),
        KeyBinding::new("cmd-d", SelectNextOccurrence, plain),
        KeyBinding::new("cmd-shift-l", SelectAllOccurrences, plain),
        KeyBinding::new("cmd-k cmd-i", Hover, ctx),
        KeyBinding::new("cmd-.", CodeActions, ctx),
        KeyBinding::new("cmd-shift-i", FormatDocument, ctx),
        KeyBinding::new("cmd-enter", RunStatement, ctx),
        KeyBinding::new("cmd-shift-space", ShowSignatureHelp, ctx),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-a", SelectAll, plain),
        KeyBinding::new("ctrl-c", Copy, plain),
        KeyBinding::new("ctrl-x", Cut, plain),
        KeyBinding::new("ctrl-v", Paste, plain),
        KeyBinding::new("ctrl-z", Undo, plain),
        KeyBinding::new("ctrl-shift-z", Redo, plain),
        KeyBinding::new("ctrl-y", Redo, plain),
        KeyBinding::new("ctrl-/", ToggleComment, plain),
        KeyBinding::new("ctrl-left", WordLeft, plain),
        KeyBinding::new("ctrl-right", WordRight, plain),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, plain),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, plain),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, plain),
        KeyBinding::new("ctrl-home", MoveToDocStart, plain),
        KeyBinding::new("ctrl-end", MoveToDocEnd, plain),
        KeyBinding::new("ctrl-shift-home", SelectToDocStart, plain),
        KeyBinding::new("ctrl-shift-end", SelectToDocEnd, plain),
        KeyBinding::new("ctrl-shift-[", Fold, plain),
        KeyBinding::new("ctrl-shift-]", Unfold, plain),
        KeyBinding::new("ctrl-k ctrl-0", FoldAll, plain),
        KeyBinding::new("ctrl-k ctrl-j", UnfoldAll, plain),
        KeyBinding::new("ctrl-alt-up", AddCursorAbove, ctx),
        KeyBinding::new("ctrl-alt-down", AddCursorBelow, ctx),
        KeyBinding::new("ctrl-d", SelectNextOccurrence, plain),
        KeyBinding::new("ctrl-shift-l", SelectAllOccurrences, plain),
        KeyBinding::new("ctrl-k ctrl-i", Hover, plain),
        KeyBinding::new("ctrl-.", CodeActions, plain),
        KeyBinding::new("ctrl-shift-i", FormatDocument, ctx),
        KeyBinding::new("ctrl-enter", RunStatement, ctx),
        KeyBinding::new("ctrl-shift-space", ShowSignatureHelp, ctx),
    ]);
    // Find bar: from the text and from the bar's own inputs.
    let find = Some("EditorFind");
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-f", Find, ctx),
        KeyBinding::new("cmd-alt-f", ToggleReplace, ctx),
        KeyBinding::new("cmd-g", FindNext, ctx),
        KeyBinding::new("cmd-shift-g", FindPrev, ctx),
        KeyBinding::new("cmd-f", Find, find),
        KeyBinding::new("cmd-alt-f", ToggleReplace, find),
        KeyBinding::new("cmd-g", FindNext, find),
        KeyBinding::new("cmd-shift-g", FindPrev, find),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-f", Find, plain),
        KeyBinding::new("ctrl-h", ToggleReplace, plain),
        KeyBinding::new("ctrl-f", Find, find),
        KeyBinding::new("ctrl-h", ToggleReplace, find),
    ]);
    cx.bind_keys([
        KeyBinding::new("f3", FindNext, ctx),
        KeyBinding::new("shift-f3", FindPrev, ctx),
        KeyBinding::new("f3", FindNext, find),
        KeyBinding::new("shift-f3", FindPrev, find),
        KeyBinding::new("shift-enter", FindPrevFromInput, find),
        KeyBinding::new("escape", CloseFind, find),
    ]);
    cx.bind_keys([
        KeyBinding::new("alt-up", MoveLineUp, plain),
        KeyBinding::new("alt-down", MoveLineDown, plain),
        KeyBinding::new("alt-shift-up", DuplicateLineUp, plain),
        KeyBinding::new("alt-shift-down", DuplicateLineDown, plain),
        KeyBinding::new("secondary-shift-k", DeleteLine, plain),
        KeyBinding::new("secondary-l", SelectLine, plain),
        KeyBinding::new("ctrl-g", GoToLine, plain),
        KeyBinding::new("escape", CloseGoToLine, Some("EditorGoTo")),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-right", ExpandSelection, plain),
        KeyBinding::new("ctrl-shift-left", ShrinkSelection, plain),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("alt-shift-right", ExpandSelection, plain),
        KeyBinding::new("alt-shift-left", ShrinkSelection, plain),
    ]);
    // Bound last so they win over the editing keys while the menu is open.
    let completing = Some(MENU_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", CompletionNext, completing),
        KeyBinding::new("up", CompletionPrev, completing),
        KeyBinding::new("ctrl-n", CompletionNext, completing),
        KeyBinding::new("ctrl-p", CompletionPrev, completing),
        KeyBinding::new("enter", ConfirmCompletion, completing),
        KeyBinding::new("tab", CompletionTab, completing),
        KeyBinding::new("shift-tab", CompletionPrev, completing),
        KeyBinding::new("ctrl-y", ConfirmCompletion, completing),
        KeyBinding::new("ctrl-e", CancelCompletion, completing),
    ]);
}

/// Emitted by [`Editor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorEvent {
    /// The text changed; read it with [`Editor::text`].
    Change,
    /// `:w` (or `:wq`, `:x`, `ZZ`) in Vim mode.
    Save,
    /// `:q` (or `:wq`, `ZZ`, `ZQ`) in Vim mode; `force` for `:q!`.
    Quit {
        /// `:q!`: quit even with unsaved changes.
        force: bool,
    },
    /// The Vim mode changed.
    ModeChange(VimMode),
    /// The editor gained focus.
    Focus,
    /// The editor lost focus.
    Blur,
    /**
     * Completions are wanted at `position` (Ctrl+Space, or typing with
     * [`Editor::auto_complete`]); answer with [`Editor::show_completions`].
     */
    CompletionRequested {
        /// Where the cursor is.
        position: Position,
        /// The char that triggered it (`.`, `:`), if any.
        trigger: Option<char>,
    },
    /**
     * Hover information is wanted (mouse rest, `K`, Cmd/Ctrl+K Cmd/Ctrl+I);
     * answer with [`Editor::show_hover`].
     */
    HoverRequested {
        /// The position hovered.
        position: Position,
    },
    /// Go to definition (F12, Cmd/Ctrl+click, `gd`).
    DefinitionRequested {
        /// The position of the symbol.
        position: Position,
    },
    /**
     * The signature of the call at the cursor is wanted (typing `(` or
     * `,`, Cmd/Ctrl+Shift+Space, `<C-s>` in Vim's insert mode); answer
     * with [`Editor::show_signature_help`], or
     * [`Editor::hide_signature_help`] outside a call.
     */
    SignatureHelpRequested {
        /// Where the cursor is.
        position: Position,
        /// The char that triggered it (`(`, `,`), if any.
        trigger: Option<char>,
    },
    /**
     * Rename the symbol at `position` (F2 or `grn`, then Enter in the
     * rename box); apply the result with [`Editor::apply_edits`].
     */
    RenameRequested {
        /// Start of the renamed word.
        position: Position,
        /// The name typed.
        new_name: SharedString,
    },
    /**
     * Code actions are wanted for `start..end`, the selection or the
     * cursor (Cmd/Ctrl+. or `gra`); answer with
     * [`Editor::show_code_actions`].
     */
    CodeActionsRequested {
        /// Start of the selection.
        start: Position,
        /// End of the selection (equal to `start` without one).
        end: Position,
    },
    /**
     * Formatting is wanted (Cmd/Ctrl+Shift+I, `:Format`, `<leader>cf`,
     * [`Editor::request_format`]); answer with [`Editor::apply_edits`].
     */
    FormatRequested {
        /**
         * The selection (or the `:Format` range's lines) to format;
         * `None` for the whole document.
         */
        range: Option<Range<Position>>,
        /// Spaces per indent level.
        tab_size: usize,
        /// Indent with spaces rather than tabs.
        insert_spaces: bool,
    },
    /**
     * Running is wanted (Cmd/Ctrl+Enter, [`Editor::request_run`]): the
     * selection, or else the SQL statement at the cursor.
     */
    RunRequested {
        /// The text to run.
        text: SharedString,
        /// Where it is in the document.
        range: Range<Position>,
        /**
         * Whether it is the user's selection rather than the statement
         * found at the cursor.
         */
        selection: bool,
    },
    /// A Vim mapping made with [`Editor::vim_map_action`] was typed.
    MappedAction {
        /// The mapping's action.
        action: SharedString,
    },
    /// A code action was picked from the menu.
    CodeActionChosen {
        /// The chosen [`CodeAction::id`].
        id: SharedString,
    },
}

/// A code editor: syntax highlighting (tree-sitter), line numbers,
/// soft wrap, code folding, multiple cursors, auto-indent, auto-closing
/// brackets and quotes, comment toggling, language-server hooks
/// (diagnostics, completion, hover, definition), and an optional Vim mode
/// with vim-surround. Stateful: create with `cx.new` and subscribe to
/// [`EditorEvent`].
///
/// It fills its parent; give the parent a height.
///
/// ```ignore
/// let editor = cx.new(|cx| {
///     Editor::new(window, cx)
///         .language(Language::Rust)
///         .default_text("fn main() {}\n")
///         .vim_mode(true)
/// });
/// cx.subscribe(&editor, |this, editor, event: &EditorEvent, cx| {
///     if *event == EditorEvent::Save { /* write editor.read(cx).text() */ }
/// })
/// .detach();
/// ```
#[allow(clippy::struct_excessive_bools)] // Independent display options.
pub struct Editor {
    focus_handle: FocusHandle,
    doc: Doc,
    vim: Option<Vim>,
    size: Size,
    font_family: Option<SharedString>,
    font_size: Option<Pixels>,
    line_spacing: f32,
    line_numbers: bool,
    relative_line_numbers: bool,
    /// `None`: shown in Vim mode only.
    status_bar: Option<bool>,
    language_label: Option<SharedString>,
    borderless: bool,
    focus_ring: bool,
    inert: bool,
    marked_range: Option<Range<usize>>,
    is_selecting: bool,
    scroll_drag: bool,
    soft_wrap: bool,
    /// Wrap width in columns from the last paint (`None` without wrap).
    wrap_cols: Option<usize>,
    display: DisplayMap,
    gutter_hovered: bool,
    diagnostics: Vec<StoredDiagnostic>,
    completion: Option<CompletionMenu>,
    hover: Option<HoverPopup>,
    auto_complete: bool,
    snippets: Vec<Snippet>,
    completion_triggers: Vec<char>,
    signature: Option<SignaturePopup>,
    signature_triggers: Vec<char>,
    code_actions: Option<CodeActionMenu>,
    rename: Option<RenameBox>,
    /// `grn` was typed: open the rename box (it needs the window).
    rename_pending: bool,
    hover_task: Option<Task<()>>,
    /// Clicked into: it stays until Escape, a click in the text, or an edit.
    hover_pinned: bool,
    hover_copied: bool,
    copied_task: Option<Task<()>>,
    hover_hide_task: Option<Task<()>>,
    hover_popup_hovered: bool,
    /// The hover popup's read-only texts and what they show.
    hover_inputs: (Vec<String>, Vec<gpui::Entity<super::input::TextInput>>),
    mouse_word: Option<Range<usize>>,
    find: Option<find::FindBar>,
    goto: Option<(gpui::Entity<super::input::TextInput>, Subscription)>,
    /// Expand-selection history: (before, after) per step.
    expand_stack: Vec<(doc::Selection, doc::Selection)>,
    vim_clipboard: bool,
    /// Held here while Vim mode is off (the engine holds them while it's on).
    vim_maps: vim::Mappings,
    map_timeout_task: Option<Task<()>>,
    /**
     * The text version and popup positions this render used, checked
     * after paint (see `popup_origin`).
     */
    popup_origins: std::cell::RefCell<(usize, Vec<PopupOrigin>)>,
    flash: Vec<(doc::AnchorId, doc::AnchorId)>,
    flash_task: Option<Task<()>>,

    // Written by the element during paint, read for hit-testing and IME.
    last_layout: Option<EditorLayout>,
    scroll: Point<Pixels>,
    swipe: SwipeAxis,
    max_scroll_y: Pixels,
    autoscroll: Option<Autoscroll>,

    cursor_visible: bool,
    blink_epoch: usize,
    blink_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// A popup's text offset and where the render put it.
type PopupOrigin = (usize, Point<Pixels>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Autoscroll {
    /// Just enough to keep the cursor in view.
    Fit,
    Align(Align),
}

impl Editor {
    /// Creates an empty plain-text editor.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let subscriptions = vec![
            cx.on_focus(&focus_handle, window, |this, _, cx| {
                this.restart_blink(cx);
                cx.emit(EditorEvent::Focus);
            }),
            cx.on_blur(&focus_handle, window, |this, _, cx| {
                this.blink_task = None;
                this.is_selecting = false;
                this.hide_completions();
                this.hide_hover();
                this.hide_signature_help();
                this.hide_code_actions();
                cx.emit(EditorEvent::Blur);
                cx.notify();
            }),
        ];
        let mut doc = Doc::new("", Language::PlainText);
        doc.syntax.set_background(true);
        Self {
            focus_handle,
            doc,
            vim: None,
            size: Size::default(),
            font_family: None,
            font_size: None,
            line_spacing: LINE_HEIGHT,
            line_numbers: true,
            relative_line_numbers: false,
            status_bar: None,
            language_label: None,
            borderless: false,
            focus_ring: true,
            inert: false,
            marked_range: None,
            is_selecting: false,
            scroll_drag: false,
            soft_wrap: false,
            wrap_cols: None,
            display: DisplayMap::default(),
            gutter_hovered: false,
            diagnostics: Vec::new(),
            completion: None,
            hover: None,
            auto_complete: false,
            snippets: Vec::new(),
            completion_triggers: vec!['.', ':'],
            signature: None,
            signature_triggers: vec!['(', ','],
            code_actions: None,
            rename: None,
            rename_pending: false,
            hover_task: None,
            hover_hide_task: None,
            hover_pinned: false,
            hover_copied: false,
            copied_task: None,
            hover_popup_hovered: false,
            hover_inputs: (Vec::new(), Vec::new()),
            mouse_word: None,
            find: None,
            goto: None,
            expand_stack: Vec::new(),
            vim_clipboard: true,
            vim_maps: vim::Mappings::default(),
            map_timeout_task: None,
            popup_origins: std::cell::RefCell::default(),
            flash: Vec::new(),
            flash_task: None,
            last_layout: None,
            scroll: Point::default(),
            swipe: SwipeAxis::default(),
            max_scroll_y: Pixels::ZERO,
            autoscroll: None,
            cursor_visible: true,
            blink_epoch: 0,
            blink_task: None,
            _subscriptions: subscriptions,
        }
    }

    /// Sets the language used for highlighting and editing rules.
    #[must_use]
    pub fn language(mut self, language: Language) -> Self {
        self.doc.set_language(language);
        self
    }

    /// Sets the initial text.
    #[must_use]
    pub fn default_text(mut self, text: impl Into<SharedString>) -> Self {
        self.doc.set_text(&normalize(&text.into()));
        self.doc.set_cursor(0);
        self
    }

    /// Turns Vim mode on (starting in normal mode).
    #[must_use]
    pub fn vim_mode(mut self, enabled: bool) -> Self {
        self.vim = enabled.then(|| self.new_vim());
        self
    }

    /**
     * In Vim mode, whether yanks, deletes and changes also go to the
     * system clipboard and `p` pastes from it, like Neovim's
     * `clipboard=unnamedplus` (on by default). Off, only `"+` does.
     */
    #[must_use]
    pub fn vim_clipboard(mut self, enabled: bool) -> Self {
        self.vim_clipboard = enabled;
        if let Some(vim) = &mut self.vim {
            vim.set_clipboard(enabled);
        }
        self
    }

    fn new_vim(&self) -> Vim {
        let mut vim = Vim::default();
        vim.set_clipboard(self.vim_clipboard);
        *vim.mappings_mut() = self.vim_maps.clone();
        vim
    }

    fn vim_maps_mut(&mut self) -> &mut vim::Mappings {
        match &mut self.vim {
            Some(vim) => vim.mappings_mut(),
            None => &mut self.vim_maps,
        }
    }

    /**
     * Sets Vim's leader key, in Vim notation (`"<Space>"`, `","`,
     * `"\\"`); Space by default. Mappings made with `<leader>` follow it.
     */
    #[must_use]
    pub fn vim_leader(mut self, key: &str) -> Self {
        self.set_vim_leader(key);
        self
    }

    /// Changes Vim's leader key (see [`Self::vim_leader`]).
    pub fn set_vim_leader(&mut self, key: &str) {
        if let Some(&key) = vim::Key::parse(key).first() {
            self.vim_maps_mut().set_leader(key);
        }
    }

    /**
     * Maps `lhs` to `rhs` in `mode`, both in Vim notation with
     * `<leader>`, like `:nnoremap` (`rhs` isn't remapped):
     * `editor.vim_map(VimMapMode::Normal, "<leader>w", ":w<CR>")`.
     */
    pub fn vim_map(&mut self, mode: VimMapMode, lhs: &str, rhs: &str) {
        let rhs = vim::MapRhs::Keys {
            notation: rhs.to_owned(),
            remap: false,
        };
        self.vim_maps_mut().map(mode, lhs, rhs);
    }

    /**
     * Maps `lhs` in `mode` to an app action: typing it emits
     * [`EditorEvent::MappedAction`] with `action`.
     */
    pub fn vim_map_action(&mut self, mode: VimMapMode, lhs: &str, action: impl Into<String>) {
        let rhs = vim::MapRhs::Action(action.into());
        self.vim_maps_mut().map(mode, lhs, rhs);
    }

    /// Removes the mapping of `lhs` in `mode`; whether there was one.
    pub fn vim_unmap(&mut self, mode: VimMapMode, lhs: &str) -> bool {
        self.vim_maps_mut().unmap(mode, lhs)
    }

    /// Shows line numbers (on by default).
    #[must_use]
    pub fn line_numbers(mut self, show: bool) -> Self {
        self.line_numbers = show;
        self
    }

    /// Numbers lines relative to the cursor's, like Vim's `relativenumber`.
    #[must_use]
    pub fn relative_line_numbers(mut self, relative: bool) -> Self {
        self.relative_line_numbers = relative;
        self
    }

    /// Closes brackets and quotes while typing (on by default).
    #[must_use]
    pub fn auto_pairs(mut self, enabled: bool) -> Self {
        self.doc.auto_pairs = enabled;
        self
    }

    /// Columns per indentation level and tab stop (4 by default).
    #[must_use]
    pub fn tab_size(mut self, size: usize) -> Self {
        self.doc.tab_size = size.clamp(1, 16);
        self
    }

    /**
     * Indents with tabs instead of spaces (default: the language's
     * convention, tabs for Go).
     */
    #[must_use]
    pub fn hard_tabs(mut self, tabs: bool) -> Self {
        self.doc.hard_tabs = tabs;
        self
    }

    /**
     * Wraps long lines at the editor's width instead of scrolling
     * sideways (off by default; `:set wrap` in Vim mode).
     */
    #[must_use]
    pub fn soft_wrap(mut self, wrap: bool) -> Self {
        self.soft_wrap = wrap;
        self
    }

    /**
     * Emits [`EditorEvent::CompletionRequested`] while typing words and
     * after trigger chars (`.` and `:` by default), not only on
     * Ctrl+Space.
     */
    #[must_use]
    pub fn auto_complete(mut self, enabled: bool) -> Self {
        self.auto_complete = enabled;
        self
    }

    /**
     * Chars that ask for completions right after them (with
     * [`Self::auto_complete`]).
     */
    #[must_use]
    pub fn completion_triggers(mut self, chars: impl IntoIterator<Item = char>) -> Self {
        self.completion_triggers = chars.into_iter().collect();
        self
    }

    /**
     * Shows the status bar (mode, command line, position). By default
     * it's shown in Vim mode only.
     */
    #[must_use]
    pub fn status_bar(mut self, show: bool) -> Self {
        self.status_bar = Some(show);
        self
    }

    /**
     * Names the text in the status bar instead of its language: the SQL
     * grammar is one, but the text is MySQL's or SQLite's.
     */
    #[must_use]
    pub fn language_label(mut self, label: impl Into<SharedString>) -> Self {
        self.language_label = Some(label.into());
        self
    }

    /**
     * Outlines the editor in the ring color while it has focus (on by
     * default). Off, focus shows only through the caret, for an editor that
     * fills a pane where an outline would box it in.
     */
    #[must_use]
    pub fn focus_ring(mut self, show: bool) -> Self {
        self.focus_ring = show;
        self
    }

    /// For a sample only looked at: Tab, the mouse and scrolling pass it by, and no caret blinks.
    #[must_use]
    pub fn inert(mut self) -> Self {
        self.focus_handle = self.focus_handle.tab_stop(false);
        self.inert = true;
        self
    }

    /**
     * Drops the outer border and rounded corners, for an editor that fills
     * a container with its own edges (a resizable panel). As with
     * [`super::Table::borderless`], the border only shows, in the ring
     * color, while the editor has focus.
     */
    #[must_use]
    pub fn borderless(mut self, borderless: bool) -> Self {
        self.borderless = borderless;
        self
    }

    /// The text.
    pub fn text(&self) -> &str {
        self.doc.text()
    }

    /// Replaces the text (clearing undo history and folds).
    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.doc.set_text(&normalize(&text.into()));
        self.marked_range = None;
        self.hide_completions();
        self.hide_hover();
        self.hide_signature_help();
        self.hide_code_actions();
        self.after_edit(0, cx);
    }

    /// The editor's language.
    pub fn current_language(&self) -> Language {
        self.doc.language()
    }

    /// Changes the language.
    pub fn set_language(&mut self, language: Language, cx: &mut Context<Self>) {
        self.doc.set_language(language);
        cx.notify();
    }

    /// Turns Vim mode on or off.
    pub fn set_vim_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled == self.vim.is_some() {
            return;
        }
        if let Some(vim) = self.vim.take() {
            self.vim_maps = vim.mappings().clone();
        }
        self.vim = enabled.then(|| self.new_vim());
        if enabled {
            let head = self.doc.head();
            self.doc.set_cursor(head);
            self.doc.others.clear();
        }
        cx.emit(EditorEvent::ModeChange(VimMode::Normal));
        self.restart_blink(cx);
    }

    /// Whether Vim mode is on.
    pub fn is_vim_mode(&self) -> bool {
        self.vim.is_some()
    }

    /// The Vim mode, when Vim mode is on.
    pub fn mode(&self) -> Option<VimMode> {
        self.vim.as_ref().map(Vim::mode)
    }

    /// Turns soft wrap on or off.
    pub fn set_soft_wrap(&mut self, wrap: bool, cx: &mut Context<Self>) {
        self.soft_wrap = wrap;
        self.autoscroll = Some(Autoscroll::Fit);
        cx.notify();
    }

    /// Whether long lines wrap.
    pub fn is_soft_wrap(&self) -> bool {
        self.soft_wrap
    }

    /**
     * Draws the text in `family` (the theme's monospace one for `None`) at
     * `size` (the editor's [`Size`]'s for `None`), lines `line_spacing`
     * times the font size apart (clamped to 1.0–2.5).
     */
    pub fn set_font(
        &mut self,
        family: Option<SharedString>,
        size: Option<Pixels>,
        line_spacing: f32,
        cx: &mut Context<Self>,
    ) {
        self.font_family = family;
        self.font_size = size;
        self.line_spacing = line_spacing.clamp(1.0, 2.5);
        cx.notify();
    }

    /// Sets how many columns a tab takes (clamped to 1–16).
    pub fn set_tab_size(&mut self, size: usize, cx: &mut Context<Self>) {
        self.doc.tab_size = size.clamp(1, 16);
        cx.notify();
    }

    /// Shows or hides line numbers.
    pub fn set_line_numbers(&mut self, show: bool, cx: &mut Context<Self>) {
        self.line_numbers = show;
        cx.notify();
    }

    /// Switches between absolute and relative line numbers.
    pub fn set_relative_line_numbers(&mut self, relative: bool, cx: &mut Context<Self>) {
        self.relative_line_numbers = relative;
        cx.notify();
    }

    /**
     * The primary selection as a byte range (empty for a caret). In
     * Vim's visual mode, the char under the cursor is not included.
     */
    pub fn selection(&self) -> Range<usize> {
        self.doc.sel.range()
    }

    /// Every cursor's selection (the primary first).
    pub fn selections(&self) -> Vec<Range<usize>> {
        std::iter::once(self.doc.sel)
            .chain(self.doc.others.iter().copied())
            .map(doc::Selection::range)
            .collect()
    }

    /// Row and column (in chars) of the cursor, both 0-based.
    pub fn cursor_position(&self) -> (usize, usize) {
        let head = self.doc.head();
        let row = self.doc.buffer.row(head);
        let col = self
            .doc
            .buffer
            .slice(self.doc.buffer.line_start(row)..head)
            .chars()
            .count();
        (row, col)
    }

    /// Moves the cursor to the start of the 0-based `row`.
    pub fn go_to_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let offset = self
            .doc
            .buffer
            .first_non_blank(row.min(self.doc.buffer.last_row()));
        self.go_to_offset(offset, cx);
    }

    /// Moves the cursor to an LSP position (a definition the app found).
    pub fn go_to(&mut self, position: Position, cx: &mut Context<Self>) {
        let offset = self.position_to_offset(position);
        self.go_to_offset(offset, cx);
    }

    pub(super) fn go_to_offset(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.doc.others.clear();
        self.doc.set_cursor(offset);
        self.doc.reveal(offset);
        self.autoscroll = Some(Autoscroll::Align(Align::Center));
        self.restart_blink(cx);
    }

    /// Folds (closes) the lines `start..=end` (0-based rows).
    pub fn fold_rows(&mut self, start: usize, end: usize, cx: &mut Context<Self>) {
        self.doc.add_fold(start, end, true);
        self.cursor_out_of_folds();
        cx.notify();
    }

    /// Opens every fold.
    pub fn unfold_all_rows(&mut self, cx: &mut Context<Self>) {
        self.doc.set_all_folds(false);
        cx.notify();
    }

    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_visible = true;
        // Never focused, it would never blur to stop.
        if self.inert {
            cx.notify();
            return;
        }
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

    fn after_edit(&mut self, version_before: usize, cx: &mut Context<Self>) {
        if self.autoscroll.is_none() {
            self.autoscroll = Some(Autoscroll::Fit);
        }
        // Never leave the cursor inside a closed fold.
        let head = self.doc.head();
        self.doc.reveal(head);
        self.refilter_completions();
        if self.doc.version != version_before {
            self.hide_hover();
            cx.emit(EditorEvent::Change);
        }
        self.restart_blink(cx);
    }

    fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Doc)) {
        let version = self.doc.version;
        self.marked_range = None;
        f(&mut self.doc);
        self.after_edit(version, cx);
    }

    /// In Vim's normal mode a cursor sits on a char, not past the line end.
    fn vim_caret(&self, offset: usize) -> usize {
        if self.vim.is_none() || self.vim_inserting() {
            return offset;
        }
        let b = &self.doc.buffer;
        let row = b.row(offset);
        let end = b.line_end(row);
        if offset >= end && end > b.line_start(row) {
            b.prev_grapheme(end)
        } else {
            offset
        }
    }

    fn feed(&mut self, input: Input, cx: &mut Context<Self>) {
        self.run_vim(cx, |vim, doc, host| vim.feed(input, doc, host));
    }

    fn run_vim(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Vim, &mut Doc, &mut dyn Host),
    ) {
        let Some(mut vim) = self.vim.take() else {
            return;
        };
        let version = self.doc.version;
        let mode = vim.mode();
        let diagnostics = self.diagnostic_starts();
        let mut host = ViewHost {
            cx,
            viewport: self.viewport(),
            last_row: self.doc.buffer.last_row(),
            scrolls: Vec::new(),
            events: Vec::new(),
            display: &self.display,
            wrap: self.wrap_cols,
            rebuilt: None,
            diagnostics,
        };
        f(&mut vim, &mut self.doc, &mut host);
        let ViewHost {
            scrolls, events, ..
        } = host;
        let new_mode = vim.mode();
        let yanked = vim.take_yanked();
        // Keys waiting on a mapping run as they are after `timeoutlen`.
        self.map_timeout_task = vim.map_waiting().then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(MAP_TIMEOUT).await;
                this.update(cx, |this, cx| {
                    this.run_vim(cx, Vim::map_timeout);
                })
                .ok();
            })
        });
        self.vim = Some(vim);
        if !yanked.is_empty() {
            self.flash_ranges(yanked, cx);
        }

        let line_height = self.line_height();
        for scroll in scrolls {
            match scroll {
                Scroll::Rows(rows) => {
                    self.scroll.y = (self.scroll.y + line_height * rows as f32).max(Pixels::ZERO);
                }
                Scroll::Cursor(align) => self.autoscroll = Some(Autoscroll::Align(align)),
            }
        }
        for event in events {
            match event {
                VimEvent::Write => cx.emit(EditorEvent::Save),
                VimEvent::Quit { force } => cx.emit(EditorEvent::Quit { force }),
                VimEvent::LineNumbers(show) => self.line_numbers = show,
                VimEvent::RelativeLineNumbers(relative) => {
                    self.relative_line_numbers = relative;
                    if relative {
                        self.line_numbers = true;
                    }
                }
                VimEvent::SoftWrap(wrap) => self.soft_wrap = wrap,
                VimEvent::Definition => {
                    let position = self.cursor_lsp_position();
                    cx.emit(EditorEvent::DefinitionRequested { position });
                }
                VimEvent::Hover => {
                    let head = self.doc.head();
                    self.hover_at(head, cx);
                }
                VimEvent::Rename => self.rename_pending = true,
                VimEvent::CodeActions => self.request_code_actions(cx),
                VimEvent::Format(rows) => {
                    let range = rows.map(|(first, last)| {
                        let b = &self.doc.buffer;
                        let end = if last >= b.last_row() {
                            b.len()
                        } else {
                            b.line_start(last + 1)
                        };
                        self.offset_to_position(b.line_start(first))..self.offset_to_position(end)
                    });
                    self.emit_format(range, cx);
                }
                VimEvent::MappedAction(action) => cx.emit(EditorEvent::MappedAction {
                    action: action.into(),
                }),
            }
        }
        if new_mode != mode {
            cx.emit(EditorEvent::ModeChange(new_mode));
            if new_mode != VimMode::Insert {
                self.hide_completions();
                self.hide_signature_help();
            }
        }
        self.after_edit(version, cx);
    }

    fn spawn_parse_job(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.doc.syntax.take_job(self.doc.buffer.text()) else {
            return;
        };
        let parse = cx.background_executor().spawn(async move { job.run() });
        cx.spawn(async move |this, cx| {
            let parsed = parse.await;
            this.update(cx, |this, cx| {
                this.doc.syntax.finish_job(parsed);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn flash_ranges(&mut self, ranges: Vec<Range<usize>>, cx: &mut Context<Self>) {
        self.clear_flash();
        for range in ranges {
            let start = self.doc.anchor(range.start);
            let end = self.doc.anchor(range.end);
            self.flash.push((start, end));
        }
        self.flash_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(YANK_FLASH).await;
            this.update(cx, |this, cx| {
                this.clear_flash();
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn clear_flash(&mut self) {
        for (start, end) in std::mem::take(&mut self.flash) {
            self.doc.drop_anchor(start);
            self.doc.drop_anchor(end);
        }
    }

    fn flash_ranges_now(&self) -> Vec<Range<usize>> {
        self.flash
            .iter()
            .filter_map(|&(start, end)| {
                Some(self.doc.anchor_offset(start)?..self.doc.anchor_offset(end)?)
            })
            .collect()
    }

    fn feed_keys(&mut self, keys: &str, cx: &mut Context<Self>) {
        for key in Key::parse(keys) {
            self.feed(Input::Key(key), cx);
        }
    }

    fn vim_inserting(&self) -> bool {
        self.vim.as_ref().is_some_and(Vim::is_inserting)
    }

    /**
     * How tall the text is with every line shown: an editor that tall
     * (one value's, in a card) never scrolls up and down.
     */
    #[must_use]
    pub fn text_height(&self) -> Pixels {
        self.line_height() * self.doc.buffer.line_count() as f32
    }

    fn shows_status_bar(&self) -> bool {
        self.status_bar.unwrap_or(self.vim.is_some())
    }

    /// What the status bar takes of the editor's height; nothing while it is hidden.
    #[must_use]
    pub fn status_bar_height(&self) -> Pixels {
        if self.shows_status_bar() {
            self.line_height() + px(4.)
        } else {
            Pixels::ZERO
        }
    }

    /// How far apart the lines are.
    #[must_use]
    pub fn line_height(&self) -> Pixels {
        self.text_size() * self.line_spacing
    }

    fn text_size(&self) -> Pixels {
        self.font_size.unwrap_or_else(|| self.size.text_size())
    }

    /// First visible row and the number of rows that fit.
    fn viewport(&self) -> (usize, usize) {
        let line_height = self.line_height();
        let rows = self.last_layout.as_ref().map_or(20, |layout| {
            (layout.text_bounds.size.height / line_height).floor() as usize
        });
        let first_line = (self.scroll.y / line_height).floor() as usize;
        let first_row = self
            .display
            .lines
            .get(first_line)
            .map_or(first_line, |line| line.row);
        (first_row, rows.max(1))
    }

    /**
     * In Vim mode, every key goes to Vim except typed text in insert
     * mode, which arrives through the input handler (so IME works).
     */
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vim) = &self.vim else {
            return;
        };
        // Keys typed in a popup's text (hover) aren't Vim's.
        if !self.focus_handle.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.platform || modifiers.function {
            return;
        }
        let Some(key) = Key::from_gpui(
            &keystroke.key,
            keystroke.key_char.as_deref(),
            modifiers.control,
            modifiers.alt,
            modifiers.shift,
        ) else {
            return;
        };
        if vim.is_inserting() && matches!(key, Key::Char(_)) {
            return;
        }
        cx.stop_propagation();
        // Vim's keyword completion (the open menu's keys are bindings).
        if vim.is_inserting() && matches!(key, Key::Ctrl('n' | 'p')) {
            self.complete_from_buffer(cx);
            return;
        }
        // Neovim's signature help key.
        if vim.is_inserting() && key == Key::Ctrl('s') {
            self.request_signature_help(None, cx);
            return;
        }
        // Keys the code action menu doesn't take close it.
        self.hide_code_actions();
        self.hide_hover();
        self.feed(Input::Key(key), cx);
        if std::mem::take(&mut self.rename_pending) {
            self.start_rename(window, cx);
        }
    }

    fn offset_for_position(&self, position: Point<Pixels>) -> usize {
        self.last_layout.as_ref().map_or(0, |layout| {
            layout.offset_for_position(&self.doc, &self.display, position, self.scroll)
        })
    }

    fn gutter_row_at(&self, position: Point<Pixels>) -> Option<usize> {
        self.last_layout
            .as_ref()?
            .gutter_row_at(&self.display, position, self.scroll)
    }

    fn toggle_fold_in_gutter(&mut self, row: usize, cx: &mut Context<Self>) -> bool {
        if !self.doc.toggle_fold_starting(row) {
            return false;
        }
        self.cursor_out_of_folds();
        cx.notify();
        true
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.hide_hover();
        self.hide_completions();
        self.hide_code_actions();
        self.hide_signature_help();
        if self.drag_scrollbar(event.position, true, cx) {
            return;
        }
        if let Some(row) = self.gutter_row_at(event.position)
            && self.toggle_fold_in_gutter(row, cx)
        {
            return;
        }
        let offset = self.offset_for_position(event.position);
        self.marked_range = None;
        if event.modifiers.secondary() && event.click_count == 1 {
            self.doc.others.clear();
            self.doc.set_cursor(offset);
            let position = self.offset_to_position(offset);
            cx.emit(EditorEvent::DefinitionRequested { position });
            self.restart_blink(cx);
            return;
        }
        if event.modifiers.alt && event.click_count == 1 {
            self.doc.others.push(self.doc.sel);
            let offset = self.vim_caret(offset);
            self.doc.set_cursor(offset);
            self.doc.merge_cursors();
            self.restart_blink(cx);
            return;
        }
        self.doc.others.clear();
        let range = match event.click_count {
            2 => Some(self.doc.word_at(offset)),
            n if n >= 3 => {
                let row = self.doc.buffer.row(offset);
                Some(self.doc.buffer.line_start(row)..self.doc.buffer.next_line_start(row))
            }
            _ => None,
        };
        if let Some(vim) = &mut self.vim {
            match range {
                Some(range) if !range.is_empty() => {
                    let head = self.doc.buffer.prev_char(range.end);
                    vim.select(&mut self.doc, range.start, head);
                }
                _ => {
                    vim.click(&mut self.doc, offset);
                    self.is_selecting = true;
                }
            }
            self.doc.goal_col = None;
            self.restart_blink(cx);
            return;
        }
        if let Some(range) = range {
            self.doc.set_cursor(range.start);
            self.doc.select_to(range.end);
        } else {
            self.is_selecting = true;
            if event.modifiers.shift {
                self.doc.select_to(offset);
            } else {
                self.doc.set_cursor(offset);
            }
        }
        self.doc.goal_col = None;
        self.doc.break_undo_group();
        self.restart_blink(cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = false;
        if self.scroll_drag {
            self.scroll_drag = false;
            cx.notify();
        }
    }

    /// Returns whether the scrollbar took the event.
    fn drag_scrollbar(
        &mut self,
        position: Point<Pixels>,
        start: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(layout) = &self.last_layout else {
            return false;
        };
        let on_track = layout
            .scrollbar
            .is_some_and(|track| track.contains(&position));
        if !(self.scroll_drag || (start && on_track)) {
            return false;
        }
        if let Some(y) = layout.scroll_for_track_y(position.y) {
            self.scroll.y = y;
            self.autoscroll = None;
            self.scroll_drag = true;
            cx.notify();
        }
        true
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.scroll_drag {
            self.drag_scrollbar(event.position, false, cx);
            return;
        }
        let over_gutter = self.gutter_row_at(event.position).is_some();
        if over_gutter != self.gutter_hovered {
            self.gutter_hovered = over_gutter;
            cx.notify();
        }
        if !self.is_selecting {
            self.schedule_hover(event.position, over_gutter, cx);
            return;
        }
        let offset = self.offset_for_position(event.position);
        if let Some(vim) = &mut self.vim {
            let anchor = self.doc.sel.anchor;
            if offset != anchor || vim.mode() != VimMode::Normal {
                vim.select(&mut self.doc, anchor, offset);
            }
        } else {
            self.doc.select_to(offset);
        }
        self.autoscroll = Some(Autoscroll::Fit);
        cx.notify();
    }

    fn mouse_left(&mut self, cx: &mut Context<Self>) {
        self.hover_task = None;
        self.mouse_word = None;
        if self.gutter_hovered {
            self.gutter_hovered = false;
            cx.notify();
        }
        if self.hover.is_some() {
            self.schedule_hover_hide(cx);
        }
    }

    fn schedule_hover(
        &mut self,
        position: Point<Pixels>,
        over_gutter: bool,
        cx: &mut Context<Self>,
    ) {
        let offset = self.offset_for_position(position);
        let on_word = !over_gutter
            && self
                .doc
                .buffer
                .char_at(offset)
                .is_some_and(|c| !c.is_whitespace());
        self.mouse_word = on_word.then(|| self.doc.word_at(offset));
        /*
         * Moving off the hovered word closes the popup, after a moment so
         * the mouse can travel onto it.
         */
        if let Some(hover) = &self.hover
            && let Some(at) = self.doc.anchor_offset(hover.at())
            && !self.doc.word_at(at).contains(&offset)
        {
            self.schedule_hover_hide(cx);
        }
        if !on_word {
            self.hover_task = None;
            return;
        }
        self.hover_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_DELAY).await;
            this.update(cx, |this, cx| {
                if this.hover.is_none() && this.completion.is_none() {
                    this.hover_at(offset, cx);
                }
            })
            .ok();
        }));
    }

    /**
     * Closes the hover popup shortly, unless by then the mouse is on it
     * (or on the hovered word) or one of its texts has focus.
     */
    pub(super) fn schedule_hover_hide(&mut self, cx: &mut Context<Self>) {
        self.hover_hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_HIDE_DELAY).await;
            this.update(cx, |this, cx| {
                let on_word = this.hover.as_ref().is_some_and(|hover| {
                    this.doc.anchor_offset(hover.at()).is_some_and(|at| {
                        this.mouse_word
                            .as_ref()
                            .is_some_and(|word| word.contains(&at))
                    })
                });
                if !this.hover_popup_hovered && !on_word && !this.hover_pinned {
                    this.hide_hover();
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inert {
            return;
        }
        let delta = event.delta.pixel_delta(self.line_height());
        // Clamped to the text when painting.
        let axis = self.swipe.follow(delta, event.touch_phase);
        match axis {
            Axis::Vertical => self.scroll.y = (self.scroll.y - delta.y).max(Pixels::ZERO),
            Axis::Horizontal => self.scroll.x = (self.scroll.x - delta.x).max(Pixels::ZERO),
        }
        self.autoscroll = None;
        self.hide_hover();
        // Lines don't wrap without soft wrap, so sideways always has room.
        let room_x = if self.wrap_cols.is_some() {
            Pixels::ZERO
        } else {
            Pixels::MAX
        };
        contain_axis(axis, gpui::point(room_x, self.max_scroll_y), cx);
        cx.notify();
    }

    fn status_language(&self) -> SharedString {
        self.language_label
            .clone()
            .unwrap_or_else(|| self.doc.language().name().into())
    }

    fn render_status_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = cx.theme().colors;
        let syntax = cx.theme().syntax;
        let (row, col) = self.cursor_position();
        let language = self.status_language();
        let size = self.size;
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(size.gap() * 2.)
            .h(self.status_bar_height())
            .px(size.padding_x())
            .border_t_1()
            .border_color(c.border)
            .bg(c.muted)
            .text_color(c.muted_foreground)
            .text_size(size.text_size() * 0.9);
        let (errors, warnings, _) = self.diagnostic_counts();
        let counts = (errors + warnings > 0).then(|| {
            div()
                .flex()
                .gap(size.gap())
                .child(div().text_color(syntax.error).child(format!("E {errors}")))
                .child(
                    div()
                        .text_color(syntax.warning)
                        .child(format!("W {warnings}")),
                )
        });
        let cursors =
            (!self.doc.others.is_empty()).then(|| format!("{} cursors", self.doc.others.len() + 1));
        let Some(vim) = &self.vim else {
            return bar
                .child(div().flex_1())
                .children(cursors)
                .children(counts)
                .child(format!("Ln {}, Col {}", row + 1, col + 1))
                .child(language);
        };
        let mode = vim.mode();
        let (badge_bg, badge_text) = match mode {
            VimMode::Normal => (c.secondary, c.secondary_foreground),
            _ => (c.primary, c.primary_foreground),
        };
        let left: gpui::AnyElement = if let Some((prompt, text)) = vim.cmdline() {
            div()
                .flex()
                .text_color(c.foreground)
                .child(format!("{prompt}{text}"))
                .child(div().w(px(1.)).h(self.line_height() * 0.8).bg(c.foreground))
                .into_any_element()
        } else if let Some((message, error)) = vim.message() {
            div()
                .text_color(if error { c.destructive } else { c.foreground })
                .child(message.to_owned())
                .into_any_element()
        } else {
            div().into_any_element()
        };
        bar.child(
            div()
                .flex_none()
                .px(px(6.))
                .bg(badge_bg)
                .text_color(badge_text)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(vim.mode_label()),
        )
        .child(div().flex_1().min_w_0().overflow_hidden().child(left))
        .children(
            vim.recording_macro()
                .map(|register| format!("recording @{register}")),
        )
        .child(vim.pending_keys())
        .children(counts)
        .child(format!("{}:{}", row + 1, col + 1))
        .child(language)
    }

    fn after_typing(&mut self, typed: &str, cx: &mut Context<Self>) {
        self.signature_after_typing(typed, cx);
        if !self.auto_complete {
            return;
        }
        let Some(last) = typed.chars().next_back() else {
            return;
        };
        if self.completion_triggers.contains(&last) {
            self.hide_completions();
            self.request_completions(Some(last), cx);
        } else if text::is_word_char(last) && self.completion.is_none() {
            self.request_completions(None, cx);
        }
    }
}

/// Normalizes line endings to `\n`.
fn normalize(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    }
}

/// Gives Vim the clipboard, the viewport, scrolling, display lines and diagnostics.
struct ViewHost<'a, 'b> {
    cx: &'a mut Context<'b, Editor>,
    viewport: (usize, usize),
    last_row: usize,
    scrolls: Vec<Scroll>,
    events: Vec<VimEvent>,
    display: &'a DisplayMap,
    wrap: Option<usize>,
    /// A display map rebuilt after this command's edits.
    rebuilt: Option<DisplayMap>,
    diagnostics: Vec<usize>,
}

impl Host for ViewHost<'_, '_> {
    fn clipboard_read(&mut self) -> Option<String> {
        self.cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .map(|text| normalize(&text))
    }

    fn clipboard_write(&mut self, text: String) {
        self.cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn viewport(&self) -> (usize, usize) {
        self.viewport
    }

    fn scroll(&mut self, scroll: Scroll) {
        if let Scroll::Rows(rows) = scroll {
            self.viewport.0 = self
                .viewport
                .0
                .saturating_add_signed(rows)
                .min(self.last_row);
        }
        self.scrolls.push(scroll);
    }

    fn event(&mut self, event: VimEvent) {
        self.events.push(event);
    }

    fn display_move(&mut self, doc: &Doc, from: usize, delta: isize) -> Option<usize> {
        if !self.display.is_current(doc, self.wrap)
            && self
                .rebuilt
                .as_ref()
                .is_none_or(|map| !map.is_current(doc, self.wrap))
        {
            self.rebuilt = Some(DisplayMap::build(doc, self.wrap));
        }
        let map = self
            .rebuilt
            .as_ref()
            .filter(|map| map.is_current(doc, self.wrap))
            .unwrap_or(self.display);
        let line = map.line_of(doc, from);
        let col = doc
            .goal_col
            .unwrap_or_else(|| map.col_in_line(doc, line, from));
        let target = line.checked_add_signed(delta)?;
        if target >= map.lines.len() {
            return None;
        }
        Some(map.offset_at(doc, target, col))
    }

    fn wraps(&self) -> bool {
        self.wrap.is_some()
    }

    fn diagnostic(&self, from: usize, forward: bool) -> Option<usize> {
        let starts = &self.diagnostics;
        if forward {
            starts
                .iter()
                .copied()
                .find(|&at| at > from)
                .or(starts.first().copied())
        } else {
            starts
                .iter()
                .copied()
                .rev()
                .find(|&at| at < from)
                .or(starts.last().copied())
        }
    }
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.doc.text();
        let range = range_from_utf16(text, &range_utf16);
        actual_range.replace(range_to_utf16(text, &range));
        Some(text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let text = self.doc.text();
        let sel = self.doc.sel;
        Some(UTF16Selection {
            range: range_to_utf16(text, &sel.range()),
            reversed: sel.head < sel.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| range_to_utf16(self.doc.text(), range))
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
        if self.vim.is_some() && !self.vim_inserting() {
            return;
        }
        let new_text = normalize(new_text);
        let range = range_utf16
            .map(|r| range_from_utf16(self.doc.text(), &r))
            .or_else(|| self.marked_range.clone());
        match range {
            // IME commit or a platform replacement: exactly that range.
            Some(range) => {
                self.edit(cx, |doc| {
                    doc.edit(range.clone(), &new_text);
                    doc.set_cursor(range.start + new_text.len());
                });
            }
            None if self.vim.is_some() => self.feed(Input::Text(new_text.clone()), cx),
            None => self.edit_each(cx, |doc| doc.type_text(&new_text)),
        }
        self.after_typing(&new_text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vim.is_some() && !self.vim_inserting() {
            return;
        }
        let range = range_utf16
            .map(|r| range_from_utf16(self.doc.text(), &r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.doc.sel.range());
        let version = self.doc.version;
        self.doc.edit(range.clone(), new_text);
        self.marked_range =
            (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let selected = new_selected_range_utf16
            .map(|r| range_from_utf16(new_text, &r))
            .unwrap_or(new_text.len()..new_text.len());
        self.doc.sel = doc::Selection {
            anchor: range.start + selected.start,
            head: range.start + selected.end,
        };
        self.after_edit(version, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: gpui::Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<gpui::Bounds<Pixels>> {
        let layout = self.last_layout.as_ref()?;
        let range = range_from_utf16(self.doc.text(), &range_utf16);
        layout.bounds_for_offset(&self.doc, &self.display, range.start, self.scroll)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.offset_for_position(point);
        Some(offset_to_utf16(self.doc.text(), offset))
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let text = self.doc.text();
        Some(offset_to_utf16(text, text.len()))
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.vim.as_ref().is_none_or(Vim::is_inserting)
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vim.is_some() {
            return;
        }
        let text = self.doc.text();
        let start = offset_from_utf16(text, range_utf16.start);
        let end = offset_from_utf16(text, range_utf16.end);
        self.doc.sel = doc::Selection {
            anchor: start,
            head: end,
        };
        cx.notify();
    }
}

impl Editor {
    fn find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(false, window, cx);
    }

    fn search_highlight(&mut self) -> Option<regex::Regex> {
        self.find_regex()
            .or_else(|| self.vim.as_mut().and_then(Vim::highlight_regex))
    }
}

impl Render for Editor {
    #[allow(clippy::too_many_lines)] // One `on_action` per action.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let focused = self.focus_handle.is_focused(window)
            || self.find_focused(window, cx)
            || self.goto_focused(window, cx)
            || self.rename_focused(window, cx);
        self.close_stale_signature();
        let mut context = KeyContext::new_with_defaults();
        context.add(KEY_CONTEXT);
        if self.vim.is_some() {
            context.add("vim");
        }
        if self.is_completing() || self.is_picking_action() {
            context.add("menu");
        }
        let show_status = self.shows_status_bar();

        let find_bar = self
            .render_find_bar(cx)
            .or_else(|| self.render_go_to_line(cx));
        let editor = div()
            .key_context(context)
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .text_color(c.foreground)
            /*
             * Its caret is placed by columns: the theme's monospace family
             * unless the app picked one.
             */
            .font_family(
                self.font_family
                    .clone()
                    .unwrap_or_else(|| cx.theme().mono_font_family.clone()),
            )
            .text_size(self.text_size())
            .line_height(self.line_height())
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_to_home))
            .on_action(cx.listener(Self::select_to_end))
            .on_action(cx.listener(Self::move_to_doc_start))
            .on_action(cx.listener(Self::move_to_doc_end))
            .on_action(cx.listener(Self::select_to_doc_start))
            .on_action(cx.listener(Self::select_to_doc_end))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::toggle_comment))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::move_line_up))
            .on_action(cx.listener(Self::move_line_down))
            .on_action(cx.listener(Self::duplicate_line_up))
            .on_action(cx.listener(Self::duplicate_line_down))
            .on_action(cx.listener(Self::delete_line))
            .on_action(cx.listener(Self::select_line))
            .on_action(cx.listener(Self::expand_selection))
            .on_action(cx.listener(Self::shrink_selection))
            .on_action(cx.listener(Self::go_to_line))
            .on_action(cx.listener(Self::fold))
            .on_action(cx.listener(Self::unfold))
            .on_action(cx.listener(Self::fold_all))
            .on_action(cx.listener(Self::unfold_all))
            .on_action(cx.listener(Self::add_cursor_above))
            .on_action(cx.listener(Self::add_cursor_below))
            .on_action(cx.listener(Self::select_next_occurrence))
            .on_action(cx.listener(Self::select_all_occurrences))
            .on_action(cx.listener(Self::trigger_completion))
            .on_action(cx.listener(Self::completion_next))
            .on_action(cx.listener(Self::completion_tab))
            .on_action(cx.listener(Self::completion_prev))
            .on_action(cx.listener(Self::confirm_completion))
            .on_action(cx.listener(Self::cancel_completion))
            .on_action(cx.listener(Self::go_to_definition))
            .on_action(cx.listener(Self::hover))
            .on_action(cx.listener(Self::next_diagnostic_action))
            .on_action(cx.listener(Self::rename_action))
            .on_action(cx.listener(Self::code_actions_action))
            .on_action(cx.listener(Self::format_action))
            .on_action(cx.listener(Self::run_action))
            .on_action(cx.listener(Self::signature_help_action))
            .on_action(cx.listener(Self::prev_diagnostic_action))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .id("editor-text")
                    .flex_1()
                    .min_h_0()
                    .cursor(CursorStyle::IBeam)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if !hovered {
                            this.mouse_left(cx);
                        }
                    }))
                    .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
                    .child(EditorElement::new(cx.entity())),
            )
            .when(show_status, |this| this.child(self.render_status_bar(cx)))
            .children({
                self.popup_origins.get_mut().1.clear();
                self.render_popups(window, cx)
            });

        div()
            .id(("editor", cx.entity_id()))
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .border_1()
            .when(!self.borderless, |this| this.radius(Radius::Md, cx))
            .border_color(match (focused && self.focus_ring, self.borderless) {
                (true, _) => c.ring,
                (false, false) => c.input,
                (false, true) => gpui::transparent_black(),
            })
            .bg(c.background)
            .overflow_hidden()
            .on_action(cx.listener(Self::find))
            .on_action(cx.listener(Self::toggle_replace))
            .on_action(cx.listener(Self::find_next))
            .on_action(cx.listener(Self::find_prev))
            .on_action(cx.listener(Self::close_find))
            .on_action(cx.listener(Self::close_go_to_line))
            .children(find_bar)
            .child(editor)
            .when(self.inert, |this| {
                let cover = div().absolute().inset_0().block_mouse_except_scroll();
                this.relative().child(cover)
            })
            .children(self.render_rename(cx))
    }
}

#[cfg(test)]
mod tests;
