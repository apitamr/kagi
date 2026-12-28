/*!
 * Shared machinery for floating layers (popover, dropdown menu).
 *
 * A popup is anchored under its trigger, rendered in a deferred layer so it
 * paints above everything, focused when opened (so Escape / arrow keys
 * work), and dismissed on Escape or a click outside both popup and trigger.
 * Focus is restored to whatever was focused before opening.
 */

use gpui::{
    Anchor, AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, Entity, FocusHandle,
    IntoElement, KeyBinding, Pixels, Point, ScrollHandle, Size, Stateful, Window, actions,
    anchored, canvas, deferred, div, point, prelude::*, px,
};

use crate::styled::StyledExt;
use crate::theme::{ActiveTheme, Radius};

actions!(popup, [Dismiss, SelectNext, SelectPrev, Confirm]);

pub(crate) const POPUP_CONTEXT: &str = "Popup";

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(POPUP_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("escape", Dismiss, ctx),
        KeyBinding::new("down", SelectNext, ctx),
        KeyBinding::new("up", SelectPrev, ctx),
        KeyBinding::new("enter", Confirm, ctx),
        KeyBinding::new("space", Confirm, ctx),
    ]);
}

/**
 * Elements that can open a popup. Implemented by [`crate::Button`]; the
 * handler is chained after the element's own click handler so both mouse
 * and keyboard (Enter/Space) activation work.
 */
pub trait PopupTrigger: IntoElement + 'static {
    /// Adds a click handler that runs in addition to any existing one.
    #[must_use]
    fn on_trigger(self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self;
}

/// Where the popup is aligned relative to its trigger.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PopupAlign {
    /// Left edges aligned.
    #[default]
    Start,
    /// Right edges aligned.
    End,
}

/// What a popup leaves free at the window's edges.
pub(crate) const WINDOW_MARGIN: Pixels = px(8.);

/**
 * Per-instance popup state, kept alive across frames with
 * `Window::use_keyed_state`.
 */
pub(crate) struct PopupState {
    pub open: bool,
    pub focus_handle: FocusHandle,
    pub trigger_bounds: Bounds<Pixels>,
    pub restore_focus: Option<FocusHandle>,
    /// Keyboard highlight, used by menus.
    pub highlighted: Option<usize>,
    /// Focused on open instead of the panel (e.g. a search field inside it).
    pub initial_focus: Option<FocusHandle>,
    /**
     * Scroll of the panel's list, kept across frames: a handle made in
     * render would put the list back at the top on every redraw.
     */
    pub scroll: ScrollHandle,
}

impl PopupState {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            open: false,
            focus_handle: cx.focus_handle(),
            trigger_bounds: Bounds::default(),
            restore_focus: None,
            highlighted: None,
            initial_focus: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_focus = window.focused(cx);
        self.open = true;
        self.highlighted = None;
        let target = self.initial_focus.as_ref().unwrap_or(&self.focus_handle);
        window.focus(target, cx);
        cx.notify();
    }

    /**
     * Opens the popup at a point instead of under a trigger, for a
     * right-click. The anchor is a zero-sized box at `position`, so
     * [`render_layer`] lays the popup out from the cursor itself.
     *
     * A right-click while the menu is open is ignored: clicks outside it
     * have already closed it in the capture phase, so the only ones left
     * are inside the menu, which must not move it.
     */
    pub fn open_at(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open {
            return;
        }
        self.trigger_bounds = Bounds::new(position, Size::default());
        self.open(window, cx);
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        if let Some(handle) = self.restore_focus.take() {
            window.focus(&handle, cx);
        }
        cx.notify();
    }

    /// Scrolls to the row the keyboard went to.
    pub fn show_highlighted(&self) {
        if let Some(ix) = self.highlighted {
            self.scroll.scroll_to_item(ix);
        }
    }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.close(window, cx);
        } else {
            self.open(window, cx);
        }
    }
}

pub(crate) fn use_popup_state(
    id: &ElementId,
    window: &mut Window,
    cx: &mut App,
) -> Entity<PopupState> {
    window.use_keyed_state(id.clone(), cx, |_, cx| PopupState::new(cx))
}

/// Wraps a trigger so it toggles `state`, and records its bounds.
pub(crate) fn render_trigger<T: PopupTrigger>(
    trigger: T,
    state: &Entity<PopupState>,
) -> AnyElement {
    let toggle_state = state.clone();
    let bounds_state = state.clone();
    /*
     * The outer row may be stretched by its parent (e.g. a flex column); the
     * inner box is a `flex_none` item of that row, so it shrinks to exactly
     * the trigger and the recorded bounds are the trigger's own.
     */
    div()
        .flex()
        .child(
            div()
                .relative()
                .flex_none()
                .child(trigger.on_trigger(move |_, window, cx| {
                    toggle_state.update(cx, |state, cx| state.toggle(window, cx));
                }))
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            bounds_state.update(cx, |s, _| s.trigger_bounds = bounds);
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
        .into_any_element()
}

/**
 * The floating surface: positioned under the trigger, focusable, dismissable.
 *
 * `build` receives the focused panel and adds children and action handlers
 * to it directly: actions only dispatch along the focus path, so handlers
 * on a *child* of the focused panel would never fire.
 */
pub(crate) fn render_layer(
    state: &Entity<PopupState>,
    align: PopupAlign,
    build: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    cx: &App,
) -> impl IntoElement {
    let popup = state.read(cx);
    let bounds = popup.trigger_bounds;
    let (anchor, position) = match align {
        PopupAlign::Start => (Anchor::TopLeft, bounds.bottom_left()),
        PopupAlign::End => (Anchor::TopRight, bounds.bottom_right()),
    };
    let c = cx.theme().colors;
    let dismiss_state = state.clone();
    let outside_state = state.clone();

    deferred(
        anchored()
            .anchor(anchor)
            .position(position + point(px(0.), px(4.)))
            .snap_to_window_with_margin(WINDOW_MARGIN)
            .child(build(
                div()
                    // Scopes ids of the popup's children (menu items).
                    .id(("ui-popup", state.entity_id()))
                    .debug_selector(|| "ui-popup".into())
                    .occlude()
                    .key_context(POPUP_CONTEXT)
                    .track_focus(&popup.focus_handle)
                    .bg(c.popover)
                    .text_color(c.popover_foreground)
                    .border_1()
                    .radius(Radius::Md, cx)
                    .border_color(c.border)
                    .shadow_md()
                    .on_action(move |_: &Dismiss, window, cx| {
                        dismiss_state.update(cx, |s, cx| s.close(window, cx));
                    })
                    .on_mouse_down_out(move |event, window, cx| {
                        // Clicks on the trigger are handled by its own toggle.
                        if !bounds.contains(&event.position) {
                            outside_state.update(cx, |s, cx| s.close(window, cx));
                        }
                    }),
            )),
    )
    .with_priority(1)
}

/**
 * Moves a keyboard highlight to the next (or previous) entry of
 * `selectable`, wrapping at both ends.
 */
pub(crate) fn step(current: Option<usize>, selectable: &[usize], forward: bool) -> Option<usize> {
    if selectable.is_empty() {
        return None;
    }
    let pos = current.and_then(|c| selectable.iter().position(|&ix| ix == c));
    let next = match (pos, forward) {
        (None, true) => 0,
        (None, false) => selectable.len() - 1,
        (Some(p), true) => (p + 1) % selectable.len(),
        (Some(p), false) => (p + selectable.len() - 1) % selectable.len(),
    };
    Some(selectable[next])
}

#[cfg(test)]
mod tests;
