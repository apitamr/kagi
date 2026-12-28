/*!
 * Link columns: cells that lead somewhere, such as a foreign key to the row
 * it references. A non-NULL cell in one shows an arrow at its end;
 * clicking it, or Cmd/Ctrl+Enter on the cell cursor, emits
 * [`TableEvent::FollowLink`]. Where it leads is the caller's to decide.
 * A link that is a guess (a key inferred, not declared) shows a fainter
 * arrow that says so.
 */

use gpui::{
    AnyElement, App, Context, KeyBinding, MouseButton, Pixels, SharedString, Window, actions, div,
    prelude::*,
};

use super::{KEY_CONTEXT, NULL_CELL, Table, TableEvent};
use crate::{
    components::Tooltip,
    icon::{Icon, IconName},
    styled::Sizable,
    theme::{ActiveTheme, Size},
};

actions!(
    table,
    [
        /// Follows the link of the cell under the cursor.
        FollowLink
    ]
);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        secondary!("enter"),
        FollowLink,
        Some(KEY_CONTEXT),
    )]);
}

impl Table {
    /**
     * Makes `columns` link columns (builder form of
     * [`Self::set_link_columns`]).
     */
    #[must_use]
    pub fn link_columns(mut self, columns: impl IntoIterator<Item = usize>) -> Self {
        self.links = columns.into_iter().collect();
        self
    }

    /// Makes `columns` the link columns, replacing any before.
    pub fn set_link_columns(
        &mut self,
        columns: impl IntoIterator<Item = usize>,
        cx: &mut Context<Self>,
    ) {
        self.links = columns.into_iter().collect();
        cx.notify();
    }

    /**
     * Marks which of the link columns are guesses: their arrows show
     * fainter, `note` in their tooltip (why it may lead nowhere).
     */
    pub fn set_guessed_links(
        &mut self,
        columns: impl IntoIterator<Item = usize>,
        note: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.guessed = (columns.into_iter().collect(), note.into());
        cx.notify();
    }

    /// Whether `column`'s link is a guess.
    #[must_use]
    pub fn is_guessed_link(&self, column: usize) -> bool {
        self.guessed.0.contains(&column)
    }

    /// Whether `column` is a link column.
    #[must_use]
    pub fn is_link_column(&self, column: usize) -> bool {
        self.links.contains(&column)
    }

    /// Follows the cell cursor's link; with none there, the key goes on.
    pub(super) fn follow_link(&mut self, _: &FollowLink, _: &mut Window, cx: &mut Context<Self>) {
        let target = self
            .active
            .zip(self.active_column)
            .filter(|&(row, column)| self.links_at(row, column));
        match target {
            Some((row, column)) => cx.emit(TableEvent::FollowLink { row, column }),
            None => cx.propagate(),
        }
    }

    fn links_at(&self, row: usize, column: usize) -> bool {
        self.is_link_column(column) && self.cell_value(row, column) != NULL_CELL
    }

    /// Right padding of a linked cell, so the text truncates short of the arrow.
    pub(super) fn link_inset(&self) -> Pixels {
        Size::XSmall.icon_size() + self.size.gap() + self.size.padding_x()
    }

    /// The arrow at the end of a linked cell, if the cell is one.
    pub(super) fn link_arrow(
        &self,
        row: usize,
        column: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.links_at(row, column) {
            return None;
        }
        let c = cx.theme().colors;
        let guess = self.is_guessed_link(column).then(|| self.guessed.1.clone());
        Some(
            /*
             * The cells have no ids, so a row's arrows are siblings to GPUI:
             * one id for all would share one click between them.
             */
            div()
                .id(("link", column))
                .debug_selector(move || format!("table-link-{row}-{column}"))
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .flex()
                .items_center()
                .pl(self.size.gap())
                .pr(self.size.padding_x())
                .cursor_pointer()
                .text_color(c.muted_foreground)
                .hover(|style| style.text_color(c.foreground))
                // Not a press on the cell: no range, no cursor move.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(TableEvent::FollowLink { row, column });
                }))
                .when_some(guess, |arrow, note| {
                    arrow.opacity(0.5).tooltip(Tooltip::text(note))
                })
                .child(Icon::new(IconName::ArrowRight).xsmall())
                .into_any_element(),
        )
    }
}
