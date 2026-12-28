//! Segmented control: a row of options where exactly one is selected.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, SharedString, Window, prelude::*};

use super::{ToggleGroup, ToggleItem};
use crate::{
    styled::{Disableable, Sizable},
    theme::Size,
};

type ChangeHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/**
 * A row of mutually exclusive options, always with one selected. Like a
 * single-mode [`ToggleGroup`], but the selected option can't be released by
 * clicking it again, and the handler only runs on a real change. Controlled:
 * pass the selected value and take the new one from `on_change`.
 *
 * The control is one tab stop: arrows move focus, Enter or Space selects.
 *
 * ```ignore
 * SegmentedControl::new("view")
 *     .items([ToggleItem::new("day"), ToggleItem::new("week"), ToggleItem::new("month")])
 *     .value("week")
 *     .on_change(cx.listener(|this, value, _, cx| { this.view = value.clone(); cx.notify(); }))
 * ```
 */
#[derive(IntoElement)]
pub struct SegmentedControl {
    id: ElementId,
    items: Vec<ToggleItem>,
    value: SharedString,
    size: Size,
    disabled: bool,
    on_change: Option<ChangeHandler>,
}

impl SegmentedControl {
    /// An empty control. `id` must be unique among siblings.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            value: SharedString::default(),
            size: Size::default(),
            disabled: false,
            on_change: None,
        }
    }

    /// Adds an option.
    #[must_use]
    pub fn item(mut self, item: ToggleItem) -> Self {
        self.items.push(item);
        self
    }

    /// Adds options.
    #[must_use]
    pub fn items(mut self, items: impl IntoIterator<Item = ToggleItem>) -> Self {
        self.items.extend(items);
        self
    }

    /// The selected option's value.
    #[must_use]
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = value.into();
        self
    }

    /// Called with the newly selected value; not for the selected one.
    #[must_use]
    pub fn on_change(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl Sizable for SegmentedControl {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for SegmentedControl {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_change;
        ToggleGroup::new(self.id)
            .outline()
            .with_size(self.size)
            .disabled(self.disabled)
            .items(self.items)
            .value(Some(self.value))
            .on_change(move |value, window, cx| {
                // Releasing the selected option is not a choice.
                if let (Some(value), Some(handler)) = (value, &on_change) {
                    handler(value, window, cx);
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Context, KeyUpEvent, Keystroke, Render, TestAppContext, VisualTestContext};

    use super::*;

    /// Presses and releases `key`: GPUI turns Enter into a click on key up.
    fn tap(cx: &mut VisualTestContext, key: &'static str) {
        cx.simulate_keystrokes(key);
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).expect("valid keystroke"),
        });
    }

    struct Host {
        picks: Rc<RefCell<Vec<SharedString>>>,
        value: SharedString,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let picks = self.picks.clone();
            let this = cx.entity();
            SegmentedControl::new("seg")
                .items(["day", "week", "month"].map(ToggleItem::new))
                .value(self.value.clone())
                .on_change(move |value, _, cx| {
                    picks.borrow_mut().push(value.clone());
                    this.update(cx, |this, cx| {
                        this.value = value.clone();
                        cx.notify();
                    });
                })
        }
    }

    #[gpui::test]
    fn picking_another_segment_changes_the_value_and_the_selected_one_stays(
        cx: &mut TestAppContext,
    ) {
        cx.update(crate::init);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let shared = picks.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Host {
            picks: shared,
            value: "week".into(),
        });
        cx.run_until_parked();
        cx.update(Window::focus_next);
        cx.run_until_parked();
        tap(cx, "enter");
        assert!(
            picks.borrow().is_empty(),
            "the selected one is not a change"
        );
        cx.simulate_keystrokes("left");
        tap(cx, "enter");
        assert_eq!(*picks.borrow(), ["day"]);
        tap(cx, "enter");
        assert_eq!(
            picks.borrow().len(),
            1,
            "the new selection again does nothing"
        );
    }
}
