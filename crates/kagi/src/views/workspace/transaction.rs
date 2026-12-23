//! Ending the session's open transaction: Commit and Rollback.

use gpui::{Context, Window};
use ui::{Toast, ToastVariant, prelude::*};

use super::{TabView, TableTab, Workspace};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Commit,
    Rollback,
}

impl Workspace {
    /// Whether a transaction is open on this session.
    pub fn transaction_open(&self) -> bool {
        self.session.transaction_open()
    }

    /// Whether the connection runs in manual commit mode.
    pub fn manual_commit(&self) -> bool {
        self.session.manual_commit()
    }

    /// Commits the open transaction.
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_transaction(End::Commit, window, cx);
    }

    /// Rolls the open transaction back, then reads the open tables without pending edits again.
    pub fn rollback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_transaction(End::Rollback, window, cx);
    }

    fn end_transaction(&mut self, end: End, window: &mut Window, cx: &mut Context<Self>) {
        if !self.session.transaction_open() {
            window.push_toast(
                cx,
                Toast::new("No transaction is open")
                    .description("Nothing waits to be committed or rolled back."),
            );
            return;
        }
        let task = match end {
            End::Commit => self.session.commit(cx),
            End::Rollback => self.session.rollback(cx),
        };
        cx.spawn_in(window, async move |this, cx| {
            let ended = task.await;
            this.update_in(cx, |this, window, cx| {
                let toast = match (ended, end) {
                    (Ok(()), End::Commit) => Toast::new("Committed").variant(ToastVariant::Success),
                    (Ok(()), End::Rollback) => {
                        let kept = this.reload_tables(window, cx);
                        let toast = Toast::new("Rolled back").variant(ToastVariant::Success);
                        if kept == 0 {
                            toast
                        } else {
                            // Their rows may still show what was rolled back.
                            toast.variant(ToastVariant::Warning).description(
                                "Tables with edits not applied weren't read again: discard \
                                 the edits and reload them to see the rows as they are.",
                            )
                        }
                    }
                    (Err(error), end) => Toast::new(match end {
                        End::Commit => "The commit failed",
                        End::Rollback => "The rollback failed",
                    })
                    .description(error.to_string())
                    .variant(ToastVariant::Destructive),
                };
                window.push_toast(cx, toast);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Returns the number of tables left as they were, as reading would drop their edits.
    fn reload_tables(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let mut kept = 0;
        for doc in &self.documents {
            let TabView::Table(tab) = &doc.tab else {
                continue;
            };
            if tab.read(cx).has_unapplied(cx) {
                kept += 1;
            } else {
                tab.update(cx, |tab, cx| TableTab::load(tab, window, cx));
            }
        }
        kept
    }
}
