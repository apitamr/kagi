//! Context menu: a menu opened by right-clicking content.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, IntoElement, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, StyleRefinement, Window, div, prelude::*, px,
};

use crate::{
    components::menu::{MenuEntry, MenuItem, menu_panel},
    overlay::{PopupAlign, render_layer, use_popup_state},
};

type OpenHandler = Rc<dyn Fn(&Point<Pixels>, &mut Window, &mut App)>;

/**
 * Wraps content in a right-click menu. The menu itself is a
 * [`crate::DropdownMenu`] by another name — same items, same keyboard
 * handling — but it opens at the cursor rather than under a trigger, and
 * closes on Escape, on an outside click or once an item is chosen.
 *
 * The items are built by the caller on every render, so a menu that
 * depends on what was clicked can be rebuilt from [`Self::on_open`],
 * including while it is already showing.
 *
 * ```ignore
 * ContextMenu::new(("row", ix))
 *     .item(MenuItem::new("Open").shortcut("⏎"))
 *     .separator()
 *     .item(MenuItem::new("Delete").icon(IconName::Trash).destructive())
 *     .on_open(cx.listener(|this, _, _, cx| this.select(ix, cx)))
 *     .child(row_content)
 * ```
 *
 * Style methods apply to the wrapper, and its size passes on to the
 * content, so `.size_full()` lets a filling child (a list, a canvas) fill
 * the space it is given.
 */
#[derive(IntoElement)]
pub struct ContextMenu {
    id: ElementId,
    children: Vec<AnyElement>,
    pub(crate) entries: Vec<MenuEntry>,
    pub(crate) min_width: Pixels,
    on_open: Option<OpenHandler>,
    style: StyleRefinement,
}

impl ContextMenu {
    /**
     * Creates a menu with no items. `id` must be unique among its
     * siblings, as it keys the open state.
     */
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            children: Vec::new(),
            entries: Vec::new(),
            min_width: px(192.),
            on_open: None,
            style: StyleRefinement::default(),
        }
    }

    /// Appends an item.
    #[must_use]
    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(MenuEntry::Item(item));
        self
    }

    /// Appends items.
    #[must_use]
    pub fn items(mut self, items: impl IntoIterator<Item = MenuItem>) -> Self {
        self.entries.extend(items.into_iter().map(MenuEntry::Item));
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

    /// Narrowest the menu may be (default 192px).
    #[must_use]
    pub fn min_width(mut self, width: Pixels) -> Self {
        self.min_width = width;
        self
    }

    /**
     * Called with the cursor position when a right-click opens the menu,
     * before it is rendered. Use it to record what was clicked, or to
     * start fetching the items the menu should offer for it.
     */
    #[must_use]
    pub fn on_open(
        mut self,
        handler: impl Fn(&Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }
}

impl ParentElement for ContextMenu {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for ContextMenu {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ContextMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = use_popup_state(&self.id, window, cx);
        let (open, highlighted) = {
            let s = state.read(cx);
            (s.open, s.highlighted)
        };

        let open_state = state.clone();
        let on_open = self.on_open;
        let mut content = div()
            /*
             * Bubble phase, so the open menu's own capture-phase outside
             * click closes it first and this reopens at the new position.
             */
            .on_mouse_down(
                MouseButton::Right,
                move |event: &MouseDownEvent, window, cx| {
                    let position = event.position;
                    open_state.update(cx, |s, cx| s.open_at(position, window, cx));
                    if let Some(handler) = &on_open {
                        handler(&position, window, cx);
                    }
                },
            )
            .children(self.children);
        content.style().size = self.style.size.clone();
        let mut root = div();
        root.style().refine(&self.style);

        if !open {
            return root.child(content);
        }

        let menu = menu_panel(self.entries, &state, highlighted, self.min_width, cx);
        root.child(content)
            .child(render_layer(&state, PopupAlign::Start, menu, cx))
    }
}

#[cfg(test)]
mod tests;
