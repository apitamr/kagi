//! Badge.

use gpui::{App, FontWeight, IntoElement, SharedString, Window, div, prelude::*, px};

use crate::styled::StyledExt;
use crate::{
    icon::{Icon, IconName},
    theme::{ActiveTheme, Radius},
};

/// Visual variant of a [`Badge`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BadgeVariant {
    /// Solid primary.
    #[default]
    Primary,
    /// Solid secondary.
    Secondary,
    /// Bordered.
    Outline,
    /// Destructive tint.
    Destructive,
}

impl BadgeVariant {
    /// All variants, in display order.
    pub const ALL: [Self; 4] = [
        Self::Primary,
        Self::Secondary,
        Self::Outline,
        Self::Destructive,
    ];
}

/// A small status label.
#[derive(IntoElement)]
pub struct Badge {
    label: SharedString,
    icon: Option<IconName>,
    variant: BadgeVariant,
}

impl Badge {
    /// Creates a badge.
    #[must_use]
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            variant: BadgeVariant::default(),
        }
    }

    /// Sets the variant.
    #[must_use]
    pub fn variant(mut self, variant: BadgeVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Sets a leading icon.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }
}

impl RenderOnce for Badge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = &cx.theme().colors;
        let clear = gpui::transparent_black();
        let (bg, fg, border) = match self.variant {
            BadgeVariant::Primary => (c.primary, c.primary_foreground, clear),
            BadgeVariant::Secondary => (c.secondary, c.secondary_foreground, clear),
            BadgeVariant::Outline => (clear, c.foreground, c.border),
            BadgeVariant::Destructive => (c.destructive.opacity(0.1), c.destructive, clear),
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(20.))
            .px_2()
            .border_1()
            .radius(Radius::Md, cx)
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .children(self.icon.map(|icon| Icon::new(icon).size_px(px(12.))))
            .child(self.label)
    }
}
