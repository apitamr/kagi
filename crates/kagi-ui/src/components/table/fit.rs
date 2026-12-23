/*!
 * Fitting columns to their content: one from its header menu, or every
 * shown one from the button in the row numbers' header corner.
 */

use gpui::{AnyElement, Context, FontWeight, Pixels, Window, div, prelude::*, px};

use super::{SORT_ICON_SIZE, Table, TableEvent};
use crate::{
    components::{FIT_CHARS, Tooltip},
    icon::{Icon, IconName},
    styled::Sizable,
    theme::ActiveTheme,
};

/**
 * How many of a column's values are shaped to find its widest: shaping
 * is the cost, and in a monospace grid the longest text is the widest.
 */
const MEASURED: usize = 64;

impl Table {
    /**
     * Sizes every shown column to its content, as [`Self::fit_column`]
     * does, but no wider than `FIT_CHARS` characters unless its
     * header needs more.
     */
    pub fn fit_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cap = self.text_width(&"0".repeat(FIT_CHARS), FontWeight::NORMAL, window, cx);
        for column in self.visibility.shown().to_vec() {
            self.fit_to(column, Some(cap), window, cx);
        }
    }

    /// Sizes `column` to its header and widest content, the content no wider than `cap`.
    pub(super) fn fit_to(
        &mut self,
        column: usize,
        cap: Option<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some((header, content)) = self.content_widths(column, window, cx) else {
            return;
        };
        let content = cap.map_or(content, |cap| content.min(cap));
        // One pixel spare so the last glyph never clips.
        let width = header.max(content) + self.size.padding_x() * 2. + px(1.);
        self.set_column_width(column, width, cx);
        if let Some(width) = self.widths[column] {
            cx.emit(TableEvent::ColumnResize(column, width));
        }
    }

    /// A column with a custom renderer is measured from the rows on screen.
    fn content_widths(
        &self,
        column: usize,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<(Pixels, Pixels)> {
        let col = self.columns.get(column)?;
        let measure = |text: &str, weight| self.text_width(text, weight, window, cx);
        let mut header = measure(&col.title, FontWeight::MEDIUM);
        if col.sortable {
            header += SORT_ICON_SIZE + px(4.);
        }
        let content = if col.render.is_some() {
            self.rendered_widths[column]
        } else {
            widest_candidates(self.loaded_rows().filter_map(|row| row.get(column)))
                .into_iter()
                .map(|value| measure(value, FontWeight::NORMAL))
                .fold(Pixels::ZERO, Pixels::max)
        };
        Some((header, content))
    }

    /// The row numbers' header corner: a button fitting every column.
    pub(super) fn fit_corner(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.theme().colors;
        div()
            .id("fit-columns")
            .debug_selector(|| "table-fit-columns".into())
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(c.muted_foreground)
            .hover(|style| style.text_color(c.foreground))
            // Not a press in the grid: no range, no cursor move.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.fit_columns(window, cx);
            }))
            .tooltip(Tooltip::text("Fit all columns"))
            .child(Icon::new(IconName::FitColumns).xsmall())
            .into_any_element()
    }
}

/**
 * The values worth shaping to find a column's widest: the longest [`MEASURED`]
 * distinct ones at least three quarters as long as the longest.
 */
pub(super) fn widest_candidates<'a, S: AsRef<str> + 'a>(
    values: impl Iterator<Item = &'a S>,
) -> Vec<&'a str> {
    let values: Vec<(&str, usize)> = values
        .map(|value| (value.as_ref(), value.as_ref().chars().count()))
        .collect();
    let longest = values.iter().map(|(_, chars)| *chars).max().unwrap_or(0);
    let mut seen = std::collections::HashSet::new();
    let mut candidates: Vec<(&str, usize)> = values
        .into_iter()
        .filter(|&(value, chars)| chars * 4 >= longest * 3 && seen.insert(value))
        .collect();
    candidates.sort_by_key(|&(_, chars)| std::cmp::Reverse(chars));
    candidates.truncate(MEASURED);
    candidates.into_iter().map(|(value, _)| value).collect()
}
