//! App hooks that don't come from a language server: the syntax around a position and app-provided highlighting.

use std::ops::Range;

use gpui::{Context, SharedString};

use super::{
    Editor,
    doc::Doc,
    language::Highlight,
    lsp::Position,
    lsp_actions::TextEdit,
    syntax::{ContextNode, Span},
};

/// The color of a [`TextHighlight`]: a theme syntax color (`theme.syntax`), or dimmed text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HighlightStyle {
    /// Comment color, in italic.
    Comment,
    /// Keyword color.
    Keyword,
    /// String color.
    String,
    /// Number color.
    Number,
    /// Constant color (booleans, `null`, enum members).
    Constant,
    /// Function color.
    Function,
    /// Type color (e.g. a known table).
    Type,
    /// Property color (fields, columns).
    Property,
    /// Operator color.
    Operator,
    /// Attribute color (decorators, labels).
    Attribute,
    /// Markup tag color.
    Tag,
    /// Muted text (e.g. an unknown table, unused code).
    Dimmed,
}

impl From<HighlightStyle> for Highlight {
    fn from(style: HighlightStyle) -> Self {
        match style {
            HighlightStyle::Comment => Self::Comment,
            HighlightStyle::Keyword => Self::Keyword,
            HighlightStyle::String => Self::String,
            HighlightStyle::Number => Self::Number,
            HighlightStyle::Constant => Self::Constant,
            HighlightStyle::Function => Self::Function,
            HighlightStyle::Type => Self::Type,
            HighlightStyle::Property => Self::Property,
            HighlightStyle::Operator => Self::Operator,
            HighlightStyle::Attribute => Self::Attribute,
            HighlightStyle::Tag => Self::Tag,
            HighlightStyle::Dimmed => Self::Dimmed,
        }
    }
}

/// A range the app colors, drawn over the editor's own highlighting; see [`Editor::set_highlights`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextHighlight {
    /// Start of the range.
    pub start: Position,
    /// End of the range (exclusive).
    pub end: Position,
    /// How it's colored.
    pub style: HighlightStyle,
}

impl TextHighlight {
    /// Colors `start..end` with `style`.
    #[must_use]
    pub fn new(start: Position, end: Position, style: HighlightStyle) -> Self {
        Self { start, end, style }
    }
}

/// A syntax-tree node, as reported by [`Editor::syntax_context`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxNode {
    /// The grammar's node kind (`identifier`, `keyword_from`, `.`, ...).
    pub kind: SharedString,
    /// The node's field in its parent (`name`, `table`, `body`, ...).
    pub field: Option<SharedString>,
    /// Named nodes are grammar rules; unnamed ones are literal tokens like `.` or `(`.
    pub named: bool,
    /// Where the node starts.
    pub start: Position,
    /// Where it ends (exclusive).
    pub end: Position,
    /// The node's byte range in [`Editor::text`], valid until the next edit.
    pub range: Range<usize>,
}

/**
 * The syntax around a position, from [`Editor::syntax_context`]. In
 * `SELECT id FROM us|` the token is `us`, the previous token `FROM`; in
 * `users.|` the token is `.`, the previous one `users`.
 */
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyntaxContext {
    /// The leaf token the position is in or right after; `None` after whitespace.
    pub token: Option<SyntaxNode>,
    /// The leaf token before [`Self::token`] (or before the position when there is no token).
    pub previous: Option<SyntaxNode>,
    /// The nodes containing the position, innermost first (the token, when there is one), the root last.
    pub ancestors: Vec<SyntaxNode>,
}

impl SyntaxContext {
    /// The innermost node of `kind` containing the position.
    #[must_use]
    pub fn ancestor(&self, kind: &str) -> Option<&SyntaxNode> {
        self.ancestors.iter().find(|node| node.kind == kind)
    }
}

impl Editor {
    /**
     * The syntax around `position`, so the app can decide what to offer (tables after `FROM`, columns after `users.`).
     * `None` for a language without a grammar (or its Cargo feature). While a slow reparse runs in the
     * background, the previous tree, shifted by the edits since, answers.
     */
    pub fn syntax_context(&mut self, position: Position) -> Option<SyntaxContext> {
        let offset = self.position_to_offset(position);
        let context = self.doc.syntax.context(self.doc.buffer.text(), offset)?;
        let node = |node: ContextNode| SyntaxNode {
            kind: node.kind.into(),
            field: node.field.map(Into::into),
            named: node.named,
            start: self.offset_to_position(node.range.start),
            end: self.offset_to_position(node.range.end),
            range: node.range,
        };
        Some(SyntaxContext {
            token: context.token.map(node),
            previous: context.previous.map(node),
            ancestors: context.ancestors.into_iter().map(node).collect(),
        })
    }

    /**
     * Replaces the app's highlights, drawn over the syntax colors (where they overlap, the one starting later wins).
     * They follow edits until the next call; an edit replacing a whole range drops it, and [`Self::set_text`]
     * clears them all. Call it again after [`super::EditorEvent::Change`].
     */
    pub fn set_highlights(
        &mut self,
        highlights: impl IntoIterator<Item = TextHighlight>,
        cx: &mut Context<Self>,
    ) {
        let spans: Vec<Span> = highlights
            .into_iter()
            .map(|h| Span {
                range: self.position_to_offset(h.start)..self.position_to_offset(h.end),
                highlight: h.style.into(),
            })
            .collect();
        self.doc.set_highlights(spans);
        cx.notify();
    }

    /// Removes the app's highlights.
    pub fn clear_highlights(&mut self, cx: &mut Context<Self>) {
        self.set_highlights([], cx);
    }

    /**
     * Edits that re-indent the lines of `range` (the whole text for `None`) by bracket depth, like Vim's `=`,
     * for answering [`super::EditorEvent::FormatRequested`] where no real formatter is at hand.
     * Only indentation changes (blank lines lose theirs); apply them with [`Self::apply_edits`].
     */
    pub fn reindent_edits(&self, range: Option<Range<Position>>) -> Vec<TextEdit> {
        let buffer = &self.doc.buffer;
        let rows = match range {
            Some(range) => {
                let first = buffer.row(self.position_to_offset(range.start));
                let end = self.position_to_offset(range.end);
                // A range ending at a line start doesn't take that line.
                let last = buffer.row(end);
                let last = if last > first && end == buffer.line_start(last) {
                    last - 1
                } else {
                    last
                };
                first..=last
            }
            None => 0..=buffer.last_row(),
        };
        let mut scratch = Doc::new(self.doc.text(), self.doc.language());
        scratch.tab_size = self.doc.tab_size;
        scratch.hard_tabs = self.doc.hard_tabs;
        super::vim::reindent(&mut scratch, rows.clone());
        rows.filter_map(|row| {
            let (old, new) = (buffer.indent(row), scratch.buffer.indent(row));
            let blank = buffer.line(row).trim().is_empty();
            let (old_len, new_text) = if blank {
                (buffer.line(row).len(), String::new())
            } else {
                (old.len(), new.to_owned())
            };
            if old_len == 0 && new_text.is_empty() || !blank && old == new {
                return None;
            }
            let start = buffer.line_start(row);
            Some(TextEdit::new(
                self.offset_to_position(start),
                self.offset_to_position(start + old_len),
                new_text,
            ))
        })
        .collect()
    }
}
