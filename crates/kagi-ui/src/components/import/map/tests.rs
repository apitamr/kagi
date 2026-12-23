use super::*;

fn names(list: &[&str]) -> Vec<SharedString> {
    list.iter()
        .map(|s| SharedString::from((*s).to_owned()))
        .collect()
}

#[test]
fn exact_names_win_over_loose_ones() {
    let mapping = auto_map(&names(&["id", "Name"]), &names(&["name", "Name", "id"]));
    assert_eq!(mapping, [Some(2), Some(1)], "Name goes to Name, not name");
}

#[test]
fn case_and_punctuation_are_ignored_in_the_second_pass() {
    let mapping = auto_map(
        &names(&["User ID", "created-at", "Email"]),
        &names(&["user_id", "createdAt", "email"]),
    );
    assert_eq!(mapping, [Some(0), Some(1), Some(2)]);
}

#[test]
fn a_target_is_used_once_and_unknown_sources_are_skipped() {
    let mapping = auto_map(&names(&["a", "A", "zzz"]), &names(&["a"]));
    assert_eq!(mapping, [Some(0), None, None]);
    assert_eq!(auto_map(&[], &names(&["a"])), []);
    assert_eq!(auto_map(&names(&["a"]), &[]), [None]);
}

#[test]
fn names_with_nothing_but_punctuation_never_match() {
    assert_eq!(auto_map(&names(&["--"]), &names(&["__"])), [None]);
}

#[test]
fn assigning_a_taken_target_clears_the_other_source() {
    let mut mapping = vec![Some(0), Some(1), None];
    assert!(assign(&mut mapping, 2, Some(0)));
    assert_eq!(mapping, [None, Some(1), Some(0)]);
    assert!(assign(&mut mapping, 2, None));
    assert!(!assign(&mut mapping, 2, None), "no change");
    assert!(!assign(&mut mapping, 9, Some(0)), "no such source");
    assert_eq!(mapping, [None, Some(1), None]);
}

#[test]
fn applying_reshapes_rows_to_the_target_columns() {
    let data = ImportData {
        columns: names(&["a", "b", "c"]),
        rows: vec![names(&["1", "2", "3"]), names(&["4", "5", "6"])],
        ragged: 0,
    };
    let rows = apply(&data, &[Some(2), None, Some(0)], 4);
    assert_eq!(rows[0], ["3", NULL_CELL, "1", NULL_CELL]);
    assert_eq!(rows[1], ["6", NULL_CELL, "4", NULL_CELL]);
    let rows = apply(&data, &[Some(9)], 2);
    assert_eq!(rows[0], [NULL_CELL, NULL_CELL]);
    assert_eq!(
        apply(&ImportData::default(), &[], 3),
        Vec::<Vec<SharedString>>::new()
    );
}
