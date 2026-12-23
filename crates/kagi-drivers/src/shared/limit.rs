//! Wrapping a plain query in a `LIMIT`, so a server driver reads no more rows than shown.

/**
 * `query` wrapped so the server stops after `limit + 1` rows (one more, to know it was cut).
 * `None` for anything but a plain query; one that can't be wrapped (a data-modifying `WITH`, a
 * locking clause) fails to prepare and runs as written.
 */
pub(crate) fn limited_query(query: &str, limit: usize) -> Option<String> {
    let body = query
        .trim()
        .trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    let first_word = first_word(body);
    if !matches!(first_word.as_str(), "select" | "with" | "values" | "table") || body.contains(';')
    {
        return None;
    }
    Some(wrapped(body, limit))
}

/// The word `sql` starts with, in lower case; empty when it starts with anything else.
pub(crate) fn first_word(sql: &str) -> String {
    sql.chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// `body`, one query without its semicolon, stopped after `limit + 1` rows.
pub(crate) fn wrapped(body: &str, limit: usize) -> String {
    // A line comment at the end would swallow the closing parenthesis.
    format!(
        "SELECT * FROM (\n{body}\n) AS kagi_limited LIMIT {}",
        limit.saturating_add(1)
    )
}

#[cfg(test)]
mod tests {
    use super::limited_query;

    #[test]
    fn plain_queries_are_wrapped_in_a_limit() {
        assert_eq!(
            limited_query("  select * from t order by 1;  ", 1000).as_deref(),
            Some("SELECT * FROM (\nselect * from t order by 1\n) AS kagi_limited LIMIT 1001")
        );
        for query in [
            "WITH x AS (SELECT 1) SELECT * FROM x",
            "VALUES (1)",
            "TABLE t",
            "SELECT 1 -- note",
        ] {
            assert!(limited_query(query, 10).is_some(), "{query}");
        }
    }

    #[test]
    fn other_statements_are_left_alone() {
        for query in [
            "EXPLAIN SELECT 1",
            "SHOW search_path",
            "INSERT INTO t VALUES (1) RETURNING id",
            "selected",
            "",
            "SELECT 1; SELECT 2",
        ] {
            assert_eq!(limited_query(query, 10), None, "{query}");
        }
        assert!(
            limited_query("SELECT 1", usize::MAX)
                .unwrap()
                .ends_with(&usize::MAX.to_string())
        );
    }
}
