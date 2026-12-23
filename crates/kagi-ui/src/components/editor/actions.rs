//! Keyboard actions: movement and editing at every cursor, multiple cursors, folding, and the language-server actions.

use std::ops::Range;

use gpui::{ClipboardItem, Context, Pixels, Window};

use super::{
    AddCursorAbove, AddCursorBelow, Autoscroll, Backspace, CancelCompletion, CodeActions,
    CompletionNext, CompletionPrev, CompletionTab, ConfirmCompletion, Copy, Cut, Delete,
    DeleteWordLeft, Editor, EditorEvent, End, Escape, Fold, FoldAll, FormatDocument,
    GoToDefinition, Home, Hover, Input, Key, MoveDown, MoveLeft, MoveRight, MoveToDocEnd,
    MoveToDocStart, MoveUp, Newline, NextDiagnostic, Outdent, PageDown, PageUp, Paste,
    PrevDiagnostic, Redo, Rename, RunStatement, SelectAll, SelectAllOccurrences, SelectDown,
    SelectLeft, SelectNextOccurrence, SelectRight, SelectToDocEnd, SelectToDocStart, SelectToEnd,
    SelectToHome, SelectUp, SelectWordLeft, SelectWordRight, ShowSignatureHelp, Tab, ToggleComment,
    TriggerCompletion, Undo, Unfold, UnfoldAll, VimMode, WordLeft, WordRight,
    display::DisplayMap,
    doc::{Doc, Selection},
    normalize,
};

fn display_vertical(doc: &Doc, map: &DisplayMap, offset: usize, delta: isize, col: usize) -> usize {
    let line = map.line_of(doc, offset).cast_signed() + delta;
    if line < 0 {
        return 0;
    }
    let line = line.cast_unsigned();
    if line >= map.lines.len() {
        return doc.buffer.len();
    }
    map.offset_at(doc, line, col)
}

impl Editor {
    /// Rebuilds the display map if the text, folds or wrap width changed since the last paint.
    pub(super) fn ensure_display(&mut self) {
        if !self.display.is_current(&self.doc, self.wrap_cols) {
            self.display = DisplayMap::build(&self.doc, self.wrap_cols);
        }
    }

    fn cursors_moved(&mut self, cx: &mut Context<Self>) {
        self.doc.merge_cursors();
        self.marked_range = None;
        self.doc.break_undo_group();
        self.hide_hover();
        self.refilter_completions();
        self.autoscroll = Some(Autoscroll::Fit);
        self.restart_blink(cx);
    }

    fn move_cursors(
        &mut self,
        select: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&Doc, &DisplayMap, Selection) -> usize,
    ) {
        self.ensure_display();
        let apply = |sel: Selection| {
            let to = f(&self.doc, &self.display, sel);
            if select {
                Selection {
                    anchor: sel.anchor,
                    head: to,
                }
            } else {
                Selection::caret(to)
            }
        };
        let sel = apply(self.doc.sel);
        let others: Vec<Selection> = self.doc.others.iter().map(|&s| apply(s)).collect();
        self.doc.sel = sel;
        self.doc.others = others;
        self.cursors_moved(cx);
    }

    pub(super) fn horizontal(
        &mut self,
        select: bool,
        forward: bool,
        word: bool,
        cx: &mut Context<Self>,
    ) {
        self.doc.goal_col = None;
        self.move_cursors(select, cx, |doc, _, sel| {
            if !select && !word && !sel.is_empty() {
                if forward {
                    sel.range().end
                } else {
                    sel.range().start
                }
            } else {
                match (forward, word) {
                    (true, true) => doc.word_right(sel.head),
                    (true, false) => doc.right(sel.head),
                    (false, true) => doc.word_left(sel.head),
                    (false, false) => doc.left(sel.head),
                }
            }
        });
    }

    fn vertical(&mut self, delta: isize, select: bool, cx: &mut Context<Self>) {
        self.ensure_display();
        let head = self.doc.head();
        let line = self.display.line_of(&self.doc, head);
        let goal = self
            .doc
            .goal_col
            .unwrap_or_else(|| self.display.col_in_line(&self.doc, line, head));
        let primary = self.doc.sel;
        self.move_cursors(select, cx, |doc, map, sel| {
            let col = if sel == primary {
                goal
            } else {
                map.col_in_line(doc, map.line_of(doc, sel.head), sel.head)
            };
            display_vertical(doc, map, sel.head, delta, col)
        });
        self.doc.goal_col = Some(goal);
    }

    pub(super) fn move_up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, false, cx);
    }

    pub(super) fn move_down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, false, cx);
    }

    pub(super) fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, true, cx);
    }

    pub(super) fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, true, cx);
    }

    pub(super) fn move_left(&mut self, _: &MoveLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(false, false, false, cx);
    }

    pub(super) fn move_right(&mut self, _: &MoveRight, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(false, true, false, cx);
    }

    pub(super) fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(true, false, false, cx);
    }

    pub(super) fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(true, true, false, cx);
    }

    pub(super) fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(false, false, true, cx);
    }

    pub(super) fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(false, true, true, cx);
    }

    pub(super) fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.horizontal(true, false, true, cx);
    }

    pub(super) fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.horizontal(true, true, true, cx);
    }

    fn page(&mut self, down: bool, cx: &mut Context<Self>) {
        let rows = self.viewport().1.saturating_sub(2).max(1).cast_signed();
        let rows = if down { rows } else { -rows };
        self.scroll.y = (self.scroll.y + self.line_height() * rows as f32).max(Pixels::ZERO);
        self.vertical(rows, false, cx);
    }

    pub(super) fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.page(false, cx);
    }

    pub(super) fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.page(true, cx);
    }

    fn line_edge(&mut self, end: bool, select: bool, cx: &mut Context<Self>) {
        self.doc.goal_col = None;
        self.move_cursors(select, cx, |doc, _, sel| {
            if end {
                doc.buffer.line_end(doc.buffer.row(sel.head))
            } else {
                doc.smart_home(sel.head)
            }
        });
    }

    pub(super) fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.line_edge(false, false, cx);
    }

    pub(super) fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.line_edge(true, false, cx);
    }

    pub(super) fn select_to_home(
        &mut self,
        _: &SelectToHome,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.line_edge(false, true, cx);
    }

    pub(super) fn select_to_end(
        &mut self,
        _: &SelectToEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.line_edge(true, true, cx);
    }

    fn doc_edge(&mut self, end: bool, select: bool, cx: &mut Context<Self>) {
        self.doc.goal_col = None;
        if !select {
            self.doc.others.clear();
        }
        self.move_cursors(
            select,
            cx,
            |doc, _, _| if end { doc.buffer.len() } else { 0 },
        );
    }

    pub(super) fn move_to_doc_start(
        &mut self,
        _: &MoveToDocStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.doc_edge(false, false, cx);
    }

    pub(super) fn move_to_doc_end(
        &mut self,
        _: &MoveToDocEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.doc_edge(true, false, cx);
    }

    pub(super) fn select_to_doc_start(
        &mut self,
        _: &SelectToDocStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.doc_edge(false, true, cx);
    }

    pub(super) fn select_to_doc_end(
        &mut self,
        _: &SelectToDocEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.doc_edge(true, true, cx);
    }

    /// Selects the whole text; in Vim mode as a visual selection, as Cmd isn't a Vim key.
    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.doc.others.clear();
        let len = self.doc.buffer.len();
        match &mut self.vim {
            Some(vim) if len > 0 => {
                let last = self.doc.buffer.prev_char(len);
                vim.select(&mut self.doc, 0, last);
            }
            Some(_) => {}
            None => {
                self.doc.sel = Selection {
                    anchor: 0,
                    head: len,
                }
            }
        }
        self.restart_blink(cx);
    }

    /// Runs `f` at every cursor as one undo step.
    pub(super) fn edit_each(&mut self, cx: &mut Context<Self>, f: impl FnMut(&mut Doc)) {
        self.edit(cx, |doc| doc.each_cursor(f));
    }

    pub(super) fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        self.edit_each(cx, Doc::backspace);
    }

    pub(super) fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        self.edit_each(cx, Doc::delete);
    }

    pub(super) fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_each(cx, Doc::delete_word_back);
    }

    pub(super) fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        self.edit_each(cx, Doc::newline);
    }

    pub(super) fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        if self.vim.is_some() {
            self.feed(Input::Key(Key::Tab), cx);
        } else if !self.expand_snippet_at_cursor(cx) {
            self.edit_each(cx, Doc::tab);
        }
    }

    pub(super) fn outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        if self.vim.is_some() {
            if self.vim_inserting() {
                self.feed(Input::Key(Key::Ctrl('d')), cx);
            }
            return;
        }
        self.edit_each(cx, |doc| {
            let range = doc.sel.range();
            let rows = doc.buffer.row(range.start)..=doc.buffer.row(range.end);
            doc.indent_rows(rows, true);
        });
    }

    pub(super) fn toggle_comment(
        &mut self,
        _: &ToggleComment,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vim.is_some() && !self.vim_inserting() {
            self.feed_keys(if self.is_visual() { "gc" } else { "gcc" }, cx);
            return;
        }
        self.edit(cx, |doc| {
            let range = doc.sel.range();
            let last = if range.end > range.start && doc.buffer.char_before(range.end) == Some('\n')
            {
                doc.buffer.row(range.end - 1)
            } else {
                doc.buffer.row(range.end)
            };
            doc.toggle_comment(doc.buffer.row(range.start)..=last);
        });
    }

    pub(super) fn escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_completing() || self.is_picking_action() {
            self.cancel_completion(&CancelCompletion, window, cx);
            // As in Vim, the Escape that closes the menu leaves insert mode too.
            if !self.vim_inserting() {
                return;
            }
        }
        if self.hover.is_some() && self.hover_popup_active(window, cx) {
            self.hide_hover();
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }
        self.hide_hover();
        if self.vim.is_none() && self.signature.is_some() {
            self.hide_signature_help();
            cx.notify();
        } else if self.vim.is_none() && self.find.is_some() {
            self.close_find(&super::CloseFind, window, cx);
        } else if self.vim.is_some() {
            self.feed(Input::Key(Key::Esc), cx);
        } else if !self.doc.others.is_empty() {
            self.doc.others.clear();
            cx.notify();
        } else if !self.doc.sel.is_empty() {
            let head = self.doc.head();
            self.doc.set_cursor(head);
            self.cursors_moved(cx);
        } else {
            cx.propagate();
        }
    }

    pub(super) fn is_visual(&self) -> bool {
        self.mode().is_some_and(|mode| {
            matches!(
                mode,
                VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
            )
        })
    }

    fn copy_ranges(&self) -> Vec<Range<usize>> {
        let mut cursors: Vec<Selection> = std::iter::once(self.doc.sel)
            .chain(self.doc.others.iter().copied())
            .collect();
        cursors.sort_by_key(|sel| sel.range().start);
        cursors
            .into_iter()
            .map(|sel| {
                let range = sel.range();
                if range.is_empty() {
                    let row = self.doc.buffer.row(range.start);
                    self.doc.buffer.line_start(row)..self.doc.buffer.next_line_start(row)
                } else {
                    range
                }
            })
            .collect()
    }

    fn copied_text(&self) -> String {
        let ranges = self.copy_ranges();
        let pieces: Vec<&str> = ranges
            .iter()
            .map(|r| self.doc.buffer.slice(r.clone()))
            .collect();
        if pieces.len() == 1 {
            pieces[0].to_owned()
        } else {
            pieces
                .iter()
                .map(|piece| piece.strip_suffix('\n').unwrap_or(piece))
                .collect::<Vec<_>>()
                .join("\n")
        }
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.vim.is_some() {
            if self.is_visual() {
                self.feed_keys("\"+y", cx);
            }
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.copied_text()));
        let ranges = self.copy_ranges();
        self.flash_ranges(ranges, cx);
    }

    pub(super) fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if self.vim.is_some() {
            if self.is_visual() {
                self.feed_keys("\"+d", cx);
            }
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.copied_text()));
        self.edit_each(cx, |doc| {
            let range = doc.sel.range();
            let range = if range.is_empty() {
                let row = doc.buffer.row(range.start);
                doc.buffer.line_start(row)..doc.buffer.next_line_start(row)
            } else {
                range
            };
            doc.edit(range.clone(), "");
            doc.set_cursor(range.start);
        });
    }

    pub(super) fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let text = normalize(&text);
        if self.vim.is_some() {
            if self.vim_inserting() {
                self.feed(Input::Text(text), cx);
            } else {
                self.feed_keys(if self.is_visual() { "\"+p" } else { "\"+P" }, cx);
            }
            return;
        }
        // One line per cursor when the counts match (a multi-cursor copy).
        let cursors = self.doc.others.len() + 1;
        let lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        let mut order: Vec<usize> = std::iter::once(self.doc.sel.range().start)
            .chain(self.doc.others.iter().map(|s| s.range().start))
            .collect();
        order.sort_unstable();
        self.edit_each(cx, |doc| {
            let range = doc.sel.range();
            let piece = if cursors > 1 && lines.len() == cursors {
                let ix = order.partition_point(|&start| start < range.start);
                lines[ix.min(lines.len() - 1)].clone()
            } else {
                text.clone()
            };
            doc.edit(range.clone(), &piece);
            doc.set_cursor(range.start + piece.len());
        });
    }

    pub(super) fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.vim.is_some() && !self.vim_inserting() {
            self.feed_keys("u", cx);
        } else {
            self.edit(cx, |doc| {
                doc.undo();
            });
        }
    }

    pub(super) fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.vim.is_some() && !self.vim_inserting() {
            self.feed_keys("<C-r>", cx);
        } else {
            self.edit(cx, |doc| {
                doc.redo();
            });
        }
    }

    fn add_cursor(&mut self, above: bool, cx: &mut Context<Self>) {
        self.ensure_display();
        let heads = std::iter::once(self.doc.head()).chain(self.doc.others.iter().map(|s| s.head));
        let base = if above { heads.min() } else { heads.max() }.unwrap_or(0);
        let head = self.doc.head();
        let col = self
            .display
            .col_in_line(&self.doc, self.display.line_of(&self.doc, head), head);
        let delta = if above { -1 } else { 1 };
        let target = display_vertical(&self.doc, &self.display, base, delta, col);
        if self.display.line_of(&self.doc, target) != self.display.line_of(&self.doc, base) {
            let target = self.vim_caret(target);
            self.doc.others.push(Selection::caret(target));
        }
        self.cursors_moved(cx);
    }

    pub(super) fn add_cursor_above(
        &mut self,
        _: &AddCursorAbove,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_cursor(true, cx);
    }

    pub(super) fn add_cursor_below(
        &mut self,
        _: &AddCursorBelow,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_cursor(false, cx);
    }

    fn occurrence_needle(&mut self) -> Option<String> {
        if self.doc.sel.is_empty() {
            let word = self.doc.word_at(self.doc.head());
            if word.is_empty() {
                return None;
            }
            self.doc.sel = Selection {
                anchor: word.start,
                head: word.end,
            };
            return None;
        }
        Some(self.doc.buffer.slice(self.doc.sel.range()).to_owned())
    }

    /// Cmd/Ctrl+D: selects the word under the cursor, then each next occurrence as another cursor.
    pub(super) fn select_next_occurrence(
        &mut self,
        _: &SelectNextOccurrence,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vim.is_some() {
            return;
        }
        if let Some(needle) = self.occurrence_needle() {
            let text = self.doc.text();
            let taken: Vec<usize> = std::iter::once(self.doc.sel)
                .chain(self.doc.others.iter().copied())
                .map(|sel| sel.range().start)
                .collect();
            let after = taken.iter().copied().max().unwrap_or(0);
            let found = text[after..]
                .match_indices(&needle)
                .map(|(ix, _)| after + ix)
                .chain(text.match_indices(&needle).map(|(ix, _)| ix))
                .find(|start| !taken.contains(start));
            if let Some(start) = found {
                self.doc.others.push(self.doc.sel);
                self.doc.sel = Selection {
                    anchor: start,
                    head: start + needle.len(),
                };
            }
        }
        self.cursors_moved(cx);
    }

    /// Cmd/Ctrl+Shift+L: a cursor on every occurrence of the selection.
    pub(super) fn select_all_occurrences(
        &mut self,
        _: &SelectAllOccurrences,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vim.is_some() {
            return;
        }
        let needle = match self.occurrence_needle() {
            Some(needle) => needle,
            None if !self.doc.sel.is_empty() => {
                self.doc.buffer.slice(self.doc.sel.range()).to_owned()
            }
            None => return,
        };
        let primary = self.doc.sel.range().start;
        let found: Vec<Selection> = self
            .doc
            .text()
            .match_indices(&needle)
            .map(|(start, _)| Selection {
                anchor: start,
                head: start + needle.len(),
            })
            .collect();
        self.doc.others = found
            .into_iter()
            .filter(|sel| sel.anchor != primary)
            .collect();
        self.cursors_moved(cx);
    }

    fn fold_at_cursor(&mut self, closed: Option<bool>, cx: &mut Context<Self>) {
        let row = self.doc.buffer.row(self.doc.head());
        self.doc.set_fold_at(row, closed);
        self.cursor_out_of_folds();
        cx.notify();
    }

    /// Moves the cursor to the first line of a closed fold hiding it.
    pub(super) fn cursor_out_of_folds(&mut self) {
        let row = self.doc.buffer.row(self.doc.head());
        if let Some((start, _)) = self.doc.hidden_by(row) {
            self.doc.set_cursor(self.doc.buffer.first_non_blank(start));
        }
    }

    pub(super) fn fold(&mut self, _: &Fold, _: &mut Window, cx: &mut Context<Self>) {
        if self.vim.is_some() {
            self.feed_keys("zc", cx);
        } else {
            self.fold_at_cursor(Some(true), cx);
        }
    }

    pub(super) fn unfold(&mut self, _: &Unfold, _: &mut Window, cx: &mut Context<Self>) {
        if self.vim.is_some() {
            self.feed_keys("zo", cx);
        } else {
            self.fold_at_cursor(Some(false), cx);
        }
    }

    pub(super) fn fold_all(&mut self, _: &FoldAll, _: &mut Window, cx: &mut Context<Self>) {
        self.doc.set_all_folds(true);
        self.cursor_out_of_folds();
        cx.notify();
    }

    pub(super) fn unfold_all(&mut self, _: &UnfoldAll, _: &mut Window, cx: &mut Context<Self>) {
        self.doc.set_all_folds(false);
        cx.notify();
    }

    pub(super) fn trigger_completion(
        &mut self,
        _: &TriggerCompletion,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_completions(None, cx);
    }

    pub(super) fn completion_next(
        &mut self,
        _: &CompletionNext,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_picking_action() {
            self.move_code_action(1, cx);
        } else {
            self.move_completion(1, cx);
        }
    }

    /// Tab in the menu: expands a snippet whose whole trigger is before the cursor, otherwise the next item.
    pub(super) fn completion_tab(
        &mut self,
        _: &CompletionTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_picking_action() || !self.expand_snippet_at_cursor(cx) {
            self.completion_next(&CompletionNext, window, cx);
        }
    }

    pub(super) fn completion_prev(
        &mut self,
        _: &CompletionPrev,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_picking_action() {
            self.move_code_action(-1, cx);
        } else {
            self.move_completion(-1, cx);
        }
    }

    pub(super) fn confirm_completion(
        &mut self,
        _: &ConfirmCompletion,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_picking_action() {
            self.choose_code_action(cx);
        } else {
            self.accept_completion(cx);
        }
    }

    pub(super) fn cancel_completion(
        &mut self,
        _: &CancelCompletion,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_code_actions();
        self.hide_completions();
        cx.notify();
    }

    pub(super) fn go_to_definition(
        &mut self,
        _: &GoToDefinition,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = self.cursor_lsp_position();
        cx.emit(EditorEvent::DefinitionRequested { position });
    }

    pub(super) fn rename_action(
        &mut self,
        _: &Rename,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_rename(window, cx);
    }

    pub(super) fn code_actions_action(
        &mut self,
        _: &CodeActions,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_code_actions(cx);
    }

    pub(super) fn format_action(
        &mut self,
        _: &FormatDocument,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_format(cx);
    }

    pub(super) fn run_action(&mut self, _: &RunStatement, _: &mut Window, cx: &mut Context<Self>) {
        self.request_run(cx);
    }

    pub(super) fn signature_help_action(
        &mut self,
        _: &ShowSignatureHelp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_signature_help(None, cx);
    }

    pub(super) fn hover(&mut self, _: &Hover, _: &mut Window, cx: &mut Context<Self>) {
        let head = self.doc.head();
        self.hover_at(head, cx);
    }

    fn jump_to_diagnostic(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.vim.is_some() {
            self.feed_keys(if forward { "]d" } else { "[d" }, cx);
            return;
        }
        if let Some(at) = self.next_diagnostic(self.doc.head(), forward) {
            self.doc.others.clear();
            self.doc.set_cursor(at);
            self.doc.reveal(at);
            self.cursors_moved(cx);
            self.hover_at(at, cx);
        }
    }

    pub(super) fn next_diagnostic_action(
        &mut self,
        _: &NextDiagnostic,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.jump_to_diagnostic(true, cx);
    }

    pub(super) fn prev_diagnostic_action(
        &mut self,
        _: &PrevDiagnostic,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.jump_to_diagnostic(false, cx);
    }
}
