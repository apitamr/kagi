use super::*;

fn model() -> FilterModel {
    FilterModel::new(vec![
        FilterColumn::new("name", FilterKind::Text),
        FilterColumn::new("age", FilterKind::Number).label("Age"),
        FilterColumn::new("active", FilterKind::Boolean),
    ])
}

fn root(m: &FilterModel) -> FilterId {
    m.root().id()
}

#[test]
fn a_new_condition_takes_the_first_column_and_its_default_operator() {
    let mut m = model();
    let id = m.add_condition(root(&m)).unwrap();
    let c = m.condition(id).unwrap();
    assert_eq!((c.column.as_ref(), c.op), ("name", FilterOp::Contains));
    assert!(!c.is_complete());
}

#[test]
fn no_columns_means_no_conditions() {
    let mut m = FilterModel::new(vec![]);
    assert_eq!(m.add_condition(root(&m)), None);
}

#[test]
fn groups_nest_and_conditions_go_into_them() {
    let mut m = model();
    let group = m.add_group(root(&m)).unwrap();
    let inner = m.add_group(group).unwrap();
    let c = m.add_condition(inner).unwrap();
    assert_eq!(m.ids().len(), 4);
    assert!(m.condition(c).is_some());
    assert_eq!(m.add_condition(FilterId(999)), None);
    assert_eq!(m.add_group(FilterId(999)), None);
}

#[test]
fn removing_a_group_takes_what_is_inside_and_the_root_stays() {
    let mut m = model();
    let group = m.add_group(root(&m)).unwrap();
    let c = m.add_condition(group).unwrap();
    assert!(m.remove(group));
    assert!(m.condition(c).is_none());
    assert_eq!(m.ids(), [root(&m)]);
    assert!(!m.remove(root(&m)), "the root can't go");
    assert!(!m.remove(group), "already gone");
}

#[test]
fn ids_are_not_reused() {
    let mut m = model();
    let a = m.add_condition(root(&m)).unwrap();
    m.remove(a);
    let b = m.add_condition(root(&m)).unwrap();
    assert_ne!(a, b);
}

#[test]
fn changing_the_column_keeps_a_valid_operator_and_resets_an_invalid_one() {
    let mut m = model();
    let c = m.add_condition(root(&m)).unwrap();
    assert!(m.set_op(c, FilterOp::StartsWith));
    assert!(m.set_column(c, "age"));
    assert_eq!(m.condition(c).unwrap().op, FilterOp::Eq);
    assert!(m.set_op(c, FilterOp::Gt));
    assert!(m.set_column(c, "name"));
    assert_eq!(m.condition(c).unwrap().op, FilterOp::Contains);
    assert!(m.set_op(c, FilterOp::IsNull));
    assert!(m.set_column(c, "age"));
    assert_eq!(
        m.condition(c).unwrap().op,
        FilterOp::IsNull,
        "NULL checks fit both"
    );
    assert!(!m.set_column(c, "age"), "same column");
    assert!(!m.set_column(c, "nope"), "unknown column");
}

#[test]
fn an_operator_the_column_does_not_offer_is_refused() {
    let mut m = model();
    let c = m.add_condition(root(&m)).unwrap();
    assert!(!m.set_op(c, FilterOp::Gt));
    assert_eq!(m.condition(c).unwrap().op, FilterOp::Contains);
}

#[test]
fn completeness_follows_the_operand_count() {
    let mut m = model();
    let c = m.add_condition(root(&m)).unwrap();
    m.set_column(c, "age");
    m.set_op(c, FilterOp::Gt);
    assert!(!m.condition(c).unwrap().is_complete());
    m.set_value(c, "  ");
    assert!(!m.condition(c).unwrap().is_complete(), "blanks don't count");
    m.set_value(c, "3");
    assert!(m.condition(c).unwrap().is_complete());
    m.set_op(c, FilterOp::Between);
    assert!(!m.condition(c).unwrap().is_complete());
    m.set_upper(c, "9");
    assert!(m.condition(c).unwrap().is_complete());
    m.set_op(c, FilterOp::IsNull);
    m.set_value(c, "");
    m.set_upper(c, "");
    assert!(m.condition(c).unwrap().is_complete(), "no operands needed");
}

#[test]
fn pruning_drops_incomplete_conditions_and_the_groups_they_empty() {
    let mut m = model();
    let kept = m.add_condition(root(&m)).unwrap();
    m.set_value(kept, "ada");
    m.add_condition(root(&m)).unwrap();
    let group = m.add_group(root(&m)).unwrap();
    m.add_condition(group).unwrap();
    let other = m.add_group(root(&m)).unwrap();
    let inner = m.add_condition(other).unwrap();
    m.set_column(inner, "active");
    m.set_op(inner, FilterOp::IsTrue);
    let pruned = m.root().pruned();
    assert_eq!(pruned.children.len(), 2);
    assert_eq!(pruned.conditions().len(), 2);
    assert_eq!(
        pruned.describe(),
        "(name contains 'ada' AND active is true)"
    );
    assert_eq!(m.root().conditions().len(), 4);
}

#[test]
fn describing_nested_groups_and_combinators() {
    let mut m = model();
    let a = m.add_condition(root(&m)).unwrap();
    m.set_value(a, "x");
    let group = m.add_group(root(&m)).unwrap();
    m.set_combinator(group, Combinator::Or);
    let b = m.add_condition(group).unwrap();
    m.set_column(b, "age");
    m.set_op(b, FilterOp::Between);
    m.set_value(b, "1");
    m.set_upper(b, "5");
    let c = m.add_condition(group).unwrap();
    m.set_column(c, "age");
    m.set_op(c, FilterOp::IsNull);
    assert_eq!(
        m.root().pruned().describe(),
        "(name contains 'x' AND (age is between '1' and '5' OR age is NULL))"
    );
    assert!(m.set_combinator(root(&m), Combinator::Or));
    assert!(!m.set_combinator(root(&m), Combinator::Or));
    assert_eq!(FilterModel::new(vec![]).root().describe(), "");
}

#[test]
fn operator_keys_round_trip() {
    for kind in [
        FilterKind::Text,
        FilterKind::Number,
        FilterKind::Date,
        FilterKind::Boolean,
        FilterKind::Spatial,
    ] {
        for op in kind.operators() {
            assert_eq!(FilterOp::from_key(op.key()), Some(*op));
        }
    }
    assert_eq!(FilterOp::from_key("nope"), None);
}

#[test]
fn shapes_match_their_text_first_and_can_be_in_an_area() {
    let ops = FilterKind::Spatial.operators();
    assert_eq!(
        ops.first(),
        Some(&FilterOp::Contains),
        "typing still matches text"
    );
    assert!(ops.contains(&FilterOp::InArea));
    assert_eq!(FilterOp::InArea.operands(), 1, "one box, as text");
    assert!(!FilterKind::Text.operators().contains(&FilterOp::InArea));
}
