//! Alert: an inline callout.

use gpui::{AnyElement, App, FontWeight, IntoElement, SharedString, Window, div, prelude::*};
use smallvec::SmallVec;

use crate::styled::StyledExt;
use crate::{
    icon::{Icon, IconName},
    theme::{ActiveTheme, LabelColor, Radius},
};

/// Visual variant of an [`Alert`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AlertVariant {
    /// Neutral information.
    #[default]
    Default,
    /// Errors and dangerous states.
    Destructive,
}

/**
 * A bordered callout with optional icon, title and description. Children
 * render below the description; an [`Alert::action`] sits at the right end.
 *
 * ```ignore
 * Alert::new()
 *     .title("Update available")
 *     .description("Restart to apply it.")
 *     .action(Button::new("restart").label("Restart").small())
 * ```
 */
#[derive(IntoElement)]
pub struct Alert {
    title: Option<SharedString>,
    description: Option<SharedString>,
    icon: Option<IconName>,
    icon_color: Option<LabelColor>,
    variant: AlertVariant,
    action: Option<AnyElement>,
    children: SmallVec<[AnyElement; 1]>,
}

impl Alert {
    /// Creates an empty alert.
    #[must_use]
    pub fn new() -> Self {
        Self {
            title: None,
            description: None,
            icon: None,
            icon_color: None,
            variant: AlertVariant::Default,
            action: None,
            children: SmallVec::new(),
        }
    }

    /// Sets the title line.
    #[must_use]
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the description text.
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets the leading icon.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /**
     * Draws the icon in a label hue, for an outcome the variants don't
     * name (a check passed: green).
     */
    #[must_use]
    pub fn icon_color(mut self, color: LabelColor) -> Self {
        self.icon_color = Some(color);
        self
    }

    /// Sets an element (e.g. a button) at the right end.
    #[must_use]
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    /// Shorthand for [`AlertVariant::Destructive`].
    #[must_use]
    pub fn destructive(mut self) -> Self {
        self.variant = AlertVariant::Destructive;
        self
    }
}

impl Default for Alert {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for Alert {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Alert {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors;
        let labels = cx.theme().labels;
        let (fg, description_fg) = match self.variant {
            AlertVariant::Default => (c.card_foreground, c.muted_foreground),
            AlertVariant::Destructive => (c.destructive, c.destructive.opacity(0.9)),
        };

        div()
            .flex()
            .items_start()
            .gap_2p5()
            .w_full()
            .px_3()
            .py_2p5()
            .border_1()
            .radius(Radius::Lg, cx)
            .border_color(c.border)
            .bg(c.card)
            .text_color(fg)
            .children(self.icon.map(|icon| {
                let color = self.icon_color.map_or(fg, |color| labels.get(color));
                div().pt_0p5().child(Icon::new(icon).color(color))
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    // Lets long text wrap inside the alert, not run past it.
                    .min_w_0()
                    .gap_1()
                    .children(
                        self.title
                            .map(|title| div().font_weight(FontWeight::MEDIUM).child(title)),
                    )
                    .children(
                        self.description
                            .map(|description| div().text_color(description_fg).child(description)),
                    )
                    .children(self.children),
            )
            .children(self.action.map(|action| div().flex_none().child(action)))
    }
}
