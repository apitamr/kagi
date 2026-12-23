/*!
 * Undo/redo history. Consecutive typing (or deleting) at the caret is
 * grouped into one undo step; moving the caret starts a new one.
 */

use std::ops::Range;

use gpui::SharedString;

const LIMIT: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub text: SharedString,
    pub selection: Range<usize>,
    pub reversed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    /// Text inserted at the caret, nothing replaced.
    Insert,
    /// Text removed, nothing inserted.
    Delete,
    /// Anything else (replacing a selection, paste over text, IME).
    Other,
}

#[derive(Default)]
pub struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Kind of the last recorded edit and the caret right after it.
    last: Option<(EditKind, usize)>,
}

impl History {
    /**
     * Records an edit of `range` that leaves the caret at `caret_after`.
     * `before` is the state just before the edit.
     */
    pub fn record(
        &mut self,
        before: Snapshot,
        kind: EditKind,
        range: &Range<usize>,
        caret_after: usize,
    ) {
        let continues = match self.last {
            Some((last_kind, caret)) if last_kind == kind => match kind {
                EditKind::Insert => range.start == caret,
                // Backspace ends at the caret, forward delete starts at it.
                EditKind::Delete => range.end == caret || range.start == caret,
                EditKind::Other => false,
            },
            _ => false,
        };
        if !continues {
            self.undo.push(before);
            if self.undo.len() > LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = Some((kind, caret_after));
    }

    /// Returns the state to restore, saving `current` for redo.
    pub fn undo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let snapshot = self.undo.pop()?;
        self.redo.push(current);
        self.last = None;
        Some(snapshot)
    }

    /// Returns the state to restore, saving `current` for undo.
    pub fn redo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let snapshot = self.redo.pop()?;
        self.undo.push(current);
        self.last = None;
        Some(snapshot)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(text: &'static str) -> Snapshot {
        Snapshot {
            text: text.into(),
            selection: text.len()..text.len(),
            reversed: false,
        }
    }

    #[test]
    fn typing_is_grouped_until_the_caret_jumps() {
        let mut h = History::default();
        h.record(snap(""), EditKind::Insert, &(0..0), 1);
        h.record(snap("a"), EditKind::Insert, &(1..1), 2);
        // Caret moved back to 0 before typing again: a new step.
        h.record(snap("ab"), EditKind::Insert, &(0..0), 1);

        assert_eq!(h.undo(snap("xab")), Some(snap("ab")));
        assert_eq!(h.undo(snap("ab")), Some(snap("")));
        assert_eq!(h.undo(snap("")), None);
        assert_eq!(h.redo(snap("")), Some(snap("ab")));
    }

    #[test]
    fn a_new_edit_clears_redo() {
        let mut h = History::default();
        h.record(snap(""), EditKind::Insert, &(0..0), 1);
        h.undo(snap("a"));
        h.record(snap(""), EditKind::Insert, &(0..0), 1);
        assert_eq!(h.redo(snap("b")), None);
    }
}
