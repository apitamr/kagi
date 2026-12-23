//! Pairs a block's deleted lines with its added lines, so a modified line sits beside its new version. No GPUI.

use std::collections::HashMap;

/// Lines sharing less than this of their words are not a modification of each other.
const MIN_SIMILARITY: f32 = 0.5;
/// Larger blocks are paired by position: the search is quadratic.
const MAX_PAIRS: usize = 40_000;

/// A deleted line and an added line that go on one row; either may be missing.
pub type Pair = (Option<usize>, Option<usize>);

/// Pairs by position: the first deleted line with the first added one, and so on.
#[must_use]
pub fn positional(deleted: usize, added: usize) -> Vec<Pair> {
    (0..deleted.max(added))
        .map(|step| {
            (
                (step < deleted).then_some(step),
                (step < added).then_some(step),
            )
        })
        .collect()
}

/**
 * Pairs the lines of a block (`old` deleted, `new` added) so that
 * similar lines meet, keeping each side's order. Lines nothing resembles
 * share rows by position between the matches.
 */
#[must_use]
pub fn pair(old: &[&str], new: &[&str]) -> Vec<Pair> {
    if old.is_empty() || new.is_empty() || old.len() * new.len() > MAX_PAIRS {
        return positional(old.len(), new.len());
    }
    let words = |lines: &[&str]| -> Vec<HashMap<String, usize>> {
        lines
            .iter()
            .map(|line| {
                let mut counts = HashMap::new();
                for word in line
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .filter(|w| !w.is_empty())
                {
                    *counts.entry(word.to_lowercase()).or_insert(0) += 1;
                }
                counts
            })
            .collect()
    };
    let (old_words, new_words) = (words(old), words(new));
    let similarity = |i: usize, j: usize| -> f32 {
        let (a, b) = (&old_words[i], &new_words[j]);
        let total: usize = a.values().sum::<usize>() + b.values().sum::<usize>();
        if total == 0 {
            return if old[i].trim() == new[j].trim() {
                1.0
            } else {
                0.0
            };
        }
        let common: usize = a
            .iter()
            .map(|(word, count)| (*count).min(b.get(word).copied().unwrap_or(0)))
            .sum();
        2.0 * common as f32 / total as f32
    };

    // best[i][j]: the most similarity old[i..] and new[j..] can match.
    let (n, m) = (old.len(), new.len());
    let mut best = vec![vec![0.0f32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let matched = similarity(i, j);
            let take = if matched >= MIN_SIMILARITY {
                matched + best[i + 1][j + 1]
            } else {
                f32::MIN
            };
            best[i][j] = take.max(best[i + 1][j]).max(best[i][j + 1]);
        }
    }

    let mut aligned = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        let matched = similarity(i, j);
        if matched >= MIN_SIMILARITY && (best[i][j] - (matched + best[i + 1][j + 1])).abs() < 1e-4 {
            aligned.push((i, j));
            i += 1;
            j += 1;
        } else if best[i + 1][j] >= best[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }

    let mut out = Vec::new();
    let (mut old_at, mut new_at) = (0, 0);
    for (i, j) in aligned.into_iter().chain([(n, m)]) {
        out.extend(
            positional(i - old_at, j - new_at)
                .into_iter()
                .map(|(a, b)| (a.map(|a| old_at + a), b.map(|b| new_at + b))),
        );
        if i < n && j < m {
            out.push((Some(i), Some(j)));
        }
        (old_at, new_at) = (i + 1, j + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positional_pairs_up_to_the_longer_side() {
        assert_eq!(
            positional(2, 3),
            [(Some(0), Some(0)), (Some(1), Some(1)), (None, Some(2))]
        );
        assert_eq!(positional(0, 0), []);
        assert_eq!(positional(1, 0), [(Some(0), None)]);
    }

    #[test]
    fn a_modified_line_meets_its_new_version_past_an_inserted_one() {
        let old = [
            "status text DEFAULT 'new'",
            "total numeric(10,2)",
            "created_at timestamp now()",
        ];
        let new = [
            "status text DEFAULT 'new' NOT NULL",
            "total numeric(12,2)",
            "currency character(3) DEFAULT 'EUR'",
            "created_at timestamp with time zone now()",
        ];
        assert_eq!(
            pair(&old, &new),
            [
                (Some(0), Some(0)),
                (Some(1), Some(1)),
                (None, Some(2)),
                (Some(2), Some(3)),
            ]
        );
    }

    #[test]
    fn unrelated_lines_share_rows_by_position() {
        let old = ["alpha beta", "gamma delta"];
        let new = ["one two", "three four", "five six"];
        assert_eq!(
            pair(&old, &new),
            [(Some(0), Some(0)), (Some(1), Some(1)), (None, Some(2))]
        );
    }

    #[test]
    fn every_line_appears_once_and_order_is_kept() {
        let old = ["a b c", "x y", "d e f", "q"];
        let new = ["d e f g", "a b c d", "z"];
        let pairs = pair(&old, &new);
        let olds: Vec<usize> = pairs.iter().filter_map(|p| p.0).collect();
        let news: Vec<usize> = pairs.iter().filter_map(|p| p.1).collect();
        assert_eq!(olds, [0, 1, 2, 3]);
        assert_eq!(news, [0, 1, 2]);
    }

    #[test]
    fn one_sided_and_huge_blocks_pair_by_position() {
        assert_eq!(pair(&[], &["a"]), [(None, Some(0))]);
        assert_eq!(pair(&["a"], &[]), [(Some(0), None)]);
        let big: Vec<&str> = vec!["line"; 300];
        let pairs = pair(&big, &big);
        assert_eq!(pairs.len(), 300);
        assert_eq!(pairs[299], (Some(299), Some(299)));
    }

    #[test]
    fn lines_without_words_match_only_when_equal() {
        assert_eq!(pair(&["---"], &["---"]), [(Some(0), Some(0))]);
        assert_eq!(
            pair(&["---"], &["***"]),
            [(Some(0), Some(0))],
            "still share the row"
        );
    }
}
