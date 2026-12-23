//! The SQL that turns the old result set into the new one. No GPUI.

use gpui::SharedString;

use super::compare::{ColumnInfo, Comparison, ResultSet, RowChange, cell};
use crate::components::{NULL_CELL, Quoting};

/// What the script is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptOptions {
    /**
     * The table to change. A dotted name (`schema.table`) has each part
     * quoted on its own.
     */
    pub table: SharedString,
    /// How identifiers are quoted.
    pub quoting: Quoting,
    /**
     * Write numbers like `42` and `-1.5` without quotes. Cells are text and
     * carry no type, so this guesses: leave it off for columns like zip
     * codes, which look like numbers but are strings.
     */
    pub bare_numbers: bool,
}

impl ScriptOptions {
    /**
     * Options for `table` with double-quoted identifiers and every value
     * quoted.
     */
    #[must_use]
    pub fn new(table: impl Into<SharedString>) -> Self {
        Self {
            table: table.into(),
            quoting: Quoting::default(),
            bare_numbers: false,
        }
    }
}

/// Why no script could be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptError {
    /**
     * Rows were matched by position, not by key, so a statement can't say
     * which row it means.
     */
    NotKeyed,
    /// The table name is empty.
    NoTable,
}

/// A script and how many statements of each kind it holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Script {
    /**
     * The statements, one per line: deletes, then updates, then inserts
     * (so a re-used key never collides). Empty when nothing differs.
     */
    pub text: String,
    /// Number of `DELETE`s, for rows only in the old set.
    pub deletes: usize,
    /// Number of `UPDATE`s, for rows whose shared cells differ.
    pub updates: usize,
    /// Number of `INSERT`s, for rows only in the new set.
    pub inserts: usize,
}

/**
 * Writes the statements that turn `old` into `new`. An `UPDATE` sets only
 * the shared, non-key columns whose text differs; an `INSERT` lists every
 * column of the new set.
 *
 * # Errors
 * [`ScriptError::NotKeyed`] if `comparison` matched rows by position, and
 * [`ScriptError::NoTable`] for an empty table name.
 */
pub fn sync_script(
    old: &ResultSet,
    new: &ResultSet,
    comparison: &Comparison,
    key: &[SharedString],
    options: &ScriptOptions,
) -> Result<Script, ScriptError> {
    if !comparison.keyed {
        return Err(ScriptError::NotKeyed);
    }
    if options.table.trim().is_empty() {
        return Err(ScriptError::NoTable);
    }
    let table = quoted_table(options);
    let columns: Vec<Col> = comparison
        .columns
        .iter()
        .map(|info| Col {
            info,
            name: options.quoting.identifier(&info.name),
            key: key.contains(&info.name),
        })
        .collect();
    let backslashes = options.quoting == Quoting::Backtick;
    let literal = |value: &str| literal(value, options.bare_numbers, backslashes);
    let condition = |row: RowChange| {
        columns
            .iter()
            .filter(|c| c.key && c.info.shared())
            .map(|c| match texts(old, new, row, c.info).0 {
                NULL_CELL => format!("{} IS NULL", c.name),
                value => format!("{} = {}", c.name, literal(value)),
            })
            .collect::<Vec<_>>()
            .join(" AND ")
    };

    let (mut deletes, mut updates, mut inserts) = (Vec::new(), Vec::new(), Vec::new());
    for &row in &comparison.rows {
        match row {
            RowChange::Same { .. } => {}
            RowChange::Removed { .. } => {
                deletes.push(format!("DELETE FROM {table} WHERE {};", condition(row)));
            }
            RowChange::Changed { .. } => {
                let assignments: Vec<String> = columns
                    .iter()
                    .filter(|c| c.info.shared() && !c.key)
                    .filter_map(|c| {
                        let (before, after) = texts(old, new, row, c.info);
                        (before != after).then(|| format!("{} = {}", c.name, literal(after)))
                    })
                    .collect();
                if !assignments.is_empty() {
                    updates.push(format!(
                        "UPDATE {table} SET {} WHERE {};",
                        assignments.join(", "),
                        condition(row)
                    ));
                }
            }
            RowChange::Added { .. } => {
                let (names, values): (Vec<&str>, Vec<String>) = columns
                    .iter()
                    .filter(|c| c.info.new.is_some())
                    .map(|c| (c.name.as_str(), literal(texts(old, new, row, c.info).1)))
                    .unzip();
                inserts.push(format!(
                    "INSERT INTO {table} ({}) VALUES ({});",
                    names.join(", "),
                    values.join(", ")
                ));
            }
        }
    }
    let counts = (deletes.len(), updates.len(), inserts.len());
    let text = deletes
        .into_iter()
        .chain(updates)
        .chain(inserts)
        .collect::<Vec<_>>()
        .join("\n");
    Ok(Script {
        text,
        deletes: counts.0,
        updates: counts.1,
        inserts: counts.2,
    })
}

struct Col<'a> {
    info: &'a ColumnInfo,
    name: String,
    key: bool,
}

/// A cell's text in the old and the new set; a missing one reads as `NULL`.
fn texts<'a>(
    old: &'a ResultSet,
    new: &'a ResultSet,
    row: RowChange,
    column: &ColumnInfo,
) -> (&'a str, &'a str) {
    let (before, after) = cell(old, new, row, column);
    (before.unwrap_or(NULL_CELL), after.unwrap_or(NULL_CELL))
}

fn quoted_table(options: &ScriptOptions) -> String {
    options
        .table
        .split('.')
        .map(|part| options.quoting.identifier(part))
        .collect::<Vec<_>>()
        .join(".")
}

fn literal(value: &str, bare_numbers: bool, backslashes: bool) -> String {
    if value == NULL_CELL {
        "NULL".to_string()
    } else if bare_numbers && is_plain_number(value) {
        value.to_string()
    } else {
        let quoted = value.replace('\'', "''");
        let quoted = if backslashes {
            quoted.replace('\\', "\\\\")
        } else {
            quoted
        };
        format!("'{quoted}'")
    }
}

/// `-?digits(.digits)?` with no leading zero (so `007` stays a string).
fn is_plain_number(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = digits
        .split_once('.')
        .map_or((digits, None), |(w, f)| (w, Some(f)));
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    all_digits(whole)
        && (whole == "0" || !whole.starts_with('0'))
        && fraction.is_none_or(all_digits)
        && whole.len() + fraction.map_or(0, str::len) <= 15
}

#[cfg(test)]
mod tests;
