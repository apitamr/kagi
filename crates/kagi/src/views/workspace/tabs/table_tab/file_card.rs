//! A card in the value panel's place for what it can't show: a folder, a file opened elsewhere, no pick.

use gpui::{AnyElement, Context, IntoElement, SharedString, div, prelude::*, rems};
use ui::{IconName, prelude::*};

use super::TableTab;

/// What the card shows.
pub(super) struct FileCard {
    /// The loaded row it is of, which its button opens; `None` with no pick.
    pub row: Option<usize>,
    pub icon: IconName,
    /// The file's or folder's name, or what to do with no pick.
    pub title: String,
    /// What it is (`MP3 sound`), and why it isn't shown here.
    pub what: String,
    /// The button's label and icon: the double-click's action.
    pub action: Option<(&'static str, IconName)>,
    /// Facts by their labels: path, size, modified, type.
    pub facts: Vec<(&'static str, String)>,
}

impl TableTab {
    /// The card as the value panel's content.
    pub(super) fn render_file_card(&self, card: &FileCard, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.theme().colors;
        let button = card.row.zip(card.action).map(|(row, (label, icon))| {
            Button::new("file-card-open")
                .icon(icon)
                .label(label)
                .xsmall()
                .on_click(cx.listener(move |this, _, window, cx| this.open_row(row, window, cx)))
        });
        let facts = card.facts.iter().map(|(label, value)| {
            div()
                .flex()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .w(rems(5.))
                        .flex_none()
                        .text_color(c.muted_foreground)
                        .child(*label),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(value.clone())),
                )
        });
        div()
            .id("file-card")
            .debug_selector(|| "file-card".into())
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .text_xs()
            .bg(c.background)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .pt_6()
                    .child(
                        Icon::new(card.icon)
                            .size_px(Size::Large.control_height())
                            .color(c.muted_foreground),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .text_sm()
                            .text_color(c.foreground)
                            .child(SharedString::from(card.title.clone())),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_color(c.muted_foreground)
                            .child(SharedString::from(card.what.clone())),
                    )
                    .children(button),
            )
            .when(!card.facts.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pt_3()
                        .border_t_1()
                        .border_color(c.border)
                        .children(facts),
                )
            })
            .into_any_element()
    }
}

/// Hooks for the workspace tests.
#[cfg(test)]
impl TableTab {
    pub fn test_card(&self) -> Option<(String, String, Option<&'static str>)> {
        let card = self.preview.card.as_ref()?;
        Some((
            card.title.clone(),
            card.what.clone(),
            card.action.map(|(label, _)| label),
        ))
    }
}
