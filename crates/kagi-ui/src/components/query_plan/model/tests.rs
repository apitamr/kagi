use super::*;

fn ids(path: &[SharedString]) -> Vec<&str> {
    path.iter().map(AsRef::as_ref).collect()
}

fn plan() -> Vec<PlanNode> {
    vec![
        PlanNode::new("join", "Hash Join")
            .time(90.)
            .child(
                PlanNode::new("scan-a", "Seq Scan")
                    .time(60.)
                    .child(PlanNode::new("leaf", "Leaf").time(5.)),
            )
            .child(PlanNode::new("scan-b", "Index Scan").time(20.)),
    ]
}

#[test]
fn the_slowest_path_follows_the_largest_time() {
    assert_eq!(ids(&slowest_path(&plan())), ["join", "scan-a", "leaf"]);
}

#[test]
fn cost_ranks_when_no_step_has_a_time() {
    let plan = vec![
        PlanNode::new("a", "A")
            .cost(10.)
            .child(PlanNode::new("b", "B").cost(3.))
            .child(PlanNode::new("c", "C").cost(7.)),
    ];
    assert_eq!(ids(&slowest_path(&plan)), ["a", "c"]);
}

#[test]
fn ties_and_missing_figures_go_to_the_first_known() {
    let plan = vec![
        PlanNode::new("a", "A")
            .time(1.)
            .child(PlanNode::new("none", "None"))
            .child(PlanNode::new("x", "X").time(2.))
            .child(PlanNode::new("y", "Y").time(2.)),
    ];
    assert_eq!(ids(&slowest_path(&plan)), ["a", "x"]);
}

#[test]
fn the_heaviest_root_starts_the_path() {
    let plan = vec![
        PlanNode::new("a", "A").time(1.),
        PlanNode::new("b", "B").time(9.),
    ];
    assert_eq!(ids(&slowest_path(&plan)), ["b"]);
    assert_eq!(slowest_path(&[]).len(), 0);
}

#[test]
fn nan_never_wins() {
    let plan = vec![
        PlanNode::new("a", "A").time(f64::NAN),
        PlanNode::new("b", "B").time(0.5),
    ];
    assert_eq!(ids(&slowest_path(&plan)), ["b"]);
}

#[test]
fn numbers_group_thousands_and_trim_zeros() {
    assert_eq!(format_number(0.), "0");
    assert_eq!(format_number(1_234_567.891), "1,234,567.89");
    assert_eq!(format_number(12.5), "12.5");
    assert_eq!(format_number(1000.), "1,000");
    assert_eq!(format_number(-1234.5), "-1,234.5");
    assert_eq!(format_number(-0.001), "0");
    assert_eq!(format_number(f64::INFINITY), "–");
}

#[test]
fn times_pick_a_unit() {
    assert_eq!(format_time(0.85), "850 µs");
    assert_eq!(format_time(12.5), "12.5 ms");
    assert_eq!(format_time(2400.), "2.4 s");
    assert_eq!(format_time(f64::NAN), "–");
}
