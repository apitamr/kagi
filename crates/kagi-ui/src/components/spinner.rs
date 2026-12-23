//! Spinner: a loading indicator.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, App, Hsla, IntoElement, SharedString, Transformation, Window,
    div, percentage, prelude::*,
};

use crate::{
    icon::{Icon, IconName},
    styled::Sizable,
    theme::{ActiveTheme, Size},
};

/**
 * A rotating loader icon, with an optional label beside it. It takes the
 * text color of its surroundings unless given one, and with reduced motion
 * it stays still (the label then says what is going on).
 *
 * ```ignore
 * Spinner::new().label("Loading candles…")
 * ```
 */
#[derive(IntoElement)]
pub struct Spinner {
    size: Size,
    color: Option<Hsla>,
    label: Option<SharedString>,
}

impl Spinner {
    /// A medium spinner.
    #[must_use]
    pub fn new() -> Self {
        Self {
            size: Size::Medium,
            color: None,
            label: None,
        }
    }

    /// The icon's color (default: the text color around it).
    #[must_use]
    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Text beside the icon.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl Default for Spinner {
    fn default() -> Self {
        Self::new()
    }
}

impl Sizable for Spinner {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for Spinner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let mut icon = Icon::new(IconName::Loader).with_size(self.size);
        if let Some(color) = self.color {
            icon = icon.color(color);
        }
        let icon = if cx.reduce_motion() {
            icon.into_any_element()
        } else {
            icon.with_animation(
                "spinner",
                Animation::new(Duration::from_secs(1)).repeat(),
                |icon, delta| icon.transform(Transformation::rotate(percentage(delta))),
            )
            .into_any_element()
        };
        div()
            .debug_selector(|| "spinner".into())
            .flex()
            .items_center()
            .gap_2()
            .child(icon)
            .children(self.label.map(|label| {
                div()
                    .debug_selector(|| "spinner-label".into())
                    .text_size(theme.metrics.font_size)
                    .text_color(theme.colors.muted_foreground)
                    .child(label)
            }))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Render, TestAppContext, Window, div};

    use super::*;

    struct Host(bool);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().child(if self.0 {
                Spinner::new().label("Loading").small()
            } else {
                Spinner::new()
            })
        }
    }

    #[gpui::test]
    fn it_draws_with_and_without_a_label(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, _| Host(true));
        cx.run_until_parked();
        assert!(cx.debug_bounds("spinner").is_some());
        assert!(cx.debug_bounds("spinner-label").is_some());
        let (_, cx) = cx.add_window_view(|_, _| Host(false));
        cx.run_until_parked();
        assert!(cx.debug_bounds("spinner-label").is_none());
    }

    #[gpui::test]
    fn it_stays_put_with_reduced_motion(cx: &mut TestAppContext) {
        cx.update(crate::init);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_, cx) = cx.add_window_view(|_, _| Host(false));
        cx.run_until_parked();
        assert!(cx.debug_bounds("spinner").is_some());
    }
}
