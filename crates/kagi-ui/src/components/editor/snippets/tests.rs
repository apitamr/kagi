use super::*;

#[test]
fn the_cursor_marker_sets_the_cursor_and_vanishes() {
    let e = expand("SELECT $0 FROM t", "");
    assert_eq!(e.text, "SELECT  FROM t");
    assert_eq!(e.cursor, 7);
}

#[test]
fn without_a_marker_the_cursor_goes_to_the_end() {
    let e = expand("COMMIT", "");
    assert_eq!((e.text.as_str(), e.cursor), ("COMMIT", 6));
}

#[test]
fn only_the_first_marker_counts() {
    let e = expand("a$0b$0c", "");
    assert_eq!((e.text.as_str(), e.cursor), ("abc", 1));
}

#[test]
fn line_breaks_keep_the_indentation() {
    let e = expand("SELECT *\nFROM $0\nWHERE 1", "    ");
    assert_eq!(e.text, "SELECT *\n    FROM \n    WHERE 1");
    assert_eq!(e.cursor, "SELECT *\n    FROM ".len());
}

#[test]
fn an_escaped_dollar_is_literal() {
    let e = expand("price \\$0 and $0", "");
    assert_eq!(e.text, "price $0 and ");
    assert_eq!(e.cursor, "price $0 and ".len());
    let e = expand("a $1 b", "");
    assert_eq!(e.text, "a $1 b", "other placeholders are text");
}

#[test]
fn unicode_bodies_give_byte_offsets() {
    let e = expand("é$0ü", "");
    assert_eq!((e.text.as_str(), e.cursor), ("éü", 2));
}

#[test]
fn the_word_before_the_cursor() {
    let text = "SELECT sel";
    assert_eq!(word_before(text, 10), 7..10);
    assert_eq!(word_before(text, 6), 0..6);
    assert_eq!(word_before(text, 7), 7..7, "after a space: no word");
    assert_eq!(word_before("a_b1", 4), 0..4);
    assert_eq!(word_before("", 0), 0..0);
    assert_eq!(word_before("héllo", "héllo".len()), 0.."héllo".len());
    assert_eq!(word_before("x", 99), 0..1, "past the end");
}

#[test]
fn finding_a_snippet_ignores_case_and_empty_words() {
    let list = vec![
        Snippet::new("sel", "SELECT $0"),
        Snippet::new("ins", "INSERT"),
    ];
    assert_eq!(find(&list, "SEL").map(|s| s.trigger.as_ref()), Some("sel"));
    assert_eq!(find(&list, "se"), None);
    assert_eq!(find(&list, ""), None);
}

#[test]
fn the_indent_of_a_line() {
    let text = "a\n  \tb\nc";
    assert_eq!(line_indent(text, 5), "  \t");
    assert_eq!(line_indent(text, 0), "");
    assert_eq!(line_indent(text, 8), "");
    assert_eq!(line_indent("   ", 3), "   ");
}
