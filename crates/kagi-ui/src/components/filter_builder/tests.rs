use std::{cell::RefCell, rc::Rc};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

use super::*;

type Events = Rc<RefCell<Vec<FilterEvent>>>;

fn open(cx: &mut TestAppContext) -> (Entity<FilterBuilder>, &mut VisualTestContext, Events) {
    cx.update(crate::init);
    let (builder, cx) = cx.add_window_view(|_, cx| {
        FilterBuilder::new(
            vec![
                FilterColumn::new("name", FilterKind::Text),
                FilterColumn::new("age", FilterKind::Number),
            ],
            cx,
        )
    });
    let events = Events::default();
    let sink = events.clone();
    cx.update(|window, cx| {
        window.activate_window();
        cx.subscribe(&builder, move |_, event: &FilterEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
        .detach();
    });
    cx.run_until_parked();
    (builder, cx, events)
}

fn sel(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn click(cx: &mut VisualTestContext, selector: String) {
    let at = cx
        .debug_bounds(sel(selector.clone()))
        .unwrap_or_else(|| panic!("{selector} not drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
}

fn root(builder: &Entity<FilterBuilder>, cx: &VisualTestContext) -> u32 {
    builder.read_with(cx, |b, _| b.model().root().id().index())
}

#[gpui::test]
fn it_starts_empty_with_an_add_button(cx: &mut TestAppContext) {
    let (builder, cx, _) = open(cx);
    assert!(cx.debug_bounds("filter-apply").is_some());
    builder.read_with(cx, |b, _| assert_eq!(b.filter().children, []));
}

#[gpui::test]
fn adding_a_condition_draws_a_row_and_reports_a_change(cx: &mut TestAppContext) {
    let (builder, cx, events) = open(cx);
    let root = root(&builder, cx);
    click(cx, format!("filter-add-{root}"));
    let id = builder.read_with(cx, |b, _| b.model().root().conditions()[0].id().index());
    assert!(
        cx.debug_bounds(sel(format!("filter-column-{id}")))
            .is_some()
    );
    assert!(cx.debug_bounds(sel(format!("filter-value-{id}"))).is_some());
    assert_eq!(*events.borrow(), [FilterEvent::Change]);
    builder.read_with(cx, |b, _| assert_eq!(b.filter().children, []));
}

#[gpui::test]
fn typing_a_value_completes_the_condition(cx: &mut TestAppContext) {
    let (builder, cx, _) = open(cx);
    let root = root(&builder, cx);
    click(cx, format!("filter-add-{root}"));
    let id = builder.read_with(cx, |b, _| b.model().root().conditions()[0].id().index());
    click(cx, format!("filter-value-{id}"));
    cx.simulate_input("ada");
    builder.read_with(cx, |b, _| {
        assert_eq!(b.filter().describe(), "name contains 'ada'");
    });
}

#[gpui::test]
fn enter_in_a_value_box_applies(cx: &mut TestAppContext) {
    let (builder, cx, events) = open(cx);
    let root = root(&builder, cx);
    click(cx, format!("filter-add-{root}"));
    let id = builder.read_with(cx, |b, _| b.model().root().conditions()[0].id().index());
    click(cx, format!("filter-value-{id}"));
    cx.simulate_input("x");
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().last(), Some(&FilterEvent::Apply));
    let _ = builder;
}

#[gpui::test]
fn the_apply_button_applies_and_clear_empties(cx: &mut TestAppContext) {
    let (builder, cx, events) = open(cx);
    click(cx, "filter-apply".into());
    assert_eq!(*events.borrow(), [FilterEvent::Apply]);
    let root = root(&builder, cx);
    click(cx, format!("filter-add-{root}"));
    click(cx, "filter-clear".into());
    builder.read_with(cx, |b, _| assert_eq!(b.model().root().children, []));
    assert_eq!(events.borrow().last(), Some(&FilterEvent::Change));
}

#[gpui::test]
fn groups_nest_switch_combinator_and_remove(cx: &mut TestAppContext) {
    let (builder, cx, _) = open(cx);
    let root = root(&builder, cx);
    click(cx, format!("filter-add-group-{root}"));
    let group = builder.read_with(cx, |b, _| match &b.model().root().children[0] {
        FilterNode::Group(g) => g.id().index(),
        FilterNode::Condition(_) => panic!("a group"),
    });
    click(cx, format!("filter-add-{group}"));
    click(cx, format!("filter-or-{group}"));
    builder.read_with(cx, |b, _| match &b.model().root().children[0] {
        FilterNode::Group(g) => {
            assert_eq!(g.combinator, Combinator::Or);
            assert_eq!(g.children.len(), 1);
        }
        FilterNode::Condition(_) => panic!("a group"),
    });
    click(cx, format!("filter-remove-{group}"));
    builder.read_with(cx, |b, _| assert_eq!(b.model().root().children, []));
    assert!(cx.debug_bounds(sel(format!("filter-or-{group}"))).is_none());
}

#[gpui::test]
fn removing_a_condition_drops_its_boxes(cx: &mut TestAppContext) {
    let (builder, cx, _) = open(cx);
    let root = root(&builder, cx);
    click(cx, format!("filter-add-{root}"));
    click(cx, format!("filter-add-{root}"));
    let ids: Vec<u32> = builder.read_with(cx, |b, _| {
        b.model()
            .root()
            .conditions()
            .iter()
            .map(|c| c.id().index())
            .collect()
    });
    click(cx, format!("filter-remove-{}", ids[0]));
    assert!(
        cx.debug_bounds(sel(format!("filter-value-{}", ids[0])))
            .is_none()
    );
    assert!(
        cx.debug_bounds(sel(format!("filter-value-{}", ids[1])))
            .is_some()
    );
    builder.read_with(cx, |b, _| assert_eq!(b.boxes.len(), 1));
}

#[gpui::test]
fn operators_without_operands_hide_the_value_box_and_between_shows_two(cx: &mut TestAppContext) {
    let (builder, cx, _) = open(cx);
    let id = builder
        .update(cx, FilterBuilder::add_condition)
        .unwrap()
        .index();
    cx.run_until_parked();
    assert!(cx.debug_bounds(sel(format!("filter-value-{id}"))).is_some());
    builder.update(cx, |b, cx| {
        b.edit(cx, |m| m.set_op(FilterId(id), FilterOp::IsNull));
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds(sel(format!("filter-value-{id}"))).is_none());
    builder.update(cx, |b, cx| {
        b.edit(cx, |m| {
            m.set_column(FilterId(id), "age");
            m.set_op(FilterId(id), FilterOp::Between)
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds(sel(format!("filter-value-{id}"))).is_some());
    assert!(cx.debug_bounds(sel(format!("filter-upper-{id}"))).is_some());
}

#[gpui::test]
fn a_flat_bar_adds_rows_switches_their_join_and_clear_applies_with_one_empty_row(
    cx: &mut TestAppContext,
) {
    let (builder, cx, events) = open(cx);
    builder.update(cx, |b, cx| {
        b.flat = true;
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "filter-add-first".into());
    let first = builder.read_with(cx, |b, _| b.model().root().conditions()[0].id().index());
    click(cx, format!("filter-add-after-{first}"));
    builder.read_with(cx, |b, _| {
        assert_eq!(b.model().root().conditions().len(), 2);
    });
    let second = builder.read_with(cx, |b, _| b.model().root().conditions()[1].id().index());
    click(cx, format!("filter-join-{second}"));
    builder.read_with(cx, |b, _| {
        let conditions = b.model().root().conditions();
        assert_eq!(conditions[1].join, Combinator::Or);
        assert_eq!(
            conditions[0].join,
            Combinator::And,
            "the first has none to switch"
        );
    });

    events.borrow_mut().clear();
    click(cx, "filter-clear".into());
    builder.read_with(cx, |b, _| {
        assert_eq!(b.model().root().conditions().len(), 1, "one row to type in");
        assert_eq!(b.filter().children, [], "and nothing to filter with");
    });
    assert_eq!(events.borrow().last(), Some(&FilterEvent::Apply));
}

#[gpui::test]
fn a_pushed_condition_is_complete_and_shows_its_value(cx: &mut TestAppContext) {
    let (builder, cx, _) = open(cx);
    let id = cx.update(|window, cx| {
        builder.update(cx, |b, cx| {
            b.push_condition("age", FilterOp::Ge, "18", window, cx)
        })
    });
    assert!(id.is_some());
    builder.read_with(cx, |b, _| {
        let filter = b.filter();
        let condition = filter.conditions()[0];
        assert_eq!(
            (
                condition.column.as_ref(),
                condition.op,
                condition.value.as_ref()
            ),
            ("age", FilterOp::Ge, "18")
        );
    });
    let unknown = cx.update(|window, cx| {
        builder.update(cx, |b, cx| {
            b.push_condition("gone", FilterOp::Eq, "1", window, cx)
        })
    });
    assert_eq!(unknown, None);

    let id = id.unwrap();
    assert!(builder.update(cx, |b, cx| b.remove(id, cx)));
    assert!(builder.read_with(cx, |b, _| b.filter().conditions().is_empty()));
    assert!(
        !builder.update(cx, |b, cx| b.remove(id, cx)),
        "already gone"
    );
    cx.run_until_parked();
    assert!(
        cx.debug_bounds(sel(format!("filter-value-{}", id.index())))
            .is_none()
    );
}
