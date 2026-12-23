/*!
 * Marks (`m{a-z}`, `'a`, `` `a ``, and the special `'` `<` `>` `.` `^`) and the
 * jumplist (`Ctrl-O`/`Ctrl-I`), held as [`Doc`] anchors so they follow edits.
 */

use super::Vim;
use crate::components::editor::doc::Doc;

const JUMP_LIMIT: usize = 100;

impl Vim {
    /// Sets `mark` at `offset`. Returns `false` for a name that can't be set.
    pub(super) fn set_mark(&mut self, doc: &mut Doc, mark: char, offset: usize) -> bool {
        let mark = if mark == '`' { '\'' } else { mark };
        if !(mark.is_ascii_alphabetic() || "'<>.^[]".contains(mark)) {
            return false;
        }
        if let Some(&id) = self.marks.get(&mark) {
            doc.move_anchor(id, offset);
        } else {
            let id = doc.anchor(offset);
            self.marks.insert(mark, id);
        }
        true
    }

    pub(super) fn mark_offset(&self, doc: &Doc, mark: char) -> Option<usize> {
        let mark = if mark == '`' { '\'' } else { mark };
        doc.anchor_offset(*self.marks.get(&mark)?)
    }

    /// Records `from` as the place a jump leaves (for `''` and `Ctrl-O`).
    pub(super) fn push_jump(&mut self, doc: &mut Doc, from: usize) {
        self.set_mark(doc, '\'', from);
        for id in self.jumps.drain(self.jump_ix.min(self.jumps.len())..) {
            doc.drop_anchor(id);
        }
        self.add_jump(doc, from);
        self.jump_ix = self.jumps.len();
    }

    /// Appends `offset`, replacing an older entry on the same line.
    fn add_jump(&mut self, doc: &mut Doc, offset: usize) {
        let row = doc.buffer.row(offset);
        self.jumps.retain(|&id| {
            let keep = doc
                .anchor_offset(id)
                .is_some_and(|at| doc.buffer.row(at) != row);
            if !keep {
                doc.drop_anchor(id);
            }
            keep
        });
        self.jumps.push(doc.anchor(offset));
        if self.jumps.len() > JUMP_LIMIT {
            let id = self.jumps.remove(0);
            doc.drop_anchor(id);
        }
    }

    /// `Ctrl-O`: `n` entries back; the first step remembers where it left, for `Ctrl-I`.
    pub(super) fn jump_back(&mut self, doc: &mut Doc, n: usize) -> Option<usize> {
        if self.jump_ix >= self.jumps.len() {
            let head = doc.head();
            self.add_jump(doc, head);
            self.jump_ix = self.jumps.len() - 1;
        }
        let target = self.jump_ix.checked_sub(n)?;
        self.jump_ix = target;
        doc.anchor_offset(self.jumps[target])
    }

    /// `Ctrl-I`: `n` entries forward.
    pub(super) fn jump_forward(&mut self, doc: &Doc, n: usize) -> Option<usize> {
        let target = self.jump_ix + n;
        if target >= self.jumps.len() {
            return None;
        }
        self.jump_ix = target;
        doc.anchor_offset(self.jumps[target])
    }
}
