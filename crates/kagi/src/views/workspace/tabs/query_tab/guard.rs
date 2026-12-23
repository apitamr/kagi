//! Before Run or Run script: destructive statements and writes with no `WHERE` ask first.

use gpui::{Context, Window};
use kagi_core::{
    Destruction, DestructionKind, UnboundedWrite, Wipe, WriteKind, destructive_statements,
    unbounded_writes,
};

use super::{QueryTab, RunState, refuse};
use crate::state::{app_settings, session::READ_ONLY};
use crate::views::workspace::ddl::{Question, Warning, confirm_statement};

impl QueryTab {
    /// Runs `then` with `statements`: at once when none needs asking about, else once the user agrees.
    pub(super) fn with_guard(
        &mut self,
        statements: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Vec<String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if statements.iter().any(|s| self.session.refuses(s)) {
            refuse("This connection is read-only", READ_ONLY, window, cx);
            return;
        }
        let confirm = app_settings::confirm(cx);
        let sql = self.dialect.is_some();
        let (asks_drops, asks_writes) = (confirm.drop_objects, sql && confirm.unbounded_writes);
        let engine = self.session.engine();
        let (mut shown, mut drops, mut writes) = (Vec::new(), Vec::new(), Vec::new());
        for statement in &statements {
            let dropped = if asks_drops {
                destructive_statements(engine, statement)
            } else {
                Vec::new()
            };
            let unbounded = if asks_writes {
                unbounded_writes(statement)
            } else {
                Vec::new()
            };
            if !dropped.is_empty() || !unbounded.is_empty() {
                shown.push(statement.trim().trim_end_matches(';'));
                drops.extend(dropped);
                writes.extend(unbounded);
            }
        }
        let mode = self.session.safe_mode();
        let changes: Vec<&str> = if mode.asks() {
            statements
                .iter()
                .filter(|s| self.session.changes(s))
                .map(|s| s.trim().trim_end_matches(';'))
                .collect()
        } else {
            Vec::new()
        };
        // On a connection that asks, every change is listed, the destructive ones among them.
        let question = if !drops.is_empty() || !writes.is_empty() {
            Question {
                warning: if !changes.is_empty() {
                    Warning::SafeMode(mode)
                } else if drops.is_empty() {
                    Warning::EveryRow
                } else {
                    Warning::Drop
                },
                title: title(&drops, &writes).into(),
                description: description(&drops, &writes).into(),
                sql: Some(if changes.is_empty() { shown } else { changes }.join(";\n")),
                destructive: true,
                action: "Run anyway",
            }
        } else if !changes.is_empty() {
            Question {
                warning: Warning::SafeMode(mode),
                title: "Run this change?".into(),
                description: "This connection asks before anything that changes data \
                              or the schema."
                    .into(),
                sql: Some(changes.join(";\n")),
                action: "Run",
                destructive: false,
            }
        } else {
            then(self, statements, window, cx);
            return;
        };
        let tab = cx.entity().downgrade();
        confirm_statement(
            question,
            move |window, cx| {
                tab.update(cx, |tab, cx| {
                    // Another run started while this one waited.
                    if tab.state != RunState::Running {
                        then(tab, statements, window, cx);
                    }
                })
                .ok();
            },
            window,
            cx,
        );
    }
}

fn title(drops: &[Destruction], writes: &[UnboundedWrite]) -> String {
    match (drops, writes) {
        ([one], []) => match &one.kind {
            DestructionKind::Drop(kind) => format!("Drop {kind} \u{201c}{}\u{201d}?", one.name),
            DestructionKind::Truncate => format!("Empty \u{201c}{}\u{201d}?", one.name),
            DestructionKind::DropColumn(column) => format!(
                "Drop column \u{201c}{column}\u{201d} of \u{201c}{}\u{201d}?",
                one.name
            ),
            DestructionKind::Wipe(Wipe::Database) => "Drop this database?".to_owned(),
            DestructionKind::Wipe(Wipe::Keys) => "Delete every key of this database?".to_owned(),
            DestructionKind::Wipe(Wipe::Server) => {
                "Delete every key of every database on the server?".to_owned()
            }
        },
        ([], [one]) => {
            let verb = match one.kind {
                WriteKind::Update => "Update",
                WriteKind::Delete => "Delete",
            };
            format!("{verb} every row of \u{201c}{}\u{201d}?", one.table)
        }
        ([], many) => format!("Run {} statements that change every row?", many.len()),
        (drops, writes) => format!(
            "Run {} statements that destroy data?",
            drops.len() + writes.len()
        ),
    }
}

fn description(drops: &[Destruction], writes: &[UnboundedWrite]) -> &'static str {
    match (drops.is_empty(), writes.is_empty()) {
        (true, _) => {
            "It has no WHERE, so it touches every row. Settings' Warnings can stop this question."
        }
        (false, true) => {
            "What it drops or empties can't be brought back. Settings' Warnings can stop this question."
        }
        (false, false) => {
            "They drop, empty or change every row, which can't be undone. \
             Settings' Warnings can stop this question."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_names_the_table_or_counts_them() {
        let write = |kind, table: &str| UnboundedWrite {
            kind,
            table: table.into(),
        };
        let destroy = |kind, name: &str| Destruction {
            kind,
            name: name.into(),
        };
        assert_eq!(
            title(&[], &[write(WriteKind::Delete, "users")]),
            "Delete every row of \u{201c}users\u{201d}?"
        );
        assert_eq!(
            title(
                &[],
                &[write(WriteKind::Update, "a"), write(WriteKind::Delete, "b")]
            ),
            "Run 2 statements that change every row?"
        );
        assert_eq!(
            title(
                &[destroy(DestructionKind::Drop("table".into()), "users")],
                &[]
            ),
            "Drop table \u{201c}users\u{201d}?"
        );
        assert_eq!(
            title(&[destroy(DestructionKind::Truncate, "logs")], &[]),
            "Empty \u{201c}logs\u{201d}?"
        );
        assert_eq!(
            title(
                &[destroy(
                    DestructionKind::DropColumn("email".into()),
                    "users"
                )],
                &[]
            ),
            "Drop column \u{201c}email\u{201d} of \u{201c}users\u{201d}?"
        );
        assert_eq!(
            title(
                &[destroy(DestructionKind::Truncate, "logs")],
                &[write(WriteKind::Delete, "b")]
            ),
            "Run 2 statements that destroy data?"
        );
        assert_eq!(
            title(&[destroy(DestructionKind::Wipe(Wipe::Server), "")], &[]),
            "Delete every key of every database on the server?"
        );
        assert_eq!(
            title(
                &[destroy(DestructionKind::Drop("collection".into()), "users")],
                &[]
            ),
            "Drop collection \u{201c}users\u{201d}?"
        );
    }
}
