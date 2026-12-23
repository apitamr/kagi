/*!
 * Input group: a [`TextInput`] with addons inside its border and buttons
 * attached to its sides.
 */

use gpui::{
    AnyElement, App, Div, Entity, Focusable, IntoElement, MouseButton, Window, div, prelude::*, px,
};

use crate::{
    components::{Button, TextInput},
    styled::{DISABLED_OPACITY, Sizable, StyledExt},
    theme::{ActiveTheme, Radius, Size, ThemeColors},
};

struct Segment {
    element: AnyElement,
    /**
     * No padding or muted background: the element fills the segment
     * (e.g. a number input's step buttons).
     */
    flush: bool,
}

/**
 * A [`TextInput`] with extra content around the text. Stateless: the
 * input stays a separate entity that the caller creates and subscribes to.
 *
 * - [`Self::prefix`] / [`Self::suffix`]: inline addons inside the field
 *   (icons, units, a spinner, a small ghost button).
 * - [`Self::leading`] / [`Self::trailing`]: attached segments on a muted
 *   background behind a divider (`https://`, `.com`).
 * - [`Self::leading_button`] / [`Self::trailing_button`]: buttons joined
 *   to the field's edge.
 *
 * The group takes the input's size and disabled state, draws the border
 * (in the ring color while the input is focused) and makes the input
 * borderless. Clicking anywhere inside the border (addons and segments
 * too) focuses the input.
 *
 * ```ignore
 * let url = cx.new(|cx| TextInput::new(window, cx).placeholder("example"));
 * InputGroup::new(&url)
 *     .leading("https://")
 *     .trailing(".com")
 *     .trailing_button(Button::new("go").label("Go"))
 * ```
 */
#[derive(IntoElement)]
pub struct InputGroup {
    input: Entity<TextInput>,
    prefix: Vec<AnyElement>,
    suffix: Vec<AnyElement>,
    leading: Vec<Segment>,
    trailing: Vec<Segment>,
    leading_buttons: Vec<Button>,
    trailing_buttons: Vec<Button>,
}

impl InputGroup {
    /// Wraps `input`.
    #[must_use]
    pub fn new(input: &Entity<TextInput>) -> Self {
        Self {
            input: input.clone(),
            prefix: Vec::new(),
            suffix: Vec::new(),
            leading: Vec::new(),
            trailing: Vec::new(),
            leading_buttons: Vec::new(),
            trailing_buttons: Vec::new(),
        }
    }

    /// Adds content inside the field, before the text.
    #[must_use]
    pub fn prefix(mut self, element: impl IntoElement) -> Self {
        self.prefix.push(element.into_any_element());
        self
    }

    /// Adds content inside the field, after the text.
    #[must_use]
    pub fn suffix(mut self, element: impl IntoElement) -> Self {
        self.suffix.push(element.into_any_element());
        self
    }

    /// Adds an attached segment before the field, on a muted background.
    #[must_use]
    pub fn leading(mut self, element: impl IntoElement) -> Self {
        self.leading.push(Segment {
            element: element.into_any_element(),
            flush: false,
        });
        self
    }

    /// Adds an attached segment after the field, on a muted background.
    #[must_use]
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(Segment {
            element: element.into_any_element(),
            flush: false,
        });
        self
    }

    /// A segment the element fills edge to edge, with no background.
    pub(crate) fn leading_flush(mut self, element: impl IntoElement) -> Self {
        self.leading.push(Segment {
            element: element.into_any_element(),
            flush: true,
        });
        self
    }

    /// A segment the element fills edge to edge, with no background.
    pub(crate) fn trailing_flush(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(Segment {
            element: element.into_any_element(),
            flush: true,
        });
        self
    }

    /// Joins a button to the group's start. It takes the input's size.
    #[must_use]
    pub fn leading_button(mut self, button: Button) -> Self {
        self.leading_buttons.push(button);
        self
    }

    /// Joins a button to the group's end. It takes the input's size.
    #[must_use]
    pub fn trailing_button(mut self, button: Button) -> Self {
        self.trailing_buttons.push(button);
        self
    }
}

fn segment(segment: Segment, size: Size, c: &ThemeColors, before_field: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .h_full()
        .items_center()
        .when(!segment.flush, |this| {
            this.gap(size.gap())
                .px(size.padding_x())
                .bg(c.muted)
                .text_color(c.muted_foreground)
        })
        .map(|this| {
            if before_field {
                this.border_r_1()
            } else {
                this.border_l_1()
            }
        })
        .border_color(c.input)
        .child(segment.element)
}

impl RenderOnce for InputGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (size, disabled, invalid, focus_handle) = {
            let input = self.input.read(cx);
            (
                input.size(),
                input.is_disabled(),
                input.is_invalid(),
                input.focus_handle(cx),
            )
        };
        self.input.update(cx, |input, _| input.set_embedded());
        let focused = focus_handle.is_focused(window);
        let c = cx.theme().colors;
        /*
         * Segment backgrounds are clipped to a rectangle, so the outermost
         * ones round their own corners to sit inside the border.
         */
        let inner_radius = (cx.theme().radius(Radius::Md) - px(1.)).max(px(0.));
        let square_left = !self.leading_buttons.is_empty();
        let square_right = !self.trailing_buttons.is_empty();

        let leading = self.leading.into_iter().enumerate().map(|(ix, s)| {
            segment(s, size, &c, true)
                .when(ix == 0 && !square_left, |this| this.rounded_l(inner_radius))
        });
        let trailing_count = self.trailing.len();
        let trailing = self.trailing.into_iter().enumerate().map(|(ix, s)| {
            segment(s, size, &c, false).when(ix + 1 == trailing_count && !square_right, |this| {
                this.rounded_r(inner_radius)
            })
        });

        let field = div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(size.gap())
            .px(size.padding_x())
            .children(self.prefix)
            .child(div().flex_1().min_w_0().child(self.input))
            .children(self.suffix);

        let group_box = div()
            .flex()
            .flex_1()
            .min_w_0()
            .h(size.control_height())
            .items_center()
            .border_1()
            .border_color(if invalid {
                c.destructive
            } else if focused {
                c.ring
            } else {
                c.input
            })
            .radius(Radius::Md, cx)
            .when(square_left, |this| this.rounded_l(px(0.)).ml(px(-1.)))
            .when(square_right, |this| this.rounded_r(px(0.)))
            .overflow_hidden()
            .text_size(size.text_size())
            .text_color(c.foreground)
            .when(disabled, |this| this.bg(c.muted))
            .when(!disabled, |this| {
                this.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.focus(&focus_handle, cx);
                    /*
                     * Otherwise a focusable ancestor takes focus back on
                     * this same mouse-down.
                     */
                    window.prevent_default();
                })
            })
            .children(leading)
            .child(field)
            .children(trailing);

        /*
         * Attached buttons overlap the box by 1px, so neighbors share one
         * border line.
         */
        let leading_buttons = self.leading_buttons.into_iter().enumerate().map(|(ix, b)| {
            div()
                .flex_none()
                .when(ix > 0, |this| this.ml(px(-1.)))
                .child(b.with_size(size).attached(ix > 0, true))
        });
        let trailing_button_count = self.trailing_buttons.len();
        let trailing_buttons = self
            .trailing_buttons
            .into_iter()
            .enumerate()
            .map(|(ix, b)| {
                div().flex_none().ml(px(-1.)).child(
                    b.with_size(size)
                        .attached(true, ix + 1 < trailing_button_count),
                )
            });

        div()
            .flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .when(disabled, |this| this.opacity(DISABLED_OPACITY))
            .children(leading_buttons)
            .child(group_box)
            .children(trailing_buttons)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Render, TestAppContext};

    use super::*;

    struct GroupView {
        input: Entity<TextInput>,
        /// A focusable ancestor, which would take focus on mouse-down.
        focus_handle: gpui::FocusHandle,
    }

    impl Render for GroupView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().track_focus(&self.focus_handle).w(px(400.)).child(
                InputGroup::new(&self.input)
                    .leading(
                        div()
                            .debug_selector(|| "group-leading".into())
                            .child("https://"),
                    )
                    .trailing_button(Button::new("go").label("Go")),
            )
        }
    }

    #[gpui::test]
    fn clicking_a_segment_focuses_the_input(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (view, cx) = cx.add_window_view(|window, cx| GroupView {
            input: cx.new(|cx| TextInput::new(window, cx)),
            focus_handle: cx.focus_handle(),
        });
        let input = view.read_with(cx, |v, _| v.input.clone());

        let leading = cx.debug_bounds("group-leading").expect("leading segment");
        cx.simulate_click(leading.center(), gpui::Modifiers::default());
        cx.update(|window, cx| assert!(input.focus_handle(cx).is_focused(window)));
        cx.simulate_input("example.com");
        input.read_with(cx, |i, _| assert_eq!(i.text(), "example.com"));
    }
}
