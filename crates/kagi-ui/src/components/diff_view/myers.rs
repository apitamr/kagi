//! The shortest edit script between two sequences (Myers, O(ND)). No GPUI.

/// One step of an edit script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// The next element of both sequences is the same.
    Equal,
    /// The next element of the old sequence is gone.
    Delete,
    /// The next element of the new sequence is added.
    Insert,
}

/**
 * Differences past this many edits in the unmatched middle are not
 * searched for: the middle is then one deletion and one insertion, which
 * keeps time and memory (about `MAX_EDITS²` numbers) bounded.
 */
const MAX_EDITS: usize = 1500;

/**
 * The edit script turning `old` into `new`: every element of `old` is
 * consumed by an `Equal` or a `Delete`, every element of `new` by an
 * `Equal` or an `Insert`. Shortest, except when the middle (what is left
 * after trimming what both start and end with) differs in more than
 * [`MAX_EDITS`] places.
 */
#[must_use]
pub fn diff<T: PartialEq>(old: &[T], new: &[T]) -> Vec<Op> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (a, b) = (
        &old[prefix..old.len() - suffix],
        &new[prefix..new.len() - suffix],
    );

    let mut ops = vec![Op::Equal; prefix];
    match (a.is_empty(), b.is_empty()) {
        (true, true) => {}
        (false, true) => ops.extend(vec![Op::Delete; a.len()]),
        (true, false) => ops.extend(vec![Op::Insert; b.len()]),
        (false, false) => ops.extend(myers(a, b).unwrap_or_else(|| {
            let mut all = vec![Op::Delete; a.len()];
            all.extend(vec![Op::Insert; b.len()]);
            all
        })),
    }
    ops.extend(vec![Op::Equal; suffix]);
    ops
}

// The algorithm's own names (n, m, d, k, v, x, y), kept so it reads like the paper.
#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::many_single_char_names
)] // Lengths and diagonals are small.
fn myers<T: PartialEq>(a: &[T], b: &[T]) -> Option<Vec<Op>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let max = (n + m).min(MAX_EDITS as isize);
    let offset = max + 1;
    let at = |k: isize| (k + offset) as usize;
    let mut v = vec![0isize; 2 * max as usize + 3];
    // `trace[d]` is `v` as round `d` found it, for the diagonals -d..=d.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    for d in 0..=max {
        trace.push((-d..=d).map(|k| v[at(k)]).collect());
        let mut k = -d;
        while k <= d {
            let mut x = if k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]) {
                v[at(k + 1)]
            } else {
                v[at(k - 1)] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x == n && y == m {
                return Some(backtrack(&trace, n, m, d));
            }
            k += 2;
        }
    }
    None
}

/// Walks the rounds back from the end to the start.
#[allow(clippy::cast_sign_loss, clippy::many_single_char_names)]
fn backtrack(trace: &[Vec<isize>], n: isize, m: isize, last: isize) -> Vec<Op> {
    let (mut x, mut y) = (n, m);
    let mut ops = Vec::new();
    for d in (1..=last).rev() {
        let round = &trace[d as usize];
        let get = |k: isize| round[(k + d) as usize];
        let k = x - y;
        let prev_k = if k == -d || (k != d && get(k - 1) < get(k + 1)) {
            k + 1
        } else {
            k - 1
        };
        let (prev_x, prev_y) = (get(prev_k), get(prev_k) - prev_k);
        let insert = prev_k == k + 1;
        let (start_x, start_y) = if insert {
            (prev_x, prev_y + 1)
        } else {
            (prev_x + 1, prev_y)
        };
        while x > start_x && y > start_y {
            ops.push(Op::Equal);
            x -= 1;
            y -= 1;
        }
        ops.push(if insert { Op::Insert } else { Op::Delete });
        (x, y) = (prev_x, prev_y);
    }
    while x > 0 && y > 0 {
        ops.push(Op::Equal);
        x -= 1;
        y -= 1;
    }
    ops.reverse();
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    /**
     * Plays `ops` over `old` and `new`, checking every `Equal` pairs equal
     * elements and everything is consumed; returns the number of edits.
     */
    fn check<T: PartialEq + std::fmt::Debug>(old: &[T], new: &[T], ops: &[Op]) -> usize {
        let (mut i, mut j, mut edits) = (0, 0, 0);
        for op in ops {
            match op {
                Op::Equal => {
                    assert_eq!(old[i], new[j], "{ops:?}");
                    i += 1;
                    j += 1;
                }
                Op::Delete => {
                    i += 1;
                    edits += 1;
                }
                Op::Insert => {
                    j += 1;
                    edits += 1;
                }
            }
        }
        assert_eq!((i, j), (old.len(), new.len()), "everything consumed");
        edits
    }

    /// The fewest edits by dynamic programming (LCS), for small inputs.
    fn fewest_edits(a: &[u8], b: &[u8]) -> usize {
        let mut lcs = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for i in 0..a.len() {
            for j in 0..b.len() {
                lcs[i + 1][j + 1] = if a[i] == b[j] {
                    lcs[i][j] + 1
                } else {
                    lcs[i][j + 1].max(lcs[i + 1][j])
                };
            }
        }
        a.len() + b.len() - 2 * lcs[a.len()][b.len()]
    }

    #[test]
    fn simple_cases() {
        assert!(diff::<u8>(&[], &[]).is_empty());
        assert_eq!(diff(&[1, 2], &[1, 2]), [Op::Equal; 2]);
        assert_eq!(diff(&[1, 2], &[]), [Op::Delete; 2]);
        assert_eq!(diff::<u8>(&[], &[1, 2]), [Op::Insert; 2]);
        assert_eq!(
            diff(&["a", "b", "c"], &["a", "x", "c"]),
            [Op::Equal, Op::Delete, Op::Insert, Op::Equal]
        );
    }

    #[test]
    fn the_textbook_example_takes_five_edits() {
        let (a, b) = (b"ABCABBA".as_slice(), b"CBABAC".as_slice());
        let ops = diff(a, b);
        assert_eq!(check(a, b, &ops), 5);
    }

    #[test]
    fn scripts_are_valid_and_shortest_on_many_small_inputs() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |modulus: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % modulus
        };
        for _ in 0..400 {
            let a: Vec<u8> = (0..next(14)).map(|_| next(4) as u8).collect();
            let b: Vec<u8> = (0..next(14)).map(|_| next(4) as u8).collect();
            let ops = diff(&a, &b);
            assert_eq!(check(&a, &b, &ops), fewest_edits(&a, &b), "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_change_in_the_middle_of_a_long_text_is_found_cheaply() {
        let old: Vec<u32> = (0..50_000).collect();
        let mut new = old.clone();
        new[25_000] = 99_999;
        new.insert(10, 77_777);
        let ops = diff(&old, &new);
        assert_eq!(check(&old, &new, &ops), 3, "one replace and one insert");
    }

    #[test]
    fn too_different_to_search_falls_back_to_replacing_the_middle() {
        let old: Vec<u32> = (0..4000).map(|i| i * 2).collect();
        let new: Vec<u32> = (0..4000).map(|i| i * 2 + 1).collect();
        let ops = diff(&old, &new);
        assert_eq!(ops.len(), 8000);
        assert_eq!(check(&old, &new, &ops), 8000);
    }

    #[test]
    fn trimmed_ends_still_count_when_the_middle_is_replaced() {
        let old = [1, 2, 3, 4, 5];
        let new = [1, 2, 9, 4, 5];
        let ops = diff(&old, &new);
        assert_eq!(check(&old, &new, &ops), 2);
        assert_eq!(&ops[..2], [Op::Equal, Op::Equal]);
    }
}
