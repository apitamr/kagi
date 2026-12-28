//! Tab bar: open documents, like an editor's tabs.

mod list;

use std::{collections::HashMap, rc::Rc};

use gpui::{
    AnyElement, App, ElementId, Entity, EntityId, FocusHandle, Hsla, IntoElement, KeyBinding,
    MouseButton, Pixels, ScrollHandle, SharedString, Window, actions, div, prelude::*, px,
    relative,
};

pub use list::{TabBarEvent, TabBarItem, TabList, TabSide};

use super::{ContextMenu, MenuItem, Tooltip};
use crate::{
    icon::{Icon, IconName},
    styled::{FocusRingExt, Sizable},
    theme::{ActiveTheme, Radius, Size, ui_scale},
};

/// Above and below a Raised tab, at scale 1.
const TAB_INSET: Pixels = px(5.);

actions!(
    tab_bar,
    [
        /// Activates and focuses the next tab (in the focused tab strip).
        SelectNextTab,
        /// Activates and focuses the previous tab (in the focused tab strip).
        SelectPrevTab,
        /// Activates and focuses the first tab (in the focused tab strip).
        SelectFirstTab,
        /// Activates and focuses the last tab (in the focused tab strip).
        SelectLastTab,
        /// Closes the focused tab (in the focused tab strip).
        CloseFocusedTab,
        /// Activates the next tab, wrapping around.
        ActivateNextTab,
        /// Activates the previous tab, wrapping around.
        ActivatePrevTab,
        /// Closes the active tab.
        CloseActiveTab,
        /// Activates the first tab.
        ActivateTab1,
        /// Activates the second tab.
        ActivateTab2,
        /// Activates the third tab.
        ActivateTab3,
        /// Activates the fourth tab.
        ActivateTab4,
        /// Activates the fifth tab.
        ActivateTab5,
        /// Activates the sixth tab.
        ActivateTab6,
        /// Activates the seventh tab.
        ActivateTab7,
        /// Activates the eighth tab.
        ActivateTab8,
        /// Activates the last tab.
        ActivateLastTab,
    ]
);

const STRIP_CONTEXT: &str = "TabBar";
/// The bar and its content: the switching shortcuts work wherever focus is inside.
const PANE_CONTEXT: &str = "TabPane";

pub(crate) fn init(cx: &mut App) {
    let strip = Some(STRIP_CONTEXT);
    let pane = Some(PANE_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("right", SelectNextTab, strip),
        KeyBinding::new("left", SelectPrevTab, strip),
        KeyBinding::new("home", SelectFirstTab, strip),
        KeyBinding::new("end", SelectLastTab, strip),
        KeyBinding::new("delete", CloseFocusedTab, strip),
        KeyBinding::new("backspace", CloseFocusedTab, strip),
        KeyBinding::new("ctrl-tab", ActivateNextTab, pane),
        KeyBinding::new("ctrl-shift-tab", ActivatePrevTab, pane),
        KeyBinding::new("ctrl-pagedown", ActivateNextTab, pane),
        KeyBinding::new("ctrl-pageup", ActivatePrevTab, pane),
        KeyBinding::new(secondary!("w"), CloseActiveTab, pane),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-alt-right", ActivateNextTab, pane),
        KeyBinding::new("cmd-alt-left", ActivatePrevTab, pane),
    ]);
    // ⌘1-⌘9 on macOS, Alt+1-9 elsewhere (Ctrl+digit is often taken).
    macro_rules! key {
        ($n:literal) => {
            if cfg!(target_os = "macos") {
                concat!("cmd-", $n)
            } else {
                concat!("alt-", $n)
            }
        };
    }
    cx.bind_keys([
        KeyBinding::new(key!(1), ActivateTab1, pane),
        KeyBinding::new(key!(2), ActivateTab2, pane),
        KeyBinding::new(key!(3), ActivateTab3, pane),
        KeyBinding::new(key!(4), ActivateTab4, pane),
        KeyBinding::new(key!(5), ActivateTab5, pane),
        KeyBinding::new(key!(6), ActivateTab6, pane),
        KeyBinding::new(key!(7), ActivateTab7, pane),
        KeyBinding::new(key!(8), ActivateTab8, pane),
        KeyBinding::new(key!(9), ActivateLastTab, pane),
    ]);
}

type EventHandler = Rc<dyn Fn(&TabBarEvent, &mut Window, &mut App)>;

#[derive(Default)]
struct TabBarState {
    scroll: ScrollHandle,
    scrolled_to: Option<SharedString>,
    hovered: Option<SharedString>,
    /// The tab a right-click opened the menu for (`None`: empty space).
    menu_tab: Option<SharedString>,
    handles: HashMap<SharedString, FocusHandle>,
    /**
     * Focus for the bar itself (not a tab stop): a click anywhere inside
     * that no element takes focus for lands here, so the shortcuts work
     * even when the content can't be focused.
     */
    pane: Option<FocusHandle>,
    drop_side: Option<TabSide>,
}

/// What a tab drag carries.
#[derive(Clone)]
pub(crate) struct DraggedTab {
    /// Tabs drop within their own bar, or within bars that share its `scope`.
    bar: EntityId,
    /// The drag scope of the bar it came from (see [`TabBar::drag_scope`]).
    pub(crate) scope: Option<SharedString>,
    pub(crate) id: SharedString,
    label: SharedString,
    icon: Option<IconName>,
    preview: bool,
    size: Size,
}

impl DraggedTab {
    /// Whether `bar`, taking tabs from `scope`, accepts this tab: its own, or one of the same scope.
    pub(crate) fn fits(&self, bar: EntityId, scope: Option<&SharedString>) -> bool {
        self.bar == bar || (scope.is_some() && self.scope.as_ref() == scope)
    }
}

struct TabGhost(DraggedTab);

impl Render for TabGhost {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        let tab = &self.0;
        div()
            .flex()
            .items_center()
            .gap(tab.size.gap())
            .h(tab.size.control_height())
            .px(tab.size.padding_x())
            .bg(c.background)
            .border_1()
            .border_color(c.border)
            .rounded(theme.radius(Radius::Md))
            .shadow_md()
            .opacity(0.9)
            .font_family(theme.font_family.clone())
            .text_size(tab.size.text_size())
            .text_color(c.foreground)
            .when_some(tab.icon, |this, icon| {
                this.child(
                    Icon::new(icon)
                        .size_px(tab.size.icon_size())
                        .color(c.muted_foreground),
                )
            })
            .child(
                div()
                    .when(tab.preview, Styled::italic)
                    .child(tab.label.clone()),
            )
    }
}

/**
 * A bar of open documents, like an editor's tabs (unlike [`super::Tabs`],
 * which switches between fixed sections).
 *
 * Tabs have an optional icon and muted detail text, a close button (shown
 * on the active and the hovered tab), a dot for unsaved changes, a pin for
 * pinned tabs and an italic label for a preview. They can be dragged to
 * reorder, closed with a middle click, and the strip scrolls when they
 * overflow (keeping the active tab in view). Right-click opens Close,
 * Close Others, Close to the Left/Right, Close Saved, Close All and
 * Pin/Unpin; "others", "all" and the sides leave pinned tabs open.
 *
 * The bar is controlled: it reports what the user did as a
 * [`TabBarEvent`] and the caller applies it, usually to a [`TabList`],
 * which knows the rules (pinned tabs first, one preview tab, a neighbor
 * becomes active on close).
 *
 * With [`Self::content`] the bar is drawn above the active document, and
 * the switching shortcuts work wherever focus is inside it: Ctrl+Tab and
 * Ctrl+Shift+Tab (or Ctrl+PageDown/PageUp, and ⌘⌥→/⌘⌥← on macOS),
 * ⌘1-⌘8 (Alt+1-8 elsewhere) for the nth tab and ⌘9 for the last, ⌘W to
 * close. The strip itself is one tab stop: Left/Right/Home/End switch
 * tabs, Delete closes the focused one. Clicking a tab doesn't move focus
 * out of the content.
 *
 * ```ignore
 * TabBar::new("editor-tabs")
 *     .list(&self.tabs)
 *     .on_event(cx.listener(|this, event, _, cx| {
 *         this.tabs.apply(event);
 *         cx.notify();
 *     }))
 *     .content(self.render_document(cx))
 * ```
 */
#[derive(IntoElement)]
pub struct TabBar {
    id: ElementId,
    items: Vec<TabBarItem>,
    active: Option<SharedString>,
    beside: Option<SharedString>,
    offers_beside: bool,
    left_share: f32,
    size: Size,
    drag_scope: Option<SharedString>,
    on_event: Option<EventHandler>,
    end_slot: Option<AnyElement>,
    content: Option<AnyElement>,
}

impl TabBar {
    /// Creates an empty tab bar. `id` must be unique among its siblings.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            active: None,
            beside: None,
            offers_beside: false,
            left_share: 0.5,
            size: Size::default(),
            drag_scope: None,
            on_event: None,
            end_slot: None,
            content: None,
        }
    }

    /// Sets the tabs, in order.
    #[must_use]
    pub fn items(mut self, items: impl IntoIterator<Item = TabBarItem>) -> Self {
        self.items = items.into_iter().collect();
        self
    }

    /// Sets the active tab by id.
    #[must_use]
    pub fn active(mut self, id: impl Into<SharedString>) -> Self {
        self.active = Some(id.into());
        self
    }

    /// Marks the tab shown beside the active one, in a split of the content.
    #[must_use]
    pub fn beside(mut self, id: impl Into<SharedString>) -> Self {
        self.beside = Some(id.into());
        self
    }

    /**
     * Adds "Show Beside" to a tab's menu, reported as
     * [`TabBarEvent::Beside`], and lets a tab be dropped on the content's
     * left or right, reported as [`TabBarEvent::DropBeside`].
     */
    #[must_use]
    pub fn offers_beside(mut self) -> Self {
        self.offers_beside = true;
        self
    }

    /**
     * How much of the content's width counts as its left, 0 to 1: where
     * the panes meet, for a drop to mean the pane under it. Half by default.
     */
    #[must_use]
    pub fn left_share(mut self, share: f32) -> Self {
        self.left_share = share;
        self
    }

    /// Sets the tabs and the active tab from a [`TabList`].
    #[must_use]
    pub fn list(mut self, list: &TabList) -> Self {
        self.active = list.active().cloned();
        self.items(list.items().iter().cloned())
    }

    /**
     * Lets this bar take tabs dragged from other bars with the same scope.
     * A tab dropped from elsewhere is reported as a [`TabBarEvent::Move`]
     * to the index it landed on, like a tab of this bar; the caller moves
     * it between its lists.
     */
    #[must_use]
    pub fn drag_scope(mut self, scope: impl Into<SharedString>) -> Self {
        self.drag_scope = Some(scope.into());
        self
    }

    /// Called with each [`TabBarEvent`].
    #[must_use]
    pub fn on_event(
        mut self,
        handler: impl Fn(&TabBarEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(handler));
        self
    }

    /**
     * Content at the right end of the bar, outside the scrolling tabs
     * (e.g. a "new tab" or "split" button).
     */
    #[must_use]
    pub fn end_slot(mut self, element: impl IntoElement) -> Self {
        self.end_slot = Some(element.into_any_element());
        self
    }

    /**
     * The active document, drawn under the bar. The bar then fills its
     * parent, and the tab shortcuts work while focus is in the content.
     */
    #[must_use]
    pub fn content(mut self, element: impl IntoElement) -> Self {
        self.content = Some(element.into_any_element());
        self
    }
}

impl Sizable for TabBar {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

/// Ids of the tabs a menu entry closes: unpinned tabs matching `keep`.
fn closable(items: &[TabBarItem], keep: impl Fn(usize, &TabBarItem) -> bool) -> Vec<SharedString> {
    items
        .iter()
        .enumerate()
        .filter(|(ix, item)| !item.pinned && keep(*ix, item))
        .map(|(_, item)| item.id.clone())
        .collect()
}

fn menu_items(
    items: &[TabBarItem],
    target: Option<usize>,
    offers_beside: bool,
    emit: &Emit,
) -> Vec<MenuItem> {
    let close_item = |label: &'static str, ids: Vec<SharedString>| {
        let emit = emit.clone();
        MenuItem::new(label)
            .disabled(ids.is_empty())
            .on_select(move |window, cx| emit(TabBarEvent::Close(ids.clone()), window, cx))
    };
    let mut entries = Vec::new();
    if let Some(ix) = target {
        let item = &items[ix];
        entries.push(close_item("Close", vec![item.id.clone()]));
        entries.push(close_item("Close Others", closable(items, |j, _| j != ix)));
        entries.push(close_item(
            "Close to the Left",
            closable(items, |j, _| j < ix),
        ));
        entries.push(close_item(
            "Close to the Right",
            closable(items, |j, _| j > ix),
        ));
    }
    entries.push(close_item(
        "Close Saved",
        closable(items, |_, item| !item.dirty),
    ));
    entries.push(close_item("Close All", closable(items, |_, _| true)));
    if let Some(ix) = target {
        let item = &items[ix];
        let (id, pinned) = (item.id.clone(), item.pinned);
        let pin_emit = emit.clone();
        entries.push(
            MenuItem::new(if pinned { "Unpin Tab" } else { "Pin Tab" })
                .icon(if pinned {
                    IconName::PinOff
                } else {
                    IconName::Pin
                })
                .on_select(move |window, cx| {
                    let event = TabBarEvent::Pin {
                        id: id.clone(),
                        pinned: !pinned,
                    };
                    pin_emit(event, window, cx);
                }),
        );
        if offers_beside {
            let (id, emit) = (item.id.clone(), emit.clone());
            entries.push(
                MenuItem::new("Show Beside")
                    .icon(IconName::Columns2)
                    .on_select(move |window, cx| {
                        emit(TabBarEvent::Beside(id.clone()), window, cx);
                    }),
            );
        }
        if item.preview {
            let (id, emit) = (item.id.clone(), emit.clone());
            entries.push(MenuItem::new("Keep Open").on_select(move |window, cx| {
                emit(TabBarEvent::KeepOpen(id.clone()), window, cx);
            }));
        }
    }
    entries
}

struct ContentDrop {
    state: Entity<TabBarState>,
    emit: Emit,
    bar: EntityId,
    scope: Option<SharedString>,
    left_share: f32,
}

/**
 * The content under the bar. The drop sits on this wrapper, not on an
 * overlay, which would take every other kind of drag in the content too.
 */
fn content_area(
    content: AnyElement,
    drop: Option<ContentDrop>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let area = div()
        .id("content")
        .relative()
        .flex_1()
        .min_h_0()
        .child(content);
    let Some(drop) = drop else {
        return area;
    };
    let ContentDrop {
        state,
        emit,
        bar,
        scope,
        left_share,
    } = drop;
    let hint = state
        .read(cx)
        .drop_side
        .filter(|_| cx.has_active_drag())
        .map(|side| {
            let share = match side {
                TabSide::Left => left_share,
                TabSide::Right => 1. - left_share,
            };
            let hint = div().absolute().top_0().bottom_0().w(relative(share)).bg(cx
                .theme()
                .colors
                .primary
                .opacity(0.15));
            match side {
                TabSide::Left => hint.left_0(),
                TabSide::Right => hint.right_0(),
            }
        });
    let (move_state, drop_state, drop_scope) = (state.clone(), state, scope.clone());
    area.children(hint)
        .on_drag_move::<DraggedTab>(move |event, _, cx| {
            let fits = event.drag(cx).fits(bar, scope.as_ref());
            let (pointer, bounds) = (event.event.position, event.bounds);
            let side = (fits && bounds.contains(&pointer)).then(|| {
                let at = (pointer.x - bounds.origin.x) / bounds.size.width;
                if at < left_share {
                    TabSide::Left
                } else {
                    TabSide::Right
                }
            });
            move_state.update(cx, |state, cx| {
                if state.drop_side != side {
                    state.drop_side = side;
                    cx.notify();
                }
            });
        })
        .can_drop(move |value, _, _| {
            value
                .downcast_ref::<DraggedTab>()
                .is_some_and(|tab| tab.fits(bar, drop_scope.as_ref()))
        })
        .on_drop(move |tab: &DraggedTab, window, cx| {
            let side = drop_state.update(cx, |state, cx| {
                cx.notify();
                state.drop_side.take()
            });
            if let Some(side) = side {
                let id = tab.id.clone();
                emit(TabBarEvent::DropBeside { id, side }, window, cx);
            }
        })
}

type Emit = Rc<dyn Fn(TabBarEvent, &mut Window, &mut App)>;
type IndexHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

fn edge_line(color: Hsla) -> gpui::Div {
    div().absolute().bg(color)
}

impl RenderOnce for TabBar {
    #[allow(clippy::too_many_lines)] // Tabs, their parts and the key handlers.
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        let (small_radius, dot_radius) = (theme.radius(Radius::Sm), theme.radius(Radius::Full));
        let size = self.size;
        let raised = theme.style().is_raised();
        let (bar_height, tab_radius) = (theme.bar_height(size), theme.radius(Radius::Md));
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| TabBarState::default());
        let bar = state.entity_id();
        let scope = self.drag_scope.clone();

        let ids: Rc<Vec<SharedString>> =
            Rc::new(self.items.iter().map(|item| item.id.clone()).collect());
        let count = ids.len();
        let active_ix = self
            .active
            .as_ref()
            .and_then(|active| ids.iter().position(|id| id == active));
        let (handles, pane, hovered, menu_tab, scroll, switched) = state.update(cx, |s, cx| {
            let pane = s.pane.get_or_insert_with(|| cx.focus_handle()).clone();
            s.handles.retain(|id, _| ids.contains(id));
            let handles: Vec<FocusHandle> = ids
                .iter()
                .map(|id| {
                    s.handles
                        .entry(id.clone())
                        .or_insert_with(|| cx.focus_handle())
                        .clone()
                })
                .collect();
            /*
             * Scroll a newly activated tab into view, once: after that the
             * user may scroll it away.
             */
            let switched = s.scrolled_to != self.active;
            if switched {
                if let Some(ix) = active_ix {
                    s.scroll.scroll_to_item(ix);
                }
                s.scrolled_to.clone_from(&self.active);
            }
            let menu_tab = s
                .menu_tab
                .as_ref()
                .and_then(|tab| ids.iter().position(|id| id == tab));
            (
                Rc::new(handles),
                pane,
                s.hovered.clone(),
                menu_tab,
                s.scroll.clone(),
                switched,
            )
        });

        /*
         * The active tab's top edge in the accent while focus is in the
         * pane (its content or the strip), so it shows where the keys go.
         * Whether it is reads the last frame, which a tab's content just
         * opened or brought forward wasn't in yet: one more frame then, so
         * the edge shows at once rather than at the next unrelated redraw.
         */
        let focused = pane.contains_focused(window, cx);
        if switched {
            window.on_next_frame(|window, _| window.refresh());
        }

        let emit: Emit = {
            let on_event = self.on_event.clone();
            Rc::new(move |event, window, cx| {
                if let Some(on_event) = &on_event {
                    on_event(&event, window, cx);
                }
            })
        };
        let activate: IndexHandler = {
            let (ids, emit) = (ids.clone(), emit.clone());
            Rc::new(move |ix, window, cx| emit(TabBarEvent::Activate(ids[ix].clone()), window, cx))
        };
        // Strip navigation also moves focus, like a radio group.
        let select: IndexHandler = {
            let (handles, activate) = (handles.clone(), activate.clone());
            Rc::new(move |ix, window, cx| {
                window.focus(&handles[ix], cx);
                activate(ix, window, cx);
            })
        };
        let cycle = move |forward: bool| match (count, active_ix) {
            (0, _) => None,
            (_, None) => Some(0),
            (_, Some(ix)) if forward => Some((ix + 1) % count),
            (_, Some(ix)) => Some((ix + count - 1) % count),
        };

        let menu = menu_items(&self.items, menu_tab, self.offers_beside, &emit);
        let beside = self.beside.clone();
        let content_emit = emit.clone();
        let tabs = self.items.into_iter().enumerate().map(|(ix, item)| {
            let active = Some(ix) == active_ix;
            let is_beside = beside.as_ref() == Some(&item.id);
            let hovered = hovered.as_ref() == Some(&item.id);
            let fg = if active || is_beside || hovered {
                c.foreground
            } else {
                c.muted_foreground
            };
            let id = item.id.clone();

            /*
             * Separators and the bottom line are separate 1px lines (a GPUI
             * border has one color for all sides). Each line between two
             * tabs belongs to one of them, so none is drawn twice: left of
             * the active tab a tab draws its left edge, right of it its
             * right edge, and the active tab both. The active tab has no
             * bottom line, so it opens into the content below.
             */
            let before_active = active_ix.is_none_or(|a| ix <= a);
            let after_active = active_ix.is_some_and(|a| ix >= a) || ix + 1 == count;
            let lines = if raised {
                [None, None, None, None]
            } else {
                [
                    (ix > 0 && before_active)
                        .then(|| edge_line(c.border).left_0().top_0().bottom_0().w(px(1.))),
                    after_active
                        .then(|| edge_line(c.border).right_0().top_0().bottom_0().w(px(1.))),
                    (!active).then(|| edge_line(c.border).left_0().right_0().bottom_0().h(px(1.))),
                    (active && focused)
                        .then(|| edge_line(c.primary).left_0().right_0().top_0().h(px(2.))),
                ]
            };

            let trailing = if item.pinned {
                let (id, emit) = (id.clone(), emit.clone());
                div()
                    .id("unpin")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .rounded(small_radius)
                    .hover(|s| s.bg(c.ghost_hover))
                    .tooltip(Tooltip::text("Unpin"))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        let event = TabBarEvent::Pin {
                            id: id.clone(),
                            pinned: false,
                        };
                        emit(event, window, cx);
                    })
                    .child(Icon::new(IconName::Pin).size_px(px(12.)).color(fg))
                    .into_any_element()
            } else if item.dirty && !hovered {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .child(div().size(px(6.)).rounded(dot_radius).bg(fg))
                    .into_any_element()
            } else {
                let (id, emit) = (id.clone(), emit.clone());
                div()
                    .id("close")
                    .debug_selector({
                        let id = id.clone();
                        move || format!("close-{id}")
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .rounded(small_radius)
                    .hover(|s| s.bg(c.ghost_hover))
                    // Keeps the tab from activating or starting a drag.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        emit(TabBarEvent::Close(vec![id.clone()]), window, cx);
                    })
                    .child(
                        Icon::new(IconName::X)
                            .size_px(px(12.))
                            // Hidden, not removed, so the width stays put.
                            .color(if active || hovered {
                                fg
                            } else {
                                gpui::transparent_black()
                            }),
                    )
                    .into_any_element()
            };

            let dragged = DraggedTab {
                bar,
                scope: scope.clone(),
                id: id.clone(),
                label: item.label.clone(),
                icon: item.icon,
                preview: item.preview,
                size,
            };
            let hover_state = state.clone();
            let hover_id = id.clone();
            let (down_emit, middle_emit, click_emit, drop_emit) =
                (emit.clone(), emit.clone(), emit.clone(), emit.clone());
            let (down_id, middle_id, click_id) = (id.clone(), id.clone(), id.clone());
            let (down_handles, down_pane) = (handles.clone(), pane.clone());
            let preview = item.preview;
            let selector_id = id.clone();
            let tab = div()
                .id((ElementId::from("tab"), id.clone()))
                .debug_selector(move || format!("tab-{selector_id}"))
                .track_focus(&handles[ix].clone().tab_stop(active))
                .flex()
                .items_center()
                .gap(size.gap())
                .h_full()
                .when(raised, |this| this.rounded(tab_radius))
                .pl(size.padding_x())
                .pr(size.padding_x() - px(4.))
                .border_1()
                .border_color(if raised && active {
                    if focused { c.ring } else { c.input }
                } else {
                    gpui::transparent_black()
                })
                .when(raised && (active || is_beside), |this| {
                    this.bg(c.background)
                })
                .when(raised && hovered && !active, |this| this.bg(c.ghost_hover))
                .focus_ring(cx)
                .text_size(size.text_size())
                .text_color(fg)
                .cursor_pointer()
                .when_some(item.tooltip, |this, tooltip| {
                    this.tooltip(Tooltip::text(tooltip))
                })
                .on_hover(move |hovered, _, cx| {
                    hover_state.update(cx, |s, cx| {
                        if *hovered {
                            s.hovered = Some(hover_id.clone());
                        } else if s.hovered.as_ref() == Some(&hover_id) {
                            s.hovered = None;
                        }
                        cx.notify();
                    });
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    /*
                     * Leave focus in the content (or, if focus is outside
                     * the bar, give it to the bar so the shortcuts work),
                     * unless the keyboard is already in the strip: then it
                     * follows the click.
                     */
                    if !down_handles.iter().any(|h| h.is_focused(window)) {
                        if !down_pane.contains_focused(window, cx) {
                            window.focus(&down_pane, cx);
                        }
                        window.prevent_default();
                    }
                    down_emit(TabBarEvent::Activate(down_id.clone()), window, cx);
                })
                .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                    middle_emit(TabBarEvent::Close(vec![middle_id.clone()]), window, cx);
                })
                .on_click(move |event, window, cx| {
                    if preview && event.standard_click() && event.click_count() == 2 {
                        click_emit(TabBarEvent::KeepOpen(click_id.clone()), window, cx);
                    }
                })
                .on_drag(dragged, |tab, _, _, cx| cx.new(|_| TabGhost(tab.clone())))
                .drag_over::<DraggedTab>({
                    let scope = scope.clone();
                    move |style, tab, _, _| {
                        if tab.fits(bar, scope.as_ref()) {
                            style.bg(c.element_active)
                        } else {
                            style
                        }
                    }
                })
                .can_drop({
                    let scope = scope.clone();
                    move |value, _, _| {
                        value
                            .downcast_ref::<DraggedTab>()
                            .is_some_and(|tab| tab.fits(bar, scope.as_ref()))
                    }
                })
                .on_drop(move |tab: &DraggedTab, window, cx| {
                    let event = TabBarEvent::Move {
                        id: tab.id.clone(),
                        to: ix,
                    };
                    drop_emit(event, window, cx);
                })
                .when_some(item.icon, |this, icon| {
                    this.child(Icon::new(icon).size_px(size.icon_size()).color(fg))
                })
                .child(
                    div()
                        .whitespace_nowrap()
                        .when(item.preview, Styled::italic)
                        .child(item.label),
                )
                .when_some(item.detail, |this, detail| {
                    this.child(
                        div()
                            .whitespace_nowrap()
                            .text_color(c.muted_foreground)
                            .child(detail),
                    )
                })
                .child(trailing);

            div()
                .relative()
                .flex_none()
                .h_full()
                .when((active || is_beside) && !raised, |this| {
                    this.bg(c.background)
                })
                .when(raised, |this| this.py(TAB_INSET * ui_scale()).pr(px(2.)))
                .children(lines.into_iter().flatten())
                .child(tab)
        });

        // Empty space after the tabs: dropping there moves a tab to the end.
        let drop_emit = emit.clone();
        let filler = div()
            .id("filler")
            .flex_1()
            .min_w(px(32.))
            .h_full()
            .when(!raised, |this| this.border_b_1().border_color(c.border))
            .drag_over::<DraggedTab>({
                let scope = scope.clone();
                move |style, tab, _, _| {
                    if tab.fits(bar, scope.as_ref()) {
                        style.bg(c.element_active)
                    } else {
                        style
                    }
                }
            })
            .can_drop({
                let scope = scope.clone();
                move |value, _, _| {
                    value
                        .downcast_ref::<DraggedTab>()
                        .is_some_and(|tab| tab.fits(bar, scope.as_ref()))
                }
            })
            .on_drop(move |tab: &DraggedTab, window, cx| {
                /*
                 * A tab of this bar leaves a place behind, so the last index is
                 * one lower than for a tab coming from another bar.
                 */
                let to = if tab.bar == bar {
                    count.saturating_sub(1)
                } else {
                    count
                };
                let event = TabBarEvent::Move {
                    id: tab.id.clone(),
                    to,
                };
                drop_emit(event, window, cx);
            });

        let wheel_scroll = scroll.clone();
        let strip = div()
            .id("tabs")
            .key_context(STRIP_CONTEXT)
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_x_scroll()
            .when(raised, |this| {
                this.pl(px(6.)).border_b_1().border_color(c.border)
            })
            .track_scroll(&scroll)
            /*
             * A vertical wheel scrolls the tabs sideways; keep it here
             * while they can scroll.
             */
            .on_scroll(move |_, _, cx| {
                if wheel_scroll.max_offset().x > px(0.) {
                    cx.stop_propagation();
                }
            })
            .children(tabs)
            .child(filler);

        let menu_state = state.clone();
        let bar_row = ContextMenu::new("menu")
            .items(menu)
            .on_open(move |_, _, cx| {
                menu_state.update(cx, |s, _| s.menu_tab.clone_from(&s.hovered));
            })
            .child(
                div()
                    .flex()
                    .w_full()
                    .h(bar_height)
                    .bg(c.panel)
                    .child(strip)
                    .when_some(self.end_slot, |this, end| {
                        this.child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap_1()
                                .px_1()
                                .h_full()
                                .border_b_1()
                                .when(!raised, gpui::Styled::border_l_1)
                                .border_color(c.border)
                                .child(end),
                        )
                    }),
            );

        let (next, prev) = (cycle, cycle);
        let (act_next, act_prev, act_nth) = (activate.clone(), activate.clone(), activate.clone());
        let (sel_next, sel_prev, sel_first, sel_last) =
            (select.clone(), select.clone(), select.clone(), select);
        let (close_emit, close_focused_emit) = (emit.clone(), emit);
        let (close_ids, focused_ids, focused_handles) = (ids.clone(), ids.clone(), handles.clone());
        let nth = move |ix: usize, window: &mut Window, cx: &mut App| {
            if ix < count {
                act_nth(ix, window, cx);
            }
        };
        let nth = Rc::new(nth);
        let nth_action = |n: usize| {
            let nth = nth.clone();
            move |window: &mut Window, cx: &mut App| nth(n, window, cx)
        };
        let (n1, n2, n3, n4) = (nth_action(0), nth_action(1), nth_action(2), nth_action(3));
        let (n5, n6, n7, n8) = (nth_action(4), nth_action(5), nth_action(6), nth_action(7));
        let last = nth_action(count.saturating_sub(1));

        /*
         * Handlers sit on the root: actions only reach the focus path, and
         * both the strip and the content are under it.
         */
        div()
            .id(self.id)
            .key_context(PANE_CONTEXT)
            .track_focus(&pane)
            .flex()
            .flex_col()
            .map(|this| {
                if self.content.is_some() {
                    this.size_full()
                } else {
                    this.w_full()
                }
            })
            .child(bar_row)
            .when_some(self.content, |this, content| {
                this.child(content_area(
                    content,
                    self.offers_beside.then_some(ContentDrop {
                        state: state.clone(),
                        emit: content_emit,
                        bar,
                        scope: scope.clone(),
                        left_share: self.left_share,
                    }),
                    cx,
                ))
            })
            .on_action(move |_: &ActivateNextTab, window, cx| {
                if let Some(ix) = next(true) {
                    act_next(ix, window, cx);
                }
            })
            .on_action(move |_: &ActivatePrevTab, window, cx| {
                if let Some(ix) = prev(false) {
                    act_prev(ix, window, cx);
                }
            })
            .on_action(move |_: &SelectNextTab, window, cx| {
                if let Some(ix) = cycle(true) {
                    sel_next(ix, window, cx);
                }
            })
            .on_action(move |_: &SelectPrevTab, window, cx| {
                if let Some(ix) = cycle(false) {
                    sel_prev(ix, window, cx);
                }
            })
            .on_action(move |_: &SelectFirstTab, window, cx| {
                if count > 0 {
                    sel_first(0, window, cx);
                }
            })
            .on_action(move |_: &SelectLastTab, window, cx| {
                if count > 0 {
                    sel_last(count - 1, window, cx);
                }
            })
            .on_action(move |_: &CloseActiveTab, window, cx| {
                match active_ix {
                    Some(ix) => {
                        close_emit(TabBarEvent::Close(vec![close_ids[ix].clone()]), window, cx);
                    }
                    /*
                     * No tab to close: the key goes on, to whatever closes
                     * the window.
                     */
                    None => cx.propagate(),
                }
            })
            .on_action(move |_: &CloseFocusedTab, window, cx| {
                let Some(ix) = focused_handles.iter().position(|h| h.is_focused(window)) else {
                    return;
                };
                /*
                 * Focus the tab that will become active (the next one, or
                 * else the previous), so the keyboard stays in the strip.
                 */
                let neighbor = if ix + 1 < count {
                    Some(ix + 1)
                } else {
                    ix.checked_sub(1)
                };
                if let Some(neighbor) = neighbor {
                    window.focus(&focused_handles[neighbor], cx);
                }
                let event = TabBarEvent::Close(vec![focused_ids[ix].clone()]);
                close_focused_emit(event, window, cx);
            })
            .on_action(move |_: &ActivateTab1, window, cx| n1(window, cx))
            .on_action(move |_: &ActivateTab2, window, cx| n2(window, cx))
            .on_action(move |_: &ActivateTab3, window, cx| n3(window, cx))
            .on_action(move |_: &ActivateTab4, window, cx| n4(window, cx))
            .on_action(move |_: &ActivateTab5, window, cx| n5(window, cx))
            .on_action(move |_: &ActivateTab6, window, cx| n6(window, cx))
            .on_action(move |_: &ActivateTab7, window, cx| n7(window, cx))
            .on_action(move |_: &ActivateTab8, window, cx| n8(window, cx))
            .on_action(move |_: &ActivateLastTab, window, cx| last(window, cx))
    }
}

#[cfg(test)]
mod tests;
