use gpui::{Modifiers, TestAppContext, VisualTestContext};

use super::*;

fn nodes() -> Vec<PlanNode> {
    vec![
        PlanNode::new("join", "Hash Join")
            .cost(1234.5)
            .rows(40)
            .time(90.)
            .child(
                PlanNode::new("scan-a", "Seq Scan")
                    .detail("on users")
                    .time(60.),
            )
            .child(PlanNode::new("scan-b", "Index Scan").time(20.)),
    ]
}

fn open(cx: &mut TestAppContext) -> (Entity<QueryPlan>, &mut VisualTestContext) {
    cx.update(crate::init);
    let (plan, cx) = cx.add_window_view(|_, cx| QueryPlan::new(cx).plan(nodes(), cx));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    (plan, cx)
}

#[gpui::test]
fn every_step_shows_opened_with_its_figures(cx: &mut TestAppContext) {
    let (plan, cx) = open(cx);
    assert!(cx.debug_bounds("tree-cell-2-2").is_some());
    assert!(cx.debug_bounds("tree-cell-3-0").is_none());
    plan.read_with(cx, |plan, cx| {
        let items = plan.tree.read(cx).to_items();
        let cells: Vec<_> = (0..3)
            .filter_map(|n| items[0].cell_text(n).map(AsRef::as_ref))
            .collect();
        assert_eq!(cells, ["1,234.5", "40", "90 ms"]);
    });
}

#[gpui::test]
fn the_slowest_path_is_flagged(cx: &mut TestAppContext) {
    let (plan, cx) = open(cx);
    plan.read_with(cx, |plan, cx| {
        let items = plan.tree.read(cx).to_items();
        assert!(items[0].is_flagged());
        let kids = items[0].child_items();
        assert!(kids[0].is_flagged(), "60 ms beats 20 ms");
        assert!(!kids[1].is_flagged());
    });
}

#[gpui::test]
fn selecting_a_step_emits_its_id(cx: &mut TestAppContext) {
    let (plan, cx) = open(cx);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = seen.clone();
    cx.update(|_, cx| {
        cx.subscribe(&plan, move |_, event: &QueryPlanEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    let cell = cx.debug_bounds("tree-cell-1-0").expect("painted");
    cx.simulate_click(cell.center(), Modifiers::none());
    assert_eq!(*seen.borrow(), [QueryPlanEvent::Select("scan-a".into())]);
}

#[gpui::test]
fn a_new_plan_replaces_the_old(cx: &mut TestAppContext) {
    let (plan, cx) = open(cx);
    plan.update(cx, |plan, cx| {
        plan.set_plan(vec![PlanNode::new("only", "Result")], cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("tree-cell-1-0").is_none());
    plan.read_with(cx, |plan, _| assert_eq!(plan.nodes().len(), 1));
}

#[test]
fn a_plan_without_figures_has_no_slowest_path() {
    let bare = vec![PlanNode::new("a", "SCAN o").child(PlanNode::new("b", "SEARCH u"))];
    assert!(model::slowest_path(&bare).is_empty());
    let partly = vec![
        PlanNode::new("a", "Sort")
            .cost(9.0)
            .child(PlanNode::new("b", "Scan")),
    ];
    assert_eq!(model::slowest_path(&partly), ["a"]);
}
