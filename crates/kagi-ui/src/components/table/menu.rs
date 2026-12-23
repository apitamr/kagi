/*!
 * Right-click menu for [`Table`]: the same panel, items and keys as
 * [`ContextMenu`], opened on a cell or a header cell. The items are built
 * by the caller for what was clicked.
 */

use std::rc::Rc;

use gpui::{AnyElement, App, Context, IntoElement, Pixels, Point, SharedString, Window};

use super::Table;
use crate::{
    components::{ContextMenu, menu::menu_panel},
    overlay::{PopupAlign, render_layer},
};

/// What a table's context menu was opened on; see [`Table::context_menu`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableMenuTarget {
    /// The clicked row, in the original `rows` order; `None` for the header.
    pub row: Option<usize>,
    /// The clicked column.
    pub column: usize,
    /**
     * The clicked row's cells; empty for the header. The builder runs
     * while the table renders, so it can't read the table itself.
     */
    pub cells: Vec<SharedString>,
    /**
     * The selected rows (original order), in display order. A right-click
     * on a row outside the selection selects that row alone first.
     */
    pub rows: Vec<usize>,
}

pub(super) type MenuBuilder =
    Rc<dyn Fn(ContextMenu, &TableMenuTarget, &mut Window, &mut App) -> ContextMenu>;

impl Table {
    /**
     * Adds a right-click menu to the cells and the header. `build` adds
     * items to the menu for what was clicked; it runs on every render
     * while the menu is open.
     *
     * ```ignore
     * Table::new(columns, cx).context_menu(|menu, target, _, _| match target.row {
     *     Some(row) => menu.item(MenuItem::new("Copy value")).item(MenuItem::new("Delete row").destructive()),
     *     None => menu.item(MenuItem::new("Sort ascending")),
     * })
     * ```
     */
    #[must_use]
    pub fn context_menu(
        mut self,
        build: impl Fn(ContextMenu, &TableMenuTarget, &mut Window, &mut App) -> ContextMenu + 'static,
    ) -> Self {
        self.menu_build = Some(Rc::new(build));
        self
    }

    /// Opens the menu for a cell (`row` is a data index) or, with no row, a header cell.
    pub(super) fn open_menu(
        &mut self,
        row: Option<usize>,
        column: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu_build.is_none() {
            return;
        }
        self.finish_edit(window, cx);
        /*
         * Focused first, so closing the menu gives focus back to the table;
         * and GPUI's own focus-on-mouse-down, which would take it back from
         * the menu once it opens, is suppressed.
         */
        window.focus(&self.focus_handle, cx);
        window.prevent_default();
        if let Some(row) = row {
            if self.selected.contains(&row) {
                self.active = Some(row);
            } else if let Some(display_ix) = self.display_ix(row) {
                self.select_display(display_ix, false, false, cx);
            }
            self.set_active_column(column, cx);
        }
        self.menu_target = TableMenuTarget {
            row,
            column,
            cells: row
                .and_then(|row| self.row_cells(row).map(<[SharedString]>::to_vec))
                .unwrap_or_default(),
            rows: self.selected_rows(),
        };
        self.menu_state
            .update(cx, |s, cx| s.open_at(position, window, cx));
        cx.notify();
    }

    /// The open menu's layer, if any.
    pub(super) fn render_menu(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let build = self.menu_build.as_ref()?;
        let state = &self.menu_state;
        let (open, highlighted) = {
            let s = state.read(cx);
            (s.open, s.highlighted)
        };
        if !open {
            return None;
        }
        let menu = build(
            ContextMenu::new("table-menu"),
            &self.menu_target,
            window,
            cx,
        );
        let panel = menu_panel(menu.entries, state, highlighted, menu.min_width, cx);
        Some(render_layer(state, PopupAlign::Start, panel, cx).into_any_element())
    }
}
