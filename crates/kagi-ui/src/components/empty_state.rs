//! Empty state: what to show where a list or table has nothing in it.

use gpui::{AnyElement, App, FontWeight, IntoElement, SharedString, Window, div, prelude::*};

use crate::{
    icon::{Icon, IconName},
    theme::ActiveTheme,
};

/**
 * A centered icon, title and description with an optional action, for an
 * empty list, table or search result.
 *
 * ```ignore
 * EmptyState::new()
 *     .icon(IconName::Search)
 *     .title("No results")
 *     .description("Try a different search.")
 *     .action(Button::new("clear").label("Clear filters").outline())
 * ```
 */
#[derive(IntoElement)]
pub struct EmptyState {
    icon: Option<IconName>,
    title: Option<SharedString>,
    description: Option<SharedString>,
    action: Option<AnyElement>,
}

impl EmptyState {
    /// An empty state with nothing in it yet.
    #[must_use]
    pub fn new() -> Self {
        Self {
            icon: None,
            title: None,
            description: None,
            action: None,
        }
    }

    /// The icon above the title.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The headline.
    #[must_use]
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// A sentence under the title.
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// A button (or anything) under the text.
    #[must_use]
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl Default for EmptyState {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        div()
            .debug_selector(|| "empty-state".into())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .p_6()
            .size_full()
            .text_center()
            .children(self.icon.map(|icon| {
                div()
                    .debug_selector(|| "empty-state-icon".into())
                    .mb_1()
                    .child(
                        Icon::new(icon)
                            .size_px(gpui::px(28.))
                            .color(c.muted_foreground),
                    )
            }))
            .children(self.title.map(|title| {
                div()
                    .debug_selector(|| "empty-state-title".into())
                    .text_size(theme.metrics.font_size)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.foreground)
                    .child(title)
            }))
            .children(self.description.map(|text| {
                div()
                    .debug_selector(|| "empty-state-description".into())
                    .max_w(gpui::px(360.))
                    .text_size(theme.metrics.font_size_sm)
                    .text_color(c.muted_foreground)
                    .child(text)
            }))
            .children(self.action.map(|action| {
                div()
                    .debug_selector(|| "empty-state-action".into())
                    .mt_2()
                    .child(action)
            }))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Render, TestAppContext, Window, div, px};

    use super::*;

    struct Host(bool);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let state = if self.0 {
                EmptyState::new()
                    .icon(IconName::Search)
                    .title("No results")
                    .description("Try a different search.")
                    .action(div().h(px(24.)).w(px(80.)))
            } else {
                EmptyState::new().title("Nothing here")
            };
            div().w(px(400.)).h(px(300.)).child(state)
        }
    }

    #[gpui::test]
    fn it_stacks_icon_title_description_and_action(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, _| Host(true));
        cx.run_until_parked();
        let (icon, title, description, action) = (
            cx.debug_bounds("empty-state-icon").unwrap(),
            cx.debug_bounds("empty-state-title").unwrap(),
            cx.debug_bounds("empty-state-description").unwrap(),
            cx.debug_bounds("empty-state-action").unwrap(),
        );
        assert!(icon.bottom() <= title.top() && title.bottom() <= description.top());
        assert!(description.bottom() <= action.top());
        let whole = cx.debug_bounds("empty-state").unwrap();
        assert!(
            (title.center().x - whole.center().x).abs() < px(1.),
            "centered"
        );
    }

    #[gpui::test]
    fn it_leaves_out_what_is_not_given(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, _| Host(false));
        cx.run_until_parked();
        assert!(cx.debug_bounds("empty-state-title").is_some());
        assert!(cx.debug_bounds("empty-state-icon").is_none());
        assert!(cx.debug_bounds("empty-state-description").is_none());
        assert!(cx.debug_bounds("empty-state-action").is_none());
    }
}
