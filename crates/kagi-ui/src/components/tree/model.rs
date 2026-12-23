/*!
 * The tree's rules, free of GPUI views: the arena of items, the visible
 * rows and tri-state checks.
 */

use std::collections::{HashMap, HashSet};

use gpui::SharedString;

use super::TreeItem;

/**
 * One item of the arena. `item.children` is always empty here: the
 * structure lives in `parent`/`children`.
 */
pub(super) struct Node {
    pub item: TreeItem,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub depth: usize,
}

impl Node {
    pub fn expandable(&self) -> bool {
        !self.children.is_empty() || self.item.lazy
    }

    /// A lazy node whose children haven't arrived yet.
    pub fn unloaded(&self) -> bool {
        self.item.lazy && self.children.is_empty()
    }
}

/// The items flattened depth-first (so a node's descendants follow it).
#[derive(Default)]
pub(super) struct Forest {
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    by_id: HashMap<SharedString, usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub node: usize,
    pub depth: usize,
    pub expanded: bool,
    /// Whether the label matches the filter (always true without one).
    pub matched: bool,
}

/// Checkbox state of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    /// Not checked (for a parent: none of its leaves).
    Unchecked,
    /// Checked (for a parent: all of its leaves).
    Checked,
    /// Some of the parent's leaves are checked.
    Mixed,
}

impl Forest {
    pub fn new(items: Vec<TreeItem>) -> Self {
        let mut forest = Self::default();
        for item in items {
            let ix = forest.push(item, None, 0);
            forest.roots.push(ix);
        }
        forest
    }

    fn push(&mut self, mut item: TreeItem, parent: Option<usize>, depth: usize) -> usize {
        let children = std::mem::take(&mut item.children);
        let under = if item.heading { depth } else { depth + 1 };
        let ix = self.nodes.len();
        self.by_id.insert(item.id.clone(), ix);
        self.nodes.push(Node {
            item,
            parent,
            children: Vec::new(),
            depth,
        });
        for child in children {
            let child_ix = self.push(child, Some(ix), under);
            self.nodes[ix].children.push(child_ix);
        }
        ix
    }

    pub fn find(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    pub fn into_items(self) -> Vec<TreeItem> {
        let mut kids: Vec<Vec<TreeItem>> = self.nodes.iter().map(|_| Vec::new()).collect();
        let mut roots = Vec::new();
        /*
         * Depth-first order: going backwards, every child is complete before
         * its parent is reached. Children arrive last-first, hence `reverse`.
         */
        for (ix, node) in self.nodes.into_iter().enumerate().rev() {
            let mut item = node.item;
            item.children = std::mem::take(&mut kids[ix]);
            item.children.reverse();
            match node.parent {
                Some(parent) => kids[parent].push(item),
                None => roots.push(item),
            }
        }
        roots.reverse();
        roots
    }

    pub fn to_items(&self) -> Vec<TreeItem> {
        fn build(forest: &Forest, ix: usize) -> TreeItem {
            let node = &forest.nodes[ix];
            let mut item = node.item.clone();
            item.children = node.children.iter().map(|c| build(forest, *c)).collect();
            item
        }
        self.roots.iter().map(|r| build(self, *r)).collect()
    }

    /// Ancestors of `ix`, nearest first.
    pub fn ancestors(&self, ix: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.nodes[ix].parent, |&p| self.nodes[p].parent)
    }

    /// `ix` and everything under it, depth-first.
    pub fn subtree(&self, ix: usize) -> Vec<usize> {
        let mut out = vec![ix];
        let mut i = 0;
        while i < out.len() {
            out.extend(self.nodes[out[i]].children.iter().copied());
            i += 1;
        }
        out
    }

    /**
     * The visible rows. Under a filter (already lowercased), nodes holding
     * a match are forced open, and a matching node's other children follow
     * the expanded set as usual.
     */
    pub fn rows(&self, expanded: &HashSet<SharedString>, filter: Option<&str>) -> Vec<Row> {
        let hits = filter.map(|query| self.hits(query));
        let mut rows = Vec::new();
        for &root in &self.roots {
            if hits
                .as_ref()
                .is_none_or(|h| h.matched[root] || h.below[root])
            {
                self.walk(root, expanded, hits.as_ref(), &mut rows);
            }
        }
        rows
    }

    fn walk(
        &self,
        ix: usize,
        expanded: &HashSet<SharedString>,
        hits: Option<&Hits>,
        rows: &mut Vec<Row>,
    ) {
        let node = &self.nodes[ix];
        let (matched, holds_match) = hits.map_or((true, false), |h| (h.matched[ix], h.below[ix]));
        let open = node.expandable() && (holds_match || expanded.contains(&node.item.id));
        rows.push(Row {
            node: ix,
            depth: node.depth,
            expanded: open,
            matched,
        });
        if !open {
            return;
        }
        for &child in &node.children {
            /*
             * Under a filter, only branches with a match show, except below a
             * matching node, whose content can be browsed.
             */
            let shown = hits.is_none_or(|h| h.matched[child] || h.below[child] || matched);
            if shown {
                self.walk(child, expanded, hits, rows);
            }
        }
    }

    fn hits(&self, query: &str) -> Hits {
        let n = self.nodes.len();
        let mut hits = Hits {
            matched: vec![false; n],
            below: vec![false; n],
        };
        /*
         * Depth-first order: every descendant comes after its node, so a
         * reverse pass sees children first.
         */
        for ix in (0..n).rev() {
            let item = &self.nodes[ix].item;
            if !item.skip_filter && item.label.to_lowercase().contains(query) {
                hits.matched[ix] = true;
            }
            if (hits.matched[ix] || hits.below[ix])
                && let Some(parent) = self.nodes[ix].parent
            {
                hits.below[parent] = true;
            }
        }
        hits
    }

    /**
     * Every node's check state, from the checked leaves (unloaded lazy
     * nodes count as leaves).
     */
    pub fn check_states(&self, checked: &HashSet<SharedString>) -> Vec<CheckState> {
        let mut states = vec![CheckState::Unchecked; self.nodes.len()];
        // (checked leaves, leaves) per node, children first.
        let mut counts = vec![(0usize, 0usize); self.nodes.len()];
        for ix in (0..self.nodes.len()).rev() {
            let node = &self.nodes[ix];
            if node.children.is_empty() {
                counts[ix] = (usize::from(checked.contains(&node.item.id)), 1);
            }
            let (on, all) = counts[ix];
            states[ix] = match on {
                0 => CheckState::Unchecked,
                _ if on == all => CheckState::Checked,
                _ => CheckState::Mixed,
            };
            if let Some(parent) = node.parent {
                counts[parent].0 += on;
                counts[parent].1 += all;
            }
        }
        states
    }

    /// Checks or unchecks `ix` and every enabled leaf under it.
    pub fn set_checked(&self, ix: usize, on: bool, checked: &mut HashSet<SharedString>) {
        for leaf in self.subtree(ix) {
            let node = &self.nodes[leaf];
            if !node.children.is_empty() || node.item.disabled {
                continue;
            }
            if on {
                checked.insert(node.item.id.clone());
            } else {
                checked.remove(&node.item.id);
            }
        }
    }
}

struct Hits {
    matched: Vec<bool>,
    /// A descendant matches.
    below: Vec<bool>,
}

/**
 * The rows to pin above row `top`: its ancestors, outermost first. `top`
 * past the end counts as the last row.
 */
pub(super) fn sticky(rows: &[Row], top: usize) -> Vec<usize> {
    ancestors(rows, top.min(rows.len().saturating_sub(1)))
}

/// A parent is the nearest earlier row one level up, so the depths are enough.
fn ancestors(rows: &[Row], ix: usize) -> Vec<usize> {
    let Some(row) = rows.get(ix) else {
        return Vec::new();
    };
    let mut depth = row.depth;
    let mut found = Vec::new();
    for j in (0..ix).rev() {
        if depth == 0 {
            break;
        }
        if rows[j].depth < depth {
            depth = rows[j].depth;
            found.push(j);
        }
    }
    found.reverse();
    found
}
