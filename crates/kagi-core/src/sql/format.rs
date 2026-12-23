//! Formatting SQL: one clause a line, comments and the words' case kept.

use sqlformat::{FormatOptions, Indent, QueryParams};

use std::ops::Range;

use crate::sql::sql_scan::first_unquoted;
use crate::{Dialect, Error, Result};

/// Arguments and clauses shorter than this stay on one line.
const INLINE: usize = 60;

/**
 * `sql` formatted for `dialect`, indented by `indent` spaces.
 *
 * # Errors
 * [`Error::Query`] for PostgreSQL's and DuckDB's `#` operators, which the formatter takes for comments.
 */
pub fn format_sql(dialect: Dialect, sql: &str, indent: usize) -> Result<String> {
    let postgres_like = matches!(dialect, Dialect::Postgres | Dialect::Duckdb);
    if postgres_like && first_unquoted(sql, '#').is_some() {
        return Err(Error::Query(
            "Format can't lay out the # operators (#>, #>>, #-, #=, bitwise #) yet".into(),
        ));
    }
    let options = FormatOptions {
        indent: Indent::Spaces(u8::try_from(indent.clamp(1, 8)).unwrap_or(2)),
        lines_between_queries: 2,
        max_inline_arguments: Some(INLINE),
        max_inline_top_level: Some(INLINE),
        joins_as_top_level: true,
        dialect: if postgres_like {
            sqlformat::Dialect::PostgreSql
        } else {
            sqlformat::Dialect::Generic
        },
        ..FormatOptions::default()
    };
    let mut formatted = sqlformat::format(sql, &QueryParams::None, &options);
    formatted.truncate(formatted.trim_end().len());
    Ok(formatted)
}

/**
 * The formatted text of `range` of `text` (all of it when empty), blanks
 * around the SQL kept; `None` when nothing would change.
 *
 * # Errors
 * As [`format_sql`].
 */
pub fn format_range(
    dialect: Dialect,
    text: &str,
    range: Range<usize>,
    indent: usize,
) -> Result<Option<(Range<usize>, String)>> {
    let range = if range.is_empty() {
        0..text.len()
    } else {
        range
    };
    let Some(original) = text.get(range.clone()) else {
        return Ok(None);
    };
    let mut formatted = format_sql(dialect, original, indent)?;
    if formatted.is_empty() {
        return Ok(None);
    }
    let trimmed = original.trim_start();
    formatted.insert_str(0, &original[..original.len() - trimmed.len()]);
    formatted.push_str(&trimmed[trimmed.trim_end().len()..]);
    Ok((formatted != original).then_some((range, formatted)))
}

#[cfg(test)]
mod tests;
