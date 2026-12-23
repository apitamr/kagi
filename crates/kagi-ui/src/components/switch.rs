//! Switch.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, SharedString, Window, div, prelude::*, px};

use super::checkbox::ChangeHandler;
use crate::{
    styled::{DISABLED_OPACITY, Disableable, FocusRingExt, StyledExt},
    theme::{ActiveTheme, Radius},
};

/// A controlled on/off toggle. Same contract as [`super::Checkbox`].
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    label: Option<SharedString>,
    checked: bool,
    disabled: bool,
    on_change: Option<ChangeHandler<bool>>,
}

impl Switch {
    /// Creates a switch in the off position.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            checked: false,
            disabled: false,
            on_change: None,
        }
    }

    /// Sets the label shown to the right.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets the on state.
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Called with the *new* state when toggled.
    #[must_use]
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl Disableable for Switch {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

const TRACK_W: f32 = 32.;
const TRACK_H: f32 = 18.;
const THUMB: f32 = 14.;
const INSET: f32 = (TRACK_H - THUMB) / 2. - 1.; // minus the 1px border

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus_handle = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let c = cx.theme().colors;
        let checked = self.checked;

        let pill = cx.theme().radius(Radius::Full);
        let track = div()
            .relative()
            .flex_none()
            .w(px(TRACK_W))
            .h(px(TRACK_H))
            .border_1()
            .radius(Radius::Full, cx)
            .map(|this| {
                if checked {
                    this.bg(c.primary).border_color(c.primary)
                } else {
                    this.bg(c.input).border_color(c.input)
                }
            })
            .child(
                div()
                    .absolute()
                    .top(px(INSET))
                    .size(px(THUMB))
                    .rounded(pill)
                    .map(|this| {
                        if checked {
                            this.right(px(INSET)).bg(c.primary_foreground)
                        } else {
                            this.left(px(INSET)).bg(c.background)
                        }
                    }),
            );

        div()
            .id(self.id)
            .track_focus(&focus_handle.tab_stop(!self.disabled))
            .flex()
            .items_center()
            .gap_2()
            .border_1()
            .radius(Radius::Sm, cx)
            .border_color(gpui::transparent_black())
            .focus_ring(cx)
            .text_color(c.foreground)
            .child(track)
            .children(self.label)
            .when(self.disabled, |this| this.opacity(DISABLED_OPACITY))
            .when(!self.disabled, |this| {
                this.cursor_pointer()
                    .when_some(self.on_change, |this, on_change| {
                        this.on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            on_change(&!checked, window, cx);
                        })
                    })
            })
    }
}
