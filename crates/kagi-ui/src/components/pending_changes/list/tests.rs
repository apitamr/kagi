use super::*;

fn list() -> PendingList {
    let mut list = PendingList::new();
    list.record(0, 1, "a", "b");
    list.record(2, 0, "x", "y");
    list.record(0, 2, "p", "q");
    list
}

#[test]
fn an_edit_that_changes_nothing_is_not_recorded() {
    let mut list = PendingList::new();
    assert!(!list.record(0, 0, "same", "same"));
    assert!(list.is_empty());
}

#[test]
fn editing_a_cell_again_keeps_the_first_original() {
    let mut list = PendingList::new();
    assert!(list.record(1, 1, "a", "b"));
    assert!(list.record(1, 1, "b", "c"));
    assert_eq!(list.len(), 1);
    let edit = list.get(1, 1).expect("pending");
    assert_eq!((edit.original.as_ref(), edit.value.as_ref()), ("a", "c"));
    assert!(
        !list.record(1, 1, "c", "c"),
        "same text again changes nothing"
    );
}

#[test]
fn putting_the_original_back_drops_the_edit() {
    let mut list = PendingList::new();
    list.record(1, 1, "a", "b");
    assert!(list.record(1, 1, "b", "a"));
    assert!(list.is_empty());
}

#[test]
fn counts_cells_and_rows() {
    let list = list();
    assert_eq!(list.len(), 3);
    assert_eq!(list.row_count(), 2);
    assert_eq!(list.cells().collect::<Vec<_>>(), [(0, 1), (2, 0), (0, 2)]);
}

#[test]
fn reverting_a_row_returns_its_edits_and_keeps_the_others() {
    let mut list = list();
    let reverted = list.revert_row(0);
    assert_eq!(
        reverted.iter().map(|e| e.column).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(list.cells().collect::<Vec<_>>(), [(2, 0)]);
    assert_eq!(list.revert_row(0).len(), 0);
}

#[test]
fn reverting_a_cell_or_the_last_edit() {
    let mut list = list();
    assert_eq!(list.revert_cell(2, 0).map(|e| e.original), Some("x".into()));
    assert!(list.revert_cell(2, 0).is_none());
    assert_eq!(list.revert_last().map(|e| (e.row, e.column)), Some((0, 2)));
    assert_eq!(list.len(), 1);
}

#[test]
fn take_empties_the_list() {
    let mut list = list();
    assert_eq!(list.take().len(), 3);
    assert!(list.is_empty());
    assert!(list.revert_last().is_none());
}

#[test]
fn edits_keep_the_order_cells_were_first_edited() {
    let mut list = list();
    list.record(0, 1, "b", "again");
    let order: Vec<(usize, usize)> = list.edits().iter().map(|e| (e.row, e.column)).collect();
    assert_eq!(order, [(0, 1), (2, 0), (0, 2)]);
    assert_eq!(list.revert_last().map(|e| (e.row, e.column)), Some((0, 2)));
}

#[test]
fn counts_stay_right_through_reverts() {
    let mut list = list();
    assert_eq!((list.len(), list.row_count()), (3, 2));
    list.revert_cell(0, 1);
    assert_eq!((list.len(), list.row_count()), (2, 2));
    list.revert_cell(0, 2);
    assert_eq!((list.len(), list.row_count()), (1, 1));
    list.take();
    assert_eq!((list.len(), list.row_count()), (0, 0));
}

#[test]
fn a_paste_of_a_hundred_thousand_cells_is_not_quadratic() {
    let mut list = PendingList::new();
    let started = std::time::Instant::now();
    for row in 0..100_000 {
        list.record(row, 0, "a", "b");
    }
    assert_eq!((list.len(), list.row_count()), (100_000, 100_000));
    assert_eq!(list.revert_row(99_999).len(), 1);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "took {:?}",
        started.elapsed()
    );
}
