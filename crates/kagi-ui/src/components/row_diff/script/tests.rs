use super::*;
use crate::components::row_diff::compare::compare;

fn set(columns: &[&str], rows: &[&[&str]]) -> ResultSet {
    ResultSet::new(
        columns.iter().map(|c| (*c).into()).collect(),
        rows.iter()
            .map(|r| r.iter().map(|c| (*c).into()).collect())
            .collect(),
    )
}

fn id() -> Vec<SharedString> {
    vec!["id".into()]
}

fn script(
    old: &ResultSet,
    new: &ResultSet,
    options: &ScriptOptions,
) -> Result<Script, ScriptError> {
    sync_script(old, new, &compare(old, new, &id()), &id(), options)
}

#[test]
fn deletes_come_first_then_updates_then_inserts() {
    let old = set(
        &["id", "name"],
        &[&["1", "Ada"], &["2", "Grace"], &["3", "Linus"]],
    );
    let new = set(
        &["id", "name"],
        &[&["1", "Ada L."], &["3", "Linus"], &["4", "Barbara"]],
    );
    let script = script(&old, &new, &ScriptOptions::new("users")).unwrap();
    assert_eq!(
        script.text,
        "DELETE FROM \"users\" WHERE \"id\" = '2';\n\
         UPDATE \"users\" SET \"name\" = 'Ada L.' WHERE \"id\" = '1';\n\
         INSERT INTO \"users\" (\"id\", \"name\") VALUES ('4', 'Barbara');"
    );
    assert_eq!((script.deletes, script.updates, script.inserts), (1, 1, 1));
}

#[test]
fn an_update_sets_only_the_cells_that_differ() {
    let old = set(&["id", "a", "b"], &[&["1", "x", "y"]]);
    let new = set(&["id", "a", "b"], &[&["1", "x", "z"]]);
    let text = script(&old, &new, &ScriptOptions::new("t")).unwrap().text;
    assert_eq!(text, "UPDATE \"t\" SET \"b\" = 'z' WHERE \"id\" = '1';");
}

#[test]
fn null_is_written_as_null_and_matched_with_is_null() {
    let old = set(&["id", "n"], &[&["1", "x"]]);
    let new = set(&["id", "n"], &[&["1", NULL_CELL]]);
    let text = script(&old, &new, &ScriptOptions::new("t")).unwrap().text;
    assert_eq!(text, "UPDATE \"t\" SET \"n\" = NULL WHERE \"id\" = '1';");
    let gone = set(&["id", "n"], &[&[NULL_CELL, "x"]]);
    let none = set(&["id", "n"], &[]);
    let text = script(&gone, &none, &ScriptOptions::new("t")).unwrap().text;
    assert_eq!(text, "DELETE FROM \"t\" WHERE \"id\" IS NULL;");
}

#[test]
fn quotes_in_values_and_names_are_doubled() {
    let old = set(&["id"], &[]);
    let new = set(&["id", "a\"b"], &[&["1", "it's"]]);
    let text = script(&old, &new, &ScriptOptions::new("s.t")).unwrap().text;
    assert_eq!(
        text,
        "INSERT INTO \"s\".\"t\" (\"id\", \"a\"\"b\") VALUES ('1', 'it''s');"
    );
}

#[test]
fn identifier_quoting_follows_the_dialect() {
    let old = set(&["id"], &[&["1"]]);
    let new = set(&["id"], &[]);
    let mut options = ScriptOptions::new("t");
    options.quoting = Quoting::Backtick;
    assert_eq!(
        script(&old, &new, &options).unwrap().text,
        "DELETE FROM `t` WHERE `id` = '1';"
    );
    options.quoting = Quoting::Bracket;
    assert_eq!(
        script(&old, &new, &options).unwrap().text,
        "DELETE FROM [t] WHERE [id] = '1';"
    );
}

#[test]
fn bare_numbers_are_opt_in_and_skip_leading_zeros() {
    let old = set(&["id", "v"], &[]);
    let new = set(
        &["id", "v"],
        &[&["1", "007"], &["2", "-1.5"], &["3", "1e5"]],
    );
    let mut options = ScriptOptions::new("t");
    let quoted = script(&old, &new, &options).unwrap().text;
    assert!(quoted.contains("VALUES ('1', '007')"));
    options.bare_numbers = true;
    let bare = script(&old, &new, &options).unwrap().text;
    assert!(bare.contains("VALUES (1, '007')"));
    assert!(bare.contains("VALUES (2, -1.5)"));
    assert!(bare.contains("VALUES (3, '1e5')"));
}

#[test]
fn a_composite_key_filters_on_every_part() {
    let old = set(&["a", "b", "v"], &[&["1", "2", "x"]]);
    let new = set(&["a", "b", "v"], &[&["1", "2", "y"]]);
    let key: Vec<SharedString> = vec!["a".into(), "b".into()];
    let comparison = compare(&old, &new, &key);
    let text = sync_script(&old, &new, &comparison, &key, &ScriptOptions::new("t"))
        .unwrap()
        .text;
    assert_eq!(
        text,
        "UPDATE \"t\" SET \"v\" = 'y' WHERE \"a\" = '1' AND \"b\" = '2';"
    );
}

#[test]
fn nothing_to_do_gives_an_empty_script() {
    let same = set(&["id"], &[&["1"]]);
    let script = script(&same, &same, &ScriptOptions::new("t")).unwrap();
    assert_eq!(script, Script::default());
}

#[test]
fn positional_comparisons_and_empty_tables_are_refused() {
    let one = set(&["id"], &[&["1"]]);
    let comparison = compare(&one, &one, &[]);
    assert_eq!(
        sync_script(&one, &one, &comparison, &[], &ScriptOptions::new("t")),
        Err(ScriptError::NotKeyed)
    );
    assert_eq!(
        script(&one, &one, &ScriptOptions::new(" ")),
        Err(ScriptError::NoTable)
    );
}

#[test]
fn mysql_strings_double_backslashes_and_the_standard_dialect_does_not() {
    let old = set(&["id"], &[]);
    let new = set(&["id", "path"], &[&["1", "C:\\dir\\it's"]]);
    let standard = script(&old, &new, &ScriptOptions::new("t")).unwrap().text;
    assert!(standard.contains("'C:\\dir\\it''s'"), "{standard}");
    let mut options = ScriptOptions::new("t");
    options.quoting = Quoting::Backtick;
    let mysql = script(&old, &new, &options).unwrap().text;
    assert!(mysql.contains("'C:\\\\dir\\\\it''s'"), "{mysql}");
}

#[test]
fn plain_numbers() {
    for yes in ["0", "7", "-3", "0.5", "10.25", "-0.1"] {
        assert!(is_plain_number(yes), "{yes}");
    }
    for no in [
        "",
        "-",
        "007",
        "1.",
        ".5",
        "1e3",
        "1,000",
        "+1",
        "1.2.3",
        "1234567890123456",
    ] {
        assert!(!is_plain_number(no), "{no}");
    }
}
