//! Statements worth a second look before they run: an `UPDATE` or `DELETE` with no `WHERE`.

use crate::sql::sql_scan::skip;

/// What a write without `WHERE` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteKind {
    /// `UPDATE`: every row changes.
    Update,
    /// `DELETE`: every row goes.
    Delete,
}

/// An `UPDATE` or `DELETE` that touches every row of its table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnboundedWrite {
    /// Update or delete.
    pub kind: WriteKind,
    /// The table as written (`users`, `"app"."users"`).
    pub table: String,
}

/// The writes in `text` (one statement or several) that have no `WHERE`, in order.
#[must_use]
pub fn unbounded_writes(text: &str) -> Vec<UnboundedWrite> {
    // Most statements run are reads: skip reading their words.
    let lower = text.to_ascii_lowercase();
    if !lower.contains("update") && !lower.contains("delete") {
        return Vec::new();
    }
    statements(text)
        .into_iter()
        .filter_map(|words| unbounded(text, &words))
        .collect()
}

/// A word outside quotes, comments and brackets, and where it ends.
pub(crate) struct Word<'a> {
    pub(crate) text: &'a str,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// Each statement's top-level words, `=` and `(`; a `;` in a `CREATE`'s `BEGIN … END` ends none.
pub(crate) fn statements(text: &str) -> Vec<Vec<Word<'_>>> {
    let mut statements: Vec<Vec<Word<'_>>> = vec![Vec::new()];
    let (mut depth, mut blocks) = (0usize, 0usize);
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        match c {
            // Kept as words at the top: a PRAGMA that sets a value has one of them.
            '(' | '=' if depth == 0 => {
                if let Some(words) = statements.last_mut() {
                    words.push(Word {
                        text: &text[at..=at],
                        start: at,
                        end: at + 1,
                    });
                }
                if c == '(' {
                    depth += 1;
                }
            }
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ';' if depth == 0 && blocks == 0 => statements.push(Vec::new()),
            c if depth == 0 && is_word_char(c) => {
                let end = text[at..]
                    .find(|c: char| !is_word_char(c))
                    .map_or(text.len(), |n| at + n);
                let word = Word {
                    text: &text[at..end],
                    start: at,
                    end,
                };
                if let Some(words) = statements.last_mut() {
                    let creating = words.first().is_some_and(|w| w.is("create"));
                    if creating && (word.is("begin") || word.is("case")) {
                        blocks += 1;
                    } else if creating && word.is("end") {
                        blocks = blocks.saturating_sub(1);
                    }
                    words.push(word);
                }
                at = end;
                continue;
            }
            _ => {}
        }
        at = skip(text, at);
    }
    statements
}

pub(crate) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Word<'_> {
    pub(crate) fn is(&self, keyword: &str) -> bool {
        self.text.eq_ignore_ascii_case(keyword)
    }
}

/// Words that may stand between the verb and the table.
const MODIFIERS: [&str; 5] = ["from", "only", "low_priority", "quick", "ignore"];

/// What starts a statement after a `WITH`'s queries.
const VERBS: [&str; 6] = ["select", "insert", "update", "delete", "merge", "values"];

fn unbounded(text: &str, words: &[Word<'_>]) -> Option<UnboundedWrite> {
    // A `WITH` names its queries first; the statement is the first verb after them.
    let verb = match words.first() {
        Some(first) if first.is("with") => words.iter().find(|w| VERBS.iter().any(|v| w.is(v)))?,
        first => first?,
    };
    let kind = if verb.is("update") {
        WriteKind::Update
    } else if verb.is("delete") {
        WriteKind::Delete
    } else {
        return None;
    };
    let after = words.iter().skip_while(|w| w.end <= verb.end);
    if after.clone().any(|w| w.is("where") || w.is("limit")) {
        return None;
    }
    /*
     * The table follows the verb (DELETE: FROM), after modifiers and
     * SQLite's `OR <action>`; a modifier's word is the table when nothing
     * but SET follows it.
     */
    let mut before = verb;
    let mut after = after;
    while let Some(word) = after.next() {
        if word.is("or") {
            match after.next() {
                Some(action) => before = action,
                None => break,
            }
            continue;
        }
        let follows = name_at(text, word.end);
        let modifier = MODIFIERS.iter().any(|m| word.is(m));
        if !modifier || follows.is_empty() || follows.eq_ignore_ascii_case("set") {
            break;
        }
        before = word;
    }
    Some(UnboundedWrite {
        kind,
        table: name_at(text, before.end).to_owned(),
    })
}

/// The name after `at`'s blanks: words, quoted parts and dots up to a blank, `;`, `(` or `,`.
pub(crate) fn name_at(text: &str, at: usize) -> &str {
    let start = text[at..]
        .find(|c: char| !c.is_whitespace())
        .map_or(text.len(), |n| at + n);
    let mut end = start;
    while let Some(c) = text[end..].chars().next() {
        if c.is_whitespace() || matches!(c, ';' | '(' | ',') {
            break;
        }
        end = skip(text, end);
    }
    &text[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables(text: &str) -> Vec<(WriteKind, String)> {
        unbounded_writes(text)
            .into_iter()
            .map(|w| (w.kind, w.table))
            .collect()
    }

    #[test]
    fn writes_without_where_are_found() {
        assert_eq!(
            tables("update users set name = 'x'"),
            [(WriteKind::Update, "users".into())]
        );
        assert_eq!(
            tables("DELETE FROM app.orders"),
            [(WriteKind::Delete, "app.orders".into())]
        );
        assert_eq!(
            tables("delete from only logs;"),
            [(WriteKind::Delete, "logs".into())]
        );
        assert_eq!(
            tables("UPDATE LOW_PRIORITY t SET a = 1"),
            [(WriteKind::Update, "t".into())]
        );
    }

    #[test]
    fn a_where_or_limit_bounds_it() {
        assert_eq!(tables("UPDATE users SET a = 1 WHERE id = 2"), []);
        assert_eq!(tables("delete from t limit 10"), []);
        assert_eq!(tables("DELETE FROM t WHERE CURRENT OF c"), []);
        assert_eq!(tables("SELECT * FROM t"), []);
        assert_eq!(tables(""), []);
    }

    #[test]
    fn where_in_a_subquery_quote_or_comment_does_not_count() {
        assert_eq!(
            tables("UPDATE t SET a = (SELECT b FROM u WHERE u.id = 1)").len(),
            1
        );
        assert_eq!(tables("UPDATE t SET note = 'where'").len(), 1);
        assert_eq!(tables("DELETE FROM t -- where id = 1").len(), 1);
        assert_eq!(tables("DELETE FROM t /* WHERE */").len(), 1);
    }

    #[test]
    fn quoted_names_and_several_statements() {
        assert_eq!(
            tables(
                r#"DELETE FROM "my schema"."my table"; UPDATE x SET a = 1 WHERE b; DELETE FROM `y`"#
            ),
            [
                (WriteKind::Delete, r#""my schema"."my table""#.into()),
                (WriteKind::Delete, "`y`".into()),
            ]
        );
    }

    #[test]
    fn with_queries_lead_to_the_write() {
        assert_eq!(
            tables("WITH old AS (SELECT id FROM t WHERE x) DELETE FROM t"),
            [(WriteKind::Delete, "t".into())]
        );
        assert_eq!(tables("WITH old AS (SELECT 1) SELECT * FROM old"), []);
        assert_eq!(
            tables("WITH old AS (SELECT 1) DELETE FROM t WHERE id IN (SELECT * FROM old)"),
            []
        );
    }

    #[test]
    fn reads_and_upserts_with_the_word_are_no_writes() {
        assert_eq!(
            tables("WITH a AS (SELECT 1 AS id) SELECT * FROM a FOR UPDATE"),
            []
        );
        assert_eq!(
            tables(
                "WITH c AS (SELECT 1) INSERT INTO t SELECT * FROM c ON CONFLICT (id) DO UPDATE SET x = 1"
            ),
            []
        );
        assert_eq!(tables("SELECT * FROM t FOR UPDATE"), []);
    }

    #[test]
    fn a_trigger_body_is_part_of_its_create() {
        assert_eq!(
            tables(
                "CREATE TRIGGER t AFTER INSERT ON o BEGIN UPDATE stats SET n = n + 1; END; DELETE FROM x"
            ),
            [(WriteKind::Delete, "x".into())]
        );
        assert_eq!(
            tables("BEGIN; DELETE FROM x; COMMIT"),
            [(WriteKind::Delete, "x".into())]
        );
    }

    #[test]
    fn modifiers_or_actions_and_tables_named_like_them() {
        assert_eq!(
            tables("UPDATE OR REPLACE users SET a = 1"),
            [(WriteKind::Update, "users".into())]
        );
        assert_eq!(
            tables("UPDATE quick SET a = 1"),
            [(WriteKind::Update, "quick".into())]
        );
        assert_eq!(
            tables("DELETE FROM ignore"),
            [(WriteKind::Delete, "ignore".into())]
        );
        assert_eq!(
            tables(r#"UPDATE ONLY "t" SET a = 1"#),
            [(WriteKind::Update, r#""t""#.into())]
        );
    }

    #[test]
    fn unicode_names() {
        assert_eq!(
            tables("UPDATE ユーザー SET 名前 = 'x'"),
            [(WriteKind::Update, "ユーザー".into())]
        );
    }
}
