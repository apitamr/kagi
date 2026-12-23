use super::*;

fn texts(sql: &str) -> Vec<&str> {
    statements(sql).into_iter().map(|r| &sql[r]).collect()
}

#[test]
fn statements_split_on_semicolons_and_are_trimmed() {
    assert_eq!(
        texts("SELECT 1; SELECT 2;\n\nSELECT 3"),
        ["SELECT 1", "SELECT 2", "SELECT 3"]
    );
    assert_eq!(texts("  SELECT 1  ;  "), ["SELECT 1"]);
}

#[test]
fn empty_and_blank_statements_are_skipped() {
    assert_eq!(texts(""), Vec::<&str>::new());
    assert_eq!(texts(" ;; \n ; "), Vec::<&str>::new());
    assert_eq!(texts(";SELECT 1;;"), ["SELECT 1"]);
}

#[test]
fn a_semicolon_inside_a_string_or_quoted_name_does_not_split() {
    assert_eq!(
        texts("SELECT 'a;b'; SELECT 2"),
        ["SELECT 'a;b'", "SELECT 2"]
    );
    assert_eq!(
        texts("SELECT 'it''s;'; SELECT 2"),
        ["SELECT 'it''s;'", "SELECT 2"]
    );
    assert_eq!(
        texts("SELECT \"a;b\" FROM t; SELECT 2"),
        ["SELECT \"a;b\" FROM t", "SELECT 2"]
    );
    assert_eq!(
        texts("SELECT `a;b`; SELECT 2"),
        ["SELECT `a;b`", "SELECT 2"]
    );
    assert_eq!(
        texts("SELECT 'a\\';b'; SELECT 2"),
        ["SELECT 'a\\';b'", "SELECT 2"]
    );
}

#[test]
fn comments_hide_semicolons_and_are_trimmed_from_the_edges() {
    assert_eq!(
        texts("-- first; one\nSELECT 1; /* a; b */ SELECT 2 -- tail; here\n"),
        ["SELECT 1", "SELECT 2 -- tail; here"]
    );
    assert_eq!(texts("/* only a comment */"), Vec::<&str>::new());
    assert_eq!(texts("-- nothing\n"), Vec::<&str>::new());
    assert_eq!(
        texts("SELECT 1 /* x /* nested; */ ; */ ; SELECT 2"),
        ["SELECT 1 /* x /* nested; */ ; */", "SELECT 2"]
    );
}

#[test]
fn dollar_quoted_bodies_keep_their_semicolons() {
    let sql = "CREATE FUNCTION f() RETURNS int AS $$ BEGIN RETURN 1; END; $$ LANGUAGE plpgsql; SELECT f()";
    assert_eq!(texts(sql).len(), 2);
    assert!(texts(sql)[0].ends_with("plpgsql"));
    let tagged = "SELECT $body$ a; b $body$; SELECT 2";
    assert_eq!(texts(tagged), ["SELECT $body$ a; b $body$", "SELECT 2"]);
    assert_eq!(texts("SELECT $1; SELECT $2"), ["SELECT $1", "SELECT $2"]);
}

#[test]
fn an_unterminated_literal_runs_to_the_end() {
    assert_eq!(texts("SELECT 'oops; SELECT 2"), ["SELECT 'oops; SELECT 2"]);
    assert_eq!(
        texts("SELECT 1 /* open; SELECT 2"),
        ["SELECT 1 /* open; SELECT 2"]
    );
}

#[test]
fn unicode_text_is_handled_on_char_boundaries() {
    let sql = "SELECT 'héllo;wörld'; SELECT 'ж'";
    assert_eq!(texts(sql), ["SELECT 'héllo;wörld'", "SELECT 'ж'"]);
}

#[test]
fn the_statement_at_the_cursor() {
    let sql = "SELECT 1;\nSELECT 2;\n\nSELECT 3";
    let at = |offset: usize| statement_at(sql, offset).map(|r| &sql[r]);
    assert_eq!(at(0), Some("SELECT 1"));
    assert_eq!(at(8), Some("SELECT 1"), "at its end");
    assert_eq!(at(9), Some("SELECT 1"), "right after the semicolon");
    assert_eq!(at(10), Some("SELECT 2"), "start of the next line");
    assert_eq!(at(15), Some("SELECT 2"));
    assert_eq!(at(19), Some("SELECT 2"), "after its semicolon");
    assert_eq!(at(20), Some("SELECT 3"), "the blank line: the next one");
    assert_eq!(at(sql.len()), Some("SELECT 3"));
    assert_eq!(at(10_000), Some("SELECT 3"), "past the end");
}

#[test]
fn between_statements_and_blank_text() {
    let sql = "SELECT 1;\n\n\n\n   SELECT 2";
    /*
     * On a blank line between them the next statement is nearer the cursor
     * only once the cursor reaches its text; before that, the one before.
     */
    assert_eq!(statement_at(sql, 11).map(|r| &sql[r]), Some("SELECT 2"));
    assert_eq!(statement_at("", 0), None);
    assert_eq!(statement_at("  ;  ", 2), None);
    assert_eq!(statement_at("-- c\nSELECT 1", 0).map(|r| r.start), Some(5));
}

#[test]
fn a_blank_line_ends_a_statement_without_a_semicolon() {
    assert_eq!(
        texts("SELECT 1\nFROM t\n\nSELECT 2\n  \n\nSELECT 3"),
        ["SELECT 1\nFROM t", "SELECT 2", "SELECT 3"]
    );
    assert_eq!(
        texts("SELECT *\nFROM t\nWHERE x = 1"),
        ["SELECT *\nFROM t\nWHERE x = 1"]
    );
    assert_eq!(texts("SELECT 1\n\n"), ["SELECT 1"]);
}

#[test]
fn a_blank_line_inside_brackets_or_a_block_stays_in_its_statement() {
    let cte = "WITH a AS (\n  SELECT 1\n\n)\nSELECT * FROM a";
    assert_eq!(texts(cte), [cte]);
    let case = "SELECT CASE\n  WHEN x THEN 1\n\n  ELSE 2\nEND FROM t";
    assert_eq!(texts(case), [case]);
    let json = "{\"find\": \"users\",\n\n \"limit\": 5}";
    assert_eq!(texts(json), [json]);
    let text = "SELECT 'a\n\nb'";
    assert_eq!(texts(text), [text]);
    assert_eq!(
        texts("SELECT legend, showcase\n\nSELECT 2"),
        ["SELECT legend, showcase", "SELECT 2"]
    );
}

#[test]
fn the_statement_at_the_cursor_without_semicolons() {
    let sql = "SELECT 1\n\nSELECT 2";
    let at = |offset: usize| statement_at(sql, offset).map(|r| &sql[r]);
    assert_eq!(at(0), Some("SELECT 1"));
    assert_eq!(at(8), Some("SELECT 1"), "at the end of its line");
    assert_eq!(at(9), Some("SELECT 2"), "on the blank line: the next one");
    assert_eq!(at(sql.len()), Some("SELECT 2"));
}
