//! Running SQL from the editor and expanding snippets.

use std::ops::Range;

use gpui::{Context, SharedString};

use super::{
    Editor, EditorEvent, Position,
    snippets::{self, Snippet},
    sql,
};

impl Editor {
    /// Words that expand on Tab (see [`Snippet`]).
    #[must_use]
    pub fn snippets(mut self, snippets: Vec<Snippet>) -> Self {
        self.snippets = snippets;
        self
    }

    /// Replaces the snippets.
    pub fn set_snippets(&mut self, snippets: Vec<Snippet>) {
        self.snippets = snippets;
    }

    /// The snippets, e.g. to list in a menu.
    #[must_use]
    pub fn snippet_list(&self) -> &[Snippet] {
        &self.snippets
    }

    /**
     * The SQL statement the cursor is in or right after (see
     * [`crate::sql_statement_at`]), as a byte range.
     */
    #[must_use]
    pub fn current_statement(&self) -> Option<Range<usize>> {
        sql::statement_at(self.doc.text(), self.doc.sel.head)
    }

    /**
     * Asks the app to run the selection, or without one the statement at
     * the cursor: emits [`EditorEvent::RunRequested`]. Does nothing with
     * no statement.
     */
    pub fn request_run(&mut self, cx: &mut Context<Self>) {
        let selected = self.doc.sel.range();
        let (range, selection) = if selected.is_empty() {
            match self.current_statement() {
                Some(range) => (range, false),
                None => return,
            }
        } else {
            (selected, true)
        };
        let text: SharedString = self.doc.text()[range.clone()].to_owned().into();
        let start: Position = self.offset_to_position(range.start);
        let end: Position = self.offset_to_position(range.end);
        cx.emit(EditorEvent::RunRequested {
            text,
            range: start..end,
            selection,
        });
    }

    /**
     * Inserts a snippet in place of the selection (or at the cursor), as
     * one undo step, and puts the cursor where `$0` was.
     */
    pub fn insert_snippet(&mut self, snippet: &Snippet, cx: &mut Context<Self>) {
        let range = self.doc.sel.range();
        self.expand_snippet(snippet, range, cx);
    }

    /// Returns whether it expanded one; only with a single caret.
    pub(super) fn expand_snippet_at_cursor(&mut self, cx: &mut Context<Self>) -> bool {
        if self.snippets.is_empty()
            || !self.doc.sel.range().is_empty()
            || !self.doc.others.is_empty()
        {
            return false;
        }
        let text = self.doc.text();
        let word = snippets::word_before(text, self.doc.sel.head);
        let Some(snippet) = snippets::find(&self.snippets, &text[word.clone()]).cloned() else {
            return false;
        };
        self.expand_snippet(&snippet, word, cx);
        true
    }

    pub(super) fn expand_snippet(
        &mut self,
        snippet: &Snippet,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let indent = snippets::line_indent(self.doc.text(), range.start).to_owned();
        let expansion = snippets::expand(&snippet.body, &indent);
        let start = range.start;
        self.hide_completions();
        self.edit(cx, |doc| {
            doc.begin();
            doc.edit(range, &super::normalize(&expansion.text));
            doc.end();
            doc.set_cursor(start + expansion.cursor);
        });
    }
}
