use std::cell::Cell;

use super::*;

fn words(list: &[&str]) -> impl Fn(&str) -> Vec<String> {
    let list: Vec<String> = list.iter().map(|w| (*w).to_owned()).collect();
    move |text: &str| {
        list.iter()
            .filter(|w| w.starts_with(text))
            .cloned()
            .collect()
    }
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| (*w).to_owned()).collect()
}

#[test]
fn the_shared_prefix_of_candidates() {
    assert_eq!(common_prefix(&strings(&["select", "set", "show"])), "s");
    assert_eq!(
        common_prefix(&strings(&["show tables", "show columns"])),
        "show "
    );
    assert_eq!(common_prefix(&strings(&["one"])), "one");
    assert_eq!(common_prefix(&[]), "");
    assert_eq!(common_prefix(&strings(&["abc", "xyz"])), "");
    assert_eq!(
        common_prefix(&strings(&["héllo", "hélp"])),
        "hél",
        "by characters"
    );
    assert_eq!(common_prefix(&strings(&["same", "same"])), "same");
}

#[test]
fn a_lone_candidate_completes_at_once() {
    let mut run = Completion::default();
    let all = words(&["select", "set"]);
    assert_eq!(run.tab("sel", true, &all).as_deref(), Some("select"));
}

#[test]
fn the_first_tab_extends_to_the_shared_prefix_and_then_tab_steps_through() {
    let mut run = Completion::default();
    let all = words(&["show tables", "show columns", "set"]);
    assert_eq!(run.tab("sh", true, &all).as_deref(), Some("show "));
    assert_eq!(
        run.tab("show ", true, &all).as_deref(),
        Some("show columns")
    );
    assert_eq!(
        run.tab("show columns", true, &all).as_deref(),
        Some("show tables")
    );
    assert_eq!(
        run.tab("show tables", true, &all).as_deref(),
        Some("show columns"),
        "wraps"
    );
    assert_eq!(
        run.tab("show columns", false, &all).as_deref(),
        Some("show tables"),
        "Shift-Tab goes back"
    );
}

#[test]
fn with_no_prefix_to_gain_tab_goes_straight_to_the_candidates() {
    let mut run = Completion::default();
    let all = words(&["select", "set"]);
    assert_eq!(run.tab("se", true, &all).as_deref(), Some("select"));
    assert_eq!(run.tab("select", true, &all).as_deref(), Some("set"));
    let mut back = Completion::default();
    assert_eq!(
        back.tab("se", false, &all).as_deref(),
        Some("set"),
        "Shift-Tab starts at the last"
    );
}

#[test]
fn editing_the_text_starts_a_new_run() {
    let mut run = Completion::default();
    let asked = Cell::new(0);
    let all = words(&["select", "set", "show"]);
    let counted = |text: &str| {
        asked.set(asked.get() + 1);
        all(text)
    };
    assert_eq!(run.tab("se", true, counted).as_deref(), Some("select"));
    assert_eq!(asked.get(), 1);
    assert_eq!(
        run.tab("select", true, |_| panic!("asked again"))
            .as_deref(),
        Some("set")
    );
    let counted = |text: &str| {
        asked.set(asked.get() + 1);
        all(text)
    };
    assert_eq!(run.tab("sh", true, counted).as_deref(), Some("show"));
    assert_eq!(asked.get(), 2);
}

#[test]
fn nothing_to_complete_gives_none_and_is_not_stuck() {
    let mut run = Completion::default();
    let all = words(&["select"]);
    assert_eq!(run.tab("zzz", true, &all), None);
    assert_eq!(run.tab("zzz", false, &all), None);
    assert_eq!(run.tab("", true, words(&[])), None);
    assert_eq!(
        run.tab("sel", true, &all).as_deref(),
        Some("select"),
        "a later text still works"
    );
}

#[test]
fn duplicates_count_once_and_reset_forgets_the_run() {
    let mut run = Completion::default();
    let twice = |_: &str| strings(&["b", "a", "b"]);
    assert_eq!(run.tab("", true, twice).as_deref(), Some("a"));
    assert_eq!(
        run.tab("a", true, |_| panic!("asked again")).as_deref(),
        Some("b")
    );
    assert_eq!(
        run.tab("b", true, |_| panic!("asked again")).as_deref(),
        Some("a")
    );
    run.reset();
    assert_eq!(
        run.tab("a", true, |_| strings(&["abc"])).as_deref(),
        Some("abc")
    );
}

#[test]
fn tab_on_the_only_candidate_already_typed_does_nothing() {
    let mut run = Completion::default();
    let list = words(&["show tables"]);
    assert_eq!(run.tab("show tables", true, &list), None);
    assert_eq!(run.tab("show tables", false, &list), None);
}
