//! Label swatches: pick one of the theme's [`LabelColor`]s, or none.

use std::rc::Rc;

use gpui::{App, IntoElement, SharedString, Window, prelude::*};

use super::{ColorSwatches, Swatch};
use crate::{
    icon::IconName,
    theme::{ActiveTheme, LabelColor},
};

const NONE: &str = "none";

type ChangeHandler = Rc<dyn Fn(&Option<LabelColor>, &mut Window, &mut App)>;

/**
 * [`ColorSwatches`] of "no color" (a cross on the background), then every
 * [`LabelColor`], each named in a tooltip.
 *
 * Stateless and controlled: it shows [`Self::value`] and reports a pick.
 * Swatches have `debug_selector`s `<id>-0` ("no color") to `<id>-6`, in
 * [`LabelColor::ALL`] order.
 *
 * ```ignore
 * LabelSwatches::new("color")
 *     .value(self.color)
 *     .on_change(cx.listener(|this, color, _, cx| {
 *         this.color = *color;
 *         cx.notify();
 *     }))
 * ```
 */
#[derive(IntoElement)]
pub struct LabelSwatches {
    id: SharedString,
    value: Option<LabelColor>,
    on_change: Option<ChangeHandler>,
}

impl LabelSwatches {
    /// Swatches with nothing chosen. `id` must be unique among siblings.
    #[must_use]
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            value: None,
            on_change: None,
        }
    }

    /// The chosen color; `None` chooses "no color".
    #[must_use]
    pub fn value(mut self, value: Option<LabelColor>) -> Self {
        self.value = value;
        self
    }

    /// Called with the swatch picked (`None` for "no color").
    #[must_use]
    pub fn on_change(
        mut self,
        handler: impl Fn(&Option<LabelColor>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for LabelSwatches {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let none = Swatch::new(NONE, theme.colors.background, "No color").icon(IconName::X);
        let labels = LabelColor::ALL
            .map(|label| Swatch::new(label.name(), theme.labels.get(label), label.name()));
        let on_change = self.on_change;
        ColorSwatches::new(self.id)
            .swatches(std::iter::once(none).chain(labels))
            .value(self.value.map_or(NONE, LabelColor::name))
            .on_change(move |value, window, cx| {
                if let Some(on_change) = &on_change {
                    let label = LabelColor::ALL
                        .into_iter()
                        .find(|l| l.name() == value.as_ref());
                    on_change(&label, window, cx);
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Context, Modifiers, Render, TestAppContext, div};

    use super::*;

    struct Picker {
        value: Option<LabelColor>,
        picks: Rc<RefCell<Vec<Option<LabelColor>>>>,
    }

    impl Render for Picker {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let picks = self.picks.clone();
            div().child(
                LabelSwatches::new("labels")
                    .value(self.value)
                    .on_change(cx.listener(move |this, color, _, cx| {
                        picks.borrow_mut().push(*color);
                        this.value = *color;
                        cx.notify();
                    })),
            )
        }
    }

    #[gpui::test]
    fn a_click_picks_a_color_and_the_first_clears_it(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let (picker, cx) = cx.add_window_view({
            let picks = picks.clone();
            move |_, _| Picker {
                value: Some(LabelColor::Red),
                picks,
            }
        });
        cx.run_until_parked();
        let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            let bounds = cx.debug_bounds(selector).expect("a swatch");
            cx.simulate_click(bounds.center(), Modifiers::none());
        };
        click("labels-5", cx);
        click("labels-0", cx);
        assert_eq!(*picks.borrow(), vec![Some(LabelColor::Blue), None]);
        picker.read_with(cx, |p, _| assert_eq!(p.value, None));
    }
}
