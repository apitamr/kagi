/*!
 * Quoting text for the languages the components write: SQL identifiers
 * (the row diff's scripts, the SQL export) and JSON strings (the export,
 * the import's JSON values). Shared, so neither depends on the other.
 */

use std::fmt::Write as _;

/// How identifiers are quoted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Quoting {
    /// `"name"` (standard SQL, `PostgreSQL`, `SQLite`).
    #[default]
    Double,
    /**
     * `` `name` `` (`MySQL`). Its string literals also treat a backslash as
     * an escape, so values are written with backslashes doubled.
     */
    Backtick,
    /// `[name]` (SQL Server).
    Bracket,
}

impl Quoting {
    /// `name` quoted this way, its own quote characters doubled.
    pub(crate) fn identifier(self, name: &str) -> String {
        match self {
            Self::Double => format!("\"{}\"", name.replace('"', "\"\"")),
            Self::Backtick => format!("`{}`", name.replace('`', "``")),
            Self::Bracket => format!("[{}]", name.replace(']', "]]")),
        }
    }
}

/// `text` as a JSON string, quoted and escaped.
pub(crate) fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
