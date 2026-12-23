/*!
 * Dialog content. Dialogs are hosted by [`crate::Root`]; open them with
 * [`crate::WindowExt::open_dialog`].
 */

use std::rc::Rc;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement, Pixels, SharedString, Window, div,
    prelude::*, px,
};
use smallvec::SmallVec;

use crate::{
    components::Button,
    icon::IconName,
    root::WindowExt as _,
    styled::{Sizable, StyledExt},
    theme::{ActiveTheme, Radius},
};

const MARGIN: Pixels = px(16.);

/**
 * A modal dialog, configured in the `open_dialog` builder.
 *
 * ```ignore
 * window.open_dialog(cx, |dialog, _, _| {
 *     dialog
 *         .title("Delete project?")
 *         .description("This cannot be undone.")
 *         .footer(Button::new("confirm").label("Delete").destructive())
 * });
 * ```
 */
pub struct Dialog {
    title: Option<SharedString>,
    description: Option<SharedString>,
    children: SmallVec<[AnyElement; 2]>,
    footer: SmallVec<[AnyElement; 2]>,
    width: Pixels,
    flush: bool,
    pub(crate) closable: bool,
    pub(crate) overlay_closable: bool,
    pub(crate) on_close: Option<OnClose>,
}

/// What runs when a dialog closes; see [`Dialog::on_close`].
pub(crate) type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

impl Dialog {
    pub(crate) fn new() -> Self {
        Self {
            title: None,
            description: None,
            children: SmallVec::new(),
            footer: SmallVec::new(),
            width: px(420.),
            flush: false,
            closable: true,
            overlay_closable: true,
            on_close: None,
        }
    }

    /// Sets the title.
    #[must_use]
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the description under the title.
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Adds an element to the right-aligned footer row.
    #[must_use]
    pub fn footer(mut self, element: impl IntoElement) -> Self {
        self.footer.push(element.into_any_element());
        self
    }

    /**
     * Sets the width (default 420px). A window narrower than that plus
     * its margins gets a narrower dialog (see `fit_within`).
     */
    #[must_use]
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// No wider than `room` (the window's width) less a margin each side, so a narrow window never cuts it off.
    pub(crate) fn fit_within(mut self, room: Pixels) -> Self {
        self.width = self.width.min((room - MARGIN * 2.).max(px(0.)));
        self
    }

    /**
     * Drops the panel's padding and corner close button, for content that
     * lays itself out edge to edge (e.g. a command palette). Escape and
     * the backdrop still close it.
     */
    #[must_use]
    pub fn flush(mut self, flush: bool) -> Self {
        self.flush = flush;
        self
    }

    /// Whether Escape and the close button dismiss the dialog (default true).
    #[must_use]
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    /**
     * Runs `on_close` once the dialog closes, however it does: its own
     * buttons, Escape, the backdrop or the close button. A caller that must
     * know a question went unanswered (a prompt dismissed) hears it here.
     */
    #[must_use]
    pub fn on_close(mut self, on_close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(on_close));
        self
    }

    /// Whether clicking the backdrop dismisses the dialog (default true).
    #[must_use]
    pub fn overlay_closable(mut self, overlay_closable: bool) -> Self {
        self.overlay_closable = overlay_closable;
        self
    }
}

impl ParentElement for Dialog {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Dialog {
    /// Renders the panel (without backdrop).
    pub(crate) fn render_panel(self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let c = theme.colors;

        div()
            .debug_selector(|| "dialog-panel".into())
            .relative()
            .w(self.width)
            .flex()
            .flex_col()
            // Flush content reaches the rounded corners, so clip it there.
            .map(|this| {
                if self.flush {
                    this.overflow_hidden()
                } else {
                    this.gap_4().p_4()
                }
            })
            .bg(c.background)
            .text_color(c.foreground)
            .border_1()
            .radius(Radius::Lg, cx)
            .border_color(c.border)
            .shadow_lg()
            .when(self.title.is_some() || self.description.is_some(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pr_6()
                        .children(self.title.map(|title| {
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title)
                        }))
                        .children(self.description.map(|description| {
                            div().text_color(c.muted_foreground).child(description)
                        })),
                )
            })
            .children(self.children)
            .when(!self.footer.is_empty(), |this| {
                this.child(div().flex().justify_end().gap_2().children(self.footer))
            })
            .when(self.closable && !self.flush, |this| {
                this.child(
                    div().absolute().top_2().right_2().child(
                        Button::new("dialog-close")
                            .icon(IconName::X)
                            .ghost()
                            .xsmall()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
            })
    }
}
