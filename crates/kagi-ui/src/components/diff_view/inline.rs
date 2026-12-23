/*!
 * Which parts of a changed line changed, for highlighting within it.
 * No GPUI.
 */

use std::ops::Range;

use super::myers::{Op, diff};

/**
 * More of a line than this changed and highlighting parts of it would
 * only be noise.
 */
const MAX_CHANGED: f32 = 0.6;

/// Cuts `text` into words, runs of spaces and single other characters.
fn tokens(text: &str) -> Vec<Range<usize>> {
    #[derive(PartialEq, Clone, Copy)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            Class::Word
        } else if c.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut current: Option<Class> = None;
    for (at, c) in text.char_indices() {
        let kind = class(c);
        if current.is_some_and(|cur| cur != kind || kind == Class::Other) {
            out.push(start..at);
            start = at;
        }
        current = Some(kind);
    }
    if current.is_some() {
        out.push(start..text.len());
    }
    out
}

/**
 * The byte ranges of `old` and of `new` that differ, with neighbouring
 * ones merged. Empty on both sides when the lines have little in common.
 */
#[must_use]
pub fn changed_ranges(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (old_tokens, new_tokens) = (tokens(old), tokens(new));
    let old_words: Vec<&str> = old_tokens.iter().map(|r| &old[r.clone()]).collect();
    let new_words: Vec<&str> = new_tokens.iter().map(|r| &new[r.clone()]).collect();
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    let (mut i, mut j) = (0, 0);
    for op in diff(&old_words, &new_words) {
        match op {
            Op::Equal => {
                i += 1;
                j += 1;
            }
            Op::Delete => {
                push(&mut removed, old_tokens[i].clone());
                i += 1;
            }
            Op::Insert => {
                push(&mut added, new_tokens[j].clone());
                j += 1;
            }
        }
    }
    let share = |ranges: &[Range<usize>], text: &str| {
        let changed: usize = ranges.iter().map(Range::len).sum();
        changed as f32 / text.len().max(1) as f32
    };
    if share(&removed, old).max(share(&added, new)) > MAX_CHANGED {
        return (Vec::new(), Vec::new());
    }
    (removed, added)
}

fn push(ranges: &mut Vec<Range<usize>>, range: Range<usize>) {
    match ranges.last_mut() {
        Some(last) if last.end == range.start => last.end = range.end,
        _ => ranges.push(range),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_word_is_found_on_both_sides() {
        let (old, new) = ("SELECT id, name FROM users", "SELECT id, email FROM users");
        let (removed, added) = changed_ranges(old, new);
        assert_eq!(
            removed.iter().map(|r| &old[r.clone()]).collect::<Vec<_>>(),
            ["name"]
        );
        assert_eq!(
            added.iter().map(|r| &new[r.clone()]).collect::<Vec<_>>(),
            ["email"]
        );
    }

    #[test]
    fn an_added_word_has_nothing_removed() {
        let (old, new) = ("one two three four five", "one two extra three four five");
        let (removed, added) = changed_ranges(old, new);
        assert!(removed.is_empty());
        let text: String = added.iter().map(|r| &new[r.clone()]).collect();
        assert_eq!(text.trim(), "extra");
    }

    #[test]
    fn lines_with_little_in_common_get_no_highlights() {
        let (removed, added) = changed_ranges("completely one thing", "entirely other stuff");
        assert!(removed.is_empty() && added.is_empty());
    }

    #[test]
    fn identical_or_empty_lines_have_no_changes() {
        assert_eq!(changed_ranges("same", "same"), (vec![], vec![]));
        assert_eq!(changed_ranges("", ""), (vec![], vec![]));
        assert_eq!(
            changed_ranges("", "x"),
            (vec![], vec![]),
            "all new is not worth marking"
        );
    }

    #[test]
    fn ranges_fall_on_character_boundaries() {
        let (old, new) = ("naïve café ok", "naïve thé ok");
        let (removed, added) = changed_ranges(old, new);
        for range in &removed {
            assert!(old.is_char_boundary(range.start) && old.is_char_boundary(range.end));
        }
        for range in &added {
            assert!(new.is_char_boundary(range.start) && new.is_char_boundary(range.end));
        }
        assert!(!removed.is_empty() && !added.is_empty());
    }

    #[test]
    fn punctuation_splits_tokens() {
        assert_eq!(tokens("a.b  c"), [0..1, 1..2, 2..3, 3..5, 5..6]);
        assert!(tokens("").is_empty());
    }
}
