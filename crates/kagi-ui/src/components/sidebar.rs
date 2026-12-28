//! Sidebar: app navigation down one side of a window.

use std::{collections::HashMap, rc::Rc};

use gpui::{
    AnyElement, App, ClickEvent, ElementId, FocusHandle, FontWeight, IntoElement, KeyBinding,
    Pixels, SharedString, Window, actions, div, prelude::*, px,
};

use super::{ScrollArea, Tooltip};
use crate::styled::RowStateExt;
use crate::{
    icon::{Icon, IconName},
    styled::{DISABLED_OPACITY, Disableable, FocusRingExt, Sizable},
    theme::{ActiveTheme, Radius, Size},
};

actions!(
    sidebar,
    [NextRow, PrevRow, FirstRow, LastRow, ExpandRow, CollapseRow]
);

const KEY_CONTEXT: &str = "Sidebar";
/// Default width while expanded.
pub const SIDEBAR_WIDTH: Pixels = px(240.);
const PAD: Pixels = px(8.);

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", NextRow, ctx),
        KeyBinding::new("up", PrevRow, ctx),
        KeyBinding::new("home", FirstRow, ctx),
        KeyBinding::new("end", LastRow, ctx),
        KeyBinding::new("right", ExpandRow, ctx),
        KeyBinding::new("left", CollapseRow, ctx),
    ]);
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/**
 * Which window edge a [`Sidebar`] sits on; the border goes on the other
 * side.
 */
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SidebarSide {
    /// Left edge (border on the right).
    #[default]
    Left,
    /// Right edge (border on the left).
    Right,
}

/**
 * A navigation entry of a [`Sidebar`]. An item with [`Self::children`]
 * expands and collapses; it starts open when [`Self::default_open`] is set
 * or one of its descendants is active.
 */
pub struct SidebarItem {
    id: SharedString,
    label: SharedString,
    icon: Option<IconName>,
    active: bool,
    disabled: bool,
    suffix: Option<AnyElement>,
    on_click: Option<ClickHandler>,
    children: Vec<SidebarItem>,
    default_open: bool,
}

impl SidebarItem {
    /// Creates an item. `id` must be unique within the sidebar.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            active: false,
            disabled: false,
            suffix: None,
            on_click: None,
            children: Vec::new(),
            default_open: false,
        }
    }

    /// Sets the leading icon (the only thing shown while collapsed).
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Marks the item as the current page.
    #[must_use]
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Shows muted text at the end of the row, like a count.
    #[must_use]
    pub fn badge(self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        self.suffix(Badge(text))
    }

    /// Shows any element at the end of the row.
    #[must_use]
    pub fn suffix(mut self, suffix: impl IntoElement) -> Self {
        self.suffix = Some(suffix.into_any_element());
        self
    }

    /**
     * Called on click, Enter or Space. An item with children also opens
     * or closes.
     */
    #[must_use]
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Adds a nested item.
    #[must_use]
    pub fn child(mut self, child: SidebarItem) -> Self {
        self.children.push(child);
        self
    }

    /// Adds nested items.
    #[must_use]
    pub fn children(mut self, children: impl IntoIterator<Item = SidebarItem>) -> Self {
        self.children.extend(children);
        self
    }

    /// Opens the nested items on first render.
    #[must_use]
    pub fn default_open(mut self, open: bool) -> Self {
        self.default_open = open;
        self
    }

    fn has_active(&self) -> bool {
        self.active || self.children.iter().any(Self::has_active)
    }
}

impl Disableable for SidebarItem {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/**
 * A labeled run of [`SidebarItem`]s. A collapsible group's label is a row
 * of its own that opens and closes it.
 */
pub struct SidebarGroup {
    label: Option<SharedString>,
    items: Vec<SidebarItem>,
    collapsible: bool,
    default_open: bool,
}

impl SidebarGroup {
    /// A group under `label`.
    #[must_use]
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: Some(label.into()),
            items: Vec::new(),
            collapsible: false,
            default_open: true,
        }
    }

    /// A group without a label.
    #[must_use]
    pub fn unlabeled() -> Self {
        Self {
            label: None,
            ..Self::new("")
        }
    }

    /// Adds an item.
    #[must_use]
    pub fn item(mut self, item: SidebarItem) -> Self {
        self.items.push(item);
        self
    }

    /// Adds items.
    #[must_use]
    pub fn items(mut self, items: impl IntoIterator<Item = SidebarItem>) -> Self {
        self.items.extend(items);
        self
    }

    /// Lets the label open and close the group.
    #[must_use]
    pub fn collapsible(mut self, collapsible: bool) -> Self {
        self.collapsible = collapsible;
        self
    }

    /// Whether a collapsible group starts open (default `true`).
    #[must_use]
    pub fn default_open(mut self, open: bool) -> Self {
        self.default_open = open;
        self
    }
}

/// Overrides of the open defaults, kept per sidebar with `use_keyed_state`.
#[derive(Default)]
struct SidebarState {
    groups: HashMap<usize, bool>,
    items: HashMap<SharedString, bool>,
}

/**
 * App navigation: an optional header, groups of items that scroll, and an
 * optional footer. Stateless; the caller marks the active item, and owns
 * `collapsed`, which shrinks it to a rail of icons (labels become
 * tooltips; nested items and group labels are hidden).
 *
 * Keyboard: the sidebar is one tab stop (the active item, or the first).
 * Up/Down move between rows, Home/End jump to the ends, Right opens an
 * item or group (or moves into it), Left closes it (or moves to its
 * parent), Enter or Space clicks.
 *
 * ```ignore
 * Sidebar::new("nav")
 *     .header(Label::new("Acme"))
 *     .group(
 *         SidebarGroup::new("Workspace")
 *             .item(SidebarItem::new("inbox", "Inbox").icon(IconName::Mail).badge("12").active(true))
 *             .item(SidebarItem::new("settings", "Settings").icon(IconName::Settings)
 *                 .child(SidebarItem::new("profile", "Profile"))),
 *     )
 *     .collapsed(self.collapsed)
 * ```
 */
#[derive(IntoElement)]
pub struct Sidebar {
    id: ElementId,
    header: Option<AnyElement>,
    footer: Option<AnyElement>,
    groups: Vec<SidebarGroup>,
    content: Option<AnyElement>,
    collapsed: bool,
    side: SidebarSide,
    width: Pixels,
    fluid: bool,
    border: bool,
    size: Size,
}

impl Sidebar {
    /// Creates an empty sidebar.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            header: None,
            footer: None,
            groups: Vec::new(),
            content: None,
            collapsed: false,
            side: SidebarSide::Left,
            width: SIDEBAR_WIDTH,
            fluid: false,
            border: true,
            size: Size::default(),
        }
    }

    /// Content above the items (a logo, a search field). It doesn't scroll.
    #[must_use]
    pub fn header(mut self, header: impl IntoElement) -> Self {
        self.header = Some(header.into_any_element());
        self
    }

    /// Content below the items (the signed-in user). It doesn't scroll.
    #[must_use]
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    /// Adds a group.
    #[must_use]
    pub fn group(mut self, group: SidebarGroup) -> Self {
        self.groups.push(group);
        self
    }

    /// Adds groups.
    #[must_use]
    pub fn groups(mut self, groups: impl IntoIterator<Item = SidebarGroup>) -> Self {
        self.groups.extend(groups);
        self
    }

    /**
     * Content that fills the space between the header and the footer and
     * brings its own scrolling, such as a virtualized [`super::Tree`] of
     * thousands of rows. It goes below the groups, without the sidebar's
     * padding or scroll area. The caller decides what it shows while
     * [`Self::collapsed`].
     */
    #[must_use]
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Shows only icons, in a narrow rail.
    #[must_use]
    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    /// Sets the window edge.
    #[must_use]
    pub fn side(mut self, side: SidebarSide) -> Self {
        self.side = side;
        self
    }

    /// Sets the expanded width (default [`SIDEBAR_WIDTH`]).
    #[must_use]
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /**
     * Fills its container's width instead of [`Self::width`], e.g. inside
     * a resizable panel that sets the width.
     */
    #[must_use]
    pub fn fluid(mut self, fluid: bool) -> Self {
        self.fluid = fluid;
        self
    }

    /**
     * Draws the border on the inner edge (on by default). Turn it off when
     * the container already draws one, like a resizable panel's divider.
     */
    #[must_use]
    pub fn border(mut self, border: bool) -> Self {
        self.border = border;
        self
    }

    /// Width of the collapsed rail for rows of `size`.
    #[must_use]
    pub fn collapsed_width(size: Size) -> Pixels {
        size.control_height() + PAD * 2. + px(1.)
    }
}

impl Sizable for Sidebar {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

enum RowKind {
    Group {
        ix: usize,
        label: SharedString,
    },
    Item {
        item: SidebarItem,
        /// A descendant is active (shown on the parent while collapsed).
        contains_active: bool,
    },
}

struct Row {
    kind: RowKind,
    key: SharedString,
    depth: usize,
    parent: Option<usize>,
    expandable: bool,
    open: bool,
    disabled: bool,
}

struct RowNav {
    handle: FocusHandle,
    target: OpenTarget,
    open: bool,
    enabled: bool,
}

#[derive(Clone)]
enum OpenTarget {
    Group(usize),
    Item(SharedString),
}

/// A group's label row (if it takes focus) comes first.
struct GroupRows {
    label: Option<SharedString>,
    rows: Vec<Row>,
}

fn flatten(
    items: Vec<SidebarItem>,
    depth: usize,
    parent: Option<usize>,
    collapsed: bool,
    state: &SidebarState,
    rows: &mut Vec<Row>,
    offset: usize,
) {
    for mut item in items {
        let children = std::mem::take(&mut item.children);
        let expandable = !collapsed && !children.is_empty();
        let contains_active = children.iter().any(SidebarItem::has_active);
        let open = expandable
            && state
                .items
                .get(&item.id)
                .copied()
                .unwrap_or(item.default_open || contains_active);
        let index = offset + rows.len();
        rows.push(Row {
            key: format!("item-{}", item.id).into(),
            depth,
            parent,
            expandable,
            open,
            disabled: item.disabled,
            kind: RowKind::Item {
                item,
                contains_active,
            },
        });
        if open {
            flatten(
                children,
                depth + 1,
                Some(index),
                collapsed,
                state,
                rows,
                offset,
            );
        }
    }
}

#[derive(IntoElement)]
struct Badge(SharedString);

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex_none()
            .text_size(cx.theme().metrics.font_size_sm)
            .text_color(cx.theme().colors.muted_foreground)
            .child(self.0)
    }
}

impl RenderOnce for Sidebar {
    #[allow(clippy::too_many_lines)] // Rows, their styling and key handlers.
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            ElementId::NamedChild(self.id.clone().into(), "state".into()),
            cx,
            |_, _| SidebarState::default(),
        );
        let collapsed = self.collapsed;
        let size = self.size;

        let mut groups: Vec<GroupRows> = Vec::new();
        let mut count = 0;
        for (gix, group) in self.groups.into_iter().enumerate() {
            let mut rows = Vec::new();
            let has_label_row = !collapsed && group.collapsible && group.label.is_some();
            let open = !has_label_row
                || state
                    .read(cx)
                    .groups
                    .get(&gix)
                    .copied()
                    .unwrap_or(group.default_open);
            if has_label_row {
                rows.push(Row {
                    kind: RowKind::Group {
                        ix: gix,
                        label: group.label.clone().unwrap_or_default(),
                    },
                    key: format!("group-{gix}").into(),
                    depth: 0,
                    parent: None,
                    expandable: true,
                    open,
                    disabled: false,
                });
            }
            if open {
                let parent = has_label_row.then_some(count);
                flatten(
                    group.items,
                    0,
                    parent,
                    collapsed,
                    state.read(cx),
                    &mut rows,
                    count,
                );
            }
            count += rows.len();
            groups.push(GroupRows {
                label: (!has_label_row && !collapsed)
                    .then_some(group.label)
                    .flatten(),
                rows,
            });
        }

        let nav: Rc<Vec<RowNav>> = Rc::new(
            groups
                .iter()
                .flat_map(|g| g.rows.iter())
                .map(|row| RowNav {
                    handle: window
                        .use_keyed_state(
                            ElementId::NamedChild(self.id.clone().into(), row.key.clone()),
                            cx,
                            |_, cx| cx.focus_handle(),
                        )
                        .read(cx)
                        .clone(),
                    target: match &row.kind {
                        RowKind::Group { ix, .. } => OpenTarget::Group(*ix),
                        RowKind::Item { item, .. } => OpenTarget::Item(item.id.clone()),
                    },
                    open: row.open,
                    enabled: !row.disabled,
                })
                .collect(),
        );

        /*
         * One tab stop: the focused row, else the active item, else the
         * first enabled row.
         */
        let active_row =
            groups
                .iter()
                .flat_map(|g| g.rows.iter())
                .position(|row| match &row.kind {
                    RowKind::Item {
                        item,
                        contains_active,
                    } => item.active || (*contains_active && !row.open),
                    RowKind::Group { .. } => false,
                });
        let tab_stop = nav
            .iter()
            .position(|row| row.handle.is_focused(window))
            .or(active_row.filter(|&ix| nav[ix].enabled))
            .or_else(|| nav.iter().position(|row| row.enabled));

        // Opens or closes a row; `None` flips it.
        let set_open = {
            let (nav, state) = (nav.clone(), state.clone());
            Rc::new(move |ix: usize, open: Option<bool>, cx: &mut App| {
                let row = &nav[ix];
                let open = open.unwrap_or(!row.open);
                state.update(cx, |state, cx| {
                    match &row.target {
                        OpenTarget::Group(gix) => state.groups.insert(*gix, open),
                        OpenTarget::Item(id) => state.items.insert(id.clone(), open),
                    };
                    cx.notify();
                });
            })
        };
        let focus = {
            let nav = nav.clone();
            Rc::new(move |ix: usize, window: &mut Window, cx: &mut App| {
                window.focus(&nav[ix].handle, cx);
            })
        };
        // The nearest enabled row from `from` in a direction; no wrapping.
        let step = {
            let (nav, focus) = (nav.clone(), focus.clone());
            Rc::new(
                move |from: usize, forward: bool, window: &mut Window, cx: &mut App| {
                    let next = if forward {
                        (from + 1..nav.len()).find(|&ix| nav[ix].enabled)
                    } else {
                        (0..from).rev().find(|&ix| nav[ix].enabled)
                    };
                    if let Some(ix) = next {
                        focus(ix, window, cx);
                    }
                },
            )
        };

        let c = cx.theme().colors;
        let radius = cx.theme().radius(Radius::Md);
        let row_height = size.control_height();
        let font_size_sm = cx.theme().metrics.font_size_sm;
        let row_count = nav.len();

        let mut ix = 0;
        let rendered_groups = groups.into_iter().map(|group| {
            // Apart, so a hovered row doesn't run into the active one; nested rows sit flush for their guides.
            let nested = group.rows.iter().any(|row| row.depth > 0);
            let rows = group.rows.into_iter().map(|row| {
                let this_ix = ix;
                ix += 1;
                let handle = nav[this_ix].handle.clone();
                let expandable = row.expandable;
                let open = row.open;
                let enabled = !row.disabled;
                let (next, prev) = (step.clone(), step.clone());
                let (to_first, to_last) = (focus.clone(), focus.clone());
                let (ends_first, ends_last) = (nav.clone(), nav.clone());
                let (focus, focus_parent) = (focus.clone(), focus.clone());
                let (expand, collapse, click_open) =
                    (set_open.clone(), set_open.clone(), set_open.clone());
                let parent = row.parent;
                let chevron = expandable.then(|| {
                    Icon::new(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size_px(px(12.))
                    .color(c.muted_foreground)
                });

                let base = div()
                    .id(row.key.clone())
                    .track_focus(&handle.tab_stop(tab_stop == Some(this_ix)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(size.gap())
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .rounded(radius)
                    .focus_ring(cx)
                    .on_action(move |_: &NextRow, window, cx| next(this_ix, true, window, cx))
                    .on_action(move |_: &PrevRow, window, cx| prev(this_ix, false, window, cx))
                    .on_action(move |_: &FirstRow, window, cx| {
                        if let Some(ix) = ends_first.iter().position(|row| row.enabled) {
                            to_first(ix, window, cx);
                        }
                    })
                    .on_action(move |_: &LastRow, window, cx| {
                        if let Some(ix) = ends_last.iter().rposition(|row| row.enabled) {
                            to_last(ix, window, cx);
                        }
                    })
                    .on_action(move |_: &ExpandRow, window, cx| {
                        if !expandable {
                            return;
                        }
                        if open {
                            // Into the first child, which is the next row.
                            if this_ix + 1 < row_count {
                                focus(this_ix + 1, window, cx);
                            }
                        } else {
                            expand(this_ix, Some(true), cx);
                        }
                    })
                    .on_action(move |_: &CollapseRow, window, cx| {
                        if expandable && open {
                            collapse(this_ix, Some(false), cx);
                        } else if let Some(parent) = parent {
                            focus_parent(parent, window, cx);
                        }
                    });

                match row.kind {
                    RowKind::Group { label, .. } => base
                        .h(px(28.))
                        .px(PAD)
                        .justify_between()
                        .text_size(font_size_sm)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c.muted_foreground)
                        .cursor_pointer()
                        .hover(move |s| s.text_color(c.foreground))
                        .child(label)
                        .children(chevron)
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            click_open(this_ix, None, cx);
                        })
                        .into_any_element(),
                    RowKind::Item {
                        item,
                        contains_active,
                    } => {
                        let highlighted = item.active || (collapsed && contains_active);
                        let on_click = item.on_click;
                        let icon = item.icon.map(|icon| Icon::new(icon).with_size(size));
                        let row_el = base
                            .h(row_height)
                            .text_size(size.text_size())
                            .map(|this| {
                                if collapsed {
                                    this.w(row_height).justify_center()
                                } else {
                                    this.w_full().px(PAD - px(1.))
                                }
                            })
                            .row_state_unless(!enabled, highlighted, &c)
                            .when(highlighted, |this| this.font_weight(FontWeight::MEDIUM))
                            .when(!highlighted, |this| this.text_color(c.foreground))
                            .when(!enabled, |this| this.opacity(DISABLED_OPACITY))
                            .when(enabled, |this| {
                                this.cursor_pointer().on_click(move |event, window, cx| {
                                    cx.stop_propagation();
                                    if expandable {
                                        click_open(this_ix, None, cx);
                                    }
                                    if let Some(on_click) = &on_click {
                                        on_click(event, window, cx);
                                    }
                                })
                            })
                            .map(|this| {
                                if collapsed {
                                    let label = item.label.clone();
                                    this.tooltip(Tooltip::text(label)).child(icon.map_or_else(
                                        || {
                                            // No icon: the label's first letter.
                                            let letter: String =
                                                item.label.chars().take(1).collect();
                                            div().child(letter).into_any_element()
                                        },
                                        IntoElement::into_any_element,
                                    ))
                                } else {
                                    this.children(icon)
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .child(item.label),
                                        )
                                        .children(item.suffix)
                                        .children(chevron)
                                }
                            });
                        /*
                         * Each level of nesting adds a guide line: the first
                         * under the top-level item's icon, deeper ones under
                         * the parent's label. Rows of one level sit flush, so
                         * their guides join into one line.
                         */
                        (1..=row.depth)
                            .rev()
                            .fold(row_el.into_any_element(), |el, level| {
                                let indent = if level == 1 {
                                    PAD + size.icon_size() / 2. - px(1.)
                                } else {
                                    PAD
                                };
                                div()
                                    .ml(indent)
                                    .pl(px(6.))
                                    .border_l_1()
                                    .border_color(c.border)
                                    .child(el)
                                    .into_any_element()
                            })
                    }
                }
            });
            let rows: Vec<AnyElement> = rows.collect();
            div()
                .flex()
                .flex_col()
                .when(!nested, gpui::Styled::gap_0p5)
                .when(collapsed, gpui::Styled::items_center)
                .children(group.label.map(|label| {
                    div()
                        .flex()
                        .items_center()
                        .h(px(28.))
                        .px(PAD)
                        .text_size(font_size_sm)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c.muted_foreground)
                        .child(label)
                }))
                .children(rows)
        });
        let rendered_groups: Vec<_> = rendered_groups.collect();

        let width = if collapsed {
            Some(Self::collapsed_width(size))
        } else {
            (!self.fluid).then_some(self.width)
        };
        let has_groups = !rendered_groups.is_empty();
        let groups = div()
            .flex()
            .flex_col()
            .gap_4()
            .p(PAD)
            .children(rendered_groups);
        div()
            .id(self.id)
            .key_context(KEY_CONTEXT)
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .map(|this| match width {
                Some(width) => this.w(width),
                None => this.w_full(),
            })
            .bg(c.panel)
            .text_color(c.foreground)
            .when(self.border, |this| match self.side {
                SidebarSide::Left => this.border_r_1(),
                SidebarSide::Right => this.border_l_1(),
            })
            .border_color(c.border)
            .children(self.header.map(|header| {
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .p(PAD)
                    .when(collapsed, gpui::Styled::items_center)
                    .child(header)
            }))
            .map(|this| match self.content {
                // The groups (if any) sit above; the content scrolls itself.
                Some(content) => this
                    .when(has_groups, |this| this.child(groups))
                    .child(div().flex_1().min_h_0().child(content)),
                None => this.child(
                    ScrollArea::new("sidebar-body")
                        .flex_1()
                        .min_h_0()
                        .child(groups),
                ),
            })
            .children(self.footer.map(|footer| {
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .p(PAD)
                    .when(collapsed, gpui::Styled::items_center)
                    .child(footer)
            }))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        Context, KeyUpEvent, Keystroke, Modifiers, Render, TestAppContext, VisualTestContext, div,
        point,
    };

    use super::*;

    struct Nav {
        active: SharedString,
    }

    impl Nav {
        fn item(&self, id: &'static str, cx: &mut Context<Self>) -> SidebarItem {
            SidebarItem::new(id, id)
                .active(self.active == id)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.active = id.into();
                    cx.notify();
                }))
        }
    }

    impl Render for Nav {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().debug_selector(|| "nav".into()).size_full().child(
                Sidebar::new("nav").group(
                    SidebarGroup::new("Group")
                        .item(self.item("a", cx))
                        .item(self.item("b", cx).child(self.item("b1", cx)))
                        .item(self.item("c", cx).disabled(true))
                        .item(self.item("d", cx)),
                ),
            )
        }
    }

    /// GPUI turns Enter into a click on key up.
    fn tap(cx: &mut VisualTestContext, key: &'static str) {
        cx.simulate_keystrokes(key);
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).expect("valid keystroke"),
        });
    }

    fn active(view: &gpui::Entity<Nav>, cx: &mut VisualTestContext) -> SharedString {
        view.read_with(cx, |view, _| view.active.clone())
    }

    struct Panel;

    impl Render for Panel {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().flex().size_full().child(
                div().w(px(320.)).h_full().child(
                    Sidebar::new("panel")
                        .fluid(true)
                        .border(false)
                        .header(div().h(px(20.)).child("Schema"))
                        .content(
                            div()
                                .debug_selector(|| "content".into())
                                .size_full()
                                .child("rows"),
                        ),
                ),
            )
        }
    }

    #[gpui::test]
    fn content_fills_a_fluid_sidebar_under_its_header(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_view, cx) = cx.add_window_view(|_, _| Panel);
        cx.run_until_parked();
        let content = cx.debug_bounds("content").expect("content rendered");
        assert_eq!(content.size.width, px(320.));
        assert!(content.top() >= px(20.), "below the header: {content:?}");
        assert!(
            content.size.height > px(100.),
            "fills the height: {content:?}"
        );
    }

    #[gpui::test]
    fn arrows_walk_rows_open_items_and_skip_disabled(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (view, cx) = cx.add_window_view(|_, _| Nav { active: "".into() });
        cx.run_until_parked();

        let bounds = cx.debug_bounds("nav").expect("sidebar rendered");
        cx.simulate_click(
            point(bounds.left() + px(40.), bounds.top() + px(56.)),
            Modifiers::default(),
        );
        assert_eq!(active(&view, cx), "a");

        cx.simulate_keystrokes("down right right");
        tap(cx, "enter");
        assert_eq!(active(&view, cx), "b1");

        cx.simulate_keystrokes("left left down");
        tap(cx, "enter");
        assert_eq!(active(&view, cx), "d");
        cx.simulate_keystrokes("home");
        tap(cx, "enter");
        assert_eq!(active(&view, cx), "a");
    }
}
