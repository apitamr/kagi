/*!
 * The parts [`crate::DropdownMenu`] and [`crate::ContextMenu`] share: the
 * items, and the panel that renders them.
 */

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, Entity, IntoElement, Pixels, SharedString, Stateful, Window, div,
    prelude::*, px,
};

use crate::{
    components::Separator,
    icon::{Icon, IconName},
    overlay::{Confirm, PopupState, SelectNext, SelectPrev, step},
    styled::DISABLED_OPACITY,
    theme::{ActiveTheme, Radius, Size, Theme},
};

pub(crate) type SelectHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A selectable menu entry.
pub struct MenuItem {
    label: SharedString,
    icon: Option<IconName>,
    shortcut: Option<SharedString>,
    disabled: bool,
    destructive: bool,
    checked: Option<bool>,
    on_select: Option<SelectHandler>,
}

impl MenuItem {
    /// Creates an item.
    #[must_use]
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            shortcut: None,
            disabled: false,
            destructive: false,
            checked: None,
            on_select: None,
        }
    }

    /// Leading icon.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Trailing shortcut hint (display only), e.g. `"⌘S"`.
    #[must_use]
    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// Greys the item out and skips it in keyboard navigation.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /**
     * Makes this a checkable item: a check-mark column is reserved (so
     * labels of checked and unchecked items line up) and filled when
     * `checked` is true. Use it on every item of a choice list.
     */
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// Renders the item in the destructive color.
    #[must_use]
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// Called when the item is chosen (click or Enter). The menu closes first.
    #[must_use]
    pub fn on_select(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

pub(crate) enum MenuEntry {
    Item(MenuItem),
    Label(SharedString),
    Separator,
}

fn selectable(entries: &[MenuEntry]) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter_map(|(ix, entry)| match entry {
            MenuEntry::Item(item) if !item.disabled => Some(ix),
            _ => None,
        })
        .collect()
}

fn select(
    state: &Entity<PopupState>,
    handler: Option<&SelectHandler>,
    window: &mut Window,
    cx: &mut App,
) {
    state.update(cx, |s, cx| s.close(window, cx));
    if let Some(handler) = handler {
        handler(window, cx);
    }
}

fn render_item(
    ix: usize,
    item: MenuItem,
    highlighted: bool,
    state: &Entity<PopupState>,
    theme: &Theme,
) -> AnyElement {
    let c = &theme.colors;
    let (pick_fill, pick_text) = theme.selection();
    let shortcut_size = theme.metrics.font_size_sm;
    let radius = theme.radius(Radius::Sm);
    let fg = if item.destructive {
        c.destructive
    } else if highlighted {
        pick_text
    } else {
        c.popover_foreground
    };
    let highlight_bg = if item.destructive {
        c.destructive.opacity(0.1)
    } else {
        pick_fill
    };
    let hover_state = state.clone();
    let click_state = state.clone();
    let handler = item.on_select;

    div()
        .id(ix)
        .flex()
        .items_center()
        .gap_2()
        .flex_none()
        .h(px(28.))
        .px_2()
        .rounded(radius)
        .text_color(fg)
        .when(highlighted, |this| this.bg(highlight_bg))
        .when(item.disabled, |this| this.opacity(DISABLED_OPACITY))
        .when(!item.disabled, |this| {
            this.cursor_pointer()
                .on_hover(move |hovered, _, cx| {
                    if *hovered {
                        hover_state.update(cx, |s, cx| {
                            s.highlighted = Some(ix);
                            cx.notify();
                        });
                    }
                })
                .on_click(move |_, window, cx| {
                    select(&click_state, handler.as_ref(), window, cx);
                })
        })
        .children(item.checked.map(|checked| {
            div()
                .flex_none()
                .size(Size::default().icon_size())
                .when(checked, |this| {
                    this.child(Icon::new(IconName::Check).color(fg))
                })
        }))
        .children(item.icon.map(|icon| Icon::new(icon).color(fg)))
        .child(div().flex_1().child(item.label))
        /*
         * Plain text rather than a `Kbd`: a key cap's `muted` fill is the same
         * gray as the `accent` highlight and would vanish on the active row.
         */
        .children(item.shortcut.map(|keys| {
            div()
                .flex_none()
                .text_size(shortcut_size)
                .text_color(if highlighted && !item.destructive {
                    pick_text
                } else {
                    c.muted_foreground
                })
                .child(keys)
        }))
        .into_any_element()
}

/**
 * Fills the popup surface with the menu's rows and its keyboard handling.
 *
 * The handlers go on the panel itself (which holds the focus) rather than
 * on a child, because actions only dispatch along the focus path.
 */
pub(crate) fn menu_panel(
    entries: Vec<MenuEntry>,
    state: &Entity<PopupState>,
    highlighted: Option<usize>,
    min_width: Pixels,
    cx: &App,
) -> impl FnOnce(Stateful<Div>) -> Stateful<Div> + use<> {
    let theme = cx.theme();
    let c = theme.colors;
    let font_size_sm = theme.metrics.font_size_sm;

    let selectable = Rc::new(selectable(&entries));
    let handlers: Rc<Vec<Option<SelectHandler>>> = Rc::new(
        entries
            .iter()
            .map(|entry| match entry {
                MenuEntry::Item(item) => item.on_select.clone(),
                _ => None,
            })
            .collect(),
    );

    let rows: Vec<AnyElement> = entries
        .into_iter()
        .enumerate()
        .map(|(ix, entry)| match entry {
            MenuEntry::Separator => div()
                .my_1()
                .child(Separator::horizontal())
                .into_any_element(),
            MenuEntry::Label(label) => div()
                .px_2()
                .py_1p5()
                .text_size(font_size_sm)
                .text_color(c.muted_foreground)
                .child(label)
                .into_any_element(),
            MenuEntry::Item(item) => render_item(ix, item, highlighted == Some(ix), state, theme),
        })
        .collect();

    let next_state = state.clone();
    let next_selectable = selectable.clone();
    let prev_state = state.clone();
    let confirm_state = state.clone();

    move |panel: Stateful<Div>| {
        panel
            .min_w(min_width)
            .p_1()
            .flex()
            .flex_col()
            .on_action(move |_: &SelectNext, _, cx| {
                next_state.update(cx, |s, cx| {
                    s.highlighted = step(s.highlighted, &next_selectable, true);
                    s.show_highlighted();
                    cx.notify();
                });
            })
            .on_action(move |_: &SelectPrev, _, cx| {
                prev_state.update(cx, |s, cx| {
                    s.highlighted = step(s.highlighted, &selectable, false);
                    s.show_highlighted();
                    cx.notify();
                });
            })
            .on_action(move |_: &Confirm, window, cx| {
                if let Some(ix) = confirm_state.read(cx).highlighted {
                    select(&confirm_state, handlers[ix].as_ref(), window, cx);
                }
            })
            .children(rows)
    }
}
