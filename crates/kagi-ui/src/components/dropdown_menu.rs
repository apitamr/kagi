//! Dropdown menu.

use gpui::{App, ElementId, IntoElement, Pixels, SharedString, Window, div, prelude::*, px};

use crate::{
    components::menu::{MenuEntry, MenuItem, menu_panel},
    overlay::{
        PopupAlign, PopupTrigger, WINDOW_MARGIN, render_layer, render_trigger, use_popup_state,
    },
    styled::ScrollContainExt as _,
};

/**
 * A menu of actions opened from a trigger. Arrow keys move, Enter selects,
 * Escape closes, and one taller than the window scrolls. To open the same menu by right-clicking something, use
 * [`crate::ContextMenu`].
 *
 * ```ignore
 * DropdownMenu::new("account", Button::new("open").label("Account").outline())
 *     .label("My account")
 *     .item(MenuItem::new("Profile").icon(IconName::User).shortcut("⇧⌘P"))
 *     .separator()
 *     .item(MenuItem::new("Log out").destructive().on_select(|_, _| log_out()))
 * ```
 */
#[derive(IntoElement)]
pub struct DropdownMenu<T: PopupTrigger> {
    id: ElementId,
    trigger: T,
    align: PopupAlign,
    min_width: Pixels,
    entries: Vec<MenuEntry>,
}

impl<T: PopupTrigger> DropdownMenu<T> {
    /// Creates an empty menu opened by `trigger`.
    #[must_use]
    pub fn new(id: impl Into<ElementId>, trigger: T) -> Self {
        Self {
            id: id.into(),
            trigger,
            align: PopupAlign::Start,
            min_width: px(192.),
            entries: Vec::new(),
        }
    }

    /// Appends an item.
    #[must_use]
    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(MenuEntry::Item(item));
        self
    }

    /// Appends a non-interactive group label.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.entries.push(MenuEntry::Label(label.into()));
        self
    }

    /// Appends a separator line.
    #[must_use]
    pub fn separator(mut self) -> Self {
        self.entries.push(MenuEntry::Separator);
        self
    }

    /// Aligns the menu to the trigger's start or end edge.
    #[must_use]
    pub fn align(mut self, align: PopupAlign) -> Self {
        self.align = align;
        self
    }
}

impl<T: PopupTrigger> RenderOnce for DropdownMenu<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = use_popup_state(&self.id, window, cx);
        let (open, highlighted) = {
            let s = state.read(cx);
            (s.open, s.highlighted)
        };
        let trigger = render_trigger(self.trigger, &state);
        if !open {
            return div().child(trigger);
        }

        let menu = menu_panel(self.entries, &state, highlighted, self.min_width, cx);
        let scroll = state.read(cx).scroll.clone();
        let max_height = window.viewport_size().height - WINDOW_MARGIN * 2.;
        let scrolling = move |panel| {
            menu(panel)
                .max_h(max_height)
                .overflow_y_scroll()
                .contain_scroll(&scroll)
        };
        div()
            .child(trigger)
            .child(render_layer(&state, self.align, scrolling, cx))
    }
}
