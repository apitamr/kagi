//! Color swatches: pick one of a few named colors, such as a theme's accent.

use std::rc::Rc;

use gpui::{
    App, ElementId, FocusHandle, Hsla, IntoElement, KeyBinding, Pixels, SharedString, Window,
    actions, div, prelude::*, px,
};

use super::Tooltip;
use crate::{
    icon::{Icon, IconName},
    styled::FocusRingExt,
    theme::{ActiveTheme, Radius, Size},
};

const SWATCH_SIZE: Pixels = px(18.);
const ICON_SIZE: Pixels = px(10.);

actions!(
    color_swatches,
    [NextSwatch, PrevSwatch, FirstSwatch, LastSwatch]
);

const KEY_CONTEXT: &str = "ColorSwatches";

type ChangeHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("right", NextSwatch, ctx),
        KeyBinding::new("down", NextSwatch, ctx),
        KeyBinding::new("left", PrevSwatch, ctx),
        KeyBinding::new("up", PrevSwatch, ctx),
        KeyBinding::new("home", FirstSwatch, ctx),
        KeyBinding::new("end", LastSwatch, ctx),
    ]);
}

/**
 * One choice of [`ColorSwatches`]: its value, the color it shows (with
 * an icon on it, maybe) and the name in its tooltip.
 */
#[derive(Debug, Clone)]
pub struct Swatch {
    value: SharedString,
    color: Hsla,
    name: SharedString,
    icon: Option<IconName>,
}

impl Swatch {
    /// A swatch of `color` picked as `value`, named `name`.
    #[must_use]
    pub fn new(
        value: impl Into<SharedString>,
        color: impl Into<Hsla>,
        name: impl Into<SharedString>,
    ) -> Self {
        Self {
            value: value.into(),
            color: color.into(),
            name: name.into(),
            icon: None,
        }
    }

    /**
     * Draws `icon` on the swatch, in the muted text color (e.g. a cross
     * for "no color").
     */
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// A row of round swatches. The chosen one has a thicker ring in the text
/// color; each names itself in a tooltip. The row is one tab stop (the
/// chosen swatch): arrows move between swatches, Enter or Space picks.
///
/// Stateless and controlled: it shows [`Self::value`] and reports a pick.
/// Swatches have `debug_selector`s named after the id and their place:
/// `accent-0`, `accent-1`... for `ColorSwatches::new("accent")`.
/// [`super::LabelSwatches`] is these over the theme's label colors.
///
/// ```ignore
/// ColorSwatches::new("accent")
///     .swatches(AccentColor::ALL.map(|a| Swatch::new(a.name(), a.swatch(base, mode), a.name())))
///     .value(self.accent.name())
///     .on_change(cx.listener(|this, name, _, cx| { /* ... */ }))
/// ```
#[derive(IntoElement)]
pub struct ColorSwatches {
    id: SharedString,
    swatches: Vec<Swatch>,
    value: Option<SharedString>,
    on_change: Option<ChangeHandler>,
}

impl ColorSwatches {
    /// No swatches yet, nothing chosen. `id` must be unique among siblings.
    #[must_use]
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            swatches: Vec::new(),
            value: None,
            on_change: None,
        }
    }

    /// Adds swatches.
    #[must_use]
    pub fn swatches(mut self, swatches: impl IntoIterator<Item = Swatch>) -> Self {
        self.swatches.extend(swatches);
        self
    }

    /// The chosen swatch's value.
    #[must_use]
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Called with the value of the swatch picked.
    #[must_use]
    pub fn on_change(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ColorSwatches {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (c, round) = (theme.colors, theme.radius(Radius::Full));
        let id = self.id.clone();
        let handles: Rc<Vec<FocusHandle>> = Rc::new(
            (0..self.swatches.len())
                .map(|ix| {
                    let key = ElementId::NamedInteger(id.clone(), ix as u64);
                    window
                        .use_keyed_state(key, cx, |_, cx| cx.focus_handle())
                        .read(cx)
                        .clone()
                })
                .collect(),
        );
        /*
         * One tab stop: the swatch focused last, else the chosen one, else
         * the first.
         */
        let tab_stop = (0..handles.len())
            .find(|&ix| handles[ix].is_focused(window))
            .or_else(|| {
                self.swatches
                    .iter()
                    .position(|swatch| self.value.as_ref() == Some(&swatch.value))
            })
            .unwrap_or(0);
        let focus = {
            let handles = handles.clone();
            move |ix: usize, window: &mut Window, cx: &mut App| {
                if let Some(handle) = handles.get(ix) {
                    window.focus(handle, cx);
                }
            }
        };
        let focus = Rc::new(focus);
        let count = handles.len();
        let swatches = self.swatches.into_iter().enumerate().map(|(ix, swatch)| {
            let on_change = self.on_change.clone();
            let chosen = self.value.as_ref() == Some(&swatch.value);
            let value = swatch.value;
            let (next, prev, first, last) =
                (focus.clone(), focus.clone(), focus.clone(), focus.clone());
            div()
                .id(ix)
                .debug_selector({
                    let id = id.clone();
                    move || format!("{id}-{ix}")
                })
                .track_focus(&handles[ix].clone().tab_stop(ix == tab_stop))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(SWATCH_SIZE)
                .rounded(round)
                .bg(swatch.color)
                .border_1()
                .border_color(c.border)
                .when(chosen, |this| this.border_2().border_color(c.foreground))
                .focus_ring(cx)
                .cursor_pointer()
                .tooltip(Tooltip::text(swatch.name))
                .children(
                    swatch
                        .icon
                        .map(|icon| Icon::new(icon).size_px(ICON_SIZE).color(c.muted_foreground)),
                )
                .on_action(move |_: &NextSwatch, window, cx| next((ix + 1) % count, window, cx))
                .on_action(move |_: &PrevSwatch, window, cx| {
                    prev((ix + count - 1) % count, window, cx);
                })
                .on_action(move |_: &FirstSwatch, window, cx| first(0, window, cx))
                .on_action(move |_: &LastSwatch, window, cx| last(count - 1, window, cx))
                .on_click(move |_, window, cx| {
                    if let Some(on_change) = &on_change {
                        on_change(&value, window, cx);
                    }
                })
        });
        div()
            .id(self.id)
            .key_context(KEY_CONTEXT)
            .flex()
            .items_center()
            .gap_2()
            .h(Size::Small.control_height())
            .children(swatches)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Context, KeyUpEvent, Keystroke, Modifiers, Render, TestAppContext};

    use super::*;
    use crate::root::Root;

    struct Picker {
        value: SharedString,
        picks: Rc<RefCell<Vec<SharedString>>>,
    }

    impl Render for Picker {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let picks = self.picks.clone();
            div().child(
                ColorSwatches::new("colors")
                    .swatches(
                        ["red", "green", "blue"]
                            .map(|name| Swatch::new(name, cx.theme().colors.primary, name)),
                    )
                    .value(self.value.clone())
                    .on_change(cx.listener(move |this, value: &SharedString, _, cx| {
                        picks.borrow_mut().push(value.clone());
                        this.value = value.clone();
                        cx.notify();
                    })),
            )
        }
    }

    #[gpui::test]
    fn a_click_or_the_keyboard_picks_a_swatch(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let mut picker = None;
        let window = cx.add_window(|window, cx| {
            let view = cx.new(|_| Picker {
                value: "red".into(),
                picks: picks.clone(),
            });
            picker = Some(view.clone());
            Root::new(view, window, cx)
        });
        let picker = picker.expect("the window built the picker");
        let cx = gpui::VisualTestContext::from_window(window.into(), cx).into_mut();
        cx.run_until_parked();
        let bounds = cx.debug_bounds("colors-2").expect("a swatch");
        cx.simulate_click(bounds.center(), Modifiers::none());
        /*
         * Focus is on the clicked swatch; Left moves to the second, then
         * Space picks it (a click on key up).
         */
        cx.simulate_keystrokes("left space");
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("space").expect("valid keystroke"),
        });
        assert_eq!(*picks.borrow(), ["blue", "green"]);
        picker.read_with(cx, |p, _| assert_eq!(p.value, "green"));
    }
}
