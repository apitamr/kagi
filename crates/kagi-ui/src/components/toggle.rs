//! Toggle and toggle group.

use std::rc::Rc;

use gpui::{
    AnyView, App, Axis, ElementId, FocusHandle, FontWeight, Hsla, IntoElement, KeyBinding, Pixels,
    SharedString, Window, actions, div, prelude::*, px,
};

use super::{Tooltip, checkbox::ChangeHandler, kbd::button_keys};
use crate::{
    icon::{Icon, IconName},
    styled::{DISABLED_OPACITY, Disableable, FocusRingExt, Sizable, StyledExt},
    theme::{ActiveTheme, LabelColor, Radius, Size, ThemeColors, ui_scale},
};

actions!(toggle_group, [NextItem, PrevItem, FirstItem, LastItem]);

const KEY_CONTEXT: &str = "ToggleGroup";

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("right", NextItem, ctx),
        KeyBinding::new("down", NextItem, ctx),
        KeyBinding::new("left", PrevItem, ctx),
        KeyBinding::new("up", PrevItem, ctx),
        KeyBinding::new("home", FirstItem, ctx),
        KeyBinding::new("end", LastItem, ctx),
    ]);
}

/// Visual variant of a [`Toggle`] or [`ToggleGroup`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ToggleVariant {
    /// No chrome until hovered or pressed.
    #[default]
    Default,
    /// Bordered; a group's items are joined into one bar.
    Outline,
}

/// Between a Raised group's track and its items.
const TRACK_PADDING: Pixels = px(2.);

type TooltipBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

struct ToggleStyle {
    bg: Hsla,
    fg: Hsla,
    border: Hsla,
}

fn toggle_style(
    variant: ToggleVariant,
    pressed: bool,
    on_track: bool,
    c: &ThemeColors,
) -> ToggleStyle {
    let clear = gpui::transparent_black();
    if on_track {
        return ToggleStyle {
            bg: if pressed { c.background } else { clear },
            fg: if pressed {
                c.foreground
            } else {
                c.muted_foreground
            },
            border: if pressed { c.input } else { clear },
        };
    }
    let border = match variant {
        ToggleVariant::Default => clear,
        ToggleVariant::Outline => c.input,
    };
    if pressed {
        ToggleStyle {
            bg: c.element_selected,
            fg: c.accent_foreground,
            border,
        }
    } else {
        ToggleStyle {
            bg: clear,
            fg: c.foreground,
            border,
        }
    }
}

struct ToggleFace {
    label: Option<SharedString>,
    icon: Option<IconName>,
    pressed: bool,
    disabled: bool,
    variant: ToggleVariant,
    /// One of a joined group's items on its track, in the Raised style.
    on_track: bool,
    size: Size,
}

impl ToggleFace {
    fn render(self, id: ElementId, cx: &App) -> gpui::Stateful<gpui::Div> {
        let c = &cx.theme().colors;
        let style = toggle_style(self.variant, self.pressed, self.on_track, c);
        let icon_only = self.label.is_none();
        let size = cx.theme().metrics.button_size.unwrap_or(self.size);
        let (hover_fill, hover_text) = (c.ghost_hover, c.muted_foreground);
        // The track's padding is inside the control's height.
        let height = if self.on_track {
            size.control_height() - TRACK_PADDING * 2.
        } else {
            size.control_height()
        };
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(size.gap())
            .h(height)
            .px(size.padding_x())
            .when(icon_only, |this| this.w(size.control_height()).px_0())
            .text_size(size.text_size())
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .border_1()
            .border_color(style.border)
            .bg(style.bg)
            .text_color(style.fg)
            .focus_ring(cx)
            .when(self.disabled, |this| this.opacity(DISABLED_OPACITY))
            .when(!self.disabled, |this| {
                this.cursor_pointer().when(!self.pressed, |this| {
                    this.hover(move |s| s.bg(hover_fill).text_color(hover_text))
                })
            })
            .children(
                self.icon
                    .map(|icon| Icon::new(icon).with_size(size).into_any_element()),
            )
            .children(self.label)
    }
}

/**
 * A two-state button, like the bold button of a text toolbar. Controlled:
 * the caller owns `pressed` and updates it in [`Toggle::on_change`].
 *
 * ```ignore
 * Toggle::new("bold")
 *     .icon(IconName::Bold)
 *     .pressed(self.bold)
 *     .on_change(cx.listener(|this, pressed, _, cx| { this.bold = *pressed; cx.notify(); }))
 * ```
 */
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<IconName>,
    dot: Option<LabelColor>,
    pressed: bool,
    variant: ToggleVariant,
    size: Size,
    disabled: bool,
    tooltip: Option<TooltipBuilder>,
    keys: Option<SharedString>,
    on_change: Option<ChangeHandler<bool>>,
}

impl Toggle {
    /// Creates an unpressed toggle. `id` must be unique among siblings.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            icon: None,
            dot: None,
            pressed: false,
            variant: ToggleVariant::default(),
            size: Size::default(),
            disabled: false,
            tooltip: None,
            keys: None,
            on_change: None,
        }
    }

    /// Sets the text label.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets a leading icon. Without a label the toggle becomes square.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Shows a small dot in a label hue, for a toggle about a live state; without a label the toggle is square.
    #[must_use]
    pub fn dot(mut self, color: LabelColor) -> Self {
        self.dot = Some(color);
        self
    }

    /// Sets the pressed state.
    #[must_use]
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    /// Sets the visual variant.
    #[must_use]
    pub fn variant(mut self, variant: ToggleVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Shorthand for [`ToggleVariant::Outline`].
    #[must_use]
    pub fn outline(self) -> Self {
        self.variant(ToggleVariant::Outline)
    }

    /// Shows a tooltip on hover (useful for icon-only toggles).
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        self.tooltip = Some(Rc::new(Tooltip::text(text)));
        self
    }

    /// Shows a tooltip with a keyboard shortcut (`"⌘B"`) beside the text.
    #[must_use]
    pub fn tooltip_keys(
        mut self,
        text: impl Into<SharedString>,
        keys: impl Into<SharedString>,
    ) -> Self {
        let (text, keys): (SharedString, SharedString) = (text.into(), keys.into());
        self.tooltip = Some(Rc::new(Tooltip::with_keys(text, keys)));
        self
    }

    /// Shows a shortcut (`"⌘B"`) after the label in the Console style; for a bar's few main actions.
    #[must_use]
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    /// Called with the *new* pressed state on click, Enter or Space.
    #[must_use]
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl Sizable for Toggle {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Toggle {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus_handle = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let pressed = self.pressed;
        let disabled = self.disabled;
        ToggleFace {
            label: self.label,
            icon: self.icon,
            pressed,
            disabled,
            variant: self.variant,
            on_track: false,
            size: self.size,
        }
        .render(self.id, cx)
        .children(self.dot.map(|color| {
            div()
                .flex_none()
                .size(px(7.) * ui_scale())
                .radius(Radius::Full, cx)
                .bg(cx.theme().labels.get(color))
        }))
        .children(button_keys(self.keys, cx))
        .track_focus(&focus_handle.tab_stop(!disabled))
        .radius(Radius::Md, cx)
        .when_some(self.tooltip, |this, tooltip| {
            this.tooltip(move |window, cx| tooltip(window, cx))
        })
        .when(!disabled, |this| {
            this.when_some(self.on_change, |this, on_change| {
                this.on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_change(&!pressed, window, cx);
                })
            })
        })
    }
}

/// One button of a [`ToggleGroup`], identified by its value.
pub struct ToggleItem {
    value: SharedString,
    label: Option<SharedString>,
    icon: Option<IconName>,
    tooltip: Option<SharedString>,
    disabled: bool,
}

impl ToggleItem {
    /// An item for `value`, which is its label unless it has one or an icon.
    #[must_use]
    pub fn new(value: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: None,
            icon: None,
            tooltip: None,
            disabled: false,
        }
    }

    /// Sets the text label.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets an icon. Without a label the item is square.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Shows a tooltip on hover.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }
}

impl Disableable for ToggleItem {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

type PressHandler = Rc<dyn Fn(&mut Window, &mut App)>;
type ValuesHandler = Rc<dyn Fn(&[SharedString], &mut Window, &mut App)>;

/**
 * A row (or column) of toggles. Controlled, like [`super::Select`]:
 * single mode (`value`/`on_change`) presses at most one item, and clicking
 * the pressed one releases it; multiple mode (`values`/`on_values_change`)
 * toggles each item on its own.
 *
 * The group is one tab stop: the arrow keys move focus between enabled
 * items, Home and End jump to the ends, and Enter or Space presses the
 * focused one.
 *
 * ```ignore
 * ToggleGroup::new("align")
 *     .outline()
 *     .items([
 *         ToggleItem::new("left").icon(IconName::ArrowLeft),
 *         ToggleItem::new("right").icon(IconName::ArrowRight),
 *     ])
 *     .value(Some(self.align.clone()))
 *     .on_change(cx.listener(|this, value, _, cx| { this.align = value.clone(); cx.notify(); }))
 * ```
 */
#[derive(IntoElement)]
pub struct ToggleGroup {
    id: ElementId,
    items: Vec<ToggleItem>,
    value: Option<SharedString>,
    /// `Some` in multiple mode.
    values: Option<Vec<SharedString>>,
    variant: ToggleVariant,
    size: Size,
    axis: Axis,
    disabled: bool,
    on_change: Option<ChangeHandler<Option<SharedString>>>,
    on_values_change: Option<ValuesHandler>,
}

impl ToggleGroup {
    /// Creates an empty horizontal group in single mode.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            value: None,
            values: None,
            variant: ToggleVariant::default(),
            size: Size::default(),
            axis: Axis::Horizontal,
            disabled: false,
            on_change: None,
            on_values_change: None,
        }
    }

    /// Adds an item.
    #[must_use]
    pub fn item(mut self, item: ToggleItem) -> Self {
        self.items.push(item);
        self
    }

    /// Adds items.
    #[must_use]
    pub fn items(mut self, items: impl IntoIterator<Item = ToggleItem>) -> Self {
        self.items.extend(items);
        self
    }

    /// Single mode: the pressed item's value.
    #[must_use]
    pub fn value(mut self, value: Option<impl Into<SharedString>>) -> Self {
        self.value = value.map(Into::into);
        self
    }

    /// Single mode: called with the new value (`None` on a release).
    #[must_use]
    pub fn on_change(
        mut self,
        handler: impl Fn(&Option<SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    /// The pressed items' values; switches the group to multiple mode.
    #[must_use]
    pub fn values(mut self, values: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.values = Some(values.into_iter().map(Into::into).collect());
        self
    }

    /// Multiple mode: called with the new pressed values, in item order.
    #[must_use]
    pub fn on_values_change(
        mut self,
        handler: impl Fn(&[SharedString], &mut Window, &mut App) + 'static,
    ) -> Self {
        self.values.get_or_insert_with(Vec::new);
        self.on_values_change = Some(Rc::new(handler));
        self
    }

    /// Sets the visual variant.
    #[must_use]
    pub fn variant(mut self, variant: ToggleVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Shorthand for [`ToggleVariant::Outline`].
    #[must_use]
    pub fn outline(self) -> Self {
        self.variant(ToggleVariant::Outline)
    }

    /// Stacks the items in a column.
    #[must_use]
    pub fn vertical(mut self) -> Self {
        self.axis = Axis::Vertical;
        self
    }
}

impl Sizable for ToggleGroup {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for ToggleGroup {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl ToggleGroup {
    fn is_pressed(&self, value: &SharedString) -> bool {
        match &self.values {
            Some(values) => values.contains(value),
            None => self.value.as_ref() == Some(value),
        }
    }

    fn press_handler(&self, ix: usize) -> PressHandler {
        let value = self.items[ix].value.clone();
        if let Some(values) = &self.values {
            let order: Vec<SharedString> = self.items.iter().map(|i| i.value.clone()).collect();
            let mut next: Vec<SharedString> = values.clone();
            if let Some(pos) = next.iter().position(|v| *v == value) {
                next.remove(pos);
            } else {
                next.push(value);
            }
            next.sort_by_key(|v| order.iter().position(|o| o == v).unwrap_or(usize::MAX));
            let handler = self.on_values_change.clone();
            Rc::new(move |window, cx| {
                if let Some(handler) = &handler {
                    handler(&next, window, cx);
                }
            })
        } else {
            let next = (self.value.as_ref() != Some(&value)).then_some(value);
            let handler = self.on_change.clone();
            Rc::new(move |window, cx| {
                if let Some(handler) = &handler {
                    handler(&next, window, cx);
                }
            })
        }
    }
}

impl RenderOnce for ToggleGroup {
    #[allow(clippy::too_many_lines)] // Items, their joins and key handlers.
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.items.len();
        let handles: Rc<Vec<FocusHandle>> = Rc::new(
            (0..count)
                .map(|ix| {
                    let id = ElementId::NamedChild(self.id.clone().into(), ix.to_string().into());
                    window
                        .use_keyed_state(id, cx, |_, cx| cx.focus_handle())
                        .read(cx)
                        .clone()
                })
                .collect(),
        );
        let enabled: Rc<Vec<usize>> = Rc::new(if self.disabled {
            Vec::new()
        } else {
            (0..count).filter(|&ix| !self.items[ix].disabled).collect()
        });
        /*
         * One tab stop: the item focused last, else the first pressed one,
         * else the first enabled one.
         */
        let focused = (0..count).find(|&ix| handles[ix].is_focused(window));
        let tab_stop = focused.filter(|ix| enabled.contains(ix)).or_else(|| {
            enabled
                .iter()
                .copied()
                .find(|&ix| self.is_pressed(&self.items[ix].value))
                .or_else(|| enabled.first().copied())
        });

        // Arrow keys move focus only; Enter or Space presses.
        let focus = {
            let handles = handles.clone();
            move |ix: usize, window: &mut Window, cx: &mut App| window.focus(&handles[ix], cx)
        };
        let focus = Rc::new(focus);
        let step = {
            let (enabled, focus) = (enabled.clone(), focus.clone());
            move |from: usize, forward: bool, window: &mut Window, cx: &mut App| {
                let next = if forward {
                    enabled.iter().find(|&&ix| ix > from).or(enabled.first())
                } else {
                    enabled
                        .iter()
                        .rev()
                        .find(|&&ix| ix < from)
                        .or(enabled.last())
                };
                if let Some(&ix) = next {
                    focus(ix, window, cx);
                }
            }
        };
        let step = Rc::new(step);

        let vertical = self.axis == Axis::Vertical;
        let outlined = self.variant == ToggleVariant::Outline;
        let on_track = outlined && !vertical && cx.theme().style().is_raised();
        let joined = outlined && !on_track;
        let radius = cx.theme().radius(Radius::Md);
        let press: Vec<_> = (0..count).map(|ix| self.press_handler(ix)).collect();
        let pressed: Vec<bool> = self
            .items
            .iter()
            .map(|item| self.is_pressed(&item.value))
            .collect();

        let items = self
            .items
            .into_iter()
            .zip(press)
            .zip(pressed)
            .enumerate()
            .map(|(ix, ((item, press), pressed))| {
                let disabled = !enabled.contains(&ix);
                let label = match (&item.label, item.icon) {
                    (None, None) => Some(item.value.clone()),
                    _ => item.label,
                };
                let (first, last) = (ix == 0, ix + 1 == count);
                let (next, prev) = (step.clone(), step.clone());
                let (to_first, to_last) = (focus.clone(), focus.clone());
                let (ends_first, ends_last) = (enabled.clone(), enabled.clone());
                let face = ToggleFace {
                    label,
                    icon: item.icon,
                    pressed,
                    // The whole group dims when disabled; an item only then.
                    disabled: disabled && !self.disabled,
                    variant: self.variant,
                    on_track,
                    size: self.size,
                };
                face.render(ElementId::Integer(ix as u64), cx)
                    .track_focus(&handles[ix].clone().tab_stop(tab_stop == Some(ix)))
                    /*
                     * Joined items share one border line: every item after
                     * the first drops its leading border.
                     */
                    .map(|this| {
                        if !joined {
                            return this.rounded(radius);
                        }
                        let this = this.border_0();
                        if vertical {
                            this.border_l_1()
                                .border_r_1()
                                .border_b_1()
                                .when(first, gpui::Styled::border_t_1)
                                .rounded_t(if first { radius } else { Pixels::ZERO })
                                .rounded_b(if last { radius } else { Pixels::ZERO })
                                .w_full()
                        } else {
                            this.border_t_1()
                                .border_b_1()
                                .border_r_1()
                                .when(first, gpui::Styled::border_l_1)
                                .rounded_l(if first { radius } else { Pixels::ZERO })
                                .rounded_r(if last { radius } else { Pixels::ZERO })
                        }
                    })
                    .when_some(item.tooltip, |this, text| this.tooltip(Tooltip::text(text)))
                    .when(!disabled, |this| {
                        this.on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            press(window, cx);
                        })
                        .on_action(move |_: &NextItem, window, cx| next(ix, true, window, cx))
                        .on_action(move |_: &PrevItem, window, cx| prev(ix, false, window, cx))
                        .on_action(move |_: &FirstItem, window, cx| {
                            if let Some(&ix) = ends_first.first() {
                                to_first(ix, window, cx);
                            }
                        })
                        .on_action(move |_: &LastItem, window, cx| {
                            if let Some(&ix) = ends_last.last() {
                                to_last(ix, window, cx);
                            }
                        })
                    })
            });

        // The group's id scopes the per-item `.id(ix)`s (see `Tabs`).
        div()
            .id(self.id)
            .key_context(KEY_CONTEXT)
            .flex()
            /*
             * No `self_start`: in a row that would pin the group to the top
             * instead of the row's `items_center`.
             */
            .when(vertical, gpui::Styled::flex_col)
            .when(!vertical, gpui::Styled::items_center)
            .when(!joined && !on_track, gpui::Styled::gap_1)
            .when(on_track, |this| {
                let c = cx.theme().colors;
                this.p(TRACK_PADDING)
                    // As much between the items, so a hovered one stays clear of the pressed one.
                    .gap(TRACK_PADDING)
                    .bg(c.secondary)
                    .rounded(radius + TRACK_PADDING)
            })
            .when(self.disabled, |this| this.opacity(DISABLED_OPACITY))
            .children(items)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{
        Context, KeyUpEvent, Keystroke, Modifiers, Render, TestAppContext, VisualTestContext,
        Window, div, point, px,
    };

    use super::*;

    /**
     * Presses and releases `key`: GPUI turns Enter/Space into a click on
     * key up, which `simulate_keystrokes` doesn't send.
     */
    fn tap(cx: &mut VisualTestContext, key: &'static str) {
        cx.simulate_keystrokes(key);
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).expect("valid keystroke"),
        });
    }

    struct Single {
        value: Option<SharedString>,
        changes: Rc<RefCell<Vec<Option<SharedString>>>>,
    }

    impl Render for Single {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let changes = self.changes.clone();
            div().debug_selector(|| "group".into()).child(
                ToggleGroup::new("group")
                    .items([
                        ToggleItem::new("a"),
                        ToggleItem::new("b").disabled(true),
                        ToggleItem::new("c"),
                    ])
                    .value(self.value.clone())
                    .on_change(
                        cx.listener(move |this, value: &Option<SharedString>, _, cx| {
                            changes.borrow_mut().push(value.clone());
                            this.value = value.clone();
                            cx.notify();
                        }),
                    ),
            )
        }
    }

    #[gpui::test]
    fn single_mode_presses_releases_and_skips_disabled(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let changes = Rc::new(RefCell::new(Vec::new()));
        let view_changes = changes.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Single {
            value: None,
            changes: view_changes,
        });
        cx.run_until_parked();

        let bounds = cx.debug_bounds("group").expect("group rendered");
        let first = point(bounds.left() + px(8.), bounds.top() + px(16.));
        cx.simulate_click(first, Modifiers::default());
        cx.simulate_click(first, Modifiers::default());
        cx.simulate_keystrokes("right");
        tap(cx, "space");
        cx.simulate_keystrokes("left");
        tap(cx, "enter");
        let a = Some(SharedString::from("a"));
        let c = Some(SharedString::from("c"));
        assert_eq!(*changes.borrow(), vec![a.clone(), None, c, a]);
    }

    struct Multiple {
        values: Vec<SharedString>,
    }

    impl Render for Multiple {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().debug_selector(|| "group".into()).child(
                ToggleGroup::new("group")
                    .outline()
                    .items([
                        ToggleItem::new("a"),
                        ToggleItem::new("b"),
                        ToggleItem::new("c"),
                    ])
                    .values(self.values.clone())
                    .on_values_change(cx.listener(|this, values: &[SharedString], _, cx| {
                        this.values = values.to_vec();
                        cx.notify();
                    })),
            )
        }
    }

    #[gpui::test]
    fn multiple_mode_keeps_item_order(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (view, cx) = cx.add_window_view(|_, _| Multiple { values: Vec::new() });
        cx.run_until_parked();

        let bounds = cx.debug_bounds("group").expect("group rendered");
        cx.simulate_click(
            point(bounds.left() + px(8.), bounds.top() + px(16.)),
            Modifiers::default(),
        );
        cx.simulate_keystrokes("end");
        tap(cx, "space");
        cx.simulate_keystrokes("left");
        tap(cx, "space");
        let values = view.read_with(cx, |view, _| view.values.clone());
        assert_eq!(values, vec!["a", "b", "c"]);
        cx.simulate_keystrokes("home");
        tap(cx, "space");
        let values = view.read_with(cx, |view, _| view.values.clone());
        assert_eq!(values, vec!["b", "c"]);
    }
}
