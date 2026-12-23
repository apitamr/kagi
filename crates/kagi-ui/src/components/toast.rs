/*!
 * Toast: a brief, non-modal notification in the window's corner, hosted by
 * [`crate::Root`]; show one with [`crate::WindowExt::push_toast`].
 */

use std::{rc::Rc, time::Duration};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, FontWeight, IntoElement, SharedString, Window,
    div, ease_out_quint, prelude::*, px,
};

use super::{Button, Progress, button::spinner};
use crate::{
    icon::{Icon, IconName},
    root::WindowExt as _,
    styled::{Sizable, StyledExt},
    theme::{ActiveTheme, Radius, Size},
};

/// How long a toast stays up unless told otherwise.
pub const DEFAULT_TOAST_DURATION: Duration = Duration::from_secs(4);

const ENTER: Duration = Duration::from_millis(200);

/**
 * Identifies a shown toast, for [`crate::WindowExt::update_toast`] and
 * [`crate::WindowExt::dismiss_toast`].
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ToastId(pub(crate) usize);

/**
 * Visual variant of a [`Toast`]. Only the icon changes, except for
 * [`ToastVariant::Destructive`], which also tints the text.
 */
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ToastVariant {
    /// Plain message, no icon.
    #[default]
    Default,
    /// Something finished well.
    Success,
    /// Neutral information.
    Info,
    /// Something needs attention but nothing failed.
    Warning,
    /// Something failed.
    Destructive,
    /// Work in progress: a spinner, and no auto-dismiss by default.
    Loading,
}

impl ToastVariant {
    /// Every variant, for galleries.
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Success,
        Self::Info,
        Self::Warning,
        Self::Destructive,
        Self::Loading,
    ];

    fn icon(self) -> Option<IconName> {
        match self {
            Self::Default | Self::Loading => None,
            Self::Success => Some(IconName::CircleCheck),
            Self::Info => Some(IconName::Info),
            Self::Warning => Some(IconName::TriangleAlert),
            Self::Destructive => Some(IconName::CircleX),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lifetime {
    /// Picked by the variant.
    Default,
    For(Duration),
    Persistent,
}

type ActionHandler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
struct ToastAction {
    label: SharedString,
    handler: ActionHandler,
}

/// A notification shown in the bottom-right corner above everything else,
/// dialogs included. It dismisses itself after [`Toast::duration`] unless
/// made persistent.
///
/// ```ignore
/// window.push_toast(
///     cx,
///     Toast::new("Event created")
///         .description("Sunday, December 03 at 9:00")
///         .success()
///         .action("Undo", |window, cx| { /* ... */ }),
/// );
/// ```
#[derive(Clone)]
pub struct Toast {
    title: SharedString,
    description: Option<SharedString>,
    variant: ToastVariant,
    lifetime: Lifetime,
    action: Option<ToastAction>,
    closable: bool,
}

impl Toast {
    /// Creates a toast with a title line.
    #[must_use]
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            description: None,
            variant: ToastVariant::Default,
            lifetime: Lifetime::Default,
            action: None,
            closable: true,
        }
    }

    /// Sets the text under the title.
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets the variant.
    #[must_use]
    pub fn variant(mut self, variant: ToastVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Shorthand for [`ToastVariant::Success`].
    #[must_use]
    pub fn success(self) -> Self {
        self.variant(ToastVariant::Success)
    }

    /// Shorthand for [`ToastVariant::Info`].
    #[must_use]
    pub fn info(self) -> Self {
        self.variant(ToastVariant::Info)
    }

    /// Shorthand for [`ToastVariant::Warning`].
    #[must_use]
    pub fn warning(self) -> Self {
        self.variant(ToastVariant::Warning)
    }

    /// Shorthand for [`ToastVariant::Destructive`].
    #[must_use]
    pub fn destructive(self) -> Self {
        self.variant(ToastVariant::Destructive)
    }

    /// Shorthand for [`ToastVariant::Loading`].
    #[must_use]
    pub fn loading(self) -> Self {
        self.variant(ToastVariant::Loading)
    }

    /**
     * Dismisses the toast after `duration` (default
     * [`DEFAULT_TOAST_DURATION`]; loading toasts default to persistent).
     */
    #[must_use]
    pub fn duration(mut self, duration: Duration) -> Self {
        self.lifetime = Lifetime::For(duration);
        self
    }

    /// Keeps the toast up until it is closed or dismissed in code.
    #[must_use]
    pub fn persistent(mut self) -> Self {
        self.lifetime = Lifetime::Persistent;
        self
    }

    /// Adds an action button: a click runs `handler`, then dismisses the toast.
    #[must_use]
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(ToastAction {
            label: label.into(),
            handler: Rc::new(handler),
        });
        self
    }

    /// Whether the toast has a close button (default true).
    #[must_use]
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    /// The title line.
    #[must_use]
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// The variant.
    #[must_use]
    pub fn variant_value(&self) -> ToastVariant {
        self.variant
    }

    /// How long the toast stays up; `None` means until dismissed.
    #[must_use]
    pub fn auto_dismiss(&self) -> Option<Duration> {
        match self.lifetime {
            Lifetime::For(duration) => Some(duration),
            Lifetime::Persistent => None,
            Lifetime::Default if self.variant == ToastVariant::Loading => None,
            Lifetime::Default => Some(DEFAULT_TOAST_DURATION),
        }
    }
}

impl Toast {
    fn render_action(&self, id: ToastId) -> Option<Button> {
        self.action.clone().map(|action| {
            Button::new("toast-action")
                .label(action.label)
                .xsmall()
                .on_click(move |_, window, cx| {
                    (action.handler)(window, cx);
                    window.dismiss_toast(cx, id);
                })
        })
    }

    fn render_countdown(&self, generation: usize, cx: &App) -> Option<impl IntoElement + use<>> {
        /*
         * With reduced motion a one-shot animation renders its last frame,
         * an empty bar.
         */
        let duration = self.auto_dismiss().filter(|_| !cx.reduce_motion())?;
        Some(
            Progress::new(("toast-countdown", generation))
                .xsmall()
                .value(1.0)
                .with_animation(
                    ("toast-countdown", generation),
                    Animation::new(duration),
                    |bar, delta| bar.value(1.0 - delta),
                ),
        )
    }

    /**
     * One toast card. `generation` changes whenever the toast is shown or
     * updated, so the entry and countdown animations restart.
     */
    pub(crate) fn render_card(&self, id: ToastId, generation: usize, cx: &App) -> AnyElement {
        let c = cx.theme().colors;
        let (fg, description_fg) = match self.variant {
            ToastVariant::Destructive => (c.destructive, c.destructive.opacity(0.9)),
            _ => (c.popover_foreground, c.muted_foreground),
        };
        let leading = match self.variant {
            ToastVariant::Loading => Some(spinner(Size::Medium).into_any_element()),
            variant => variant
                .icon()
                .map(|icon| Icon::new(icon).color(fg).into_any_element()),
        };
        let action = self.render_action(id);
        let countdown = self.render_countdown(generation, cx);

        div()
            .id(("toast", id.0))
            .debug_selector(move || format!("toast-{}", id.0))
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(c.popover)
            .text_color(fg)
            .border_1()
            .border_color(c.border)
            .radius(Radius::Lg, cx)
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2p5()
                    .px_3()
                    .py_2p5()
                    .children(leading.map(|icon| div().flex_none().pt_0p5().child(icon)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(self.title.clone()),
                            )
                            .children(self.description.clone().map(|description| {
                                div().text_color(description_fg).child(description)
                            }))
                            .children(action.map(|button| {
                                // A flex row, so the button hugs its label.
                                div()
                                    .flex()
                                    .pt_1()
                                    .debug_selector(move || format!("toast-{}-action", id.0))
                                    .child(button)
                            })),
                    )
                    .when(self.closable, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .debug_selector(move || format!("toast-{}-close", id.0))
                                .child(
                                    Button::new("toast-close")
                                        .icon(IconName::X)
                                        .ghost()
                                        .xsmall()
                                        .on_click(move |_, window, cx| {
                                            window.dismiss_toast(cx, id);
                                        }),
                                ),
                        )
                    }),
            )
            .children(countdown)
            .with_animation(
                ("toast-enter", generation),
                Animation::new(ENTER).with_easing(ease_out_quint()),
                |card, delta| card.top(px(16.) * (1.0 - delta)).opacity(delta),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_toasts_default_to_persistent() {
        assert_eq!(Toast::new("t").auto_dismiss(), Some(DEFAULT_TOAST_DURATION));
        assert_eq!(Toast::new("t").loading().auto_dismiss(), None);
        let explicit = Toast::new("t").loading().duration(Duration::from_secs(1));
        assert_eq!(explicit.auto_dismiss(), Some(Duration::from_secs(1)));
        assert_eq!(Toast::new("t").success().persistent().auto_dismiss(), None);
    }
}
