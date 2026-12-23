/*!
 * The plan's rules, free of GPUI: the node type, the slowest path and the
 * number formats.
 */

use gpui::SharedString;

/**
 * One step of a query plan, with what the planner or the run reported.
 * `time` and `cost` are each node's own reported totals, children included
 * (as `EXPLAIN ANALYZE` prints them).
 */
#[derive(Debug, Clone, PartialEq)]
pub struct PlanNode {
    /// Unique in the plan.
    pub id: SharedString,
    /// What the step does, e.g. "Seq Scan".
    pub label: SharedString,
    /// What it works on, e.g. "on users".
    pub detail: Option<SharedString>,
    /// The planner's cost estimate.
    pub cost: Option<f64>,
    /// Rows the step produced.
    pub rows: Option<u64>,
    /// Time in milliseconds.
    pub time: Option<f64>,
    /// The steps feeding this one.
    pub children: Vec<PlanNode>,
}

impl PlanNode {
    /// A step with only an id and a label.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            detail: None,
            cost: None,
            rows: None,
            time: None,
            children: Vec::new(),
        }
    }

    /// What the step works on.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// The cost estimate.
    #[must_use]
    pub fn cost(mut self, cost: f64) -> Self {
        self.cost = Some(cost);
        self
    }

    /// The rows produced.
    #[must_use]
    pub fn rows(mut self, rows: u64) -> Self {
        self.rows = Some(rows);
        self
    }

    /// The time in milliseconds.
    #[must_use]
    pub fn time(mut self, time: f64) -> Self {
        self.time = Some(time);
        self
    }

    /// Adds a feeding step.
    #[must_use]
    pub fn child(mut self, child: PlanNode) -> Self {
        self.children.push(child);
        self
    }
}

/// Which figure ranks the steps: the time if any step has one, else the cost.
fn metric(roots: &[PlanNode]) -> fn(&PlanNode) -> Option<f64> {
    fn any_time(nodes: &[PlanNode]) -> bool {
        nodes
            .iter()
            .any(|n| n.time.is_some() || any_time(&n.children))
    }
    if any_time(roots) {
        |n| n.time
    } else {
        |n| n.cost
    }
}

/**
 * The ids on the slowest path: from the most expensive root, always into
 * the child with the largest figure (first on a tie; a step without a
 * figure ranks last). It stops where no step has a figure, so a plan
 * without costs or times flags nothing.
 */
#[must_use]
pub fn slowest_path(roots: &[PlanNode]) -> Vec<SharedString> {
    let figure = metric(roots);
    let heaviest = |nodes: &[PlanNode]| -> Option<usize> {
        let mut best: Option<(usize, f64)> = None;
        for (ix, node) in nodes.iter().enumerate() {
            let value = figure(node)
                .filter(|v| !v.is_nan())
                .unwrap_or(f64::NEG_INFINITY);
            if best.is_none_or(|(_, top)| value > top) {
                best = Some((ix, value));
            }
        }
        best.filter(|(_, top)| top.is_finite()).map(|(ix, _)| ix)
    };
    let mut path = Vec::new();
    let mut level = roots;
    while let Some(ix) = heaviest(level) {
        path.push(level[ix].id.clone());
        level = &level[ix].children;
    }
    path
}

/**
 * A number with thousands separators and at most two decimals; a dash for
 * one that isn't finite.
 */
#[must_use]
pub fn format_number(value: f64) -> String {
    if value.is_finite() {
        crate::components::chart::scale::format_number(value)
    } else {
        String::from("–")
    }
}

/// Milliseconds as "850 µs", "12.5 ms" or "2.4 s".
#[must_use]
pub fn format_time(ms: f64) -> String {
    if !ms.is_finite() {
        return String::from("–");
    }
    if ms.abs() < 1. {
        format!("{} µs", format_number(ms * 1000.))
    } else if ms.abs() < 1000. {
        format!("{} ms", format_number(ms))
    } else {
        format!("{} s", format_number(ms / 1000.))
    }
}

#[cfg(test)]
mod tests;
