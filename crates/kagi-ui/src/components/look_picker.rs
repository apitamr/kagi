//! Look picker: a row of small windows, each drawn in the look it stands for.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, IntoElement, Pixels, SharedString, Window, div,
    prelude::*, relative,
};

use crate::{
    styled::{FocusRingExt, StyledExt},
    theme::{ActiveTheme, ControlStyle, Radius, ThemeColors},
};

type ChangeHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// One choice of a [`LookPicker`]: a small window in its colors and style.
pub struct LookItem {
    value: SharedString,
    label: SharedString,
    colors: Vec<ThemeColors>,
    style: Option<ControlStyle>,
}

impl LookItem {
    /// A choice drawn in `colors`, and in the style the app has now.
    #[must_use]
    pub fn new(
        value: impl Into<SharedString>,
        label: impl Into<SharedString>,
        colors: ThemeColors,
    ) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            colors: vec![colors],
            style: None,
        }
    }

    /// Draws the right half in `colors`, for a choice that is one look or the other.
    #[must_use]
    pub fn or(mut self, colors: ThemeColors) -> Self {
        self.colors.push(colors);
        self
    }

    /// Draws its controls in `style`.
    #[must_use]
    pub fn style(mut self, style: ControlStyle) -> Self {
        self.style = Some(style);
        self
    }
}

/**
 * Picks one look among a few from pictures of them. Controlled: pass the
 * chosen value and take the new one from `on_change`, which doesn't run for
 * the one already chosen. Tab walks the pictures, Enter or Space picks.
 *
 * Pictures have `debug_selector`s `<id>-<value>`.
 *
 * ```ignore
 * LookPicker::new("mode")
 *     .item(LookItem::new("light", "Light", ThemeColors::light()))
 *     .item(LookItem::new("dark", "Dark", ThemeColors::dark()))
 *     .value("dark")
 *     .on_change(|value, window, cx| { /* save it */ })
 * ```
 */
#[derive(IntoElement)]
pub struct LookPicker {
    id: SharedString,
    items: Vec<LookItem>,
    value: SharedString,
    on_change: Option<ChangeHandler>,
}

impl LookPicker {
    /// An empty picker. `id` must be unique among siblings.
    #[must_use]
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            value: SharedString::default(),
            on_change: None,
        }
    }

    /// Adds a choice.
    #[must_use]
    pub fn item(mut self, item: LookItem) -> Self {
        self.items.push(item);
        self
    }

    /// Adds choices.
    #[must_use]
    pub fn items(mut self, items: impl IntoIterator<Item = LookItem>) -> Self {
        self.items.extend(items);
        self
    }

    /// The chosen value.
    #[must_use]
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = value.into();
        self
    }

    /// Called with the newly chosen value.
    #[must_use]
    pub fn on_change(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for LookPicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tiles: Vec<AnyElement> = self
            .items
            .into_iter()
            .enumerate()
            .map(|(ix, item)| {
                let key = ElementId::NamedInteger(self.id.clone(), ix as u64);
                let handle = window
                    .use_keyed_state(key, cx, |_, cx| cx.focus_handle())
                    .read(cx)
                    .clone();
                let chosen = item.value == self.value;
                let selector = format!("{}-{}", self.id, item.value);
                let on_change = self.on_change.clone().filter(|_| !chosen);
                let theme = cx.theme();
                let c = theme.colors;
                let inner = theme.radius(Radius::Md) - Pixels::from(1.);
                let style = item.style.unwrap_or_else(|| theme.style());
                let halves = item.colors.len();
                let value = item.value;
                div()
                    .id(ix)
                    .debug_selector(move || selector.clone())
                    .track_focus(&handle.tab_stop(true))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w(gpui::rems(7.))
                    .cursor_pointer()
                    .when_some(on_change, |this, on_change| {
                        this.on_click(move |_, window, cx| on_change(&value, window, cx))
                    })
                    // The outline's room is always there, so choosing moves nothing.
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .radius(Radius::Md, cx)
                    .focus_ring(cx)
                    .child(
                        div()
                            .flex()
                            .h(gpui::rems(3.5))
                            .border_1()
                            .border_color(if chosen { c.primary } else { c.border })
                            .radius(Radius::Md, cx)
                            .children(item.colors.iter().enumerate().map(|(half, colors)| {
                                small_window(colors, style)
                                    .when(half == 0, |this| this.rounded_l(inner))
                                    .when(half + 1 == halves, |this| this.rounded_r(inner))
                            })),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_xs()
                            .truncate()
                            .map(|this| {
                                if chosen {
                                    this.font_weight(FontWeight::MEDIUM)
                                        .text_color(c.foreground)
                                } else {
                                    this.text_color(c.muted_foreground)
                                }
                            })
                            .child(item.label),
                    )
                    .into_any_element()
            })
            .collect();
        div().id(self.id).flex().gap_2().children(tiles)
    }
}

/// A window in miniature: a sidebar with a picked row, a button and rows of data.
fn small_window(c: &ThemeColors, style: ControlStyle) -> Div {
    let raised = style.is_raised();
    let bar = |color, width: f32| div().h_0p5().w(relative(width)).bg(color);
    let row = |width: f32| {
        div()
            .flex()
            .items_center()
            .h_2()
            .px_1()
            .child(bar(c.muted_foreground, width))
    };
    let picked = div()
        .flex()
        .items_center()
        .h_2()
        .px_1()
        .bg(c.primary)
        .when(raised, |this| this.mx_0p5().rounded_full())
        .child(bar(c.primary_foreground, 0.7));
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .bg(c.background)
        .child(
            div()
                .flex()
                .flex_col()
                .w(relative(0.38))
                .py_1()
                .gap_0p5()
                .border_r_1()
                .border_color(c.border)
                .child(row(0.8))
                .child(picked)
                .child(row(0.6)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div().flex().justify_end().p_1().child(
                        div()
                            .h_1p5()
                            .w_3()
                            .bg(c.primary)
                            .when(raised, Styled::rounded_full),
                    ),
                )
                .children([0.7, 0.5, 0.6].map(|width| {
                    row(width).when(!raised, |this| this.border_t_1().border_color(c.border))
                })),
        )
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::{Context, Modifiers, Render, TestAppContext};

    use super::*;

    struct Host(Rc<RefCell<Vec<SharedString>>>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let picks = self.0.clone();
            LookPicker::new("mode")
                .item(LookItem::new("light", "Light", ThemeColors::light()))
                .item(LookItem::new("dark", "Dark", ThemeColors::dark()))
                .value("dark")
                .on_change(move |value, _, _| picks.borrow_mut().push(value.clone()))
        }
    }

    #[gpui::test]
    fn a_picture_picks_its_look_and_the_chosen_one_does_nothing(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let (_, cx) = cx.add_window_view({
            let picks = picks.clone();
            move |_, _| Host(picks)
        });
        cx.run_until_parked();
        for selector in ["mode-dark", "mode-light"] {
            let bounds = cx.debug_bounds(selector).expect(selector);
            cx.simulate_click(bounds.center(), Modifiers::none());
        }
        assert_eq!(*picks.borrow(), ["light"]);
    }
}
