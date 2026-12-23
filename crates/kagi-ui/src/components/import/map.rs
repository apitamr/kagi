//! Matching the columns of imported data to the columns of the target table. Pure.

use gpui::SharedString;

use super::parse::ImportData;
use crate::components::NULL_CELL;

/**
 * A name reduced to lowercase letters and digits, so `User ID`, `user_id`
 * and `userId` compare equal.
 */
fn key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/**
 * For each source column, the target column it should fill: an exact name
 * first, then a name that matches ignoring case and punctuation. A target
 * is used once; the rest are `None`.
 */
#[must_use]
pub fn auto_map(sources: &[SharedString], targets: &[SharedString]) -> Vec<Option<usize>> {
    let mut mapping: Vec<Option<usize>> = vec![None; sources.len()];
    let mut taken = vec![false; targets.len()];
    for pass in 0..2 {
        for (ix, source) in sources.iter().enumerate() {
            if mapping[ix].is_some() {
                continue;
            }
            let found = targets.iter().enumerate().position(|(t, target)| {
                !taken[t]
                    && if pass == 0 {
                        target == source
                    } else {
                        let k = key(target);
                        !k.is_empty() && k == key(source)
                    }
            });
            if let Some(t) = found {
                taken[t] = true;
                mapping[ix] = Some(t);
            }
        }
    }
    mapping
}

/**
 * Points `source` at `target` (or at nothing). A target can be filled by
 * one source, so another source that had it is cleared. Returns whether
 * anything changed.
 */
pub fn assign(mapping: &mut [Option<usize>], source: usize, target: Option<usize>) -> bool {
    if source >= mapping.len() || mapping[source] == target {
        return false;
    }
    if let Some(target) = target {
        for other in mapping.iter_mut().filter(|m| **m == Some(target)) {
            *other = None;
        }
    }
    mapping[source] = target;
    true
}

/**
 * The rows reshaped to the target's `target_count` columns: each source
 * cell goes where `mapping` says, every other target cell is NULL.
 */
#[must_use]
pub fn apply(
    data: &ImportData,
    mapping: &[Option<usize>],
    target_count: usize,
) -> Vec<Vec<SharedString>> {
    data.rows
        .iter()
        .map(|row| {
            let mut out: Vec<SharedString> = vec![NULL_CELL.into(); target_count];
            for (source, cell) in row.iter().enumerate() {
                if let Some(Some(target)) = mapping.get(source)
                    && *target < target_count
                {
                    out[*target] = cell.clone();
                }
            }
            out
        })
        .collect()
}

#[cfg(test)]
mod tests;
