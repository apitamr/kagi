//! Number input: a text field with step buttons, limits and arrow keys.

/*
 * Values are rounded to the shown decimals before they're stored, so exact
 * comparison is what "the value changed" means.
 */
#![allow(clippy::float_cmp)]

use std::rc::Rc;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyBinding, Render,
    Subscription, Window, actions, div, prelude::*, px,
};

use super::input::{self, InputEvent, TextInput};
use crate::{
    components::InputGroup,
    icon::{Icon, IconName},
    styled::{DISABLED_OPACITY, Sizable},
    theme::{ActiveTheme, Size},
};

actions!(number_input, [StepUpPage, StepDownPage]);

const KEY_CONTEXT: &str = "NumberInput";
const PAGE_STEPS: f64 = 10.;

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("pageup", StepUpPage, ctx),
        KeyBinding::new("pagedown", StepDownPage, ctx),
    ]);
}

/// Emitted by [`NumberInput`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NumberInputEvent {
    /**
     * The value changed: a step, a typed number within the limits, or the
     * clamped value when the field loses focus.
     */
    Change(f64),
    /// Enter was pressed; carries the (clamped) value.
    Submit(f64),
}

/// Where a [`NumberInput`] puts its step buttons.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum NumberButtons {
    /// Up and down chevrons stacked at the end.
    #[default]
    Stacked,
    /// Minus at the start, plus at the end.
    Split,
    /// No buttons; keys only.
    None,
}

/// A numeric field. Stateful: create with `cx.new` and subscribe to
/// [`NumberInputEvent`].
///
/// Up/Down step by [`Self::step`], Shift+Up/Down and PageUp/PageDown by ten
/// steps. Stepping lands on the step grid (counted from `min`, or from 0
/// without one) and stays within the limits. Keys that would make the text
/// something no number within the limits starts with are ignored (a `0`
/// when `min` is 1, a third decimal when the precision is 2, a leading
/// zero, a minus sign when `min` isn't negative). Typed text becomes the
/// value as soon as it's a number within the limits; when the field loses
/// focus or Enter is pressed, the text is clamped and reformatted (so `1`
/// on the way to `15` with `min` 10 becomes 10), or restored if empty.
///
/// ```ignore
/// let qty = cx.new(|cx| NumberInput::new(window, cx).min(0.).max(99.).default_value(1.));
/// cx.subscribe(&qty, |this, _, event: &NumberInputEvent, cx| { /* ... */ }).detach();
/// ```
pub struct NumberInput {
    input: Entity<TextInput>,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    /// Decimals shown; `None` takes them from `step`.
    precision: Option<usize>,
    buttons: NumberButtons,
    size: Size,
    /// Builder settings not yet pushed to `input` (builders have no `cx`).
    pending_sync: bool,
    _subscription: Subscription,
}

impl NumberInput {
    /// Creates an input holding 0, with no limits and a step of 1.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).default_text("0"));
        let subscription = cx.subscribe_in(&input, window, Self::on_input_event);
        Self {
            input,
            value: 0.,
            min: f64::NEG_INFINITY,
            max: f64::INFINITY,
            step: 1.,
            precision: None,
            buttons: NumberButtons::default(),
            size: Size::default(),
            pending_sync: true,
            _subscription: subscription,
        }
    }

    /// Sets the initial value (clamped to the limits set so far).
    #[must_use]
    pub fn default_value(mut self, value: f64) -> Self {
        self.value = self.clamp(value);
        self.pending_sync = true;
        self
    }

    /// Sets the lowest value.
    #[must_use]
    pub fn min(mut self, min: f64) -> Self {
        self.min = min;
        self.value = self.clamp(self.value);
        self.pending_sync = true;
        self
    }

    /// Sets the highest value.
    #[must_use]
    pub fn max(mut self, max: f64) -> Self {
        self.max = max;
        self.value = self.clamp(self.value);
        self.pending_sync = true;
        self
    }

    /**
     * Sets how much a step adds (1 by default). Non-positive steps are
     * ignored.
     */
    #[must_use]
    pub fn step(mut self, step: f64) -> Self {
        if step > 0. {
            self.step = step;
            self.pending_sync = true;
        }
        self
    }

    /**
     * Sets the number of decimals shown. By default it's the step's
     * (0.25 shows two).
     */
    #[must_use]
    pub fn precision(mut self, decimals: usize) -> Self {
        self.precision = Some(decimals);
        self.pending_sync = true;
        self
    }

    /// Sets where the step buttons go.
    #[must_use]
    pub fn buttons(mut self, buttons: NumberButtons) -> Self {
        self.buttons = buttons;
        self
    }

    /// Current value.
    #[must_use]
    pub fn value(&self) -> f64 {
        self.value
    }

    /**
     * Sets the value (clamped) and shows it. Does not emit
     * [`NumberInputEvent::Change`].
     */
    pub fn set_value(&mut self, value: f64, cx: &mut Context<Self>) {
        self.value = self.clamp(self.round(value));
        self.show_value(cx);
        cx.notify();
    }

    /// Whether the input is disabled.
    #[must_use]
    pub fn is_disabled(&self, cx: &App) -> bool {
        self.input.read(cx).is_disabled()
    }

    /// Enables or disables the input.
    pub fn set_disabled(&mut self, disabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_disabled(disabled, window, cx));
        cx.notify();
    }

    fn clamp(&self, value: f64) -> f64 {
        value.clamp(self.min, self.max.max(self.min))
    }

    fn decimals(&self) -> usize {
        self.precision.unwrap_or_else(|| {
            let step = self.step.to_string();
            step.split_once('.')
                .map_or(0, |(_, fraction)| fraction.len())
        })
    }

    /// Rounds to the shown decimals, so float noise (0.1 + 0.2) never shows.
    fn round(&self, value: f64) -> f64 {
        self.format(value).parse().unwrap_or(value)
    }

    fn format(&self, value: f64) -> String {
        format!("{value:.*}", self.decimals())
    }

    fn show_value(&self, cx: &mut App) {
        let text = self.format(self.value);
        self.input.update(cx, |input, cx| input.set_text(text, cx));
    }

    fn parse(&self, cx: &App) -> Option<f64> {
        let text = self.input.read(cx).text().trim().to_owned();
        text.parse::<f64>().ok().filter(|value| value.is_finite())
    }

    fn commit(&mut self, value: f64, cx: &mut Context<Self>) {
        let value = self.clamp(self.round(value));
        let changed = value != self.value;
        self.value = value;
        self.show_value(cx);
        if changed {
            cx.emit(NumberInputEvent::Change(value));
        }
        cx.notify();
    }

    /**
     * Moves `steps` steps along the grid. From a value between two grid
     * points, the first step lands on the neighboring one.
     */
    fn step_by(&mut self, steps: f64, cx: &mut Context<Self>) {
        if self.is_disabled(cx) {
            return;
        }
        let base = self.parse(cx).unwrap_or(self.value);
        let origin = if self.min.is_finite() { self.min } else { 0. };
        // Tolerates float error in values that are on the grid.
        let position = (base - origin) / self.step;
        let slack = 1e-9;
        let from = if steps > 0. {
            (position + slack).floor()
        } else {
            (position - slack).ceil()
        };
        self.commit(origin + (from + steps) * self.step, cx);
    }

    fn can_step(&self, up: bool) -> bool {
        if up {
            self.value < self.max
        } else {
            self.value > self.min
        }
    }

    fn on_input_event(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change(_) => {
                if let Some(value) = self.parse(cx)
                    && (self.min..=self.max).contains(&value)
                    && value != self.value
                {
                    self.value = value;
                    cx.emit(NumberInputEvent::Change(value));
                    cx.notify();
                }
            }
            InputEvent::Submit(_) => {
                self.commit(self.parse(cx).unwrap_or(self.value), cx);
                cx.emit(NumberInputEvent::Submit(self.value));
            }
            InputEvent::Blur => self.commit(self.parse(cx).unwrap_or(self.value), cx),
            InputEvent::Focus => {}
        }
    }

    /**
     * A button that steps when clicked. It doesn't take focus: the
     * group's field focuses the input on mouse-down.
     */
    fn step_button(
        &self,
        up: bool,
        icon: IconName,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let c = cx.theme().colors;
        let enabled = !disabled && self.can_step(up);
        let steps = if up { 1. } else { -1. };
        div()
            .id(if up { "increment" } else { "decrement" })
            .debug_selector(move || {
                if up {
                    "number-input-increment".into()
                } else {
                    "number-input-decrement".into()
                }
            })
            .flex()
            .items_center()
            .justify_center()
            .text_color(c.muted_foreground)
            .when(!enabled, |this| this.opacity(DISABLED_OPACITY))
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|s| s.bg(c.element_hover).text_color(c.foreground))
                    .on_click(cx.listener(move |this, _, _, cx| this.step_by(steps, cx)))
            })
            // Stacked buttons are half height, so their icons stay small.
            .child(
                Icon::new(icon).with_size(if self.buttons == NumberButtons::Stacked {
                    Size::XSmall
                } else {
                    self.size
                }),
            )
    }
}

/**
 * Whether typing more characters after `text` can still make a number in
 * `min..=max` with at most `decimals` decimals. The empty text is allowed
 * (the value is restored on blur); leading zeros are not, so `0` only
 * continues as `0.…`.
 */
fn reachable(text: &str, min: f64, max: f64, decimals: usize) -> bool {
    let (negative, body) = match text.strip_prefix('-') {
        Some(body) => (true, body),
        None => (false, text),
    };
    if negative && min >= 0. {
        return false;
    }
    let (int, fraction) = match body.split_once('.') {
        Some((int, fraction)) => (int, Some(fraction)),
        None => (body, None),
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !digits(int) || !fraction.is_none_or(digits) || (int.len() > 1 && int.starts_with('0')) {
        return false;
    }
    let overlaps = |lo: f64, hi: f64| {
        let (lo, hi) = if negative { (-hi, -lo) } else { (lo, hi) };
        lo <= max && hi >= min
    };
    if body.is_empty() {
        return !negative || overlaps(0., f64::INFINITY);
    }
    let whole: f64 = if int.is_empty() {
        0.
    } else {
        int.parse().unwrap_or(0.)
    };
    if let Some(fraction) = fraction {
        if decimals == 0 || fraction.len() > decimals {
            return false;
        }
        let value: f64 = format!("{whole}.{fraction}0").parse().unwrap_or(whole);
        let room = if fraction.len() < decimals {
            10f64.powi(-i32::try_from(fraction.len()).unwrap_or(i32::MAX))
        } else {
            0.
        };
        return overlaps(value, value + room);
    }
    let fractions = if decimals > 0 { 1. } else { 0. };
    if overlaps(whole, whole + fractions) {
        return true;
    }
    if int == "0" {
        return false;
    }
    /*
     * More digits: `12` can become 120..=129.9…, 1200..=1299.9…, … up to
     * the largest limit (bounded, since a limit may be infinite).
     */
    let largest = min.abs().max(max.abs());
    let mut scale = 10f64;
    while scale.is_finite() && whole * scale <= largest {
        if overlaps(whole * scale, (whole + 1.) * scale) {
            return true;
        }
        scale *= 10.;
    }
    false
}

impl Sizable for NumberInput {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self.pending_sync = true;
        self
    }
}

impl EventEmitter<NumberInputEvent> for NumberInput {}

impl Focusable for NumberInput {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for NumberInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_sync {
            self.pending_sync = false;
            let size = self.size;
            let (min, max, decimals) = (self.min, self.max, self.decimals());
            self.input.update(cx, |input, _| {
                input.set_size(size);
                input.set_filter(Rc::new(move |text| reachable(text, min, max, decimals)));
            });
            // The precision may have been set after the value.
            self.value = self.clamp(self.round(self.value));
            self.show_value(cx);
        }
        let disabled = self.is_disabled(cx);
        let size = self.size;
        let c = cx.theme().colors;
        let group = InputGroup::new(&self.input);

        let group = match self.buttons {
            NumberButtons::Stacked => {
                let half = |button: gpui::Stateful<gpui::Div>| button.w_full().flex_1();
                group.trailing_flush(
                    div()
                        .flex()
                        .flex_col()
                        .h_full()
                        .w(size.control_height() * 0.75)
                        .child(
                            half(self.step_button(true, IconName::ChevronUp, disabled, cx))
                                .border_b_1()
                                .border_color(c.input),
                        )
                        .child(half(self.step_button(
                            false,
                            IconName::ChevronDown,
                            disabled,
                            cx,
                        ))),
                )
            }
            NumberButtons::Split => {
                // Square buttons: the border takes 2px of the height.
                let square = size.control_height() - px(2.);
                group
                    .leading_flush(
                        self.step_button(false, IconName::Minus, disabled, cx)
                            .size(square),
                    )
                    .trailing_flush(
                        self.step_button(true, IconName::Plus, disabled, cx)
                            .size(square),
                    )
            }
            NumberButtons::None => group,
        };

        div()
            .id(("number-input", cx.entity_id()))
            .key_context(KEY_CONTEXT)
            .w_full()
            // Single-line inputs pass Up/Down on (`cx.propagate`).
            .on_action(cx.listener(|this, _: &input::Up, _, cx| this.step_by(1., cx)))
            .on_action(cx.listener(|this, _: &input::Down, _, cx| this.step_by(-1., cx)))
            .on_action(cx.listener(|this, _: &input::SelectUp, _, cx| {
                this.step_by(PAGE_STEPS, cx);
            }))
            .on_action(cx.listener(|this, _: &input::SelectDown, _, cx| {
                this.step_by(-PAGE_STEPS, cx);
            }))
            .on_action(cx.listener(|this, _: &StepUpPage, _, cx| this.step_by(PAGE_STEPS, cx)))
            .on_action(cx.listener(|this, _: &StepDownPage, _, cx| {
                this.step_by(-PAGE_STEPS, cx);
            }))
            .child(group)
    }
}

#[cfg(test)]
mod tests;
