/*!
 * Sheet (drawer) content: a panel that slides out from a window edge.
 * Sheets are hosted by [`crate::Root`], on the same stack as dialogs;
 * open them with [`crate::WindowExt::open_sheet`].
 */

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement, Pixels, SharedString, div, prelude::*,
    px,
};
use smallvec::SmallVec;

use crate::{
    components::Button,
    icon::IconName,
    root::WindowExt as _,
    styled::Sizable,
    theme::{ActiveTheme, Radius},
};

const DEFAULT_WIDTH: Pixels = px(360.);

/// The window edge a [`Sheet`] is attached to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SheetSide {
    /// Full height, on the left.
    Left,
    /// Full height, on the right.
    #[default]
    Right,
    /// Full width, along the top.
    Top,
    /// Full width, along the bottom (the classic "drawer").
    Bottom,
}

impl SheetSide {
    pub(crate) fn is_horizontal(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

/**
 * A modal side panel, configured in the `open_sheet` builder.
 *
 * ```ignore
 * window.open_sheet(cx, |sheet, _, _| {
 *     sheet
 *         .side(SheetSide::Right)
 *         .title("Edit profile")
 *         .description("Changes are saved when you click Save.")
 *         .child(form)
 *         .footer(Button::new("save").label("Save"))
 * });
 * ```
 */
pub struct Sheet {
    side: SheetSide,
    size: Option<Pixels>,
    title: Option<SharedString>,
    description: Option<SharedString>,
    children: SmallVec<[AnyElement; 2]>,
    footer: SmallVec<[AnyElement; 2]>,
    pub(crate) closable: bool,
    pub(crate) overlay_closable: bool,
}

impl Sheet {
    pub(crate) fn new() -> Self {
        Self {
            side: SheetSide::default(),
            size: None,
            title: None,
            description: None,
            children: SmallVec::new(),
            footer: SmallVec::new(),
            closable: true,
            overlay_closable: true,
        }
    }

    /// Sets the edge the sheet is attached to (default right).
    #[must_use]
    pub fn side(mut self, side: SheetSide) -> Self {
        self.side = side;
        self
    }

    /**
     * Sets the width of a left/right sheet or the height of a top/bottom
     * one. By default left/right sheets are 360px wide and top/bottom
     * sheets fit their content.
     */
    #[must_use]
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = Some(size);
        self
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

    /// Adds an element to the footer row, pinned to the end of the sheet.
    #[must_use]
    pub fn footer(mut self, element: impl IntoElement) -> Self {
        self.footer.push(element.into_any_element());
        self
    }

    /// Whether Escape and the close button dismiss the sheet (default true).
    #[must_use]
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    /// Whether clicking the backdrop dismisses the sheet (default true).
    #[must_use]
    pub fn overlay_closable(mut self, overlay_closable: bool) -> Self {
        self.overlay_closable = overlay_closable;
        self
    }

    pub(crate) fn side_value(&self) -> SheetSide {
        self.side
    }

    /**
     * The sheet's extent away from its edge, when known before layout
     * (content-sized top/bottom sheets return `None`).
     */
    pub(crate) fn extent(&self) -> Option<Pixels> {
        if self.side.is_horizontal() {
            Some(self.size.unwrap_or(DEFAULT_WIDTH))
        } else {
            self.size
        }
    }
}

impl ParentElement for Sheet {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Sheet {
    /// Renders the panel (without backdrop); the caller places it against its edge.
    pub(crate) fn render_panel(self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let c = theme.colors;
        // Only the corners facing into the window are rounded.
        let r = theme.radius(Radius::Xl);
        let side = self.side;

        let panel = div()
            .relative()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .bg(c.background)
            .text_color(c.foreground)
            .border_color(c.border)
            .shadow_lg()
            .overflow_hidden()
            .debug_selector(|| "sheet".into());
        let panel = match side {
            SheetSide::Left => panel
                .h_full()
                .w(self.size.unwrap_or(DEFAULT_WIDTH))
                .border_r_1()
                .rounded_tr(r)
                .rounded_br(r),
            SheetSide::Right => panel
                .h_full()
                .w(self.size.unwrap_or(DEFAULT_WIDTH))
                .border_l_1()
                .rounded_tl(r)
                .rounded_bl(r),
            SheetSide::Top => panel
                .w_full()
                .when_some(self.size, Styled::h)
                .border_b_1()
                .rounded_bl(r)
                .rounded_br(r),
            SheetSide::Bottom => panel
                .w_full()
                .when_some(self.size, Styled::h)
                .border_t_1()
                .rounded_tl(r)
                .rounded_tr(r),
        };

        panel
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
            /*
             * The body takes the remaining space, so the footer sits at the
             * far end of a full-height sheet.
             */
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .when(side.is_horizontal() || self.size.is_some(), |this| {
                        this.flex_1().min_h_0()
                    })
                    .children(self.children),
            )
            .when(!self.footer.is_empty(), |this| {
                this.child(div().flex().justify_end().gap_2().children(self.footer))
            })
            .when(self.closable, |this| {
                this.child(
                    div().absolute().top_2().right_2().child(
                        Button::new("sheet-close")
                            .icon(IconName::X)
                            .ghost()
                            .xsmall()
                            .on_click(|_, window, cx| window.close_sheet(cx)),
                    ),
                )
            })
    }
}
