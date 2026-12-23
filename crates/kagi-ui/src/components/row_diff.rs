//! Result set diff: two query results compared row by row, matched by key columns.

mod compare;
mod script;
#[cfg(test)]
mod tests;

use crate::components::FIT_CHARS;
use std::{ops::Range, rc::Rc};

use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, IntoElement, KeyBinding, Render,
    ScrollHandle, SharedString, Window, div, prelude::*, px,
};

pub use self::compare::{ColumnInfo, Comparison, ResultSet, RowChange, RowStats};
use self::compare::{cell, compare};
pub use self::script::{Script, ScriptError, ScriptOptions};
use super::{
    Button, Toggle, VirtualList, VirtualListScrollHandle,
    diff_view::{NextChange, PreviousChange},
    value_view::cell_text,
};
use crate::{
    icon::IconName,
    styled::{Disableable, FocusRingExt, ScrollContainExt, Sizable},
    theme::ActiveTheme,
};

const KEY_CONTEXT: &str = "RowDiffView";
const ROW_HEIGHT: f32 = 22.;
const SIGN_WIDTH: f32 = 22.;

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("alt-down", NextChange, ctx),
        KeyBinding::new("f8", NextChange, ctx),
        KeyBinding::new("alt-up", PreviousChange, ctx),
        KeyBinding::new("shift-f8", PreviousChange, ctx),
    ]);
}

/**
 * Two result sets compared. Stateful: create with `cx.new`, give it the
 * sets with [`Self::set_results`] and step through the changes with
 * Alt+Down and Alt+Up (or F8 and Shift+F8).
 *
 * ```ignore
 * let view = cx.new(RowDiffView::new);
 * view.update(cx, |v, cx| v.set_results(before, after, vec!["id".into()], cx));
 * ```
 */
pub struct RowDiffView {
    old: Rc<ResultSet>,
    new: Rc<ResultSet>,
    key: Vec<SharedString>,
    comparison: Comparison,
    show_same: bool,
    /// The rows listed: indexes into `comparison.rows`.
    visible: Vec<usize>,
    /// Where each block of changes starts in `visible`.
    starts: Vec<usize>,
    current: Option<usize>,
    /// Each column's width in characters.
    widths: Vec<usize>,
    scroll: VirtualListScrollHandle,
    x_scroll: ScrollHandle,
    focus_handle: FocusHandle,
}

impl Focusable for RowDiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl RowDiffView {
    /// A view of two empty results.
    #[must_use]
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            old: Rc::new(ResultSet::default()),
            new: Rc::new(ResultSet::default()),
            key: Vec::new(),
            comparison: Comparison::default(),
            show_same: false,
            visible: Vec::new(),
            starts: Vec::new(),
            current: None,
            widths: Vec::new(),
            scroll: VirtualListScrollHandle::new(),
            x_scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle().tab_stop(true),
        }
    }

    /// Sets the results to compare (builder form of [`Self::set_results`]).
    #[must_use]
    pub fn results(mut self, old: ResultSet, new: ResultSet, key: Vec<SharedString>) -> Self {
        self.load(old, new, key);
        self
    }

    /// Shows unchanged rows too (default hidden).
    #[must_use]
    pub fn show_unchanged(mut self, show: bool) -> Self {
        self.show_same = show;
        self.arrange();
        self
    }

    /// How many rows of each kind.
    #[must_use]
    pub fn stats(&self) -> RowStats {
        self.comparison.stats()
    }

    /**
     * The SQL that turns the old result into the new one.
     *
     * # Errors
     * [`ScriptError::NotKeyed`] if rows were matched by position.
     */
    pub fn sync_script(&self, options: &ScriptOptions) -> Result<Script, ScriptError> {
        script::sync_script(&self.old, &self.new, &self.comparison, &self.key, options)
    }

    /// Whether rows were matched by key (not by position).
    #[must_use]
    pub fn is_keyed(&self) -> bool {
        self.comparison.keyed
    }

    /// The rows listed now.
    #[must_use]
    pub fn listed(&self) -> usize {
        self.visible.len()
    }

    /// Number of blocks of changed rows.
    #[must_use]
    pub fn changes(&self) -> usize {
        self.starts.len()
    }

    /// The change last moved to, from 0.
    #[must_use]
    pub fn current_change(&self) -> Option<usize> {
        self.current
    }

    /// Compares `new` with `old`, matching rows by the `key` columns.
    pub fn set_results(
        &mut self,
        old: ResultSet,
        new: ResultSet,
        key: Vec<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.load(old, new, key);
        cx.notify();
    }

    /// Shows or hides unchanged rows.
    pub fn set_show_unchanged(&mut self, show: bool, cx: &mut Context<Self>) {
        if self.show_same != show {
            self.show_same = show;
            self.arrange();
            cx.notify();
        }
    }

    /// Scrolls to the next changed row, wrapping to the first.
    pub fn next_change(&mut self, cx: &mut Context<Self>) {
        self.move_to_change(true, cx);
    }

    /// Scrolls to the previous changed row, wrapping to the last.
    pub fn prev_change(&mut self, cx: &mut Context<Self>) {
        self.move_to_change(false, cx);
    }

    fn load(&mut self, old: ResultSet, new: ResultSet, key: Vec<SharedString>) {
        self.comparison = compare(&old, &new, &key);
        self.widths = self.column_widths(&old, &new);
        self.old = Rc::new(old);
        self.new = Rc::new(new);
        self.key = key;
        self.arrange();
    }

    fn arrange(&mut self) {
        self.visible = self
            .comparison
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| self.show_same || row.is_change())
            .map(|(ix, _)| ix)
            .collect();
        self.starts = (0..self.visible.len())
            .filter(|&at| {
                self.comparison.rows[self.visible[at]].is_change()
                    && (at == 0 || !self.comparison.rows[self.visible[at - 1]].is_change())
            })
            .collect();
        self.current = None;
        self.scroll.scroll_to_item_top(0);
    }

    fn column_widths(&self, old: &ResultSet, new: &ResultSet) -> Vec<usize> {
        self.comparison
            .columns
            .iter()
            .map(|column| {
                let side = |set: &ResultSet, ix: Option<usize>| {
                    ix.map_or(0, |ix| {
                        set.rows
                            .iter()
                            .filter_map(|row| row.get(ix))
                            .map(|text| text.chars().count().min(FIT_CHARS))
                            .max()
                            .unwrap_or(0)
                    })
                };
                let (before, after) = (side(old, column.old), side(new, column.new));
                let both = if column.shared() {
                    before + after + 3
                } else {
                    before.max(after)
                };
                column.name.chars().count().max(both.min(FIT_CHARS)).max(3) + 2
            })
            .collect()
    }

    fn move_to_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.starts.len();
        if count == 0 {
            return;
        }
        let next = match (self.current, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(ix), true) => (ix + 1) % count,
            (Some(ix), false) => (ix + count - 1) % count,
        };
        self.current = Some(next);
        self.scroll
            .scroll_to_item_top(self.starts[next].saturating_sub(1));
        cx.notify();
    }

    fn glyph_width(cx: &App) -> f32 {
        f32::from(cx.theme().metrics.font_size_sm) * 0.6
    }

    fn column_px(&self, column: usize, cx: &App) -> gpui::Pixels {
        let chars = self.widths.get(column).copied().unwrap_or(8);
        px(chars as f32 * Self::glyph_width(cx) + 16.)
    }

    fn render_cell(&self, row: RowChange, column: usize, cx: &App) -> AnyElement {
        let c = cx.theme().colors;
        let Some(info) = self.comparison.columns.get(column) else {
            return div().into_any_element();
        };
        let (before, after) = cell(&self.old, &self.new, row, info);
        let text = |value: &str| cell_text(SharedString::from(value.to_owned()), cx);
        let changed = matches!(row, RowChange::Changed { .. }) && info.shared() && before != after;
        let body: AnyElement = if changed {
            div()
                .flex()
                .gap_1()
                .items_center()
                .child(
                    div()
                        .text_color(c.muted_foreground)
                        .line_through()
                        .children(before.map(text)),
                )
                .child(div().text_color(c.muted_foreground).child("→"))
                .child(div().children(after.map(text)))
                .into_any_element()
        } else if let Some(value) = after.or(before) {
            let dim = !info.shared() && !matches!(row, RowChange::Added { .. });
            div()
                .when(dim, |this| this.text_color(c.muted_foreground))
                .child(text(value))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        div()
            .flex_none()
            .w(self.column_px(column, cx))
            .h_full()
            .flex()
            .items_center()
            .px_2()
            .overflow_hidden()
            .whitespace_nowrap()
            .when(changed, |this| {
                this.bg(cx.theme().syntax.warning.opacity(0.22))
            })
            .child(body)
            .into_any_element()
    }

    fn render_row(&self, position: usize, cx: &App) -> AnyElement {
        let c = cx.theme().colors;
        let Some(&ix) = self.visible.get(position) else {
            return div().h(px(ROW_HEIGHT)).into_any_element();
        };
        let row = self.comparison.rows[ix];
        let (sign, tint, tone) = match row {
            RowChange::Added { .. } => ("+", Some(c.chart_2.opacity(0.14)), c.chart_2),
            RowChange::Removed { .. } => ("-", Some(c.destructive.opacity(0.12)), c.destructive),
            RowChange::Changed { .. } => ("~", None, cx.theme().syntax.warning),
            RowChange::Same { .. } => (" ", None, c.muted_foreground),
        };
        let current = self
            .current
            .is_some_and(|cur| self.starts.get(cur) == Some(&position));
        div()
            .id(("rowdiff-row", position))
            .debug_selector(move || format!("rowdiff-row-{position}"))
            .flex()
            .h(px(ROW_HEIGHT))
            .items_center()
            .border_b_1()
            .border_color(if current { c.ring } else { c.border })
            .when_some(tint, gpui::Styled::bg)
            .child(
                div()
                    .flex_none()
                    .w(px(SIGN_WIDTH))
                    .text_center()
                    .text_color(tone)
                    .child(sign),
            )
            .children((0..self.comparison.columns.len()).map(|col| self.render_cell(row, col, cx)))
            .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let this = cx.entity();
        let stats = self.stats();
        let chip = |text: String, color: gpui::Hsla| div().text_color(color).child(text);
        let position = match (self.current, self.starts.len()) {
            (_, 0) => "No changes".to_owned(),
            (Some(ix), count) => format!("{} of {count}", ix + 1),
            (None, count) => format!("{count} change{}", if count == 1 { "" } else { "s" }),
        };
        let step = |id: &'static str, icon: IconName, tip: &'static str, forward: bool| {
            let this = this.clone();
            Button::new(id)
                .xsmall()
                .ghost()
                .icon(icon)
                .tooltip(tip)
                .disabled(self.starts.is_empty())
                .on_click(move |_, _, cx| {
                    this.update(cx, |this, cx| {
                        if forward {
                            this.next_change(cx);
                        } else {
                            this.prev_change(cx);
                        }
                    });
                })
        };
        let unchanged = {
            let this = this.clone();
            Toggle::new("rowdiff-same")
                .xsmall()
                .label(format!("Unchanged ({})", stats.same))
                .pressed(self.show_same)
                .on_change(move |on, _, cx| {
                    let on = *on;
                    this.update(cx, |this, cx| this.set_show_unchanged(on, cx));
                })
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .h(px(32.))
            .px_2()
            .border_b_1()
            .border_color(c.border)
            .child(chip(format!("+{} added", stats.added), c.chart_2))
            .child(chip(format!("-{} removed", stats.removed), c.destructive))
            .child(chip(
                format!("~{} changed", stats.changed),
                cx.theme().syntax.warning,
            ))
            .child(
                div()
                    .flex_1()
                    .text_color(c.muted_foreground)
                    .child(if self.comparison.keyed {
                        format!("{position} · by {}", self.key.join(", "))
                    } else {
                        format!("{position} · by position")
                    }),
            )
            .child(step(
                "rowdiff-prev",
                IconName::ArrowUp,
                "Previous change",
                false,
            ))
            .child(step(
                "rowdiff-next",
                IconName::ArrowDown,
                "Next change",
                true,
            ))
            .child(unchanged)
    }

    fn render_columns(&self, cx: &App) -> impl IntoElement {
        let c = cx.theme().colors;
        div()
            .flex_none()
            .flex()
            .items_center()
            .h(px(ROW_HEIGHT + 2.))
            .border_b_1()
            .border_color(c.border)
            .text_color(c.muted_foreground)
            .child(div().flex_none().w(px(SIGN_WIDTH)))
            .children(
                self.comparison
                    .columns
                    .iter()
                    .enumerate()
                    .map(|(ix, column)| {
                        let (mark, color) = match (column.old, column.new) {
                            (None, Some(_)) => ("+ ", Some(c.chart_2)),
                            (Some(_), None) => ("- ", Some(c.destructive)),
                            _ => ("", None),
                        };
                        div()
                            .flex_none()
                            .w(self.column_px(ix, cx))
                            .px_2()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .when_some(color, gpui::Styled::text_color)
                            .child(format!("{mark}{}", column.name))
                    }),
            )
    }
}

impl Render for RowDiffView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        let message = if self.comparison.rows.is_empty() {
            Some("Nothing to compare")
        } else if self.starts.is_empty() && !self.show_same {
            Some("No differences")
        } else {
            None
        };
        let total: gpui::Pixels = px(SIGN_WIDTH)
            + (0..self.comparison.columns.len())
                .map(|ix| self.column_px(ix, cx))
                .sum::<gpui::Pixels>();
        let body: AnyElement = match message {
            Some(text) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(c.muted_foreground)
                .child(text)
                .into_any_element(),
            None => VirtualList::new(
                ("rowdiff-rows", cx.entity_id()),
                self.visible.len(),
                cx.processor(|this, range: Range<usize>, _, cx| {
                    range.map(|ix| this.render_row(ix, cx)).collect()
                }),
            )
            .track_scroll(&self.scroll)
            .into_any_element(),
        };
        div()
            .id(("row-diff", cx.entity_id()))
            .font_family(cx.theme().mono_font_family.clone())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &NextChange, _, cx| this.next_change(cx)))
            .on_action(cx.listener(|this, _: &PreviousChange, _, cx| this.prev_change(cx)))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_ring(cx)
            .bg(c.background)
            .text_size(theme.metrics.font_size_sm)
            .text_color(c.foreground)
            .child(self.render_header(cx))
            .child(
                div()
                    .id("rowdiff-x")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .contain_scroll(&self.x_scroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .h_full()
                            .w_full()
                            .min_w(total)
                            .child(self.render_columns(cx))
                            .child(body),
                    ),
            )
    }
}
