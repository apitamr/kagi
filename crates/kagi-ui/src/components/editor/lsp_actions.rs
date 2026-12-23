/*!
 * More language-server hooks, which only emit events and show what the app
 * passes back.
 *
 * - Signature help: [`EditorEvent::SignatureHelpRequested`] (typing `(`
 *   or `,`, Cmd/Ctrl+Shift+Space, `<C-s>` in Vim's insert mode); answer
 *   with [`Editor::show_signature_help`]. Typing `)`, Escape, or moving
 *   off the line or before where it opened closes it.
 * - Rename: F2 (`grn` in Vim) opens a box at the word; Enter emits
 *   [`EditorEvent::RenameRequested`]. Apply the server's edits with
 *   [`Editor::apply_edits`].
 * - Code actions: Cmd/Ctrl+. (`gra` in Vim) emits
 *   [`EditorEvent::CodeActionsRequested`]; answer with
 *   [`Editor::show_code_actions`]. Picking one emits
 *   [`EditorEvent::CodeActionChosen`]; the app applies it (usually with
 *   [`Editor::apply_edits`]).
 */

use std::ops::Range;

use gpui::{
    Anchor, AnyElement, Context, Entity, Focusable, FontWeight, HighlightStyle, IntoElement,
    MouseButton, SharedString, StyledText, Subscription, UnderlineStyle, Window, anchored,
    deferred, div, point, prelude::*, px,
};

use super::{CancelRename, Editor, EditorEvent, VimMode, doc::AnchorId, lsp::Position, text};
use crate::styled::RowStateExt;
use crate::{
    InputEvent, Sizable, TextInput,
    styled::StyledExt,
    theme::{ActiveTheme, Radius},
};

const SIGNATURE_COLUMNS: usize = 72;

/// A text edit as LSP sends it: replace `start..end` with `new_text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    /// Start of the replaced range.
    pub start: Position,
    /// End of the replaced range (equal to `start` to insert).
    pub end: Position,
    /// The replacement.
    pub new_text: SharedString,
}

impl TextEdit {
    /// Replaces `start..end` with `new_text`.
    #[must_use]
    pub fn new(start: Position, end: Position, new_text: impl Into<SharedString>) -> Self {
        Self {
            start,
            end,
            new_text: new_text.into(),
        }
    }
}

/**
 * A code action offered by the language server (a quick fix, a
 * refactoring). The editor shows its title; the app applies it when
 * [`EditorEvent::CodeActionChosen`] names its `id`.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeAction {
    /// The app's name for the action.
    pub id: SharedString,
    /// What the menu shows.
    pub title: SharedString,
    /// LSP's kind (`quickfix`, `refactor.extract`, ...), shown dimmed.
    pub kind: Option<SharedString>,
    /// The server's preferred fix: selected when the menu opens.
    pub preferred: bool,
}

impl CodeAction {
    /// An action named `id`, shown as `title`.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            kind: None,
            preferred: false,
        }
    }

    /// LSP's kind, shown dimmed after the title.
    #[must_use]
    pub fn kind(mut self, kind: impl Into<SharedString>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    /// Marks it as the preferred fix (selected when the menu opens).
    #[must_use]
    pub fn preferred(mut self, preferred: bool) -> Self {
        self.preferred = preferred;
        self
    }
}

/**
 * The signature of the call being typed, with its parameters' places in
 * the label so the active one can be highlighted.
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignatureHelp {
    /// The whole signature, e.g. `fn word_counts(text: &str) -> usize`.
    pub label: SharedString,
    /// Each parameter's byte range in `label`.
    pub parameters: Vec<Range<usize>>,
    /// The parameter being typed.
    pub active_parameter: Option<usize>,
    /// Shown under the signature.
    pub documentation: Option<SharedString>,
}

impl SignatureHelp {
    /// A signature without parameters yet.
    #[must_use]
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    /// Adds a parameter by its byte range in the label.
    #[must_use]
    pub fn parameter(mut self, range: Range<usize>) -> Self {
        self.parameters.push(range);
        self
    }

    /**
     * Adds a parameter by its text, found in the label after the previous
     * parameter (LSP's string form of a parameter label). Ignored when the
     * label doesn't contain it.
     */
    #[must_use]
    pub fn parameter_named(mut self, name: &str) -> Self {
        let from = self.parameters.last().map_or(0, |range| range.end);
        if let Some(ix) = self.label.get(from..).and_then(|rest| rest.find(name)) {
            let start = from + ix;
            self.parameters.push(start..start + name.len());
        }
        self
    }

    /// Which parameter is being typed (0-based).
    #[must_use]
    pub fn active_parameter(mut self, ix: usize) -> Self {
        self.active_parameter = Some(ix);
        self
    }

    /// Documentation shown under the signature.
    #[must_use]
    pub fn documentation(mut self, text: impl Into<SharedString>) -> Self {
        self.documentation = Some(text.into());
        self
    }
}

pub(super) struct SignaturePopup {
    help: SignatureHelp,
    at: AnchorId,
}

pub(super) struct CodeActionMenu {
    actions: Vec<CodeAction>,
    at: AnchorId,
    selected: usize,
}

pub(super) struct RenameBox {
    pub(super) input: Entity<TextInput>,
    at: AnchorId,
    old: String,
    _subscription: Subscription,
}

impl Editor {
    /**
     * Chars that ask for signature help when typed (`(` and `,` by
     * default; empty turns it off).
     */
    #[must_use]
    pub fn signature_help_triggers(mut self, chars: impl IntoIterator<Item = char>) -> Self {
        self.signature_triggers = chars.into_iter().collect();
        self
    }

    pub(super) fn request_signature_help(&mut self, trigger: Option<char>, cx: &mut Context<Self>) {
        let position = self.cursor_lsp_position();
        cx.emit(EditorEvent::SignatureHelpRequested { position, trigger });
    }

    /**
     * Shows the signature of the call at the cursor, above it. While open,
     * later answers only replace its text, so it doesn't move as the
     * arguments are typed.
     */
    pub fn show_signature_help(&mut self, help: SignatureHelp, cx: &mut Context<Self>) {
        if self.vim.is_some() && !self.vim_inserting() {
            return;
        }
        if let Some(popup) = &mut self.signature {
            popup.help = help;
        } else {
            let head = self.doc.head();
            self.signature = Some(SignaturePopup {
                help,
                at: self.doc.anchor(head),
            });
        }
        cx.notify();
    }

    /// Closes signature help.
    pub fn hide_signature_help(&mut self) {
        if let Some(popup) = self.signature.take() {
            self.doc.drop_anchor(popup.at);
        }
    }

    pub(super) fn signature_after_typing(&mut self, typed: &str, cx: &mut Context<Self>) {
        let Some(last) = typed.chars().next_back() else {
            return;
        };
        if last == ')' {
            self.hide_signature_help();
        } else if self.signature_triggers.contains(&last) {
            self.request_signature_help(Some(last), cx);
        }
    }

    /**
     * Closes signature help once the cursor left its line or went before
     * where it opened.
     */
    pub(super) fn close_stale_signature(&mut self) {
        let Some(popup) = &self.signature else {
            return;
        };
        let head = self.doc.head();
        let stale = self
            .doc
            .anchor_offset(popup.at)
            .is_none_or(|at| head < at || self.doc.buffer.row(head) != self.doc.buffer.row(at));
        if stale {
            self.hide_signature_help();
        }
    }

    pub(super) fn render_signature(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let popup = self.signature.as_ref()?;
        let at = self.doc.anchor_offset(popup.at)?;
        let layout = self.last_layout.as_ref()?;
        let bounds = layout.bounds_for_offset(&self.doc, &self.display, at, self.scroll)?;
        let help = &popup.help;
        let c = cx.theme().colors;
        let size = self.size;
        let longest = std::iter::once(help.label.as_ref())
            .chain(help.documentation.as_deref())
            .flat_map(str::lines)
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0)
            .min(SIGNATURE_COLUMNS);
        let width = self.char_width() * (longest + 1) as f32;
        let active = help
            .active_parameter
            .and_then(|ix| help.parameters.get(ix))
            .filter(|range| {
                range.end <= help.label.len()
                    && help.label.is_char_boundary(range.start)
                    && help.label.is_char_boundary(range.end)
            })
            .cloned();
        let label = StyledText::new(help.label.clone()).with_highlights(active.map(|range| {
            (
                range,
                HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(c.foreground),
                        wavy: false,
                    }),
                    ..HighlightStyle::default()
                },
            )
        }));
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .position(point(bounds.left(), bounds.top()))
                    .snap_to_window()
                    .child(
                        div()
                            .id("signature-help")
                            .occlude()
                            .flex()
                            .flex_col()
                            .gap(size.gap())
                            .p(size.gap())
                            .border_1()
                            .border_color(c.border)
                            .radius(Radius::Lg, cx)
                            .bg(c.popover)
                            .text_color(c.popover_foreground)
                            .text_size(size.text_size())
                            .shadow_md()
                            .child(div().w(width).child(label))
                            .children(help.documentation.clone().map(|doc| {
                                div()
                                    .w(width)
                                    .pt(size.gap())
                                    .border_t_1()
                                    .border_color(c.border)
                                    .text_color(c.muted_foreground)
                                    .child(doc)
                            })),
                    ),
            )
            .into_any_element(),
        )
    }

    pub(super) fn request_code_actions(&mut self, cx: &mut Context<Self>) {
        let range = self.doc.sel.range();
        let start = self.offset_to_position(range.start);
        let end = self.offset_to_position(range.end);
        cx.emit(EditorEvent::CodeActionsRequested { start, end });
    }

    /**
     * Shows the app's code actions in a menu at the cursor (Up/Down or
     * Tab to choose, Enter to apply, Escape to close). An empty list
     * shows "No code actions".
     */
    pub fn show_code_actions(&mut self, actions: Vec<CodeAction>, cx: &mut Context<Self>) {
        self.hide_code_actions();
        self.hide_completions();
        self.hide_hover();
        let selected = actions.iter().position(|a| a.preferred).unwrap_or(0);
        let head = self.doc.head();
        self.code_actions = Some(CodeActionMenu {
            actions,
            at: self.doc.anchor(head),
            selected,
        });
        cx.notify();
    }

    /// Closes the code action menu.
    pub fn hide_code_actions(&mut self) {
        if let Some(menu) = self.code_actions.take() {
            self.doc.drop_anchor(menu.at);
        }
    }

    pub(super) fn is_picking_action(&self) -> bool {
        self.code_actions.is_some()
    }

    pub(super) fn move_code_action(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.code_actions {
            let len = menu.actions.len().cast_signed();
            if len > 0 {
                menu.selected = (menu.selected.cast_signed() + delta)
                    .rem_euclid(len)
                    .cast_unsigned();
            }
        }
        cx.notify();
    }

    pub(super) fn choose_code_action(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.code_actions.take() else {
            return;
        };
        self.doc.drop_anchor(menu.at);
        if let Some(action) = menu.actions.get(menu.selected) {
            cx.emit(EditorEvent::CodeActionChosen {
                id: action.id.clone(),
            });
        }
        cx.notify();
    }

    pub(super) fn render_code_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.code_actions.as_ref()?;
        let at = self.doc.anchor_offset(menu.at)?;
        let origin = self.popup_origin(at)?;
        let c = cx.theme().colors;
        let size = self.size;
        let widest = menu
            .actions
            .iter()
            .map(|a| a.title.chars().count() + a.kind.as_ref().map_or(0, |k| k.len() + 2))
            .max()
            .unwrap_or(16);
        let width =
            (self.char_width() * (widest + 2) as f32 + size.padding_x()).clamp(px(160.), px(560.));
        let rows = menu.actions.iter().enumerate().map(|(ix, action)| {
            let selected = ix == menu.selected;
            div()
                .id(("code-action", ix))
                .flex()
                .items_center()
                .gap(size.gap())
                .px(size.padding_x() / 2.)
                .row_state(selected, &c)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(menu) = &mut this.code_actions {
                        menu.selected = ix;
                    }
                    this.choose_code_action(cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(action.title.clone()),
                )
                .children(
                    action
                        .kind
                        .clone()
                        .map(|kind| div().flex_none().text_color(c.muted_foreground).child(kind)),
                )
        });
        let empty = menu.actions.is_empty().then(|| {
            div()
                .px(size.padding_x() / 2.)
                .text_color(c.muted_foreground)
                .child("No code actions")
        });
        Some(
            deferred(
                anchored().position(origin).snap_to_window().child(
                    div()
                        .id("code-actions")
                        .occlude()
                        .w(width)
                        .py_1()
                        .border_1()
                        .border_color(c.border)
                        .radius(Radius::Lg, cx)
                        .bg(c.popover)
                        .text_color(c.popover_foreground)
                        .text_size(size.text_size())
                        .shadow_md()
                        .children(rows)
                        .children(empty),
                ),
            )
            .into_any_element(),
        )
    }

    pub(super) fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.doc.head();
        let range = self.doc.word_at(head);
        let old = self.doc.text()[range.clone()].to_owned();
        if !old.chars().any(text::is_word_char) {
            return;
        }
        self.close_rename();
        self.hide_completions();
        self.hide_code_actions();
        self.hide_hover();
        let len = old.len();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).small().default_text(old.clone());
            input.set_selection(0..len, cx);
            input
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Submit(text) => this.submit_rename(text, window, cx),
                InputEvent::Blur => {
                    this.close_rename();
                    cx.notify();
                }
                _ => {}
            },
        );
        window.focus(&input.focus_handle(cx), cx);
        self.rename = Some(RenameBox {
            input,
            at: self.doc.anchor(range.start),
            old,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn close_rename(&mut self) {
        if let Some(rename) = self.rename.take() {
            self.doc.drop_anchor(rename.at);
        }
    }

    fn submit_rename(&mut self, new_name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let at = self.doc.anchor_offset(rename.at);
        self.doc.drop_anchor(rename.at);
        let new_name = new_name.trim();
        if let Some(at) = at
            && !new_name.is_empty()
            && new_name != rename.old
        {
            let position = self.offset_to_position(at);
            cx.emit(EditorEvent::RenameRequested {
                position,
                new_name: new_name.to_owned().into(),
            });
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn cancel_rename(
        &mut self,
        _: &CancelRename,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_rename();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn rename_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.rename
            .as_ref()
            .is_some_and(|rename| rename.input.focus_handle(cx).is_focused(window))
    }

    /**
     * Rendered outside the editor's key context, so its input's keys don't
     * reach the editor's actions.
     */
    pub(super) fn render_rename(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rename = self.rename.as_ref()?;
        let at = self.doc.anchor_offset(rename.at)?;
        let origin = self.popup_origin(at)?;
        let c = cx.theme().colors;
        let chars = rename.old.chars().count().max(12) + 8;
        let width = self.char_width() * chars as f32 + self.size.padding_x() * 2.;
        Some(
            deferred(
                anchored().position(origin).snap_to_window().child(
                    div()
                        .key_context("EditorRename")
                        .on_action(cx.listener(Self::cancel_rename))
                        .occlude()
                        .w(width)
                        .p_1()
                        .border_1()
                        .border_color(c.border)
                        .radius(Radius::Lg, cx)
                        .bg(c.popover)
                        .shadow_md()
                        .child(rename.input.clone()),
                ),
            )
            .into_any_element(),
        )
    }

    /**
     * Asks the app to format the selection (Vim's visual one too), or
     * the whole document without one: emits
     * [`EditorEvent::FormatRequested`].
     */
    pub fn request_format(&mut self, cx: &mut Context<Self>) {
        let visual = self
            .vim
            .as_ref()
            .filter(|vim| {
                matches!(
                    vim.mode(),
                    VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
                )
            })
            .and_then(|vim| vim.visual_ranges(&self.doc).into_iter().next());
        let selection = visual.unwrap_or_else(|| self.doc.sel.range());
        let range = (!selection.is_empty()).then(|| {
            self.offset_to_position(selection.start)..self.offset_to_position(selection.end)
        });
        self.emit_format(range, cx);
    }

    pub(super) fn emit_format(&mut self, range: Option<Range<Position>>, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::FormatRequested {
            range,
            tab_size: self.doc.tab_size,
            insert_spaces: !self.doc.hard_tabs,
        });
    }

    /**
     * Applies a server's edits (a rename, a code action, formatting) as
     * one undo step. Positions refer to the text before any of them, as
     * in LSP; edits must not overlap.
     */
    pub fn apply_edits(&mut self, edits: Vec<TextEdit>, cx: &mut Context<Self>) {
        let mut edits: Vec<(Range<usize>, SharedString)> = edits
            .into_iter()
            .map(|edit| {
                let start = self.position_to_offset(edit.start);
                let end = self.position_to_offset(edit.end).max(start);
                (start..end, edit.new_text)
            })
            .collect();
        if edits.is_empty() {
            return;
        }
        /*
         * Back to front, so earlier offsets stay valid. The sort is
         * stable: inserts at one position keep their order.
         */
        edits.sort_by_key(|(range, _)| range.start);
        self.hide_completions();
        self.hide_code_actions();
        self.edit(cx, |doc| {
            doc.begin();
            for (range, text) in edits.iter().rev() {
                doc.edit(range.clone(), &super::normalize(text));
            }
            doc.end();
        });
    }
}
