//! Checkbox.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, SharedString, Window, div, prelude::*, px};

use crate::{
    icon::{Icon, IconName},
    styled::{DISABLED_OPACITY, Disableable, FocusRingExt, StyledExt},
    theme::{ActiveTheme, Radius},
};

pub(crate) type ChangeHandler<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;

/**
 * A controlled checkbox: the caller owns `checked` and updates it in
 * [`Checkbox::on_change`].
 *
 * ```ignore
 * Checkbox::new("terms")
 *     .label("Accept terms")
 *     .checked(self.accepted)
 *     .on_change(cx.listener(|this, checked, _, cx| { this.accepted = *checked; cx.notify(); }))
 * ```
 */
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    label: Option<SharedString>,
    checked: bool,
    indeterminate: bool,
    disabled: bool,
    on_change: Option<ChangeHandler<bool>>,
}

impl Checkbox {
    /// Creates an unchecked checkbox.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            checked: false,
            indeterminate: false,
            disabled: false,
            on_change: None,
        }
    }

    /// Sets the label shown to the right. Clicking it toggles the box.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets the checked state.
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /**
     * Shows the mixed state (a dash), e.g. for a "select all" box when only
     * some rows are selected. It overrides `checked` for display; clicking
     * reports `true`.
     */
    #[must_use]
    pub fn indeterminate(mut self, indeterminate: bool) -> Self {
        self.indeterminate = indeterminate;
        self
    }

    /// Called with the *new* checked state when toggled.
    #[must_use]
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl Disableable for Checkbox {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus_handle = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let c = cx.theme().colors;
        let checked = self.checked;
        let indeterminate = self.indeterminate;
        let filled = checked || indeterminate;

        let indicator = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(16.))
            .border_1()
            .radius(Radius::Sm, cx)
            .map(|this| {
                if filled {
                    this.bg(c.primary).border_color(c.primary)
                } else {
                    this.border_color(c.input)
                }
            })
            .when(filled, |this| {
                this.child(
                    Icon::new(if indeterminate {
                        IconName::Minus
                    } else {
                        IconName::Check
                    })
                    .size_px(px(12.))
                    .color(c.primary_foreground),
                )
            });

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
            .child(indicator)
            .children(self.label)
            .when(self.disabled, |this| this.opacity(DISABLED_OPACITY))
            .when(!self.disabled, |this| {
                this.cursor_pointer()
                    .when_some(self.on_change, |this, on_change| {
                        this.on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            on_change(&(indeterminate || !checked), window, cx);
                        })
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Context, Modifiers, Render, TestAppContext, Window, div};

    use super::*;

    struct Mixed {
        changes: Rc<RefCell<Vec<bool>>>,
    }

    impl Render for Mixed {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let changes = self.changes.clone();
            div().debug_selector(|| "box".into()).child(
                Checkbox::new("all")
                    .checked(false)
                    .indeterminate(true)
                    .on_change(move |checked, _, _| changes.borrow_mut().push(*checked)),
            )
        }
    }

    #[gpui::test]
    fn indeterminate_click_checks(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let changes = Rc::new(RefCell::new(Vec::new()));
        let view_changes = changes.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Mixed {
            changes: view_changes,
        });
        cx.run_until_parked();

        let bounds = cx.debug_bounds("box").expect("checkbox rendered");
        cx.simulate_click(
            gpui::point(bounds.left() + px(8.), bounds.top() + px(8.)),
            Modifiers::default(),
        );
        assert_eq!(*changes.borrow(), vec![true]);
    }
}
