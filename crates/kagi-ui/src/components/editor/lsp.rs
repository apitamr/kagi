/*!
 * Language-server hooks.
 *
 * The editor has no LSP client (no processes, no network): the app runs
 * one and passes its results in. Positions use LSP's convention: 0-based
 * lines and UTF-16 columns.
 *
 * - Diagnostics: [`Editor::set_diagnostics`] draws squiggles, lists them
 *   in the hover popup and lets `]d`/`[d` (Vim) or F8 jump between them.
 * - Completion: the editor emits [`EditorEvent::CompletionRequested`]
 *   (Ctrl+Space, or while typing with [`Editor::auto_complete`]); the app
 *   answers with [`Editor::show_completions`].
 * - Hover: [`EditorEvent::HoverRequested`] (mouse rest, `K` in Vim);
 *   answer with [`Editor::show_hover`].
 * - Definition: [`EditorEvent::DefinitionRequested`] (F12, Cmd/Ctrl+click,
 *   `gd` in Vim).
 *
 * Signature help, rename and code actions are in [`super::lsp_actions`].
 */

use std::ops::Range;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Focusable, Hsla, IntoElement, MouseButton,
    SharedString, Window, anchored, deferred, div, point, prelude::*, px,
};

use super::{Editor, EditorEvent, doc::AnchorId, snippets};
use crate::components::input::text::{offset_from_utf16, offset_to_utf16};
use crate::styled::RowStateExt;
use crate::{
    Button, Sizable, TextInput,
    icon::{Icon, IconName},
    styled::StyledExt,
    theme::{ActiveTheme, Radius, Size},
};

const MENU_ROWS: usize = 8;
const HOVER_COLUMNS: usize = 72;
const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1500);

/// A position as LSP sends it: 0-based line, UTF-16 column.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Position {
    /// 0-based line.
    pub line: u32,
    /// 0-based column in UTF-16 code units.
    pub character: u32,
}

impl Position {
    /// A position from a line and a UTF-16 column.
    #[must_use]
    pub fn new(line: u32, character: u32) -> Self {
        Self { line, character }
    }
}

/// How serious a [`Diagnostic`] is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DiagnosticSeverity {
    /// An error.
    #[default]
    Error,
    /// A warning.
    Warning,
    /// Information.
    Information,
    /// A hint.
    Hint,
}

/// A problem reported for a range of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// Start of the range.
    pub start: Position,
    /// End of the range (exclusive).
    pub end: Position,
    /// How serious it is.
    pub severity: DiagnosticSeverity,
    /// What's wrong.
    pub message: SharedString,
    /// Who reported it (`rustc`, `eslint`, ...).
    pub source: Option<SharedString>,
}

impl Diagnostic {
    /// A diagnostic over `start..end`.
    #[must_use]
    pub fn new(
        start: Position,
        end: Position,
        severity: DiagnosticSeverity,
        message: impl Into<SharedString>,
    ) -> Self {
        Self {
            start,
            end,
            severity,
            message: message.into(),
            source: None,
        }
    }

    /// Sets who reported it.
    #[must_use]
    pub fn source(mut self, source: impl Into<SharedString>) -> Self {
        self.source = Some(source.into());
        self
    }
}

/// What a completion is, shown as an icon in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs)] // The LSP `CompletionItemKind` names.
pub enum CompletionKind {
    Text,
    Method,
    Function,
    Constructor,
    Field,
    Variable,
    Class,
    Interface,
    Module,
    Property,
    Unit,
    Value,
    Enum,
    Keyword,
    Snippet,
    Color,
    File,
    Reference,
    Folder,
    EnumMember,
    Constant,
    Struct,
    Event,
    Operator,
    TypeParameter,
    /// A database table (not an LSP kind; for apps like SQL clients).
    Table,
}

impl CompletionKind {
    /// The kind for an LSP `CompletionItemKind` number (1 is `Text`, 25 `TypeParameter`); `None` for an unknown one.
    #[must_use]
    pub fn from_lsp(kind: u32) -> Option<Self> {
        const LSP: [CompletionKind; 25] = [
            CompletionKind::Text,
            CompletionKind::Method,
            CompletionKind::Function,
            CompletionKind::Constructor,
            CompletionKind::Field,
            CompletionKind::Variable,
            CompletionKind::Class,
            CompletionKind::Interface,
            CompletionKind::Module,
            CompletionKind::Property,
            CompletionKind::Unit,
            CompletionKind::Value,
            CompletionKind::Enum,
            CompletionKind::Keyword,
            CompletionKind::Snippet,
            CompletionKind::Color,
            CompletionKind::File,
            CompletionKind::Reference,
            CompletionKind::Folder,
            CompletionKind::EnumMember,
            CompletionKind::Constant,
            CompletionKind::Struct,
            CompletionKind::Event,
            CompletionKind::Operator,
            CompletionKind::TypeParameter,
        ];
        LSP.get(usize::try_from(kind).ok()?.checked_sub(1)?)
            .copied()
    }

    fn icon(self) -> IconName {
        match self {
            Self::Text => IconName::Type,
            Self::Method | Self::Function => IconName::SquareFunction,
            Self::Constructor => IconName::Hammer,
            Self::Field => IconName::Tag,
            Self::Variable => IconName::Variable,
            Self::Class => IconName::Box,
            Self::Interface => IconName::Component,
            Self::Module => IconName::Package,
            Self::Property => IconName::Wrench,
            Self::Unit => IconName::Ruler,
            Self::Value => IconName::Binary,
            Self::Enum => IconName::ListOrdered,
            Self::Keyword => IconName::Code,
            Self::Snippet => IconName::Scissors,
            Self::Color => IconName::Palette,
            Self::File => IconName::File,
            Self::Reference => IconName::Link,
            Self::Folder => IconName::Folder,
            Self::EnumMember => IconName::ListChecks,
            Self::Constant => IconName::Pi,
            Self::Struct => IconName::Braces,
            Self::Event => IconName::Zap,
            Self::Operator => IconName::Percent,
            Self::TypeParameter => IconName::Brackets,
            Self::Table => IconName::Table,
        }
    }

    fn color(self, cx: &App) -> Hsla {
        let syntax = cx.theme().syntax;
        match self {
            Self::Method | Self::Function | Self::Constructor => syntax.function,
            Self::Class
            | Self::Interface
            | Self::Enum
            | Self::Struct
            | Self::TypeParameter
            | Self::Table => syntax.type_name,
            Self::Field | Self::Property | Self::EnumMember => syntax.property,
            Self::Keyword | Self::Operator => syntax.keyword,
            Self::Constant | Self::Unit | Self::Value => syntax.constant,
            Self::Text
            | Self::Variable
            | Self::Module
            | Self::Snippet
            | Self::Color
            | Self::File
            | Self::Reference
            | Self::Folder
            | Self::Event => cx.theme().colors.muted_foreground,
        }
    }
}

/// One completion offered by the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    /// Shown in the menu.
    pub label: SharedString,
    /// Shown dimmed after the label (a type or signature).
    pub detail: Option<SharedString>,
    /// What it is.
    pub kind: Option<CompletionKind>,
    /// Inserted in place of the typed word; the label when `None`.
    pub insert_text: Option<SharedString>,
}

impl CompletionItem {
    /// A completion that inserts its label.
    #[must_use]
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            detail: None,
            kind: None,
            insert_text: None,
        }
    }

    /// Sets the dimmed detail.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Sets the kind.
    #[must_use]
    pub fn kind(mut self, kind: CompletionKind) -> Self {
        self.kind = Some(kind);
        self
    }

    /// Sets the text inserted instead of the label.
    #[must_use]
    pub fn insert_text(mut self, text: impl Into<SharedString>) -> Self {
        self.insert_text = Some(text.into());
        self
    }
}

pub(super) struct StoredDiagnostic {
    start: AnchorId,
    end: AnchorId,
    severity: DiagnosticSeverity,
    message: SharedString,
    source: Option<SharedString>,
}

pub(super) struct CompletionMenu {
    items: Vec<CompletionItem>,
    start: AnchorId,
    /// The char before the word when the menu opened (a trigger like `.`): deleting or changing it closes the menu.
    before: Option<char>,
    filtered: Vec<usize>,
    selected: usize,
    /// The app named where the replaced text starts ([`Editor::show_completions_from`]): a token, which may hold `.`, `-` or `$`.
    token: bool,
}

pub(super) struct HoverPopup {
    text: Option<SharedString>,
    at: AnchorId,
}

impl HoverPopup {
    /// The anchor of the hovered position.
    pub(super) fn at(&self) -> AnchorId {
        self.at
    }
}

fn kind_icon(kind: Option<CompletionKind>, size: Size, cx: &App) -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(size.icon_size())
        .children(kind.map(|kind| Icon::new(kind.icon()).with_size(size).color(kind.color(cx))))
}

/// Whether `candidate` contains the chars of `typed` in order, ignoring case.
fn fuzzy_match(candidate: &str, typed: &str) -> bool {
    let mut chars = candidate.chars().flat_map(char::to_lowercase);
    typed
        .chars()
        .flat_map(char::to_lowercase)
        .all(|t| chars.any(|c| c == t))
}

impl Editor {
    /// The LSP position of a byte offset.
    pub fn offset_to_position(&self, offset: usize) -> Position {
        let buffer = &self.doc.buffer;
        let offset = self.doc.clamp(offset);
        let row = buffer.row(offset);
        let col = offset_to_utf16(
            buffer.slice(buffer.line_start(row)..offset),
            offset - buffer.line_start(row),
        );
        Position::new(
            u32::try_from(row).unwrap_or(u32::MAX),
            u32::try_from(col).unwrap_or(u32::MAX),
        )
    }

    /// The byte offset of an LSP position, clamped to the text.
    pub fn position_to_offset(&self, position: Position) -> usize {
        let buffer = &self.doc.buffer;
        let row = (position.line as usize).min(buffer.last_row());
        let line = buffer.line(row);
        let col = offset_from_utf16(line, position.character as usize).min(line.len());
        buffer.line_start(row) + col
    }

    /// The cursor as an LSP position.
    pub fn cursor_lsp_position(&self) -> Position {
        self.offset_to_position(self.doc.head())
    }

    /// Replaces the diagnostics. They follow edits until the next call.
    pub fn set_diagnostics(
        &mut self,
        diagnostics: impl IntoIterator<Item = Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        for old in std::mem::take(&mut self.diagnostics) {
            self.doc.drop_anchor(old.start);
            self.doc.drop_anchor(old.end);
        }
        for diagnostic in diagnostics {
            let start = self.position_to_offset(diagnostic.start);
            let end = self.position_to_offset(diagnostic.end).max(start);
            self.diagnostics.push(StoredDiagnostic {
                start: self.doc.anchor(start),
                end: self.doc.anchor(end),
                severity: diagnostic.severity,
                message: diagnostic.message,
                source: diagnostic.source,
            });
        }
        cx.notify();
    }

    /// The number of diagnostics of each severity (errors, warnings, others).
    pub fn diagnostic_counts(&self) -> (usize, usize, usize) {
        self.diagnostics
            .iter()
            .fold((0, 0, 0), |(e, w, o), d| match d.severity {
                DiagnosticSeverity::Error => (e + 1, w, o),
                DiagnosticSeverity::Warning => (e, w + 1, o),
                _ => (e, w, o + 1),
            })
    }

    fn diagnostic_range(&self, diagnostic: &StoredDiagnostic) -> Option<Range<usize>> {
        let start = self.doc.anchor_offset(diagnostic.start)?;
        let end = self.doc.anchor_offset(diagnostic.end)?;
        Some(start..end.max(start))
    }

    fn severity_color(severity: DiagnosticSeverity, cx: &App) -> Hsla {
        let syntax = cx.theme().syntax;
        match severity {
            DiagnosticSeverity::Error => syntax.error,
            DiagnosticSeverity::Warning => syntax.warning,
            DiagnosticSeverity::Information => syntax.info,
            DiagnosticSeverity::Hint => syntax.hint,
        }
    }

    pub(super) fn diagnostic_underlines(&self, cx: &App) -> Vec<(Range<usize>, Hsla)> {
        self.diagnostics
            .iter()
            .filter_map(|d| {
                Some((
                    self.diagnostic_range(d)?,
                    Self::severity_color(d.severity, cx),
                ))
            })
            .collect()
    }

    /// Start offsets of all diagnostics, sorted.
    pub(super) fn diagnostic_starts(&self) -> Vec<usize> {
        let mut starts: Vec<usize> = self
            .diagnostics
            .iter()
            .filter_map(|d| self.doc.anchor_offset(d.start))
            .collect();
        starts.sort_unstable();
        starts.dedup();
        starts
    }

    /// The next diagnostic after (or before) `from`, wrapping around.
    pub(super) fn next_diagnostic(&self, from: usize, forward: bool) -> Option<usize> {
        let starts = self.diagnostic_starts();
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

    /// Diagnostics covering `offset`, most severe first.
    fn diagnostics_at(&self, offset: usize) -> Vec<&StoredDiagnostic> {
        let mut found: Vec<&StoredDiagnostic> = self
            .diagnostics
            .iter()
            .filter(|d| {
                self.diagnostic_range(d).is_some_and(|range| {
                    range.start <= offset && offset <= range.end.max(range.start + 1)
                })
            })
            .collect();
        found.sort_by_key(|d| d.severity);
        found
    }

    /// Asks the app for completions at the cursor.
    pub(super) fn request_completions(&mut self, trigger: Option<char>, cx: &mut Context<Self>) {
        let position = self.cursor_lsp_position();
        cx.emit(EditorEvent::CompletionRequested { position, trigger });
    }

    fn word_start(&self) -> usize {
        let head = self.doc.head();
        let text = self.doc.text();
        text[..head]
            .char_indices()
            .rev()
            .take_while(|&(_, c)| super::text::is_word_char(c))
            .last()
            .map_or(head, |(ix, _)| ix)
    }

    /// Shows the app's completions for the word at the cursor; the menu filters as typing goes on and closes when nothing matches.
    pub fn show_completions(&mut self, mut items: Vec<CompletionItem>, cx: &mut Context<Self>) {
        self.hide_completions();
        let start = self.word_start();
        let before = self.doc.buffer.slice(0..start).chars().next_back();
        // The snippets join a word being typed, not a member after a `.`.
        if start < self.doc.head() && before != Some('.') {
            /*
             * The body as its insert text tells them from a language
             * server's snippet of the same name.
             */
            items.extend(self.snippets.iter().map(|snippet| {
                CompletionItem::new(snippet.trigger.clone())
                    .detail(snippet.label.clone())
                    .kind(CompletionKind::Snippet)
                    .insert_text(snippet.body.clone())
            }));
        }
        if items.is_empty() || (self.vim.is_some() && !self.vim_inserting()) {
            cx.notify();
            return;
        }
        self.open_completions(items, start, before, false, cx);
    }

    /**
     * Shows the app's completions for the text from `from` to the cursor, which an accepted item replaces whole:
     * a name with dots or dashes (`orders.v1`), an operator with its `$`. The menu closes at whitespace or a quote.
     * A `from` after the cursor or on another line is the cursor.
     */
    pub fn show_completions_from(
        &mut self,
        items: Vec<CompletionItem>,
        from: Position,
        cx: &mut Context<Self>,
    ) {
        self.hide_completions();
        let head = self.doc.head();
        let start = self.position_to_offset(from).min(head);
        let start = if self.doc.buffer.row(start) == self.doc.buffer.row(head) {
            start
        } else {
            head
        };
        let before = self.doc.buffer.slice(0..start).chars().next_back();
        if items.is_empty() || (self.vim.is_some() && !self.vim_inserting()) {
            cx.notify();
            return;
        }
        self.open_completions(items, start, before, true, cx);
    }

    fn open_completions(
        &mut self,
        items: Vec<CompletionItem>,
        start: usize,
        before: Option<char>,
        token: bool,
        cx: &mut Context<Self>,
    ) {
        self.completion = Some(CompletionMenu {
            items,
            start: self.doc.anchor(start),
            before,
            filtered: Vec::new(),
            selected: 0,
            token,
        });
        self.refilter_completions();
        cx.notify();
    }

    /// Closes the completion menu.
    pub fn hide_completions(&mut self) {
        if let Some(menu) = self.completion.take() {
            self.doc.drop_anchor(menu.start);
        }
    }

    /// Whether the completion menu is open, so an app whose completions change can show them again.
    #[must_use]
    pub fn is_completing(&self) -> bool {
        self.completion.is_some()
    }

    /// Refilters by the typed prefix; closes the menu when the cursor left the word or nothing matches.
    pub(super) fn refilter_completions(&mut self) {
        let Some(menu) = &mut self.completion else {
            return;
        };
        let head = self.doc.head();
        let start = self.doc.anchor_offset(menu.start).unwrap_or(head);
        let before = self.doc.buffer.slice(0..start).chars().next_back();
        let typed = if before == menu.before
            && start <= head
            && self.doc.buffer.row(start) == self.doc.buffer.row(head)
        {
            Some(self.doc.buffer.slice(start..head))
        } else {
            None
        };
        let token = menu.token;
        let fits = |c: char| {
            if token {
                !c.is_whitespace() && c != '"' && c != '\''
            } else {
                super::text::is_word_char(c)
            }
        };
        let Some(typed) = typed.filter(|t| t.chars().all(fits)) else {
            self.hide_completions();
            return;
        };
        menu.filtered = menu
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| fuzzy_match(&item.label, typed))
            .map(|(ix, _)| ix)
            .collect();
        // Prefix matches first, then the rest in the app's order.
        let lower = typed.to_lowercase();
        menu.filtered
            .sort_by_key(|&ix| !menu.items[ix].label.to_lowercase().starts_with(&lower));
        menu.selected = menu.selected.min(menu.filtered.len().saturating_sub(1));
        if menu.filtered.is_empty() {
            self.hide_completions();
        }
    }

    pub(super) fn move_completion(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.completion {
            let len = menu.filtered.len().cast_signed();
            if len > 0 {
                menu.selected = (menu.selected.cast_signed() + delta)
                    .rem_euclid(len)
                    .cast_unsigned();
            }
        }
        cx.notify();
    }

    /// Replaces the typed word with the selected completion.
    pub(super) fn accept_completion(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.completion.take() else {
            return;
        };
        let start = self.doc.anchor_offset(menu.start);
        self.doc.drop_anchor(menu.start);
        let (Some(start), Some(&ix)) = (start, menu.filtered.get(menu.selected)) else {
            return;
        };
        let item = &menu.items[ix];
        let head = self.doc.head();
        if item.kind == Some(CompletionKind::Snippet)
            && let Some(snippet) = snippets::find(&self.snippets, &item.label)
                .filter(|snippet| item.insert_text.as_ref() == Some(&snippet.body))
                .cloned()
        {
            self.expand_snippet(&snippet, start..head.max(start), cx);
            return;
        }
        let text = item
            .insert_text
            .clone()
            .unwrap_or_else(|| item.label.clone());
        self.edit(cx, |doc| {
            doc.edit(start..head.max(start), &text);
            doc.set_cursor(start + text.len());
        });
    }

    /// Vim's `Ctrl-N`/`Ctrl-P` without a language server: words from the text starting with the typed word, nearest after the cursor first.
    pub(super) fn complete_from_buffer(&mut self, cx: &mut Context<Self>) {
        let start = self.word_start();
        let head = self.doc.head();
        let typed = self.doc.buffer.slice(start..head).to_owned();
        let text = self.doc.text();
        let mut words: Vec<&str> = Vec::new();
        let (after, before) = (&text[head..], &text[..start]);
        for part in [after, before] {
            for word in part.split(|c: char| !super::text::is_word_char(c)) {
                if word.len() > typed.len() && word.starts_with(&typed) && !words.contains(&word) {
                    words.push(word);
                }
            }
        }
        let items = words
            .into_iter()
            .take(100)
            .map(|word| CompletionItem::new(word.to_owned()).kind(CompletionKind::Text))
            .collect();
        self.show_completions(items, cx);
    }

    /// Shows `text` in a popup at the last hover request (or the cursor), with any diagnostics there.
    pub fn show_hover(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let at = self
            .hover
            .as_ref()
            .and_then(|hover| self.doc.anchor_offset(hover.at));
        let at = at.unwrap_or(self.doc.head());
        self.open_hover(at, Some(text.into()));
        cx.notify();
    }

    /// Closes the hover popup.
    pub fn hide_hover(&mut self) {
        self.hover_pinned = false;
        self.hover_popup_hovered = false;
        self.hover_hide_task = None;
        if let Some(hover) = self.hover.take() {
            self.doc.drop_anchor(hover.at);
        }
    }

    pub(super) fn open_hover(&mut self, at: usize, text: Option<SharedString>) {
        self.hide_hover();
        self.hover = Some(HoverPopup {
            text,
            at: self.doc.anchor(at),
        });
    }

    /// Hover at `offset`: shows the diagnostics there right away and asks the app for its hover text.
    pub(super) fn hover_at(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.open_hover(offset, None);
        let position = self.offset_to_position(offset);
        cx.emit(EditorEvent::HoverRequested { position });
        cx.notify();
    }

    /**
     * Where a popup for `offset` goes, from the last paint's layout. The render records it:
     * if the paint that follows scrolls or moves the text, [`Self::popups_moved`] asks for another frame.
     */
    pub(super) fn popup_origin(&self, offset: usize) -> Option<gpui::Point<gpui::Pixels>> {
        let origin = self.layout_origin(offset)?;
        let mut used = self.popup_origins.borrow_mut();
        used.0 = self.doc.version;
        used.1.push((offset, origin));
        Some(origin)
    }

    fn layout_origin(&self, offset: usize) -> Option<gpui::Point<gpui::Pixels>> {
        let layout = self.last_layout.as_ref()?;
        let bounds = layout.bounds_for_offset(&self.doc, &self.display, offset, self.scroll)?;
        Some(point(bounds.left(), bounds.bottom()))
    }

    /**
     * Whether a popup rendered this frame now sits somewhere else (the paint scrolled, or the text moved).
     * The recorded offsets live for one render and paint; after an edit they're stale, which counts as moved.
     */
    pub(super) fn popups_moved(&self) -> bool {
        let (version, used) = &*self.popup_origins.borrow();
        !used.is_empty()
            && (*version != self.doc.version
                || used
                    .iter()
                    .any(|&(offset, origin)| self.layout_origin(offset) != Some(origin)))
    }

    pub(super) fn render_popups(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut popups = Vec::new();
        popups.extend(self.render_signature(cx));
        if let Some(menu) = self.render_code_actions(cx) {
            popups.push(menu);
        } else if let Some(menu) = self.render_completion_menu(cx) {
            popups.push(menu);
        } else if let Some(hover) = self.render_hover(window, cx) {
            popups.push(hover);
        }
        popups
    }

    fn render_completion_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.completion.as_ref()?;
        let start = self.doc.anchor_offset(menu.start)?;
        let c = cx.theme().colors;
        let size = self.size;
        /*
         * An icon column when any item has a kind (all items, so it
         * doesn't come and go while filtering).
         */
        let icons = menu.items.iter().any(|item| item.kind.is_some());
        /*
         * The menu's edge at the word's start: where the cursor was when it
         * opened, and it stays there while typing filters it.
         */
        let origin = self.popup_origin(start)?;
        /*
         * An explicit width from the content: near the window's edge the
         * popup would otherwise be squeezed until the labels vanish. From
         * all items, so it doesn't change (and shift) while filtering.
         */
        let char_width = self.char_width();
        let widest = menu
            .items
            .iter()
            .map(|item| {
                let detail = item
                    .detail
                    .as_ref()
                    .map_or(0, |d| d.chars().count().min(30) + 2);
                item.label.chars().count() + detail
            })
            .max()
            .unwrap_or(10);
        let widest = widest + if icons { 3 } else { 0 };
        let width = (char_width * (widest + 2) as f32 + size.padding_x()).clamp(px(160.), px(520.));
        let first = menu
            .selected
            .saturating_sub(MENU_ROWS - 1)
            .min(menu.filtered.len().saturating_sub(MENU_ROWS));
        let rows = menu
            .filtered
            .iter()
            .enumerate()
            .skip(first)
            .take(MENU_ROWS)
            .map(|(pos, &ix)| {
                let item = &menu.items[ix];
                let selected = pos == menu.selected;
                div()
                    .id(("completion", ix))
                    .debug_selector(move || format!("completion-row-{pos}"))
                    .flex()
                    .items_center()
                    .gap(size.gap())
                    .px(size.padding_x() / 2.)
                    .row_state(selected, &c)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(menu) = &mut this.completion {
                            menu.selected = pos;
                        }
                        this.accept_completion(cx);
                    }))
                    .when(icons, |this| this.child(kind_icon(item.kind, size, cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(item.label.clone()),
                    )
                    .children(item.detail.clone().map(|detail| {
                        div()
                            .flex_none()
                            .max_w(px(220.))
                            .truncate()
                            .text_color(c.muted_foreground)
                            .child(detail)
                    }))
            })
            .collect::<Vec<_>>();
        Some(
            deferred(
                anchored().position(origin).snap_to_window().child(
                    div()
                        .id("completion-menu")
                        .w(width)
                        .py_1()
                        .border_1()
                        .border_color(c.border)
                        .radius(Radius::Lg, cx)
                        .bg(c.popover)
                        .text_color(c.popover_foreground)
                        .text_size(size.text_size())
                        .shadow_md()
                        .children(rows),
                ),
            )
            .into_any_element(),
        )
    }

    fn hover_pieces(&self, at: usize, cx: &App) -> Vec<(Option<Hsla>, String)> {
        let mut pieces: Vec<(Option<Hsla>, String)> = self
            .diagnostics_at(at)
            .into_iter()
            .map(|d| {
                let source = d
                    .source
                    .as_ref()
                    .map_or(String::new(), |s| format!("{s}: "));
                (
                    Some(Self::severity_color(d.severity, cx)),
                    format!("{source}{}", d.message),
                )
            })
            .collect();
        if let Some(text) = self.hover.as_ref().and_then(|hover| hover.text.clone()) {
            pieces.push((None, text.to_string()));
        }
        pieces
    }

    /// Advance of one char of the editor font (from the last paint).
    pub(super) fn char_width(&self) -> gpui::Pixels {
        self.last_layout.as_ref().map_or(
            self.size.text_size() * 0.6,
            super::element::EditorLayout::char_width,
        )
    }

    fn flash_copied(&mut self, cx: &mut Context<Self>) {
        self.hover_copied = true;
        self.copied_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| {
                this.hover_copied = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Whether the mouse is over the hover popup, or one of its texts has focus (a selection is being made or copied).
    pub(super) fn hover_popup_active(&self, window: &Window, cx: &App) -> bool {
        self.hover_popup_hovered
            || self
                .hover_inputs
                .1
                .iter()
                .any(|input| input.focus_handle(cx).is_focused(window))
    }

    /// Kept while the texts are unchanged so a selection survives repaints.
    fn hover_texts(
        &mut self,
        texts: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::Entity<TextInput>> {
        if self.hover_inputs.0 != texts {
            let inputs = texts
                .iter()
                .map(|text| {
                    let rows: usize = text
                        .lines()
                        .map(|line| line.chars().count().div_ceil(HOVER_COLUMNS).max(1))
                        .sum();
                    cx.new(|cx| {
                        TextInput::new(window, cx)
                            .read_only(true)
                            .plain(true)
                            .multi_line(rows.max(1))
                            .default_text(text.clone())
                    })
                })
                .collect();
            self.hover_inputs = (texts.to_vec(), inputs);
        }
        self.hover_inputs.1.clone()
    }

    fn render_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hover = self.hover.as_ref()?;
        let at = self.doc.anchor_offset(hover.at)?;
        let origin = self.popup_origin(at)?;
        let pieces = self.hover_pieces(at, cx);
        if pieces.is_empty() {
            return None;
        }
        let texts: Vec<String> = pieces.iter().map(|(_, text)| text.clone()).collect();
        let inputs = self.hover_texts(&texts, window, cx);
        let c = cx.theme().colors;
        let size = self.size;
        let char_width = self.char_width();
        let longest = texts
            .iter()
            .flat_map(|text| text.lines())
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0)
            .min(HOVER_COLUMNS);
        let text_width = char_width * (longest + 1) as f32;
        let copied = self.hover_copied;
        let all_text = texts.join("\n\n");
        Some(
            deferred(
                anchored().position(origin).snap_to_window().child(
                    div()
                        .id("hover-popup")
                        .occlude()
                        .flex()
                        .items_start()
                        .gap(size.gap())
                        .p(size.gap())
                        .border_1()
                        .border_color(c.border)
                        .radius(Radius::Lg, cx)
                        .bg(c.popover)
                        .text_color(c.popover_foreground)
                        .text_size(size.text_size())
                        .shadow_md()
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            this.hover_popup_hovered = *hovered;
                            if !*hovered {
                                this.schedule_hover_hide(cx);
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.hover_pinned = true;
                                cx.stop_propagation();
                            }),
                        )
                        .child(div().flex().flex_col().gap(size.gap()).children(
                            pieces.iter().zip(inputs).map(|((color, _), input)| {
                                div()
                                    .flex()
                                    .gap(size.gap())
                                    .children(
                                        color.map(|color| div().flex_none().w(px(3.)).bg(color)),
                                    )
                                    .child(div().w(text_width).child(input))
                            }),
                        ))
                        .child(
                            Button::new("hover-copy")
                                .icon(if copied {
                                    IconName::Check
                                } else {
                                    IconName::Copy
                                })
                                .ghost()
                                .small()
                                .tooltip(if copied { "Copied" } else { "Copy" })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        all_text.clone(),
                                    ));
                                    this.flash_copied(cx);
                                })),
                        ),
                ),
            )
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::fuzzy_match;

    #[test]
    fn fuzzy() {
        assert!(fuzzy_match("to_lowercase", "tlc"));
        assert!(fuzzy_match("HashMap", "hm"));
        assert!(!fuzzy_match("abc", "ac d"));
    }
}
