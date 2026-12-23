//! Foreign key columns as links to the referenced row; keys never declared are guessed from names.

use std::rc::Rc;

use gpui::{App, Context};
use kagi_core::{RowLink, follow_key, guessed_keys, link_columns};
use ui::prelude::*;

use super::{TableTab, TableTabEvent};

const GUESSED: &str = "No foreign key: guessed from the column's name";

impl TableTab {
    /// Marks the grid's key columns as links once the structure is read, the guessed ones as guesses.
    pub(super) fn show_links(&mut self, cx: &mut Context<Self>) {
        let Some(declared) = self
            .structure
            .read(cx)
            .foreign_key_defs()
            .map(<[_]>::to_vec)
        else {
            return;
        };
        self.guessed_keys = self
            .catalog
            .read(cx)
            .namespaces
            .iter()
            .find(|ns| ns.name == self.source.namespace)
            .map_or_default(|ns| guessed_keys(ns, &self.source.table, &declared));
        let Some(grid) = &self.grid else {
            return;
        };
        let links = link_columns(
            &[declared, self.guessed_keys.clone()].concat(),
            &self.grid_columns,
        );
        self.guessed_links = link_columns(&self.guessed_keys, &self.grid_columns);
        let guessed_links = self.guessed_links.clone();
        grid.update(cx, |grid, cx| {
            grid.set_link_columns(links, cx);
            grid.set_guessed_links(guessed_links, GUESSED, cx);
        });
    }

    /// Where the key in `column` of loaded row `row` leads, and whether that key is a guess.
    pub(super) fn link_at(&self, row: usize, column: usize, cx: &App) -> Option<(RowLink, bool)> {
        let declared = self.structure.read(cx).foreign_key_defs()?;
        let guess = self.guessed_links.contains(&column);
        let keys = [declared, &self.guessed_keys].concat();
        let values = self.shown.as_ref()?.rows.get(row)?;
        let catalog = self.catalog.read(cx);
        follow_key(
            &keys,
            &self.source.namespace,
            &self.grid_columns,
            values,
            column,
            |namespace, table| {
                catalog.table(namespace, table).map_or_default(|t| {
                    t.columns
                        .iter()
                        .filter(|c| c.primary_key)
                        .map(|c| c.name.clone())
                        .collect()
                })
            },
        )
        .map(|link| (link, guess))
    }

    /// Opens where the key in `column` of loaded row `row` leads.
    pub(super) fn follow_link(&self, row: usize, column: usize, cx: &mut Context<Self>) {
        if let Some((link, _)) = self.link_at(row, column, cx) {
            cx.emit(TableTabEvent::OpenLink(link));
        }
    }

    /// The cell menu's "Open referenced row" item; it reads this tab when the menu opens.
    pub(super) fn link_menu(
        cx: &Context<Self>,
    ) -> crate::views::workspace::panes::results::CellMenu {
        let tab = cx.weak_entity();
        Rc::new(move |target, cx| {
            let row = target.row?;
            let column = target.column;
            let (link, guess) = tab.upgrade()?.read(cx).link_at(row, column, cx)?;
            let tab = tab.clone();
            let label = if guess {
                format!("Open the row it likely means in {}", link.table)
            } else {
                format!("Open referenced row in {}", link.table)
            };
            Some(
                MenuItem::new(label)
                    .icon(IconName::ArrowUpRight)
                    .shortcut(kagi_core::keymap::label("secondary-enter"))
                    .on_select(move |_, cx| {
                        tab.update(cx, |tab, cx| tab.follow_link(row, column, cx))
                            .ok();
                    }),
            )
        })
    }
}
