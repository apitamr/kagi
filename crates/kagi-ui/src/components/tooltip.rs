//! Tooltip.

use gpui::{AnyView, App, Context, IntoElement, Render, SharedString, Window, div, prelude::*, px};

use crate::styled::StyledExt;
use crate::{
    components::Kbd,
    theme::{ActiveTheme, Radius},
};

/**
 * Tooltip content. Attach with GPUI's `.tooltip(...)` on any stateful
 * element, or with [`crate::Button::tooltip`].
 *
 * ```ignore
 * div().id("save").tooltip(Tooltip::text("Save"))
 * ```
 */
pub struct Tooltip {
    text: SharedString,
    keys: Option<SharedString>,
}

impl Tooltip {
    /// A tooltip builder showing `text`.
    pub fn text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
        let text = text.into();
        move |_, cx| {
            cx.new(|_| Self {
                text: text.clone(),
                keys: None,
            })
            .into()
        }
    }

    /// A tooltip builder showing `text` and a shortcut (none when `keys` is empty).
    pub fn with_keys(
        text: impl Into<SharedString>,
        keys: impl Into<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView {
        let (text, keys) = (text.into(), keys.into());
        move |_, cx| {
            cx.new(|_| Self {
                text: text.clone(),
                keys: Some(keys.clone()),
            })
            .into()
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        /*
         * GPUI places tooltips at the cursor; the offset keeps the pointer
         * off the text.
         */
        div().pl(px(8.)).pt(px(12.)).child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .bg(c.primary)
                .radius(Radius::Md, cx)
                .text_color(c.primary_foreground)
                .font_family(theme.font_family.clone())
                .text_size(theme.metrics.font_size_sm)
                .child(self.text.clone())
                .children(
                    self.keys
                        .clone()
                        .filter(|keys| !keys.is_empty())
                        .map(Kbd::new),
                ),
        )
    }
}
