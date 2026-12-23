//! Review: a tab's pending changes before they are saved, as rows before and after or as the statements Apply runs.

use gpui::{Context, Entity, IntoElement, SharedString, Window, div, prelude::*, px};
use kagi_core::Dialect;
use ui::{RowDiffView, prelude::*};

use crate::views::workspace::{
    ddl::{cancel_button, statements_block},
    editing::Editing,
};

const DIALOG_WIDTH: f32 = 760.;
const DIFF_HEIGHT: f32 = 320.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Rows,
    Sql,
}

impl Mode {
    fn key(self) -> &'static str {
        match self {
            Self::Rows => "rows",
            Self::Sql => "sql",
        }
    }
}

struct ChangeReview {
    mode: Mode,
    rows: Entity<RowDiffView>,
    /// `None` where the engine takes no SQL (MongoDB, Redis).
    statements: Option<Vec<SharedString>>,
}

impl Render for ChangeReview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let this = cx.weak_entity();
        let modes = self.statements.is_some().then(|| {
            SegmentedControl::new("review-mode")
                .items([
                    ToggleItem::new(Mode::Rows.key()).label("Rows"),
                    ToggleItem::new(Mode::Sql.key()).label("SQL"),
                ])
                .value(self.mode.key())
                .small()
                .on_change(move |key: &SharedString, _, cx| {
                    let mode = if key == Mode::Sql.key() {
                        Mode::Sql
                    } else {
                        Mode::Rows
                    };
                    this.update(cx, |this, cx| {
                        this.mode = mode;
                        cx.notify();
                    })
                    .ok();
                })
        });
        let body = match (self.mode, &self.statements) {
            (Mode::Sql, Some(statements)) => {
                statements_block("review-sql", statements.clone(), cx).into_any_element()
            }
            _ => div()
                .h(px(DIFF_HEIGHT))
                .overflow_hidden()
                .border_1()
                .border_color(c.border)
                .radius(Radius::Md, cx)
                .child(self.rows.clone())
                .into_any_element(),
        };
        div().flex().flex_col().gap_2().children(modes).child(body)
    }
}

/// Opens the review of `editing`'s changes; its Apply runs `apply` on the tab. Nothing while they are being saved.
pub fn review<T: 'static>(
    editing: Option<&mut Editing>,
    dialect: Option<Dialect>,
    apply: fn(&mut T, &mut Window, &mut Context<T>),
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let Some(editing) = editing.filter(|e| e.saving.is_none()) else {
        return;
    };
    let changes = match editing.changes.changes(&editing.target, &editing.base) {
        Ok(changes) => changes,
        Err(reason) => {
            editing.error = Some(reason.into());
            cx.notify();
            return;
        }
    };
    let statements = dialect.map(|dialect| {
        changes
            .iter()
            .map(|change| format!("{};", change.display_sql(&editing.target, dialect)).into())
            .collect()
    });
    let (before, after, key) = editing.review_rows();
    let rows = cx.new(|cx| RowDiffView::new(cx).results(before, after, key));
    let title: SharedString =
        format!("Review changes to \u{201c}{}\u{201d}", editing.target.table).into();
    let review = cx.new(|_| ChangeReview {
        mode: Mode::Rows,
        rows,
        statements,
    });
    let tab = cx.weak_entity();
    window.open_dialog(cx, move |dialog, _, _| {
        let tab = tab.clone();
        dialog
            .title(title.clone())
            .width(px(DIALOG_WIDTH))
            .child(review.clone())
            .footer(cancel_button("review-cancel"))
            .footer(
                div().debug_selector(|| "review-apply".into()).child(
                    Button::new("review-apply")
                        .label("Apply")
                        .icon(IconName::Save)
                        .xsmall()
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            tab.update(cx, |tab, cx| apply(tab, window, cx)).ok();
                        }),
                ),
            )
    });
}
