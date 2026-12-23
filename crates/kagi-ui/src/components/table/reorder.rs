/*!
 * Dragging a column header to move the column. The order is kept in
 * `ColumnVisibility`; the data indexes of columns never change.
 */

use gpui::{Context, EntityId, SharedString};

use super::{Table, TableEvent, columns::drop_place};
use crate::components::dnd::DropPlace;

/// What a header drag carries; `table` keeps another table's columns out.
#[derive(Clone)]
pub(super) struct ColumnDrag {
    pub table: EntityId,
    pub column: usize,
}

impl Table {
    /**
     * Lets the user drag a header to move its column (default off). Frozen
     * columns stay first. Indexes in events, `set_cell`, sort keys and
     * filters stay the columns' own; read the order with [`Self::column_order`].
     */
    #[must_use]
    pub fn reorderable_columns(mut self, reorderable: bool) -> Self {
        self.reorderable = reorderable;
        self
    }

    /// Every column's index in drawing order (hidden ones keep their place).
    #[must_use]
    pub fn column_order(&self) -> &[usize] {
        self.visibility.order()
    }

    /**
     * Moves `column` to place `to` of the display order (counting hidden
     * columns), keeping frozen columns first. Emits
     * [`TableEvent::ColumnsChange`] if anything moved.
     */
    pub fn move_column(&mut self, column: usize, to: usize, cx: &mut Context<Self>) {
        let frozen = self.frozen.min(self.columns.len());
        let (low, high) = if column < frozen {
            (0, frozen.saturating_sub(1))
        } else {
            (frozen, self.columns.len().saturating_sub(1))
        };
        if self.visibility.move_to(column, to.clamp(low, high)) {
            cx.emit(TableEvent::ColumnsChange);
            cx.notify();
        }
    }

    /// Puts the columns back in their own order.
    pub fn reset_column_order(&mut self, cx: &mut Context<Self>) {
        if self.visibility.reset_order() {
            cx.emit(TableEvent::ColumnsChange);
            cx.notify();
        }
    }

    /// Where a drop would put the column, or `None` if that changes nothing.
    pub(super) fn column_drop_target(
        &self,
        drag: usize,
        target: usize,
        place: DropPlace,
    ) -> Option<usize> {
        let from = self.visibility.position(drag)?;
        let at = self.visibility.position(target)?;
        let frozen = self.frozen.min(self.columns.len());
        // A frozen column and a free one never trade places.
        if (drag < frozen) != (target < frozen) {
            return None;
        }
        let to = drop_place(from, at, place == DropPlace::After);
        // Hopping over hidden columns changes nothing that can be seen.
        (to != from && self.visibility.moves_shown(drag, to)).then_some(to)
    }

    /// Ends a header drag, moving the column if it landed somewhere new.
    pub(super) fn drop_column(&mut self, drag: usize, cx: &mut Context<Self>) {
        let drop = self.column_drop.take();
        if let Some((target, place)) = drop
            && let Some(to) = self.column_drop_target(drag, target, place)
        {
            self.move_column(drag, to, cx);
        }
        cx.notify();
    }

    /// The title a column's drag ghost shows.
    pub(super) fn column_title(&self, column: usize) -> SharedString {
        self.columns[column].title.clone()
    }
}
