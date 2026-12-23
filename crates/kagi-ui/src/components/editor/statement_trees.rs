/*!
 * A tree per SQL statement, for highlighting. The grammar ends statements
 * only at `;`, so in one tree a statement a blank line ends swallows the
 * next (`FROM a` then `SELECT * FROM b` parse as aliases) and the next
 * loses its colors. When a blank line ends one, each statement is parsed
 * on its own; pieces are cached by content, so an edit reparses only the
 * statement it touched.
 */

use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    ops::Range,
};

use tree_sitter::{Parser, Tree};

use super::{language::Grammar, sql};

/**
 * Longer statements keep the whole text's tree, which reparses
 * incrementally and off the UI thread.
 */
const MAX_PIECE: usize = 64 * 1024;

#[derive(Default)]
pub(crate) struct StatementTrees {
    /// `None` while every statement but the last ends with `;`.
    pieces: Option<Vec<Piece>>,
    stale: bool,
    hasher: RandomState,
    parser: Option<Parser>,
}

pub(crate) struct Piece {
    pub range: Range<usize>,
    /// Rows of `range.start` and `range.end` in the whole text.
    pub start_row: usize,
    pub last_row: usize,
    hash: u64,
    /// `None` for a piece over [`MAX_PIECE`], or not parsed yet.
    pub tree: Option<Tree>,
}

impl StatementTrees {
    /// The text changed: cut it again before the next use.
    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    /**
     * The pieces of `text`, parsed where they overlap `window`, or `None`
     * when one tree for the whole text is right.
     */
    pub fn pieces(
        &mut self,
        text: &str,
        window: &Range<usize>,
        grammar: &Grammar,
    ) -> Option<&[Piece]> {
        if self.stale {
            self.stale = false;
            self.cut(text);
        }
        let pieces = self.pieces.as_mut()?;
        let parser = self.parser.get_or_insert_with(|| {
            let mut parser = Parser::new();
            // The grammar is the one the editor already parses with.
            let _ = parser.set_language(&grammar.language);
            parser
        });
        for piece in pieces.iter_mut().filter(|piece| {
            piece.tree.is_none()
                && piece.range.len() <= MAX_PIECE
                && piece.range.start <= window.end
                && window.start <= piece.range.end
        }) {
            piece.tree = parser.parse(&text[piece.range.clone()], None);
        }
        Some(pieces)
    }

    fn cut(&mut self, text: &str) {
        let mut ends = sql::statement_ends(text);
        let blank_line_ends = ends
            .iter()
            .rev()
            .skip(1)
            .any(|&end| !text[..end].ends_with(';'));
        if !blank_line_ends {
            self.pieces = None;
            return;
        }
        if let Some(last) = ends.last_mut() {
            *last = text.len();
        }
        let mut old: HashMap<u64, Tree> = self
            .pieces
            .take()
            .into_iter()
            .flatten()
            .filter_map(|piece| Some((piece.hash, piece.tree?)))
            .collect();
        let mut start = 0;
        let mut row = 0;
        let pieces = ends
            .into_iter()
            .map(|end| {
                let range = start..end;
                start = end;
                let piece = &text[range.clone()];
                let start_row = row;
                row += piece.bytes().filter(|&b| b == b'\n').count();
                let hash = self.hasher.hash_one(piece);
                Piece {
                    range,
                    start_row,
                    last_row: row,
                    hash,
                    tree: old.remove(&hash),
                }
            })
            .collect();
        self.pieces = Some(pieces);
    }
}
