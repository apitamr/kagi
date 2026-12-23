/*!
 * Running a statement with parameters: prepared on most servers; on Doris,
 * whose answer to a prepare puts the client out of step, as text with the
 * values written in as literals.
 */

use kagi_core::fill_placeholders;
use mysql::{Params, Value as MyValue, prelude::FromRow, prelude::Queryable};

use super::Server;

/// How a server takes a statement's parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Binding {
    /// Prepared, the values sent apart.
    Prepared,
    /// Written into the statement's text (Doris).
    Inline,
}

impl Binding {
    /// How `server` takes them.
    pub(super) fn of(server: Server) -> Self {
        if server == Server::Doris {
            Self::Inline
        } else {
            Self::Prepared
        }
    }

    /// The rows of `sql` with `params`.
    pub(super) fn rows<T: FromRow>(
        self,
        conn: &mut impl Queryable,
        sql: &str,
        params: Vec<MyValue>,
    ) -> mysql::Result<Vec<T>> {
        match self {
            Self::Prepared => conn.exec(sql, positional(params)),
            Self::Inline => conn.query(inline(sql, &params)),
        }
    }

    /// The first row of `sql` with `params`, if any.
    pub(super) fn first<T: FromRow>(
        self,
        conn: &mut impl Queryable,
        sql: &str,
        params: Vec<MyValue>,
    ) -> mysql::Result<Option<T>> {
        match self {
            Self::Prepared => conn.exec_first(sql, positional(params)),
            Self::Inline => conn.query_first(inline(sql, &params)),
        }
    }

    /// The rows `sql` with `params` changed.
    pub(super) fn affected(
        self,
        conn: &mut impl Queryable,
        sql: &str,
        params: Vec<MyValue>,
    ) -> mysql::Result<u64> {
        match self {
            Self::Prepared => conn
                .exec_iter(sql, positional(params))
                .map(|done| done.affected_rows()),
            Self::Inline => conn
                .query_iter(inline(sql, &params))
                .map(|done| done.affected_rows()),
        }
    }
}

/// `sql` with each `?` replaced by its value as a literal, backslashes escaped.
pub(super) fn inline(sql: &str, params: &[MyValue]) -> String {
    let literals: Vec<String> = params.iter().map(|value| value.as_sql(false)).collect();
    fill_placeholders(sql, &literals)
}

/// Positional parameters; none at all when empty, as a statement without `?` requires.
pub(super) fn positional(values: Vec<MyValue>) -> Params {
    if values.is_empty() {
        Params::Empty
    } else {
        Params::Positional(values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_go_in_as_escaped_literals() {
        let params = [
            MyValue::from("it's a \\ path"),
            MyValue::NULL,
            MyValue::Bytes(vec![0xff, 0x00]),
            MyValue::Int(-5),
        ];
        assert_eq!(
            inline("SELECT ?, ?, ?, ? FROM t WHERE c = '?'", &params),
            "SELECT 'it\\'s a \\\\ path', NULL, 0xFF00, -5 FROM t WHERE c = '?'"
        );
    }
}
