/*!
 * The rich-text document model, free of GPUI views.
 *
 * A [`RichDocument`] is a list of [`Block`]s (paragraphs, headings, list
 * items, quotes, code blocks, dividers), never empty. A block's text is
 * styled by [`Span`]s: runs that cover the text exactly, each with one
 * [`InlineStyle`], kept merged (no empty spans, no two equal neighbors).
 * Positions are a block index plus a byte offset into that block's text.
 */

use std::ops::Range;

use gpui::SharedString;

/// Inline formatting of a run of text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[allow(clippy::struct_excessive_bools)] // Independent marks.
pub struct InlineStyle {
    /// Bold weight.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// Underlined.
    pub underline: bool,
    /// Struck through.
    pub strike: bool,
    /// Inline code (muted background).
    pub code: bool,
    /// Link target.
    pub link: Option<SharedString>,
}

impl InlineStyle {
    /// Whether the mark is on.
    #[must_use]
    pub fn has(&self, mark: Mark) -> bool {
        match mark {
            Mark::Bold => self.bold,
            Mark::Italic => self.italic,
            Mark::Underline => self.underline,
            Mark::Strike => self.strike,
            Mark::Code => self.code,
        }
    }

    /// Turns a mark on or off.
    pub fn set(&mut self, mark: Mark, on: bool) {
        match mark {
            Mark::Bold => self.bold = on,
            Mark::Italic => self.italic = on,
            Mark::Underline => self.underline = on,
            Mark::Strike => self.strike = on,
            Mark::Code => self.code = on,
        }
    }

    /// The same style with the mark set.
    #[must_use]
    pub fn with(mut self, mark: Mark, on: bool) -> Self {
        self.set(mark, on);
        self
    }
}

/// A toggleable inline mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    /// Bold weight.
    Bold,
    /// Italic.
    Italic,
    /// Underline.
    Underline,
    /// Strikethrough.
    Strike,
    /// Inline code.
    Code,
}

impl Mark {
    /// Every mark, in toolbar order.
    pub const ALL: [Self; 5] = [
        Self::Bold,
        Self::Italic,
        Self::Underline,
        Self::Strike,
        Self::Code,
    ];
}

/// A run of text with one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// Length in bytes.
    pub len: usize,
    /// Its style.
    pub style: InlineStyle,
}

/// What a block is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum BlockKind {
    /// Body text.
    #[default]
    Paragraph,
    /// Heading level 1 to 3.
    Heading(u8),
    /// Bulleted list item.
    Bullet,
    /// Numbered list item (numbers are counted, not stored).
    Numbered,
    /// Checklist item.
    Todo {
        /// Whether it is ticked.
        checked: bool,
    },
    /// Block quote.
    Quote,
    /// Code block: plain text, newlines kept.
    Code,
    /// Horizontal rule; holds no text.
    Divider,
}

impl BlockKind {
    /// Bulleted, numbered or checklist item.
    #[must_use]
    pub fn is_list(self) -> bool {
        matches!(self, Self::Bullet | Self::Numbered | Self::Todo { .. })
    }

    /// Whether the kind ignores inline styles.
    #[must_use]
    pub fn is_plain(self) -> bool {
        matches!(self, Self::Code | Self::Divider)
    }

    /// Same kind, ignoring a checklist item's tick.
    #[must_use]
    pub fn same_kind(self, other: Self) -> bool {
        match (self, other) {
            (Self::Todo { .. }, Self::Todo { .. }) => true,
            _ => self == other,
        }
    }

    /// The kind of the block Enter creates after this one.
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Bullet | Self::Numbered | Self::Code => self,
            Self::Todo { .. } => Self::Todo { checked: false },
            _ => Self::Paragraph,
        }
    }
}

/// Deepest list nesting.
pub const MAX_INDENT: u8 = 6;

/// One block of the document.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Block {
    /// What it is.
    pub kind: BlockKind,
    /// List nesting depth (0 for top level); only list items use it.
    pub indent: u8,
    /// Its text. `\n` is a line break inside the block.
    pub text: String,
    /// Styled runs covering `text`.
    pub spans: Vec<Span>,
    /// The number a numbered list starts at, on its first item; `None` is 1.
    pub start: Option<usize>,
}

impl Block {
    /// A block of unstyled text.
    #[must_use]
    pub fn new(kind: BlockKind, text: impl Into<String>) -> Self {
        let text = if kind == BlockKind::Divider {
            String::new()
        } else {
            text.into()
        };
        let spans = if text.is_empty() {
            Vec::new()
        } else {
            vec![Span {
                len: text.len(),
                style: InlineStyle::default(),
            }]
        };
        Self {
            kind,
            indent: 0,
            text,
            spans,
            start: None,
        }
    }

    /// A block built from styled pieces.
    #[must_use]
    pub fn styled(
        kind: BlockKind,
        pieces: impl IntoIterator<Item = (String, InlineStyle)>,
    ) -> Self {
        let mut block = Self::new(kind, "");
        for (text, style) in pieces {
            block.spans.push(Span {
                len: text.len(),
                style,
            });
            block.text.push_str(&text);
        }
        block.normalize();
        block
    }

    /// Sets the list nesting depth.
    #[must_use]
    pub fn indented(mut self, indent: u8) -> Self {
        self.indent = indent.min(MAX_INDENT);
        self
    }

    /// Each span with its byte range.
    pub fn runs(&self) -> impl Iterator<Item = (Range<usize>, &InlineStyle)> {
        let mut start = 0;
        self.spans.iter().map(move |span| {
            let range = start..start + span.len;
            start += span.len;
            (range, &span.style)
        })
    }

    /**
     * The style typing at `offset` continues: the character before it
     * (after it at the start). Links don't continue past their end.
     */
    #[must_use]
    pub fn style_at(&self, offset: usize) -> InlineStyle {
        if self.kind.is_plain() {
            return InlineStyle::default();
        }
        let mut before = None;
        let mut after = None;
        for (range, style) in self.runs() {
            if range.start < offset && offset <= range.end {
                before = Some(style);
            }
            if range.start <= offset && offset < range.end && after.is_none() {
                after = Some(style);
            }
        }
        match (before, after) {
            (Some(before), after) => {
                let mut style = before.clone();
                if after.is_none_or(|after| after.link != style.link) {
                    style.link = None;
                }
                style
            }
            (None, Some(after)) => InlineStyle {
                link: None,
                ..after.clone()
            },
            (None, None) => InlineStyle::default(),
        }
    }

    fn normalize(&mut self) {
        if self.kind.is_plain() {
            self.spans = if self.text.is_empty() {
                Vec::new()
            } else {
                vec![Span {
                    len: self.text.len(),
                    style: InlineStyle::default(),
                }]
            };
            return;
        }
        let mut merged: Vec<Span> = Vec::with_capacity(self.spans.len());
        for span in self.spans.drain(..) {
            if span.len == 0 {
                continue;
            }
            match merged.last_mut() {
                Some(last) if last.style == span.style => last.len += span.len,
                _ => merged.push(span),
            }
        }
        self.spans = merged;
        debug_assert_eq!(
            self.spans.iter().map(|span| span.len).sum::<usize>(),
            self.text.len()
        );
    }

    /**
     * Makes `offset` a span boundary; returns the index of the span that
     * starts there (`spans.len()` at the end).
     */
    fn split_span_at(&mut self, offset: usize) -> usize {
        let mut start = 0;
        for ix in 0..self.spans.len() {
            let len = self.spans[ix].len;
            if offset == start {
                return ix;
            }
            if offset < start + len {
                let head = offset - start;
                let style = self.spans[ix].style.clone();
                self.spans[ix].len = head;
                self.spans.insert(
                    ix + 1,
                    Span {
                        len: len - head,
                        style,
                    },
                );
                return ix + 1;
            }
            start += len;
        }
        self.spans.len()
    }

    /// Inserts styled text.
    pub(crate) fn insert(&mut self, offset: usize, text: &str, style: InlineStyle) {
        if text.is_empty() {
            return;
        }
        let ix = self.split_span_at(offset);
        self.spans.insert(
            ix,
            Span {
                len: text.len(),
                style,
            },
        );
        self.text.insert_str(offset, text);
        self.normalize();
    }

    /// Removes a byte range.
    pub(crate) fn remove(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let start = self.split_span_at(range.start);
        let end = self.split_span_at(range.end);
        self.spans.drain(start..end);
        self.text.replace_range(range, "");
        self.normalize();
    }

    fn split_off(&mut self, offset: usize) -> (String, Vec<Span>) {
        let ix = self.split_span_at(offset);
        let spans = self.spans.split_off(ix);
        let text = self.text.split_off(offset);
        self.normalize();
        (text, spans)
    }

    fn append(&mut self, text: &str, spans: Vec<Span>) {
        self.text.push_str(text);
        self.spans.extend(spans);
        self.normalize();
    }

    fn restyle(&mut self, range: Range<usize>, mut change: impl FnMut(&mut InlineStyle)) {
        if range.is_empty() || self.kind.is_plain() {
            return;
        }
        let start = self.split_span_at(range.start);
        let end = self.split_span_at(range.end);
        for span in &mut self.spans[start..end] {
            change(&mut span.style);
        }
        self.normalize();
    }

    /// Whether every character in `range` has the mark (false when empty).
    fn all_have(&self, range: &Range<usize>, mark: Mark) -> bool {
        let mut any = false;
        for (run, style) in self.runs() {
            if run.end <= range.start || run.start >= range.end {
                continue;
            }
            any = true;
            if !style.has(mark) {
                return false;
            }
        }
        any
    }
}

/// A position: block index and byte offset in its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    /// Block index.
    pub block: usize,
    /// Byte offset in the block's text.
    pub offset: usize,
}

impl Pos {
    /// A position.
    #[must_use]
    pub fn new(block: usize, offset: usize) -> Self {
        Self { block, offset }
    }
}

/// A selection: where it started and where the cursor is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// The fixed end.
    pub anchor: Pos,
    /// The moving end, where the cursor is drawn.
    pub head: Pos,
}

impl Selection {
    /// A collapsed selection.
    #[must_use]
    pub fn caret(pos: Pos) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }

    /// Start to end, in document order.
    #[must_use]
    pub fn range(&self) -> Range<Pos> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// Whether nothing is selected.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// A rich-text document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichDocument {
    blocks: Vec<Block>,
}

impl Default for RichDocument {
    fn default() -> Self {
        Self::new()
    }
}

impl RichDocument {
    /// One empty paragraph.
    #[must_use]
    pub fn new() -> Self {
        Self {
            blocks: vec![Block::default()],
        }
    }

    /// A document of these blocks (an empty list gives one empty paragraph).
    #[must_use]
    pub fn from_blocks(blocks: Vec<Block>) -> Self {
        let mut doc = Self { blocks };
        if doc.blocks.is_empty() {
            doc.blocks.push(Block::default());
        }
        for block in &mut doc.blocks {
            block.normalize();
            if !block.kind.is_list() {
                block.indent = 0;
            }
        }
        doc
    }

    /// The blocks, in order.
    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Whether the document is a single empty paragraph.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blocks.len() == 1
            && self.blocks[0].text.is_empty()
            && self.blocks[0].kind == BlockKind::Paragraph
    }

    /// The text of every block, one per line (dividers as empty lines).
    #[must_use]
    pub fn plain_text(&self) -> String {
        self.blocks
            .iter()
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The last position.
    #[must_use]
    pub fn end(&self) -> Pos {
        let last = self.blocks.len() - 1;
        Pos::new(last, self.blocks[last].text.len())
    }

    /// Clamps a position into the document (and onto a char boundary).
    #[must_use]
    pub fn clamp(&self, pos: Pos) -> Pos {
        let block = pos.block.min(self.blocks.len() - 1);
        let text = &self.blocks[block].text;
        let mut offset = pos.offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        Pos::new(block, offset)
    }

    /// Offset into [`Self::plain_text`].
    #[must_use]
    pub fn to_flat(&self, pos: Pos) -> usize {
        self.blocks[..pos.block]
            .iter()
            .map(|block| block.text.len() + 1)
            .sum::<usize>()
            + pos.offset
    }

    /// Position of an offset into [`Self::plain_text`].
    #[must_use]
    pub fn from_flat(&self, mut offset: usize) -> Pos {
        for (ix, block) in self.blocks.iter().enumerate() {
            if offset <= block.text.len() {
                return self.clamp(Pos::new(ix, offset));
            }
            offset -= block.text.len() + 1;
        }
        self.end()
    }

    /// The part of block `ix` inside `range`.
    #[must_use]
    pub fn block_range(&self, ix: usize, range: &Range<Pos>) -> Range<usize> {
        let len = self.blocks[ix].text.len();
        let start = if ix == range.start.block {
            range.start.offset
        } else {
            0
        };
        let end = if ix == range.end.block {
            range.end.offset
        } else {
            len
        };
        start.min(len)..end.min(len)
    }

    /**
     * The number shown before numbered item `ix`: one more than the
     * previous numbered item at its depth, unless something shallower or a
     * non-list block comes between: then its own [`Block::start`].
     */
    #[must_use]
    pub fn list_number(&self, ix: usize) -> usize {
        let indent = self.blocks[ix].indent;
        let mut first = &self.blocks[ix];
        let mut before = 0;
        for block in self.blocks[..ix].iter().rev() {
            if !block.kind.is_list() || block.indent < indent {
                break;
            }
            if block.indent == indent {
                if block.kind != BlockKind::Numbered {
                    break;
                }
                before += 1;
                first = block;
            }
        }
        first.start.unwrap_or(1) + before
    }

    /// Inserts a block before index `ix`.
    pub fn insert_block(&mut self, ix: usize, mut block: Block) {
        block.normalize();
        self.blocks.insert(ix.min(self.blocks.len()), block);
    }

    pub(crate) fn block_mut(&mut self, ix: usize) -> &mut Block {
        &mut self.blocks[ix]
    }

    /**
     * Inserts text at `pos`; a `\n` starts a new block (except in code
     * blocks, where it stays a newline). Returns the position after it.
     */
    pub fn insert_text(&mut self, pos: Pos, text: &str, style: &InlineStyle) -> Pos {
        let mut pos = self.clamp(pos);
        if self.blocks[pos.block].kind == BlockKind::Divider {
            self.blocks.insert(pos.block + 1, Block::default());
            pos = Pos::new(pos.block + 1, 0);
        }
        if self.blocks[pos.block].kind == BlockKind::Code {
            self.blocks[pos.block].insert(pos.offset, text, InlineStyle::default());
            return Pos::new(pos.block, pos.offset + text.len());
        }
        for (ix, line) in text.split('\n').enumerate() {
            if ix > 0 {
                pos = self.split(pos);
            }
            self.blocks[pos.block].insert(pos.offset, line, style.clone());
            pos.offset += line.len();
        }
        pos
    }

    /**
     * Deletes a range (joining its first and last blocks); returns its
     * start.
     */
    pub fn delete(&mut self, range: Range<Pos>) -> Pos {
        let start = self.clamp(range.start);
        let end = self.clamp(range.end);
        if start >= end {
            return start;
        }
        if start.block == end.block {
            self.blocks[start.block].remove(start.offset..end.offset);
            return start;
        }
        let tail_block = &mut self.blocks[end.block];
        let (tail, tail_spans) = tail_block.split_off(end.offset);
        self.blocks.drain(start.block + 1..=end.block);
        let first = &mut self.blocks[start.block];
        let len = first.text.len();
        first.remove(start.offset..len);
        first.append(&tail, tail_spans);
        start
    }

    /**
     * Splits the block at `pos` (Enter). The new block gets
     * [`BlockKind::next`]; at the start of a non-empty block an empty block
     * goes before it instead. Returns the cursor position after.
     */
    pub fn split(&mut self, pos: Pos) -> Pos {
        let pos = self.clamp(pos);
        let block = &self.blocks[pos.block];
        let kind = block.kind;
        let indent = block.indent;
        if kind == BlockKind::Divider {
            self.blocks.insert(pos.block + 1, Block::default());
            return Pos::new(pos.block + 1, 0);
        }
        if pos.offset == 0 && !block.text.is_empty() {
            let kind = if kind.is_list() {
                kind.next()
            } else {
                BlockKind::Paragraph
            };
            self.blocks
                .insert(pos.block, Block::new(kind, "").indented(indent));
            return Pos::new(pos.block + 1, 0);
        }
        let (text, spans) = self.blocks[pos.block].split_off(pos.offset);
        let mut next = Block::new(kind.next(), "");
        next.indent = if kind.is_list() { indent } else { 0 };
        next.append(&text, spans);
        self.blocks.insert(pos.block + 1, next);
        Pos::new(pos.block + 1, 0)
    }

    /**
     * Joins block `ix` onto the one before it (Backspace at a block's
     * start). A divider before it is removed instead. Returns the cursor.
     */
    pub fn join_backward(&mut self, ix: usize) -> Pos {
        if ix == 0 || ix >= self.blocks.len() {
            return Pos::new(ix.min(self.blocks.len() - 1), 0);
        }
        if self.blocks[ix - 1].kind == BlockKind::Divider {
            self.blocks.remove(ix - 1);
            return Pos::new(ix - 1, 0);
        }
        if self.blocks[ix].kind == BlockKind::Divider {
            self.blocks.remove(ix);
            let prev = ix - 1;
            return Pos::new(prev, self.blocks[prev].text.len());
        }
        let block = self.blocks.remove(ix);
        let prev = &mut self.blocks[ix - 1];
        let offset = prev.text.len();
        prev.append(&block.text, block.spans);
        Pos::new(ix - 1, offset)
    }

    /**
     * Removes block `ix` (keeping at least one block); returns a cursor
     * near where it was.
     */
    pub fn remove_block(&mut self, ix: usize) -> Pos {
        if self.blocks.len() == 1 {
            self.blocks[0] = Block::default();
            return Pos::default();
        }
        self.blocks.remove(ix);
        if ix < self.blocks.len() {
            Pos::new(ix, 0)
        } else {
            self.end()
        }
    }

    /**
     * Sets the kind of blocks `range`. Code blocks lose inline styles;
     * list items keep their depth, others reset it.
     */
    pub fn set_kind(&mut self, range: Range<usize>, kind: BlockKind) {
        for block in &mut self.blocks[range] {
            if block.kind == BlockKind::Divider {
                continue;
            }
            block.kind = kind;
            if !kind.is_list() {
                block.indent = 0;
            }
            if kind == BlockKind::Divider {
                block.text.clear();
            }
            block.normalize();
        }
    }

    /// Whether every block in `range` (ignoring dividers) has this kind.
    #[must_use]
    pub fn all_kind(&self, range: Range<usize>, kind: BlockKind) -> bool {
        let mut any = false;
        for block in &self.blocks[range] {
            if block.kind == BlockKind::Divider {
                continue;
            }
            any = true;
            if !block.kind.same_kind(kind) {
                return false;
            }
        }
        any
    }

    /// Sets `kind`, or back to paragraphs when every block already has it.
    pub fn toggle_kind(&mut self, range: Range<usize>, kind: BlockKind) {
        let kind = if self.all_kind(range.clone(), kind) {
            BlockKind::Paragraph
        } else {
            kind
        };
        self.set_kind(range, kind);
    }

    /**
     * Inserts a divider after block `ix`, and an empty paragraph after it
     * when it would be last. Returns the position after the divider.
     */
    pub fn insert_divider(&mut self, ix: usize) -> Pos {
        self.blocks
            .insert(ix + 1, Block::new(BlockKind::Divider, ""));
        if ix + 2 >= self.blocks.len() {
            self.blocks.push(Block::default());
        }
        Pos::new(ix + 2, 0)
    }

    /// Whether every character in `range` has the mark.
    #[must_use]
    pub fn mark_active(&self, range: &Range<Pos>, mark: Mark) -> bool {
        let mut any = false;
        for ix in range.start.block..=range.end.block {
            let part = self.block_range(ix, range);
            if part.is_empty() || self.blocks[ix].kind.is_plain() {
                continue;
            }
            any = true;
            if !self.blocks[ix].all_have(&part, mark) {
                return false;
            }
        }
        any
    }

    /// Turns a mark on or off over `range`.
    pub fn set_mark(&mut self, range: &Range<Pos>, mark: Mark, on: bool) {
        for ix in range.start.block..=range.end.block {
            let part = self.block_range(ix, range);
            self.blocks[ix].restyle(part, |style| style.set(mark, on));
        }
    }

    /**
     * Adds the mark over `range`, or removes it if it is on everywhere.
     * Returns whether it is now on.
     */
    pub fn toggle_mark(&mut self, range: &Range<Pos>, mark: Mark) -> bool {
        let on = !self.mark_active(range, mark);
        self.set_mark(range, mark, on);
        on
    }

    /// Sets or clears the link over `range`.
    pub fn set_link(&mut self, range: &Range<Pos>, link: Option<SharedString>) {
        for ix in range.start.block..=range.end.block {
            let part = self.block_range(ix, range);
            self.blocks[ix].restyle(part, |style| style.link.clone_from(&link));
        }
    }

    /// The link at `pos` and the range it covers.
    #[must_use]
    pub fn link_at(&self, pos: Pos) -> Option<(SharedString, Range<Pos>)> {
        let block = &self.blocks[pos.block];
        let runs: Vec<_> = block.runs().collect();
        let hit = runs.iter().position(|(range, style)| {
            style.link.is_some() && range.start <= pos.offset && pos.offset <= range.end
        })?;
        let link = runs[hit].1.link.clone()?;
        let mut start = hit;
        while start > 0 && runs[start - 1].1.link.as_ref() == Some(&link) {
            start -= 1;
        }
        let mut end = hit;
        while end + 1 < runs.len() && runs[end + 1].1.link.as_ref() == Some(&link) {
            end += 1;
        }
        Some((
            link,
            Pos::new(pos.block, runs[start].0.start)..Pos::new(pos.block, runs[end].0.end),
        ))
    }

    /**
     * Changes the depth of list items in `range` by `delta`. Returns
     * whether any changed.
     */
    pub fn indent(&mut self, range: Range<usize>, delta: i8) -> bool {
        let mut changed = false;
        for block in &mut self.blocks[range] {
            if !block.kind.is_list() {
                continue;
            }
            let indent = block.indent.saturating_add_signed(delta).min(MAX_INDENT);
            changed |= indent != block.indent;
            block.indent = indent;
        }
        changed
    }

    /// A copy of the blocks inside `range`, cut to it.
    #[must_use]
    pub fn fragment(&self, range: &Range<Pos>) -> Self {
        let mut blocks = Vec::new();
        for ix in range.start.block..=range.end.block {
            let mut block = self.blocks[ix].clone();
            let part = self.block_range(ix, range);
            let len = block.text.len();
            block.remove(part.end..len);
            block.remove(0..part.start);
            blocks.push(block);
        }
        Self::from_blocks(blocks)
    }

    /**
     * Pastes a fragment at `pos`: its first block's text joins the block
     * at `pos`, later blocks come after with their kinds. Returns the
     * position after it.
     */
    pub fn insert_fragment(&mut self, pos: Pos, fragment: &Self) -> Pos {
        let mut pos = self.clamp(pos);
        if self.blocks[pos.block].kind == BlockKind::Divider {
            pos = self.split(pos);
        }
        let blocks = fragment.blocks();
        if blocks.len() == 1 {
            let block = &blocks[0];
            if block.kind == BlockKind::Divider {
                let after = self.split(pos);
                self.blocks
                    .insert(after.block, Block::new(BlockKind::Divider, ""));
                return Pos::new(after.block + 1, 0);
            }
            let target = &mut self.blocks[pos.block];
            let (tail, tail_spans) = target.split_off(pos.offset);
            target.append(&block.text, block.spans.clone());
            let end = target.text.len();
            target.append(&tail, tail_spans);
            return Pos::new(pos.block, end);
        }
        /*
         * Several blocks: split at `pos`, append the first block's text to
         * the head, insert the middle blocks, prepend the last to the tail.
         */
        let after = self.split_keep_kind(pos);
        let first = &blocks[0];
        self.blocks[pos.block].append(&first.text, first.spans.clone());
        // A trailing divider stays whole; the tail keeps its own kind.
        let last = blocks.last().filter(|last| last.kind != BlockKind::Divider);
        let middle = &blocks[1..blocks.len() - usize::from(last.is_some())];
        for (ix, block) in middle.iter().enumerate() {
            self.blocks.insert(after.block + ix, block.clone());
        }
        let last_ix = after.block + middle.len();
        let Some(last) = last else {
            return Pos::new(last_ix, 0);
        };
        let tail = &mut self.blocks[last_ix];
        let (rest, rest_spans) = tail.split_off(0);
        tail.kind = last.kind;
        tail.indent = last.indent;
        tail.append(&last.text, last.spans.clone());
        let end = tail.text.len();
        tail.append(&rest, rest_spans);
        Pos::new(last_ix, end)
    }

    /**
     * Splits at `pos` always making a new block (even at offset 0), the
     * new block taking the old one's kind.
     */
    fn split_keep_kind(&mut self, pos: Pos) -> Pos {
        let (text, spans) = self.blocks[pos.block].split_off(pos.offset);
        let block = &self.blocks[pos.block];
        let mut next = Block::new(block.kind, "");
        next.indent = block.indent;
        next.append(&text, spans);
        self.blocks.insert(pos.block + 1, next);
        Pos::new(pos.block + 1, 0)
    }
}

/// What kind of change an undo step records, so typing coalesces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditKind {
    Typing,
    Other,
}

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub doc: RichDocument,
    pub selection: Selection,
}

/// Undo/redo stacks of whole-document snapshots.
#[derive(Default)]
pub(crate) struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last: Option<EditKind>,
}

const MAX_UNDO: usize = 200;

impl History {
    /// Records the state before an edit. Consecutive typing is one step.
    pub fn record(&mut self, kind: EditKind, before: Snapshot) {
        self.redo.clear();
        if kind == EditKind::Typing && self.last == Some(EditKind::Typing) {
            return;
        }
        self.undo.push(before);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.last = Some(kind);
    }

    /// Ends the current typing run (the cursor moved, or time passed).
    pub fn break_group(&mut self) {
        self.last = None;
    }

    pub fn undo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let snapshot = self.undo.pop()?;
        self.redo.push(current);
        self.last = None;
        Some(snapshot)
    }

    pub fn redo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let snapshot = self.redo.pop()?;
        self.undo.push(current);
        self.last = None;
        Some(snapshot)
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.last = None;
    }
}
