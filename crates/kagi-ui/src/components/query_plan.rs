/*!
 * Query plan view: an `EXPLAIN` plan as a tree with cost, rows and time per
 * step and the slowest path marked.
 */

mod model;

use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    SharedString, Window, px,
};

pub use self::model::{PlanNode, format_number, format_time, slowest_path};
use super::{Tree, TreeColumn, TreeEvent, TreeItem};
use crate::{icon::IconName, styled::Sizable};

/// Events a [`QueryPlan`] emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryPlanEvent {
    /// A step was selected (by click or keyboard); the id is the node's.
    Select(SharedString),
}

/**
 * A plan shown as a tree table: the step (with what it works on), then
 * cost, rows and time. The steps on the slowest path (see
 * `slowest_path`) are drawn in the destructive color. Stateful: create
 * with `cx.new` and subscribe to [`QueryPlanEvent`]; the app parses the
 * database's output into [`PlanNode`]s.
 *
 * ```ignore
 * let plan = cx.new(|cx| QueryPlan::new(cx).plan(vec![
 *     PlanNode::new("join", "Hash Join").cost(120.5).rows(40).time(3.2)
 *         .child(PlanNode::new("scan", "Seq Scan").detail("on users").time(2.9)),
 * ], cx));
 * ```
 */
pub struct QueryPlan {
    tree: Entity<Tree>,
    nodes: Vec<PlanNode>,
}

impl QueryPlan {
    /// An empty view.
    #[must_use]
    pub fn new(cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| {
            Tree::new(cx)
                .columns(vec![
                    TreeColumn::new("Step"),
                    TreeColumn::new("Cost").width(px(90.)).align_end(),
                    TreeColumn::new("Rows").width(px(90.)).align_end(),
                    TreeColumn::new("Time").width(px(90.)).align_end(),
                ])
                .empty_text("No plan.")
                .xsmall()
        });
        cx.subscribe(&tree, |_, _, event: &TreeEvent, cx| {
            if let TreeEvent::Select(id) = event {
                cx.emit(QueryPlanEvent::Select(id.clone()));
            }
        })
        .detach();
        Self {
            tree,
            nodes: Vec::new(),
        }
    }

    /// Sets the plan (builder form of [`Self::set_plan`]).
    #[must_use]
    pub fn plan(mut self, nodes: Vec<PlanNode>, cx: &mut Context<Self>) -> Self {
        self.set_plan(nodes, cx);
        self
    }

    /// Replaces the plan, opens every step and marks the slowest path.
    pub fn set_plan(&mut self, nodes: Vec<PlanNode>, cx: &mut Context<Self>) {
        let path = slowest_path(&nodes);
        let items = nodes.iter().map(|node| item(node, &path)).collect();
        self.nodes = nodes;
        self.tree.update(cx, |tree, cx| {
            tree.set_items(items, cx);
            tree.expand_all(cx);
        });
        cx.notify();
    }

    /// The plan as it was set.
    #[must_use]
    pub fn nodes(&self) -> &[PlanNode] {
        &self.nodes
    }

    /// Selects a step by id; `false` if there is none.
    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        self.tree.update(cx, |tree, cx| tree.select(id, cx))
    }
}

fn item(node: &PlanNode, path: &[SharedString]) -> TreeItem {
    let text = |value: Option<String>| value.unwrap_or_default();
    let mut item = TreeItem::new(node.id.clone(), node.label.clone())
        .icon(IconName::Table)
        .cells([
            text(node.cost.map(format_number)),
            text(node.rows.map(|rows| format_number(rows as f64))),
            text(node.time.map(format_time)),
        ])
        .flagged(path.contains(&node.id))
        .children(node.children.iter().map(|child| item(child, path)));
    if let Some(detail) = &node.detail {
        item = item.detail(detail.clone());
    }
    item
}

impl EventEmitter<QueryPlanEvent> for QueryPlan {}

impl Focusable for QueryPlan {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.tree.focus_handle(cx)
    }
}

impl Render for QueryPlan {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.tree.clone()
    }
}

#[cfg(test)]
mod tests;
