//! Copying selected cells as text another tool takes: the formats a grid's "Copy as" offers.

use std::collections::HashSet;

use crate::sql::params::is_number;
use crate::{Dialect, ExportKind};

/// What "Copy as" writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyFormat {
    /// Comma-separated, with a header line.
    Csv,
    /// A JSON array of objects.
    Json,
    /// A Markdown (GitHub) table.
    Markdown,
    /// An `INSERT` per row.
    Inserts,
    /// A condition matching the rows: `"id" IN (1, 2)`.
    InList,
}

impl CopyFormat {
    /// Every format, in menu order.
    pub const ALL: [Self; 5] = [
        Self::Csv,
        Self::Json,
        Self::Markdown,
        Self::Inserts,
        Self::InList,
    ];

    /// The name shown for it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::Markdown => "Markdown",
            Self::Inserts => "SQL INSERTs",
            Self::InList => "WHERE \u{2026} IN (\u{2026})",
        }
    }

    /// Whether it is SQL, so only offered over a SQL session.
    #[must_use]
    pub fn is_sql(self) -> bool {
        matches!(self, Self::Inserts | Self::InList)
    }
}

/**
 * A condition matching `rows` on the columns `names`, each value once; `None` without columns or
 * rows. A single column's NULL becomes `OR "id" IS NULL`, since `IN` never matches NULL.
 */
#[must_use]
pub fn in_list(
    dialect: Dialect,
    names: &[&str],
    kinds: &[ExportKind],
    rows: &[Vec<Option<String>>],
) -> Option<String> {
    if names.is_empty() || rows.is_empty() {
        return None;
    }
    let literal = |ix: usize, cell: Option<&String>| {
        sql_literal(dialect, kinds.get(ix).copied(), cell.map(String::as_str))
    };
    let mut seen = HashSet::new();
    let mut values = Vec::new();
    let mut null = false;
    for row in rows {
        let cell = |ix: usize| row.get(ix).and_then(Option::as_ref);
        let value = if let [_] = names {
            let Some(text) = cell(0) else {
                null = true;
                continue;
            };
            literal(0, Some(text))
        } else {
            let tuple: Vec<String> = (0..names.len()).map(|ix| literal(ix, cell(ix))).collect();
            format!("({})", tuple.join(", "))
        };
        if seen.insert(value.clone()) {
            values.push(value);
        }
    }
    let quoted: Vec<String> = names.iter().map(|name| dialect.quote(name)).collect();
    let target = match quoted.as_slice() {
        [one] => one.clone(),
        many => format!("({})", many.join(", ")),
    };
    let condition = format!("{target} IN ({})", values.join(", "));
    Some(match (values.is_empty(), null) {
        (_, false) => condition,
        (true, true) => format!("{target} IS NULL"),
        (false, true) => format!("({condition} OR {target} IS NULL)"),
    })
}

/// A cell as a SQL literal: numbers and booleans bare when the text is one, else a string.
pub(crate) fn sql_literal(
    dialect: Dialect,
    kind: Option<ExportKind>,
    cell: Option<&str>,
) -> String {
    let Some(text) = cell else {
        return "NULL".into();
    };
    let bare = match kind {
        Some(ExportKind::Number) => is_number(text),
        Some(ExportKind::Boolean) => text == "true" || text == "false",
        _ => false,
    };
    if bare {
        text.to_uppercase()
    } else {
        dialect.string_literal(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(rows: &[&[Option<&str>]]) -> Vec<Vec<Option<String>>> {
        rows.iter()
            .map(|row| row.iter().map(|cell| cell.map(str::to_owned)).collect())
            .collect()
    }

    #[test]
    fn one_column_lists_its_values_once() {
        let kinds = [ExportKind::Number];
        let list =
            |cells: &[&[Option<&str>]]| in_list(Dialect::Postgres, &["id"], &kinds, &rows(cells));
        assert_eq!(
            list(&[&[Some("1")], &[Some("2")], &[Some("1")]]).as_deref(),
            Some(r#""id" IN (1, 2)"#)
        );
        assert_eq!(
            list(&[&[Some("1")], &[None]]).as_deref(),
            Some(r#"("id" IN (1) OR "id" IS NULL)"#)
        );
        assert_eq!(list(&[&[None]]).as_deref(), Some(r#""id" IS NULL"#));
        assert_eq!(list(&[]), None);
    }

    #[test]
    fn values_are_literals_of_their_kind() {
        let kinds = [ExportKind::Text, ExportKind::Number, ExportKind::Boolean];
        let list = in_list(
            Dialect::Mysql,
            &["code", "n", "ok"],
            &kinds,
            &rows(&[
                &[Some("007"), Some("1.5"), Some("true")],
                &[Some("it's \\"), Some("NaN"), None],
            ]),
        );
        assert_eq!(
            list.as_deref(),
            Some(r"(`code`, `n`, `ok`) IN (('007', 1.5, TRUE), ('it''s \\', 'NaN', NULL))")
        );
    }

    #[test]
    fn sql_formats_are_marked() {
        let sql: Vec<_> = CopyFormat::ALL.into_iter().filter(|f| f.is_sql()).collect();
        assert_eq!(sql, [CopyFormat::Inserts, CopyFormat::InList]);
        assert_eq!(CopyFormat::InList.label(), "WHERE \u{2026} IN (\u{2026})");
    }
}
