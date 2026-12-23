//! Where object storage's rows are: the path bar over them, the tab's title, the page's summary.

use gpui::{Context, IntoElement, SharedString, Window, div, prelude::*};
use kagi_core::{CompareOp, Filter, folder_crumbs, listing_summary, place_in_view, place_title};
use ui::prelude::*;

use super::{Mode, TableTab, TableTabEvent};
use crate::views::workspace::panes::results::Look;

impl TableTab {
    /// How its rows are drawn: as files where they are.
    pub(super) fn look(&self) -> Look {
        if self.store.is_some() {
            Look::Files
        } else {
            Look::Rows
        }
    }

    /// The store its files are named in (a bucket, a NATS object store).
    pub(super) fn store_name(&self) -> String {
        self.store
            .as_ref()
            .map_or_else(|| self.source.namespace.clone(), |s| s.name.clone())
    }

    /// The place the rows shown are: one folder's, or one file's.
    fn place_shown(&self) -> Option<String> {
        let shown = self.shown_browse.as_ref()?;
        place_in_view(&shown.filters)
    }

    /// Names the tab after the place shown (`sandbox/2026/`), when it changed.
    pub(super) fn title_place(&mut self, cx: &mut Context<Self>) {
        let Some(store) = &self.store else {
            return;
        };
        let title = place_title(&store.name, self.place_shown().as_deref());
        if self.titled.as_deref() != Some(title.as_str()) {
            self.titled = Some(title.clone());
            cx.emit(TableTabEvent::Titled(title.into()));
        }
    }

    /// Opens what loaded row `row` stands for: its folder, or its file previewed.
    pub(super) fn open_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.is_none() {
            return;
        }
        if !self.is_folder(row) {
            self.open_file(row, window, cx);
            return;
        }
        if let Some(kagi_core::Value::Text(key)) = self.row_value(row, "path").cloned() {
            self.open_folder(&key, window, cx);
        }
    }

    /// Shows `folder` (`""` for the bucket's top), as a link to it would.
    fn open_folder(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let filter = Filter::Compare(CompareOp::Eq, folder.into());
        self.show_matching(vec![("folder".into(), filter)], window, cx);
    }

    /// The page summed up (`3 folders · 1 file · 7 B`), when its rows are files.
    pub fn page_summary(&self) -> Option<SharedString> {
        self.store.as_ref()?;
        listing_summary(self.shown.as_deref()?).map(Into::into)
    }

    /// The path bar: the bucket, then each folder down to the one shown, each a button that opens it.
    pub(super) fn render_path_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.store.is_none() || self.mode != Mode::Data {
            return None;
        }
        let place = self.place_shown()?;
        let c = cx.theme().colors;
        let crumbs = folder_crumbs(&place);
        let place = |ix: usize, name: &str, opens: &str, last: bool, cx: &mut Context<Self>| {
            if last {
                return div()
                    .px_1()
                    .text_color(c.foreground)
                    .child(SharedString::from(name.to_owned()))
                    .into_any_element();
            }
            let opens = opens.to_owned();
            Button::new(("crumb", ix))
                .label(name.to_owned())
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_folder(&opens, window, cx);
                }))
                .into_any_element()
        };
        let mut parts = vec![place(0, &self.store_name(), "", crumbs.is_empty(), cx)];
        for (ix, (name, opens)) in crumbs.iter().enumerate() {
            parts.push(
                div()
                    .text_color(c.muted_foreground)
                    .child("/")
                    .into_any_element(),
            );
            parts.push(place(ix + 1, name, opens, ix + 1 == crumbs.len(), cx));
        }
        Some(
            div()
                .id("path-bar")
                .debug_selector(|| "path-bar".into())
                .flex()
                .flex_none()
                .items_center()
                .gap_0p5()
                .h(Size::Medium.control_height())
                .px_2()
                .border_b_1()
                .border_color(c.border)
                .text_xs()
                .overflow_x_scroll()
                .children(parts),
        )
    }
}

/// Hooks for the workspace tests, which browse without a pointer.
#[cfg(test)]
impl TableTab {
    pub fn test_open_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open_row(row, window, cx);
    }

    pub fn test_open_folder(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_folder(folder, window, cx);
    }

    pub fn filter_is_open(&self) -> bool {
        self.filter_open
    }
}
