//! Keyboard actions, Markdown shortcuts and the clipboard.

use gpui::{ClipboardItem, Context, Window, point, px};

use super::{
    Backspace, BlockKind, BulletList, CLIPBOARD_TAG, CodeBlock, Copy, Cut, Delete, DeleteWordLeft,
    DeleteWordRight, DocEnd, DocStart, Down, End, Enter, Heading1, Heading2, Heading3, Home,
    Indent, InlineStyle, Left, LineBreak, Mark, NumberedList, Outdent, Paragraph, Paste, Pos,
    Quote, Redo, RichDocument, RichTextEditor, Right, RowLayout, SelectAll, SelectDown, SelectLeft,
    SelectRight, SelectToDocEnd, SelectToDocStart, SelectToEnd, SelectToHome, SelectUp,
    SelectWordLeft, SelectWordRight, Selection, ShowCharacterPalette, TodoList, ToggleBold,
    ToggleChecked, ToggleCode, ToggleItalic, ToggleStrike, ToggleUnderline, Undo, Up, WordLeft,
    WordRight,
    doc::{Block, EditKind},
};
use crate::components::input::text;

#[derive(Clone, Copy)]
enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    Home,
    End,
    DocStart,
    DocEnd,
}

impl RichTextEditor {
    fn target(&mut self, motion: Motion) -> Pos {
        let head = self.selection.head;
        let blocks = self.doc.blocks();
        let block = &blocks[head.block];
        match motion {
            Motion::Left if head.offset > 0 => {
                Pos::new(head.block, text::prev_grapheme(&block.text, head.offset))
            }
            Motion::Left if head.block > 0 => {
                Pos::new(head.block - 1, blocks[head.block - 1].text.len())
            }
            Motion::Right if head.offset < block.text.len() => {
                Pos::new(head.block, text::next_grapheme(&block.text, head.offset))
            }
            Motion::Right if head.block + 1 < blocks.len() => Pos::new(head.block + 1, 0),
            Motion::WordLeft if head.offset > 0 => {
                Pos::new(head.block, text::prev_word(&block.text, head.offset))
            }
            Motion::WordRight if head.offset < block.text.len() => {
                Pos::new(head.block, text::next_word(&block.text, head.offset))
            }
            Motion::WordLeft => self.target(Motion::Left),
            Motion::WordRight => self.target(Motion::Right),
            Motion::Home => self.visual_line_edge(head, false).unwrap_or(Pos::new(
                head.block,
                text::line_start(&block.text, head.offset),
            )),
            Motion::End => self.visual_line_edge(head, true).unwrap_or(Pos::new(
                head.block,
                text::line_end(&block.text, head.offset),
            )),
            Motion::DocStart => Pos::default(),
            Motion::DocEnd => self.doc.end(),
            Motion::Up => self.vertical(head, false),
            Motion::Down => self.vertical(head, true),
            Motion::Left | Motion::Right => head,
        }
    }

    fn visual_line_edge(&self, pos: Pos, end: bool) -> Option<Pos> {
        let Some(RowLayout::Text(layout)) = self.row(pos.block) else {
            return None;
        };
        let at = layout.position_for_index(pos.offset)?;
        let bounds = layout.bounds();
        let y = at.y + layout.line_height() / 2.;
        let x = if end {
            bounds.right() + px(1000.)
        } else {
            bounds.left() - px(1.)
        };
        let ix = layout
            .index_for_position(point(x, y))
            .unwrap_or_else(|ix| ix);
        Some(self.doc.clamp(Pos::new(pos.block, ix)))
    }

    fn vertical(&mut self, head: Pos, down: bool) -> Pos {
        let last = self.doc.blocks().len() - 1;
        let Some(RowLayout::Text(layout)) = self.row(head.block) else {
            // A divider (or not painted yet): step to the neighbor block.
            return match (down, head.block) {
                (false, 0) => Pos::default(),
                (false, b) => Pos::new(b - 1, 0),
                (true, b) if b == last => self.doc.end(),
                (true, b) => Pos::new(b + 1, 0),
            };
        };
        let Some(at) = layout.position_for_index(head.offset) else {
            return head;
        };
        let x = *self.goal_x.get_or_insert(at.x);
        let line = layout.line_height();
        let bounds = layout.bounds();
        let y = if down {
            at.y + line * 1.5
        } else {
            at.y - line / 2.
        };
        if y > bounds.top() && y < bounds.bottom() {
            let ix = layout
                .index_for_position(point(x, y))
                .unwrap_or_else(|ix| ix);
            return self.doc.clamp(Pos::new(head.block, ix));
        }
        let next = if down {
            if head.block == last {
                return self.doc.end();
            }
            head.block + 1
        } else {
            if head.block == 0 {
                return Pos::default();
            }
            head.block - 1
        };
        match self.row(next) {
            Some(RowLayout::Text(layout)) => {
                let bounds = layout.bounds();
                let half = layout.line_height() / 2.;
                let y = if down {
                    bounds.top() + half
                } else {
                    bounds.bottom() - half
                };
                let ix = layout
                    .index_for_position(point(x, y))
                    .unwrap_or_else(|ix| ix);
                self.doc.clamp(Pos::new(next, ix))
            }
            _ => Pos::new(next, 0),
        }
    }

    fn move_to(&mut self, motion: Motion, extend: bool, cx: &mut Context<Self>) {
        let vertical = matches!(motion, Motion::Up | Motion::Down);
        if !vertical {
            self.goal_x = None;
        }
        let range = self.selection.range();
        // An arrow with a selection collapses it to that side.
        let pos = match motion {
            Motion::Left if !extend && !range.is_empty() => range.start,
            Motion::Right if !extend && !range.is_empty() => range.end,
            _ => self.target(motion),
        };
        let goal = self.goal_x;
        self.selection = if extend {
            Selection {
                anchor: self.selection.anchor,
                head: pos,
            }
        } else {
            Selection::caret(pos)
        };
        self.after_move(cx);
        if vertical {
            self.goal_x = goal;
        }
    }

    pub(super) fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::Left, false, cx);
    }
    pub(super) fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::Right, false, cx);
    }
    pub(super) fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::WordLeft, false, cx);
    }
    pub(super) fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::WordRight, false, cx);
    }
    pub(super) fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::Up, false, cx);
    }
    pub(super) fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::Down, false, cx);
    }
    pub(super) fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::Home, false, cx);
    }
    pub(super) fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::End, false, cx);
    }
    pub(super) fn doc_start(&mut self, _: &DocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::DocStart, false, cx);
    }
    pub(super) fn doc_end(&mut self, _: &DocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::DocEnd, false, cx);
    }
    pub(super) fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::Left, true, cx);
    }
    pub(super) fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::Right, true, cx);
    }
    pub(super) fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(Motion::WordLeft, true, cx);
    }
    pub(super) fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(Motion::WordRight, true, cx);
    }
    pub(super) fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::Up, true, cx);
    }
    pub(super) fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(Motion::Down, true, cx);
    }
    pub(super) fn select_to_home(
        &mut self,
        _: &SelectToHome,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(Motion::Home, true, cx);
    }
    pub(super) fn select_to_end(
        &mut self,
        _: &SelectToEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(Motion::End, true, cx);
    }
    pub(super) fn select_to_doc_start(
        &mut self,
        _: &SelectToDocStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(Motion::DocStart, true, cx);
    }
    pub(super) fn select_to_doc_end(
        &mut self,
        _: &SelectToDocEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(Motion::DocEnd, true, cx);
    }
    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selection = Selection {
            anchor: Pos::default(),
            head: self.doc.end(),
        };
        self.after_move(cx);
    }

    pub(super) fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            self.replace_selection("", EditKind::Other, cx);
            return;
        }
        let head = self.selection.head;
        let block = &self.doc.blocks()[head.block];
        let (kind, indent) = (block.kind, block.indent);
        if kind == BlockKind::Divider {
            self.edit(EditKind::Other, cx, |this| {
                let prev = head.block.saturating_sub(1);
                let pos = this.doc.remove_block(head.block);
                if head.block > 0 {
                    Selection::caret(Pos::new(prev, this.doc.blocks()[prev].text.len()))
                } else {
                    Selection::caret(pos)
                }
            });
        } else if head.offset > 0 {
            let start = text::prev_grapheme(&block.text, head.offset);
            self.edit(EditKind::Typing, cx, |this| {
                Selection::caret(this.doc.delete(Pos::new(head.block, start)..head))
            });
        } else if kind.is_list() && indent > 0 {
            /*
             * At a list item's start: outdent, then turn into a paragraph,
             * then join (like Notion and Google Docs).
             */
            self.edit(EditKind::Other, cx, |this| {
                this.doc.indent(head.block..head.block + 1, -1);
                this.selection
            });
        } else if kind != BlockKind::Paragraph {
            self.edit(EditKind::Other, cx, |this| {
                this.doc
                    .set_kind(head.block..head.block + 1, BlockKind::Paragraph);
                this.selection
            });
        } else if head.block > 0 {
            self.edit(EditKind::Other, cx, |this| {
                Selection::caret(this.doc.join_backward(head.block))
            });
        }
    }

    pub(super) fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            self.replace_selection("", EditKind::Other, cx);
            return;
        }
        let head = self.selection.head;
        let blocks = self.doc.blocks();
        let block = &blocks[head.block];
        if block.kind == BlockKind::Divider {
            self.edit(EditKind::Other, cx, |this| {
                Selection::caret(this.doc.remove_block(head.block))
            });
        } else if head.offset < block.text.len() {
            let end = text::next_grapheme(&block.text, head.offset);
            self.edit(EditKind::Other, cx, |this| {
                Selection::caret(this.doc.delete(head..Pos::new(head.block, end)))
            });
        } else if head.block + 1 < blocks.len() {
            self.edit(EditKind::Other, cx, |this| {
                if this.doc.blocks()[head.block + 1].kind == BlockKind::Divider {
                    this.doc.remove_block(head.block + 1);
                    return Selection::caret(head);
                }
                Selection::caret(this.doc.join_backward(head.block + 1))
            });
        }
    }

    pub(super) fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selection.is_empty() && self.selection.head.offset > 0 {
            self.selection.head = self.target(Motion::WordLeft);
        }
        self.backspace(&Backspace, window, cx);
    }

    pub(super) fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let head = self.selection.head;
        if self.selection.is_empty() && head.offset < self.doc.blocks()[head.block].text.len() {
            self.selection.head = self.target(Motion::WordRight);
        }
        self.delete(&Delete, window, cx);
    }

    pub(super) fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if !self.selection.is_empty() {
            self.replace_selection("", EditKind::Other, cx);
        }
        let head = self.selection.head;
        let block = &self.doc.blocks()[head.block];
        let (kind, indent) = (block.kind, block.indent);
        let empty = block.text.is_empty();
        if kind == BlockKind::Code {
            // Enter on an empty last line leaves the code block.
            if head.offset == block.text.len() && block.text.ends_with('\n') {
                self.edit(EditKind::Other, cx, |this| {
                    let trimmed = Pos::new(head.block, head.offset - 1);
                    this.doc.delete(trimmed..head);
                    this.doc.insert_block(head.block + 1, Block::default());
                    Selection::caret(Pos::new(head.block + 1, 0))
                });
            } else {
                self.replace_selection("\n", EditKind::Other, cx);
            }
            return;
        }
        if empty && kind.is_list() && indent > 0 {
            self.edit(EditKind::Other, cx, |this| {
                this.doc.indent(head.block..head.block + 1, -1);
                this.selection
            });
        } else if empty && !matches!(kind, BlockKind::Paragraph | BlockKind::Divider) {
            self.edit(EditKind::Other, cx, |this| {
                this.doc
                    .set_kind(head.block..head.block + 1, BlockKind::Paragraph);
                this.selection
            });
        } else {
            let style = self.caret_style();
            self.edit(EditKind::Other, cx, |this| {
                Selection::caret(this.doc.split(head))
            });
            // Formatting toggled at the end of a line carries on.
            if style != self.caret_style() {
                self.typing_style = Some(InlineStyle {
                    link: None,
                    ..style
                });
            }
        }
    }

    pub(super) fn line_break(&mut self, _: &LineBreak, _: &mut Window, cx: &mut Context<Self>) {
        if self.current_kind() == BlockKind::Divider {
            return;
        }
        let style = self.caret_style();
        self.edit(EditKind::Other, cx, |this| {
            let start = this.doc.delete(this.selection.range());
            let block = this.doc.block_mut(start.block);
            let style = if block.kind.is_plain() {
                InlineStyle::default()
            } else {
                style
            };
            block.insert(start.offset, "\n", style);
            Selection::caret(Pos::new(start.block, start.offset + 1))
        });
    }

    pub(super) fn indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        self.shift_indent(1, window, cx);
    }

    pub(super) fn outdent(&mut self, _: &Outdent, window: &mut Window, cx: &mut Context<Self>) {
        self.shift_indent(-1, window, cx);
    }

    fn shift_indent(&mut self, delta: i8, _: &mut Window, cx: &mut Context<Self>) {
        let blocks = self.selected_blocks();
        let lists = self.doc.blocks()[blocks.clone()]
            .iter()
            .any(|block| block.kind.is_list());
        if self.read_only || !lists {
            if delta > 0 && !self.read_only && self.current_kind() == BlockKind::Code {
                self.replace_selection("    ", EditKind::Typing, cx);
                return;
            }
            // Let Tab move focus on (Root's Tab navigation).
            cx.propagate();
            return;
        }
        self.edit(EditKind::Other, cx, |this| {
            this.doc.indent(blocks, delta);
            this.selection
        });
    }

    /// Sets (or toggles back to paragraphs) the kind of the selected blocks.
    pub fn toggle_block_kind(&mut self, kind: BlockKind, cx: &mut Context<Self>) {
        let blocks = self.selected_blocks();
        if kind == BlockKind::Divider {
            let after = blocks.end - 1;
            self.edit(EditKind::Other, cx, |this| {
                Selection::caret(this.doc.insert_divider(after))
            });
            return;
        }
        self.edit(EditKind::Other, cx, |this| {
            if kind == BlockKind::Paragraph {
                this.doc.set_kind(blocks, kind);
            } else {
                this.doc.toggle_kind(blocks, kind);
            }
            let anchor = this.doc.clamp(this.selection.anchor);
            let head = this.doc.clamp(this.selection.head);
            Selection { anchor, head }
        });
    }

    pub(super) fn paragraph(&mut self, _: &Paragraph, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_block_kind(BlockKind::Paragraph, cx);
    }
    pub(super) fn heading1(&mut self, _: &Heading1, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_block_kind(BlockKind::Heading(1), cx);
    }
    pub(super) fn heading2(&mut self, _: &Heading2, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_block_kind(BlockKind::Heading(2), cx);
    }
    pub(super) fn heading3(&mut self, _: &Heading3, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_block_kind(BlockKind::Heading(3), cx);
    }
    pub(super) fn bullet_list(&mut self, _: &BulletList, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_block_kind(BlockKind::Bullet, cx);
    }
    pub(super) fn numbered_list(
        &mut self,
        _: &NumberedList,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_block_kind(BlockKind::Numbered, cx);
    }
    pub(super) fn todo_list(&mut self, _: &TodoList, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_block_kind(BlockKind::Todo { checked: false }, cx);
    }
    pub(super) fn quote(&mut self, _: &Quote, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_block_kind(BlockKind::Quote, cx);
    }
    pub(super) fn code_block(&mut self, _: &CodeBlock, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_block_kind(BlockKind::Code, cx);
    }

    /// Ticks or unticks checklist item `ix`.
    pub fn toggle_checked_at(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.read_only || ix >= self.doc.blocks().len() {
            return;
        }
        self.edit(EditKind::Other, cx, |this| {
            let block = this.doc.block_mut(ix);
            if let BlockKind::Todo { checked } = block.kind {
                block.kind = BlockKind::Todo { checked: !checked };
            }
            this.selection
        });
    }

    pub(super) fn toggle_checked(
        &mut self,
        _: &ToggleChecked,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blocks = self.selected_blocks();
        let all = self.doc.blocks()[blocks.clone()]
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Todo { .. }))
            .all(|block| block.kind == BlockKind::Todo { checked: true });
        self.edit(EditKind::Other, cx, |this| {
            for ix in blocks {
                let block = this.doc.block_mut(ix);
                if let BlockKind::Todo { .. } = block.kind {
                    block.kind = BlockKind::Todo { checked: !all };
                }
            }
            this.selection
        });
    }

    /**
     * Toggles a mark on the selection, or for the next typed text when
     * nothing is selected.
     */
    pub fn toggle_mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let range = self.selection.range();
        if range.is_empty() {
            let style = self.caret_style();
            let on = !style.has(mark);
            self.typing_style = Some(style.with(mark, on));
            cx.notify();
            return;
        }
        self.edit(EditKind::Other, cx, |this| {
            this.doc.toggle_mark(&range, mark);
            this.selection
        });
    }

    pub(super) fn toggle_bold(&mut self, _: &ToggleBold, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_mark(Mark::Bold, cx);
    }
    pub(super) fn toggle_italic(
        &mut self,
        _: &ToggleItalic,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_mark(Mark::Italic, cx);
    }
    pub(super) fn toggle_underline(
        &mut self,
        _: &ToggleUnderline,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_mark(Mark::Underline, cx);
    }
    pub(super) fn toggle_strike(
        &mut self,
        _: &ToggleStrike,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_mark(Mark::Strike, cx);
    }
    pub(super) fn toggle_code(&mut self, _: &ToggleCode, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_mark(Mark::Code, cx);
    }

    /// Types text at the caret, running the Markdown shortcuts.
    pub(super) fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.replace_selection(text, EditKind::Typing, cx);
        if text.chars().count() == 1 {
            self.markdown_shortcuts(cx);
        }
    }

    fn markdown_shortcuts(&mut self, cx: &mut Context<Self>) {
        let head = self.selection.head;
        let block = &self.doc.blocks()[head.block];
        if block.kind == BlockKind::Code {
            return;
        }
        let before = &block.text[..head.offset];
        if (block.kind == BlockKind::Paragraph || block.kind.is_list())
            && let Some(kind) = block_shortcut(before, block.kind)
        {
            let prefix = before.len();
            self.edit(EditKind::Other, cx, |this| {
                this.doc
                    .delete(Pos::new(head.block, 0)..Pos::new(head.block, prefix));
                if kind == BlockKind::Divider {
                    // The divider goes before the rest of the line.
                    this.doc
                        .set_kind(head.block..head.block + 1, BlockKind::Paragraph);
                    this.doc
                        .insert_block(head.block, Block::new(BlockKind::Divider, ""));
                    return Selection::caret(Pos::new(head.block + 1, 0));
                }
                this.doc.set_kind(head.block..head.block + 1, kind);
                Selection::caret(Pos::new(head.block, 0))
            });
            return;
        }
        if let Some((open, close, mark)) = inline_shortcut(before) {
            let base = self.doc.blocks()[head.block].style_at(open.start);
            self.edit(EditKind::Other, cx, |this| {
                let b = head.block;
                // Close marker first so the open marker's offsets hold.
                this.doc
                    .delete(Pos::new(b, close.start)..Pos::new(b, close.end));
                this.doc
                    .delete(Pos::new(b, open.start)..Pos::new(b, open.end));
                let end = close.start - open.len();
                let range = Pos::new(b, open.start)..Pos::new(b, end);
                this.doc.set_mark(&range, mark, true);
                Selection::caret(Pos::new(b, end))
            });
            // Text typed next doesn't continue the mark.
            self.typing_style = Some(base);
        }
    }

    pub(super) fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(snapshot) = self.history.undo(self.snapshot()) {
            self.doc = snapshot.doc;
            self.selection = snapshot.selection;
            self.marked = None;
            self.typing_style = None;
            self.restart_blink(cx);
            cx.emit(super::RichTextEvent::Change);
        }
    }

    pub(super) fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(snapshot) = self.history.redo(self.snapshot()) {
            self.doc = snapshot.doc;
            self.selection = snapshot.selection;
            self.marked = None;
            self.typing_style = None;
            self.restart_blink(cx);
            cx.emit(super::RichTextEvent::Change);
        }
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection.range();
        if range.is_empty() {
            return;
        }
        let fragment = self.doc.fragment(&range);
        cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(
            fragment.plain_text(),
            format!("{CLIPBOARD_TAG}{}", fragment.to_markdown()),
        ));
    }

    pub(super) fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        self.copy(&Copy, window, cx);
        self.replace_selection("", EditKind::Other, cx);
    }

    pub(super) fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let rich = item.entries().iter().find_map(|entry| match entry {
            gpui::ClipboardEntry::String(string) => string
                .metadata
                .as_deref()
                .and_then(|meta| meta.strip_prefix(CLIPBOARD_TAG))
                .map(RichDocument::from_markdown),
            _ => None,
        });
        match rich {
            Some(fragment) => self.edit(EditKind::Other, cx, |this| {
                let start = this.doc.delete(this.selection.range());
                Selection::caret(this.doc.insert_fragment(start, &fragment))
            }),
            None => {
                if let Some(text) = item.text() {
                    let text = text.replace("\r\n", "\n");
                    self.replace_selection(&text, EditKind::Other, cx);
                }
            }
        }
    }

    pub(super) fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    /// Selects the word at `pos` (double-click).
    pub(super) fn word_selection(&self, pos: Pos) -> Selection {
        let block = &self.doc.blocks()[pos.block];
        let range = text::word_range(&block.text, pos.offset);
        Selection {
            anchor: Pos::new(pos.block, range.start),
            head: Pos::new(pos.block, range.end),
        }
    }

    /// Selects the whole block at `pos` (triple-click).
    pub(super) fn block_selection(&self, pos: Pos) -> Selection {
        let len = self.doc.blocks()[pos.block].text.len();
        Selection {
            anchor: Pos::new(pos.block, 0),
            head: Pos::new(pos.block, len),
        }
    }
}

/// `before` is the text before the caret, ending with the typed character.
fn block_shortcut(before: &str, kind: BlockKind) -> Option<BlockKind> {
    let list = kind.is_list();
    Some(match before {
        "# " if !list => BlockKind::Heading(1),
        "## " if !list => BlockKind::Heading(2),
        "### " if !list => BlockKind::Heading(3),
        // List markers also switch a list item's kind (keeping its depth).
        "- " | "* " | "+ " => BlockKind::Bullet,
        "[] " | "[ ] " => BlockKind::Todo { checked: false },
        "[x] " => BlockKind::Todo { checked: true },
        "> " if !list => BlockKind::Quote,
        "```" if !list => BlockKind::Code,
        "---" if !list => BlockKind::Divider,
        _ if before.len() >= 3 && before.ends_with(". ") => {
            let digits = &before[..before.len() - 2];
            if !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            BlockKind::Numbered
        }
        _ => return None,
    })
}

/**
 * A closed inline marker pair right before the caret: the opening and
 * closing marker ranges and the mark they mean.
 */
fn inline_shortcut(before: &str) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>, Mark)> {
    const MARKERS: [(&str, Mark); 6] = [
        ("**", Mark::Bold),
        ("__", Mark::Bold),
        ("~~", Mark::Strike),
        ("`", Mark::Code),
        ("*", Mark::Italic),
        ("_", Mark::Italic),
    ];
    for (marker, mark) in MARKERS {
        let Some(head) = before.strip_suffix(marker) else {
            continue;
        };
        // A single `*` right after another belongs to `**`.
        if marker.len() == 1 && head.ends_with(marker) {
            continue;
        }
        let Some(open) = head.rfind(marker) else {
            continue;
        };
        if marker.len() == 1 && open > 0 && head[..open].ends_with(marker) {
            continue;
        }
        let content = &head[open + marker.len()..];
        if content.is_empty()
            || content.starts_with(char::is_whitespace)
            || content.ends_with(char::is_whitespace)
        {
            continue;
        }
        // `snake_case`: an underscore inside a word isn't a marker.
        if marker.starts_with('_')
            && head[..open]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
        {
            continue;
        }
        let close = head.len()..before.len();
        return Some((open..open + marker.len(), close, mark));
    }
    None
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    #[test]
    fn block_prefixes() {
        assert_eq!(
            block_shortcut("# ", BlockKind::Paragraph),
            Some(BlockKind::Heading(1))
        );
        assert_eq!(
            block_shortcut("12. ", BlockKind::Paragraph),
            Some(BlockKind::Numbered)
        );
        assert_eq!(block_shortcut("a. ", BlockKind::Paragraph), None);
        assert_eq!(
            block_shortcut("[] ", BlockKind::Bullet),
            Some(BlockKind::Todo { checked: false })
        );
        assert_eq!(block_shortcut("# ", BlockKind::Bullet), None);
        assert_eq!(
            block_shortcut("1. ", BlockKind::Bullet),
            Some(BlockKind::Numbered)
        );
    }

    #[test]
    fn inline_markers() {
        assert_eq!(inline_shortcut("a **b**"), Some((2..4, 5..7, Mark::Bold)));
        assert_eq!(inline_shortcut("a *b*"), Some((2..3, 4..5, Mark::Italic)));
        assert_eq!(inline_shortcut("x `y`"), Some((2..3, 4..5, Mark::Code)));
        assert_eq!(inline_shortcut("a ** b**"), None);
        assert_eq!(inline_shortcut("snake_case_"), None);
        assert_eq!(inline_shortcut("**b*"), None);
    }
}
