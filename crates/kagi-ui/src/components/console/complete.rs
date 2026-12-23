//! Tab completion of the command line. No GPUI.

/**
 * Where Tab has got to. Starting from the text the user typed, the first
 * Tab extends it to what all the candidates share (or, with one candidate,
 * to it); when that gains nothing, or on the next Tab, it steps through
 * the candidates. Editing the text starts over.
 */
#[derive(Debug, Default)]
pub struct Completion {
    candidates: Vec<String>,
    /// What this state last put in the input; continued only while the input still holds it.
    shown: String,
    /// The candidate shown, or `None` while the shared prefix is.
    at: Option<usize>,
}

impl Completion {
    /**
     * Handles a Tab (`forward`) or Shift-Tab for `text`. `candidates` asks
     * the app for the full input texts that `text` could become; it is
     * called only when a new run starts. Returns the text to put in the
     * input, or `None` when there is nothing to complete.
     */
    pub fn tab(
        &mut self,
        text: &str,
        forward: bool,
        candidates: impl FnOnce(&str) -> Vec<String>,
    ) -> Option<String> {
        if self.candidates.is_empty() || self.shown != text {
            let mut found = candidates(text);
            found.sort();
            found.dedup();
            self.candidates = found;
            self.at = None;
            text.clone_into(&mut self.shown);
            let shared = common_prefix(&self.candidates);
            if shared.len() > text.len() && shared.starts_with(text) {
                self.shown.clone_from(&shared);
                // A lone candidate is the whole answer.
                self.at = (self.candidates.len() == 1).then_some(0);
                return Some(shared);
            }
        }
        let count = self.candidates.len();
        // Nothing to add to what is typed: let Tab move on.
        if count == 0 || (count == 1 && self.candidates[0] == text) {
            return None;
        }
        let next = match (self.at, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(ix), true) => (ix + 1) % count,
            (Some(ix), false) => (ix + count - 1) % count,
        };
        self.at = Some(next);
        self.shown.clone_from(&self.candidates[next]);
        Some(self.shown.clone())
    }

    /// Forgets the run, e.g. after a command was entered.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The longest text every candidate starts with (by characters).
fn common_prefix(candidates: &[String]) -> String {
    let Some(first) = candidates.first() else {
        return String::new();
    };
    let mut end = first.len();
    for other in &candidates[1..] {
        end = first
            .char_indices()
            .zip(other.chars())
            .take_while(|((_, a), b)| a == b)
            .last()
            .map_or(0, |((at, ch), _)| at + ch.len_utf8())
            .min(end);
    }
    first[..end].to_owned()
}

#[cfg(test)]
mod tests;
