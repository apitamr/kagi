use super::*;

const QUERY: &str = "select u.id, u.name, count(o.id) as orders from users u left join orders o \
     on o.user_id = u.id -- the join\nwhere u.city = 'Paris; Rome' and o.total > 10 /* big */ \
     group by u.id, u.name having count(*) > 2 order by orders desc limit 10;";

#[test]
fn clauses_go_a_line_each_keeping_comments_and_case() {
    assert_eq!(
        format_sql(Dialect::Postgres, QUERY, 2).unwrap(),
        "select u.id, u.name, count(o.id) as orders\n\
         from users u\n\
         left join orders o on o.user_id = u.id -- the join\n\
         where u.city = 'Paris; Rome' and o.total > 10\n\
         /* big */\n\
         group by u.id, u.name\n\
         having count(*) > 2\n\
         order by orders desc\n\
         limit 10;"
    );
}

#[test]
fn statements_are_a_blank_line_apart_with_placeholders_kept() {
    assert_eq!(
        format_sql(
            Dialect::Postgres,
            "INSERT INTO t (a, b, c) VALUES ($1, $2, :name) RETURNING id; WITH x AS (SELECT 1 AS a) SELECT * FROM x",
            2
        ).unwrap(),
        "INSERT INTO t (a, b, c)\nVALUES ($1, $2, :name)\nRETURNING id;\n\n\
         WITH x AS (SELECT 1 AS a)\nSELECT *\nFROM x"
    );
    assert_eq!(
        format_sql(Dialect::Mysql, "SELECT `a b` FROM `t` WHERE x = ?", 2).unwrap(),
        "SELECT `a b`\nFROM `t`\nWHERE x = ?"
    );
}

#[test]
fn long_lists_break_and_indent() {
    let formatted = format_sql(
        Dialect::Sqlite,
        "create table t (id integer primary key, name text not null, -- who\n score real)",
        4,
    )
    .unwrap();
    assert!(
        formatted.contains("\n        name text not null,  -- who\n"),
        "{formatted}"
    );
}

#[test]
fn formatting_again_changes_nothing() {
    for dialect in [
        Dialect::Postgres,
        Dialect::Mysql,
        Dialect::Sqlite,
        Dialect::Duckdb,
    ] {
        let once = format_sql(dialect, QUERY, 2).unwrap();
        assert_eq!(format_sql(dialect, &once, 2).unwrap(), once, "{dialect:?}");
    }
    assert_eq!(format_sql(Dialect::Postgres, "  \n ", 2).unwrap(), "");
}

#[test]
fn postgres_hash_operators_are_refused_not_ignored() {
    let sql = "select data #>> '{a,b}' as v from t";
    for dialect in [Dialect::Postgres, Dialect::Duckdb] {
        let error = format_sql(dialect, sql, 2).unwrap_err();
        assert!(error.to_string().contains('#'), "{dialect:?}");
    }
    assert!(format_sql(Dialect::Postgres, "select '#' as x -- #1", 2).is_ok());
    assert!(format_sql(Dialect::Mysql, "select 1 # note", 2).is_ok());
}

#[test]
fn a_range_keeps_the_text_around_it() {
    let text = "-- caf\u{e9}\nSELECT 1;\n  select 'caf\u{e9}' as x from t where id = 1\n";
    let start = text.find("  select").unwrap();
    let (range, new) = format_range(Dialect::Sqlite, text, start..text.len(), 2)
        .unwrap()
        .expect("a change");
    assert_eq!(range, start..text.len());
    assert_eq!(
        new, "  select 'caf\u{e9}' as x\nfrom t\nwhere id = 1\n",
        "indent and line break kept"
    );

    let (whole, _) = format_range(Dialect::Sqlite, "select 1 from t", 0..0, 2)
        .unwrap()
        .expect("a change");
    assert_eq!(whole, 0..15);
    assert_eq!(
        format_range(Dialect::Sqlite, "select 1\nfrom t", 0..0, 2).unwrap(),
        None
    );
    assert_eq!(
        format_range(Dialect::Sqlite, "  \n", 0..0, 2).unwrap(),
        None
    );
    assert_eq!(
        format_range(Dialect::Sqlite, "caf\u{e9}", 0..4, 2).unwrap(),
        None,
        "not a char boundary"
    );
}
