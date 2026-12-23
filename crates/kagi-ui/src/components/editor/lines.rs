/*!
 * Line commands, expanding the selection by syntax node, and the go-to-line bar.
 * Plain mode only: Vim has its own (`:m`, `:t`, `dd`, `V`, `:{n}`).
 */

use gpui::{AnyElement, Context, Focusable, IntoElement, Window, div, prelude::*, px};

use super::{
    CloseGoToLine, DeleteLine, DuplicateLineDown, DuplicateLineUp, Editor, ExpandSelection,
    GoToLine, MoveLineDown, MoveLineUp, SelectLine, ShrinkSelection, doc::Doc,
};
use crate::{InputEvent, Sizable, TextInput, theme::ActiveTheme};

impl Editor {
    fn line_command(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Doc)) {
        if self.vim.is_some() {
            return;
        }
        self.doc.others.clear();
        self.edit(cx, f);
    }

    pub(super) fn move_line_up(&mut self, _: &MoveLineUp, _: &mut Window, cx: &mut Context<Self>) {
        self.line_command(cx, |doc| doc.move_lines(true));
    }

    pub(super) fn move_line_down(
        &mut self,
        _: &MoveLineDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.line_command(cx, |doc| doc.move_lines(false));
    }

    pub(super) fn duplicate_line_up(
        &mut self,
        _: &DuplicateLineUp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.line_command(cx, |doc| doc.duplicate_lines(true));
    }

    pub(super) fn duplicate_line_down(
        &mut self,
        _: &DuplicateLineDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.line_command(cx, |doc| doc.duplicate_lines(false));
    }

    pub(super) fn delete_line(&mut self, _: &DeleteLine, _: &mut Window, cx: &mut Context<Self>) {
        self.line_command(cx, Doc::delete_lines);
    }

    pub(super) fn select_line(&mut self, _: &SelectLine, _: &mut Window, cx: &mut Context<Self>) {
        if self.vim.is_some() {
            return;
        }
        self.doc.others.clear();
        self.doc.select_line();
        self.autoscroll = Some(super::Autoscroll::Fit);
        self.restart_blink(cx);
    }

    /// Grows the selection to the enclosing word, then syntax nodes; [`Self::shrink_selection`] steps back.
    pub(super) fn expand_selection(
        &mut self,
        _: &ExpandSelection,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vim.is_some() {
            return;
        }
        // A selection changed some other way starts a new history.
        if self
            .expand_stack
            .last()
            .is_some_and(|last| last.1 != self.doc.sel)
        {
            self.expand_stack.clear();
        }
        let range = self.doc.sel.range();
        let Some(bigger) = self.doc.expanded_range(range) else {
            return;
        };
        let before = self.doc.sel;
        self.doc.others.clear();
        self.doc.sel = super::doc::Selection {
            anchor: bigger.start,
            head: bigger.end,
        };
        self.expand_stack.push((before, self.doc.sel));
        self.restart_blink(cx);
    }

    pub(super) fn shrink_selection(
        &mut self,
        _: &ShrinkSelection,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((before, after)) = self.expand_stack.pop()
            && after == self.doc.sel
        {
            self.doc.sel = before;
            self.restart_blink(cx);
        } else {
            self.expand_stack.clear();
        }
    }

    pub(super) fn go_to_line(&mut self, _: &GoToLine, window: &mut Window, cx: &mut Context<Self>) {
        if self.goto.is_none() {
            let (row, _) = self.cursor_position();
            let placeholder = format!(
                "Line (1-{}), or line:column; now {}",
                self.doc.buffer.line_count(),
                row + 1
            );
            let input = cx.new(|cx| TextInput::new(window, cx).placeholder(placeholder).small());
            let subscription =
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::Submit(text) = event {
                        this.submit_go_to_line(text, window, cx);
                    }
                });
            self.goto = Some((input, subscription));
        }
        if let Some((input, _)) = &self.goto {
            window.focus(&input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// `12` goes to line 12, `12:5` to its 5th column (1-based).
    fn submit_go_to_line(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut parts = text.trim().splitn(2, [':', ',']);
        let row = parts.next().and_then(|n| n.trim().parse::<usize>().ok());
        let col = parts.next().and_then(|n| n.trim().parse::<usize>().ok());
        if let Some(row) = row {
            let row = row.saturating_sub(1).min(self.doc.buffer.last_row());
            let start = self.doc.buffer.line_start(row);
            let offset = match col {
                Some(col) => self
                    .doc
                    .buffer
                    .line(row)
                    .char_indices()
                    .nth(col.saturating_sub(1))
                    .map_or(self.doc.buffer.line_end(row), |(ix, _)| start + ix),
                None => self.doc.buffer.first_non_blank(row),
            };
            self.go_to_offset(offset, cx);
        }
        self.close_go_to_line(&CloseGoToLine, window, cx);
    }

    pub(super) fn close_go_to_line(
        &mut self,
        _: &CloseGoToLine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goto = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn goto_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.goto
            .as_ref()
            .is_some_and(|(input, _)| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn render_go_to_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (input, _) = self.goto.as_ref()?;
        let c = cx.theme().colors;
        Some(
            div()
                .key_context("EditorGoTo")
                .flex()
                .flex_none()
                .items_center()
                .gap(self.size.gap())
                .p(self.size.gap())
                .border_b_1()
                .border_color(c.border)
                .bg(c.muted)
                .text_color(c.muted_foreground)
                .text_size(self.size.text_size() * 0.9)
                .child("Go to line")
                .child(div().w(px(320.)).child(input.clone()))
                .into_any_element(),
        )
    }
}
