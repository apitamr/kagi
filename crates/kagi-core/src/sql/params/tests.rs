use super::*;

fn values(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn names_and_numbers_are_found_outside_quotes_and_comments() {
    let sql = "SELECT :city, $1, $2, :city, x::int FROM t -- :not\n\
               WHERE a = ':nor' AND b = $1 AND c := 3 AND d = $$:no$$ /* $3 */";
    assert_eq!(
        find_params(Dialect::Postgres, &[sql.to_owned()]),
        [":city", "$1", "$2"]
    );
    assert_eq!(
        find_params(Dialect::Mysql, &["SELECT :name, $1 FROM `:t`".to_owned()]),
        [":name"],
        "$1 is PostgreSQL's"
    );
    assert_eq!(
        find_params(Dialect::Sqlite, &["SELECT :caf\u{e9}_2".to_owned()]),
        [":caf\u{e9}_2"]
    );
    assert_eq!(
        find_params(
            Dialect::Postgres,
            &["SELECT a[1:2], a[1:n], f(x):y, '10:30', ::x, $1abc, x$1".to_owned()]
        ),
        Vec::<String>::new()
    );
}

#[test]
fn values_go_in_as_literals() {
    let sql = "SELECT * FROM t WHERE city = :city AND id = $1 AND note = :note OR city = :city";
    let bound = bind_params(
        Dialect::Postgres,
        sql,
        &values(&[(":city", "O'Hare"), ("$1", "42"), (":note", "NULL")]),
    );
    assert_eq!(
        bound,
        "SELECT * FROM t WHERE city = 'O''Hare' AND id = 42 AND note = NULL OR city = 'O''Hare'"
    );
    assert_eq!(
        bind_params(Dialect::Postgres, "SELECT :a, :b", &values(&[(":a", "1")])),
        "SELECT 1, :b",
        "a parameter without a value stays"
    );
}

#[test]
fn literals_keep_numbers_and_quote_the_rest() {
    for (typed, literal_text) in [
        ("42", "42"),
        ("-3.5", "-3.5"),
        ("1e3", "1e3"),
        ("0", "0"),
        ("0.5", "0.5"),
        ("007", "'007'"),
        ("NULL", "NULL"),
        ("true", "true"),
        ("'10001'", "'10001'"),
        ("'it''s'", "'it''s'"),
        ("'a'); DELETE FROM t; --'", "'a''); DELETE FROM t; --'"),
        ("Paris", "'Paris'"),
        ("", "''"),
        ("inf", "'inf'"),
        ("12abc", "'12abc'"),
    ] {
        assert_eq!(literal(Dialect::Postgres, typed), literal_text, "{typed}");
    }
    assert_eq!(literal(Dialect::Mysql, "a\\b'c"), "'a\\\\b''c'");
    assert_eq!(literal(Dialect::Postgres, "a\\b"), "'a\\b'");
}

#[test]
fn every_statement_is_searched_once_per_name() {
    let statements = [
        "SELECT :a, :b".to_owned(),
        "SELECT :b, :c WHERE x = :a".to_owned(),
    ];
    assert_eq!(
        find_params(Dialect::Sqlite, &statements),
        [":a", ":b", ":c"]
    );
    assert_eq!(
        find_params(
            Dialect::Sqlite,
            &["SELECT x FROM t WHERE y IN (:a,:b)".to_owned()]
        ),
        [":a", ":b"]
    );
}
