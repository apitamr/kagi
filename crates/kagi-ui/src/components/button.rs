//! Button.

use std::rc::Rc;

use gpui::{
    AnyView, App, ClickEvent, ElementId, FontWeight, Hsla, IntoElement, Pixels, SharedString,
    Window, div, prelude::*,
};

use crate::{
    components::{Tooltip, kbd::button_keys},
    icon::{Icon, IconName},
    overlay::PopupTrigger,
    styled::{DISABLED_OPACITY, Disableable, FocusRingExt, Sizable, StyledExt},
    theme::{ActiveTheme, Radius, Size, ThemeColors},
};

/// Visual variant of a [`Button`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ButtonVariant {
    /// Solid, high emphasis.
    #[default]
    Primary,
    /// Solid, low emphasis.
    Secondary,
    /// Bordered.
    Outline,
    /// No chrome until hovered.
    Ghost,
    /// Destructive action.
    Destructive,
    /// Looks like a hyperlink.
    Link,
}

impl ButtonVariant {
    /// All variants, in display order.
    pub const ALL: [Self; 6] = [
        Self::Primary,
        Self::Secondary,
        Self::Outline,
        Self::Ghost,
        Self::Destructive,
        Self::Link,
    ];
}

struct VariantStyle {
    bg: Hsla,
    fg: Hsla,
    border: Hsla,
    hover_bg: Hsla,
}

impl ButtonVariant {
    fn style(self, c: &ThemeColors) -> VariantStyle {
        let clear = gpui::transparent_black();
        match self {
            Self::Primary => VariantStyle {
                bg: c.primary,
                fg: c.primary_foreground,
                border: clear,
                hover_bg: c.primary.opacity(0.8),
            },
            Self::Secondary => VariantStyle {
                bg: c.secondary,
                fg: c.secondary_foreground,
                border: clear,
                hover_bg: c.secondary.opacity(0.8),
            },
            Self::Outline => VariantStyle {
                bg: c.background,
                fg: c.foreground,
                border: c.input,
                hover_bg: c.element_hover,
            },
            Self::Ghost => VariantStyle {
                bg: clear,
                fg: c.foreground,
                border: clear,
                hover_bg: c.ghost_hover,
            },
            Self::Destructive => VariantStyle {
                bg: c.destructive.opacity(0.1),
                fg: c.destructive,
                border: clear,
                hover_bg: c.destructive.opacity(0.2),
            },
            Self::Link => VariantStyle {
                bg: clear,
                fg: c.primary,
                border: clear,
                hover_bg: clear,
            },
        }
    }
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type TooltipBuilder = Box<dyn Fn(&mut Window, &mut App) -> AnyView>;

/**
 * A clickable button with an optional leading icon.
 *
 * ```ignore
 * Button::new("save").label("Save").icon(IconName::Check).on_click(|_, _, _| save())
 * ```
 */
#[derive(IntoElement)]
#[allow(clippy::struct_excessive_bools)] // Independent UI flags, not a state machine.
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<IconName>,
    variant: ButtonVariant,
    size: Size,
    disabled: bool,
    loading: bool,
    full_width: bool,
    icon_end: bool,
    min_square: bool,
    on_click: Option<ClickHandler>,
    tooltip: Option<TooltipBuilder>,
    keys: Option<SharedString>,
    joined: bool,
    square_left: bool,
    square_right: bool,
}

impl Button {
    /// Creates a button. `id` must be unique among siblings.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            icon: None,
            variant: ButtonVariant::default(),
            size: Size::default(),
            disabled: false,
            loading: false,
            full_width: false,
            icon_end: false,
            min_square: false,
            on_click: None,
            tooltip: None,
            keys: None,
            joined: false,
            square_left: false,
            square_right: false,
        }
    }

    /// Sets the text label.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets a leading icon. Without a label the button becomes square.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Sets the visual variant.
    #[must_use]
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Shorthand for [`ButtonVariant::Secondary`].
    #[must_use]
    pub fn secondary(self) -> Self {
        self.variant(ButtonVariant::Secondary)
    }

    /// Shorthand for [`ButtonVariant::Outline`].
    #[must_use]
    pub fn outline(self) -> Self {
        self.variant(ButtonVariant::Outline)
    }

    /// Shorthand for [`ButtonVariant::Ghost`].
    #[must_use]
    pub fn ghost(self) -> Self {
        self.variant(ButtonVariant::Ghost)
    }

    /// Shorthand for [`ButtonVariant::Destructive`].
    #[must_use]
    pub fn destructive(self) -> Self {
        self.variant(ButtonVariant::Destructive)
    }

    /// Shorthand for [`ButtonVariant::Link`].
    #[must_use]
    pub fn link(self) -> Self {
        self.variant(ButtonVariant::Link)
    }

    /// Shows a spinner instead of the icon and blocks clicks.
    #[must_use]
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// Shows a shortcut (`"⌘B"`) after the label in the Console style; for a bar's few main actions.
    #[must_use]
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    /// Puts the icon after the label, like the arrow of a "Next" button.
    #[must_use]
    pub fn icon_end(mut self) -> Self {
        self.icon_end = true;
        self
    }

    /// Stretches to the parent's width.
    #[must_use]
    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    /// Called on mouse click and on Enter/Space while focused.
    #[must_use]
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Shows a tooltip on hover.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        self.tooltip = Some(Box::new(Tooltip::text(text)));
        self
    }

    /// Shows a tooltip with a keyboard shortcut (`"⌘↵"`) beside the text.
    #[must_use]
    pub fn tooltip_keys(
        mut self,
        text: impl Into<SharedString>,
        keys: impl Into<SharedString>,
    ) -> Self {
        let (text, keys): (SharedString, SharedString) = (text.into(), keys.into());
        self.tooltip = Some(Box::new(Tooltip::with_keys(text, keys)));
        self
    }
}

impl Button {
    /// Keeps the button at least as wide as it is tall.
    pub(crate) fn min_square(mut self) -> Self {
        self.min_square = true;
        self
    }

    /// Joins a neighbor: squares the corners that touch it and keeps the size asked for, the neighbor's.
    pub(crate) fn attached(mut self, square_left: bool, square_right: bool) -> Self {
        self.square_left = square_left;
        self.square_right = square_right;
        self.joined = true;
        self
    }
}

impl PopupTrigger for Button {
    fn on_trigger(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let previous = self.on_click.take();
        self.on_click = Some(Rc::new(move |event, window, cx| {
            if let Some(previous) = &previous {
                previous(event, window, cx);
            }
            handler(event, window, cx);
        }));
        self
    }
}

impl Sizable for Button {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Button {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus_handle = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let style = self.variant.style(&cx.theme().colors);
        let interactive = !self.disabled && !self.loading;
        let icon_only = self.label.is_none();
        let size = cx
            .theme()
            .metrics
            .button_size
            .filter(|_| !self.joined)
            .unwrap_or(self.size);
        let radius = cx.theme().radius(Radius::Md);

        let mut leading = if self.loading {
            Some(spinner(size).into_any_element())
        } else {
            self.icon
                .map(|icon| Icon::new(icon).with_size(size).into_any_element())
        };

        div()
            .id(self.id)
            .track_focus(&focus_handle.tab_stop(interactive))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(size.gap())
            .control_size(size)
            .when(icon_only, |this| this.w(size.control_height()).px_0())
            // A link sits in text, its label where the text runs.
            .when(self.variant == ButtonVariant::Link, gpui::Styled::px_0)
            .when(self.min_square, |this| this.min_w(size.control_height()))
            .when(self.full_width, gpui::Styled::w_full)
            .border_1()
            .rounded_l(if self.square_left {
                Pixels::ZERO
            } else {
                radius
            })
            .rounded_r(if self.square_right {
                Pixels::ZERO
            } else {
                radius
            })
            .border_color(style.border)
            .bg(style.bg)
            .text_color(style.fg)
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .focus_ring(cx)
            .when(self.disabled, |this| this.opacity(DISABLED_OPACITY))
            .when(interactive, |this| {
                let is_link = self.variant == ButtonVariant::Link;
                this.cursor_pointer()
                    .hover(move |s| {
                        if is_link {
                            s.underline()
                        } else {
                            s.bg(style.hover_bg)
                        }
                    })
                    .when_some(self.on_click, |this, handler| {
                        this.on_click(move |event, window, cx| {
                            cx.stop_propagation();
                            handler(event, window, cx);
                        })
                    })
            })
            .when_some(self.tooltip, |this, tooltip| this.tooltip(tooltip))
            .when(!self.icon_end, |this| this.children(leading.take()))
            .children(self.label)
            .children(leading)
            .children(button_keys(self.keys.filter(|_| !icon_only), cx))
    }
}

/// A rotating loader icon in the surrounding text color.
pub(crate) fn spinner(size: Size) -> impl IntoElement {
    super::Spinner::new().with_size(size)
}
