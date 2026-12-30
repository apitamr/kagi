/*!
 * Tree: nested items that open and close, with keyboard navigation,
 * selection and optional checkboxes.
 */

mod columns;
mod model;
mod moves;

use std::{
    collections::HashSet,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    HighlightStyle, IntoElement, KeyBinding, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent,
    Pixels, Point, Render, SharedString, StyledText, Subscription, Window, actions, canvas, div,
    prelude::*, px,
};

pub use self::columns::TreeColumn;
pub use self::model::CheckState;
use self::model::{Forest, Row};
use super::{
    ContextMenu, InputEvent, TextInput, VirtualList, VirtualListScrollHandle,
    button::spinner,
    dnd::{DragSourceExt, DropPlace, DropZoneExt, drop_line, zone},
    menu::menu_panel,
};
use crate::edit::SelectAll;
use crate::{
    icon::{Icon, IconName},
    overlay::{PopupAlign, PopupState, render_layer},
    styled::{DISABLED_OPACITY, Sizable},
    theme::{ActiveTheme, LabelColor, Radius, Size},
};

actions!(
    tree,
    [
        /// Moves to the next visible item.
        SelectNext,
        /// Moves to the previous visible item.
        SelectPrev,
        /// Moves to the first item.
        SelectFirst,
        /// Moves to the last visible item.
        SelectLast,
        /// Moves a page down.
        SelectPageDown,
        /// Moves a page up.
        SelectPageUp,
        /// Extends the selection to the next item (multi-select).
        ExtendNext,
        /// Extends the selection to the previous item (multi-select).
        ExtendPrev,
        /// Opens the item, or moves to its first child when it is open.
        ExpandOrEnter,
        /// Closes the item, or moves to its parent when it is closed.
        CollapseOrParent,
        /// Confirms the item (and opens or closes it if it has children).
        Confirm,
        /// Toggles the item's checkbox, or its selection in multi-select.
        ToggleItem,
        /// Clears the selection.
        ClearSelection,
        /// Renames the current item in place.
        Rename
    ]
);

/// Between a Raised row and the tree's edges.
const PILL_INSET: f32 = 6.;
const KEY_CONTEXT: &str = "Tree";
/// Horizontal step per nesting level; also the chevron's column.
const INDENT: f32 = 16.;
const PADDING: f32 = 4.;
const ACCENT_STRIPE: f32 = 3.;
const ACCENT_TINT: f32 = 0.14;
const PAGE_ROWS: isize = 10;
const TYPEAHEAD_TIMEOUT: Duration = Duration::from_millis(800);

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, ctx),
        KeyBinding::new("up", SelectPrev, ctx),
        KeyBinding::new("home", SelectFirst, ctx),
        KeyBinding::new("end", SelectLast, ctx),
        KeyBinding::new("pagedown", SelectPageDown, ctx),
        KeyBinding::new("pageup", SelectPageUp, ctx),
        KeyBinding::new("shift-down", ExtendNext, ctx),
        KeyBinding::new("shift-up", ExtendPrev, ctx),
        KeyBinding::new(secondary!("a"), SelectAll, ctx),
        KeyBinding::new("right", ExpandOrEnter, ctx),
        KeyBinding::new("left", CollapseOrParent, ctx),
        KeyBinding::new("enter", Confirm, ctx),
        KeyBinding::new("space", ToggleItem, ctx),
        KeyBinding::new("escape", ClearSelection, ctx),
        KeyBinding::new("f2", Rename, ctx),
    ]);
}

/**
 * One item of a [`Tree`], with its children. Ids must be unique across
 * the whole tree: expansion, selection and checks are kept by id.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Independent switches.
pub struct TreeItem {
    id: SharedString,
    label: SharedString,
    icon: Option<IconName>,
    open_icon: Option<IconName>,
    icon_color: Option<LabelColor>,
    image: Option<SharedString>,
    dot: Option<LabelColor>,
    accent: Option<LabelColor>,
    detail: Option<SharedString>,
    cells: Rc<[SharedString]>,
    children: Vec<TreeItem>,
    lazy: bool,
    disabled: bool,
    flagged: bool,
    strong: bool,
    quiet: bool,
    heading: bool,
    menu_button: bool,
    alert: bool,
    skip_filter: bool,
}

impl TreeItem {
    /// An item with an id (unique in the tree) and a label.
    #[must_use]
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            open_icon: None,
            icon_color: None,
            image: None,
            dot: None,
            accent: None,
            detail: None,
            cells: Rc::default(),
            children: Vec::new(),
            lazy: false,
            disabled: false,
            flagged: false,
            strong: false,
            quiet: false,
            heading: false,
            menu_button: false,
            alert: false,
            skip_filter: false,
        }
    }

    /// Draws the label muted: something listed but not open.
    #[must_use]
    pub fn quiet(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }

    /// A heading over its children: a small, muted label that stays quiet when picked.
    #[must_use]
    pub fn heading(mut self) -> Self {
        self.heading = true;
        self
    }

    /// A button at the row's end, while it is hovered or selected, that opens the context menu.
    #[must_use]
    pub fn menu_button(mut self) -> Self {
        self.menu_button = true;
        self
    }

    /// Marks that something went wrong with it, with a warning sign at the row's end.
    #[must_use]
    pub fn alert(mut self, alert: bool) -> Self {
        self.alert = alert;
        self
    }

    /// An icon before the label.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The icon shown instead while the item is open (a folder that opens).
    #[must_use]
    pub fn open_icon(mut self, icon: IconName) -> Self {
        self.open_icon = Some(icon);
        self
    }

    /**
     * Draws the icon in a label hue instead of the muted color, so kinds
     * of item tell apart at a glance. A selected row keeps that hue.
     */
    #[must_use]
    pub fn icon_color(mut self, color: LabelColor) -> Self {
        self.icon_color = Some(color);
        self
    }

    /**
     * An image (an asset path) in place of the icon: a logo, an avatar.
     * Drawn a size up from the icons, as a picture loses its detail sooner.
     */
    #[must_use]
    pub fn image(mut self, path: impl Into<SharedString>) -> Self {
        self.image = Some(path.into());
        self
    }

    /// A small dot in a label hue after the label, for a live state.
    #[must_use]
    pub fn dot(mut self, color: LabelColor) -> Self {
        self.dot = Some(color);
        self
    }

    /**
     * Marks the item and everything under it in a label hue a user picked:
     * a stripe down their left edge and, in the Console style, a faint
     * tint behind them. A descendant with its own accent keeps it.
     */
    #[must_use]
    pub fn accent(mut self, color: LabelColor) -> Self {
        self.accent = Some(color);
        self
    }

    /// Muted text at the end of the row (a count, a size, a status).
    #[must_use]
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /**
     * The text of the columns after the tree column ([`Tree::columns`]);
     * missing cells are blank.
     */
    #[must_use]
    pub fn cells<T: Into<SharedString>>(mut self, cells: impl IntoIterator<Item = T>) -> Self {
        self.cells = cells.into_iter().map(Into::into).collect();
        self
    }

    /**
     * Never matches the tree's filter; still shown under a matching
     * ancestor that is open.
     */
    #[must_use]
    pub fn skip_filter(mut self) -> Self {
        self.skip_filter = true;
        self
    }

    /// Draws the label bold, to mark the item that is current elsewhere.
    #[must_use]
    pub fn strong(mut self, strong: bool) -> Self {
        self.strong = strong;
        self
    }

    /**
     * Draws the item's label and cells in the destructive color. A
     * selected row keeps its own.
     */
    #[must_use]
    pub fn flagged(mut self, flagged: bool) -> Self {
        self.flagged = flagged;
        self
    }

    /// Adds a child.
    #[must_use]
    pub fn child(mut self, child: TreeItem) -> Self {
        self.children.push(child);
        self
    }

    /// Adds children.
    #[must_use]
    pub fn children(mut self, children: impl IntoIterator<Item = TreeItem>) -> Self {
        self.children.extend(children);
        self
    }

    /**
     * Marks the item as having children that load on demand: it shows a
     * chevron, and opening it emits [`TreeEvent::LoadChildren`] (with a
     * spinner in the row) until [`Tree::set_children`] supplies them.
     */
    #[must_use]
    pub fn lazy(mut self) -> Self {
        self.lazy = true;
        self
    }

    /**
     * Disables the item: it can't be selected or checked, and the keys
     * skip it. It can still open and close.
     */
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The id.
    #[must_use]
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// The label.
    #[must_use]
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// The detail text.
    #[must_use]
    pub fn detail_text(&self) -> Option<&SharedString> {
        self.detail.as_ref()
    }

    /// The text of cell `n` (column `n + 1`), if the item has one.
    #[must_use]
    pub fn cell_text(&self, n: usize) -> Option<&SharedString> {
        self.cells.get(n)
    }

    /// The hue the row is marked in (see [`Self::accent`]).
    #[must_use]
    pub fn accent_color(&self) -> Option<LabelColor> {
        self.accent
    }

    /// Whether the label is drawn bold (see [`Self::strong`]).
    #[must_use]
    pub fn is_strong(&self) -> bool {
        self.strong
    }

    /// Whether the item is flagged (see [`Self::flagged`]).
    #[must_use]
    pub fn is_flagged(&self) -> bool {
        self.flagged
    }

    /// The item's children.
    #[must_use]
    pub fn child_items(&self) -> &[TreeItem] {
        &self.children
    }

    /// Whether the item is disabled.
    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }
}

/// Emitted by [`Tree`]. Ids are [`TreeItem`] ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeEvent {
    /**
     * The current item (the keyboard cursor, and the selection in
     * single-select mode) moved to this item.
     */
    Select(SharedString),
    /// The selection changed (multi-select); read it with [`Tree::selected_ids`].
    SelectionChange,
    /// An item was chosen: Enter, or a double-click.
    Confirm(SharedString),
    /// An item opened.
    Expand(SharedString),
    /// An item closed.
    Collapse(SharedString),
    /**
     * A lazy item opened for the first time: answer with
     * [`Tree::set_children`].
     */
    LoadChildren(SharedString),
    /**
     * A checkbox was toggled on this item (its descendants follow); read
     * the result with [`Tree::checked_ids`].
     */
    Check {
        /// The item clicked or toggled with Space.
        id: SharedString,
        /// Its new state.
        checked: bool,
    },
    /**
     * The user renamed an item in place (F2 or [`Tree::start_rename`]).
     * The tree already shows the new label; save it.
     */
    Rename {
        /// The item.
        id: SharedString,
        /// Its new label.
        label: SharedString,
    },
    /**
     * The user dragged an item to a new place ([`Tree::draggable`]). The
     * tree already shows it there; read the result with [`Tree::to_items`].
     */
    Move {
        /// The item that moved, with everything under it.
        id: SharedString,
        /// The item it was dropped on.
        target: SharedString,
        /// Where, relative to `target`.
        place: DropPlace,
    },
}

struct Renaming {
    id: SharedString,
    input: gpui::Entity<TextInput>,
    _subscription: gpui::Subscription,
}

#[derive(Clone)]
struct TreeDrag {
    tree: gpui::EntityId,
    id: SharedString,
    label: SharedString,
}

type MenuBuilder = Rc<dyn Fn(ContextMenu, &TreeItem, &mut Window, &mut App) -> ContextMenu>;
type DragRule = Rc<dyn Fn(&str) -> bool>;
type DropRule = Rc<dyn Fn(&str, &str, DropPlace) -> bool>;

/// A tree of nested items; only the visible rows render. Stateful: create
/// with `cx.new` and place it in a container with a bounded height.
///
/// Keys: Up/Down, Home/End and PageUp/PageDown move; Right opens an item
/// (or moves to its first child), Left closes it (or moves to its parent);
/// Enter confirms; typing a label's first letters jumps to it. With
/// [`Tree::multi_select`], Shift/Cmd-click (Ctrl elsewhere) and
/// Shift+Up/Down extend the selection, Space toggles an item and Cmd+A
/// selects every visible item. With [`Tree::checkable`], Space toggles the
/// row's tri-state checkbox.
///
/// ```ignore
/// let tree = cx.new(|cx| {
///     Tree::new(cx).items(vec![
///         TreeItem::new("src", "src").icon(IconName::Folder).open_icon(IconName::FolderOpen)
///             .child(TreeItem::new("src/main.rs", "main.rs").icon(IconName::File)),
///     ])
/// });
/// cx.subscribe(&tree, |this, tree, event: &TreeEvent, cx| { /* ... */ }).detach();
/// ```
#[allow(clippy::struct_excessive_bools)] // Independent switches.
pub struct Tree {
    focus_handle: FocusHandle,
    /// Made on the first render, which has the window.
    focus_watch: Option<[Subscription; 2]>,
    forest: Forest,
    rows: Vec<Row>,
    expanded: HashSet<SharedString>,
    selected: HashSet<SharedString>,
    cursor: Option<SharedString>,
    anchor: Option<SharedString>,
    checked: HashSet<SharedString>,
    filter: Option<String>,
    multi_select: bool,
    checkable: bool,
    confirm_toggles: bool,
    indent_guides: bool,
    focus_ring: bool,
    sticky_scroll: bool,
    /// The top visible row the pinned rows were built for.
    sticky_top: usize,
    draggable: bool,
    can_drag: Option<DragRule>,
    can_drop: Option<DropRule>,
    drop_target: Option<(SharedString, DropPlace)>,
    renaming: Option<Renaming>,
    size: Size,
    columns: Vec<TreeColumn>,
    empty_text: SharedString,
    hovered: Option<usize>,
    typeahead: String,
    typed_at: Option<Instant>,
    scroll_handle: VirtualListScrollHandle,
    menu_build: Option<MenuBuilder>,
    menu_state: gpui::Entity<PopupState>,
    menu_target: Option<SharedString>,
}

impl Tree {
    /// Creates an empty tree.
    #[must_use]
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            focus_watch: None,
            forest: Forest::default(),
            rows: Vec::new(),
            expanded: HashSet::new(),
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            checked: HashSet::new(),
            filter: None,
            multi_select: false,
            checkable: false,
            confirm_toggles: true,
            indent_guides: true,
            focus_ring: true,
            sticky_scroll: true,
            sticky_top: 0,
            draggable: false,
            can_drag: None,
            can_drop: None,
            drop_target: None,
            renaming: None,
            size: Size::default(),
            columns: Vec::new(),
            empty_text: "No items.".into(),
            hovered: None,
            typeahead: String::new(),
            typed_at: None,
            scroll_handle: VirtualListScrollHandle::new(),
            menu_build: None,
            menu_state: {
                let state = cx.new(PopupState::new);
                cx.observe(&state, |_, _, cx| cx.notify()).detach();
                state
            },
            menu_target: None,
        }
    }

    /**
     * Shows the tree as a table under a header row: the first column holds
     * the tree, the others the items' [`TreeItem::cells`], clipped.
     */
    #[must_use]
    pub fn columns(mut self, columns: Vec<TreeColumn>) -> Self {
        self.columns = columns;
        self
    }

    /// Sets the initial items (builder form of [`Self::set_items`]).
    #[must_use]
    pub fn items(mut self, items: Vec<TreeItem>) -> Self {
        self.forest = Forest::new(items);
        self.refresh();
        self
    }

    /// Opens these items at the start.
    #[must_use]
    pub fn default_expanded(
        mut self,
        ids: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        self.expanded.extend(ids.into_iter().map(Into::into));
        self.refresh();
        self
    }

    /// Allows selecting several items (see the type docs for the gestures).
    #[must_use]
    pub fn multi_select(mut self, multi: bool) -> Self {
        self.multi_select = multi;
        self
    }

    /**
     * Whether Enter or a double-click also opens or closes the item, as
     * well as confirming it (on by default).
     */
    #[must_use]
    pub fn confirm_toggles(mut self, confirm_toggles: bool) -> Self {
        self.confirm_toggles = confirm_toggles;
        self
    }

    /// Shows a tri-state checkbox on every row.
    #[must_use]
    pub fn checkable(mut self, checkable: bool) -> Self {
        self.checkable = checkable;
        self
    }

    /**
     * Outlines the keyboard cursor's row while the tree has focus (on by
     * default).
     */
    #[must_use]
    pub fn focus_ring(mut self, show: bool) -> Self {
        self.focus_ring = show;
        self
    }

    /// Draws a vertical guide per nesting level (default on).
    #[must_use]
    pub fn indent_guides(mut self, show: bool) -> Self {
        self.indent_guides = show;
        self
    }

    /**
     * Keeps the ancestors of the top visible row pinned at the top while
     * scrolling (default on).
     */
    #[must_use]
    pub fn sticky_scroll(mut self, sticky: bool) -> Self {
        self.sticky_scroll = sticky;
        self
    }

    /**
     * Lets the user move items by dragging their rows. The tree applies the
     * move and sends [`TreeEvent::Move`]. Off while a filter is set;
     * [`Self::can_drag`] and [`Self::can_drop`] narrow it.
     */
    #[must_use]
    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    /**
     * Which items a [`Self::draggable`] tree lets the user drag, by id
     * (default all but disabled ones).
     */
    #[must_use]
    pub fn can_drag(mut self, rule: impl Fn(&str) -> bool + 'static) -> Self {
        self.can_drag = Some(Rc::new(rule));
        self
    }

    /**
     * Where a dragged item may land: `rule(moving, target, place)`, asked
     * on top of the tree's own rules (never into itself or an unloaded
     * folder); default anywhere.
     */
    #[must_use]
    pub fn can_drop(mut self, rule: impl Fn(&str, &str, DropPlace) -> bool + 'static) -> Self {
        self.can_drop = Some(Rc::new(rule));
        self
    }

    /**
     * Text shown when there are no items, or none match the filter
     * (default "No items.").
     */
    #[must_use]
    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    /**
     * Adds a right-click menu to the rows. `build` adds items for the
     * clicked item, which becomes current first; it runs on every render
     * while the menu is open.
     */
    #[must_use]
    pub fn context_menu(
        mut self,
        build: impl Fn(ContextMenu, &TreeItem, &mut Window, &mut App) -> ContextMenu + 'static,
    ) -> Self {
        self.menu_build = Some(Rc::new(build));
        self
    }

    /// The items as they are now, with their children.
    #[must_use]
    pub fn to_items(&self) -> Vec<TreeItem> {
        self.forest.to_items()
    }

    /**
     * Moves item `id` (with its children) to `place` of item `target`, as
     * a drag would. Returns whether anything moved; see [`TreeEvent::Move`].
     */
    pub fn move_item(
        &mut self,
        id: &str,
        target: &str,
        place: DropPlace,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut items = self.forest.to_items();
        if !moves::move_item(&mut items, id, target, place) {
            return false;
        }
        self.forest = Forest::new(items);
        if place == DropPlace::Into {
            self.expanded.insert(target.to_string().into());
        }
        self.prune();
        self.refresh();
        cx.emit(TreeEvent::Move {
            id: id.to_string().into(),
            target: target.to_string().into(),
            place,
        });
        cx.notify();
        true
    }

    /**
     * Replaces the items. Open, selected and checked items stay so when
     * their ids are still there.
     */
    pub fn set_items(&mut self, items: Vec<TreeItem>, cx: &mut Context<Self>) {
        self.set_items_open(items, [], cx);
    }

    /// Replaces the items as [`Self::set_items`] does, opening `open` with them.
    pub fn set_items_open(
        &mut self,
        items: Vec<TreeItem>,
        open: impl IntoIterator<Item = String>,
        cx: &mut Context<Self>,
    ) {
        self.forest = Forest::new(items);
        self.expanded.extend(open.into_iter().map(Into::into));
        self.prune();
        self.refresh();
        cx.notify();
    }

    /**
     * Supplies (or replaces) the children of item `id`, e.g. after a
     * [`TreeEvent::LoadChildren`]. If the item was checked, its new
     * children start checked. Returns whether the item exists.
     */
    pub fn set_children(
        &mut self,
        id: &str,
        children: Vec<TreeItem>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ix) = self.forest.find(id) else {
            return false;
        };
        let was_checked =
            self.checkable && self.forest.check_states(&self.checked)[ix] == CheckState::Checked;
        let mut items = std::mem::take(&mut self.forest).into_items();
        replace_children(&mut items, id, children);
        self.forest = Forest::new(items);
        if was_checked && let Some(ix) = self.forest.find(id) {
            self.checked.remove(id);
            self.forest.set_checked(ix, true, &mut self.checked);
        }
        self.prune();
        self.refresh();
        cx.notify();
        true
    }

    /**
     * Edits the item's label in place: Enter or leaving the box keeps it
     * ([`TreeEvent::Rename`]), Escape or an empty or unchanged name cancels.
     * Returns whether the item exists and can be renamed (not disabled).
     */
    pub fn start_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.forest.find(id) else {
            return false;
        };
        let item = &self.forest.nodes[ix].item;
        if item.disabled {
            return false;
        }
        let label = item.label.clone();
        let size = self.size;
        let input = cx.new(|cx| TextInput::new(window, cx).default_text(label.clone()));
        input.update(cx, |input, cx| {
            input.set_embedded();
            input.set_size(size);
            input.set_selection(0..label.len(), cx);
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            if matches!(event, InputEvent::Submit(_) | InputEvent::Blur) {
                let text = input.read(cx).text().clone();
                this.finish_rename(Some(text), window, cx);
            }
        });
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.renaming = Some(Renaming {
            id: item.id.clone(),
            input,
            _subscription: subscription,
        });
        cx.notify();
        true
    }

    fn finish_rename(
        &mut self,
        text: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        window.focus(&self.focus_handle, cx);
        let label: Option<SharedString> = text
            .map(|t| t.trim().to_string().into())
            .filter(|t: &SharedString| !t.is_empty());
        if let (Some(label), Some(ix)) = (label, self.forest.find(&renaming.id)) {
            let node = &mut self.forest.nodes[ix];
            if node.item.label != label {
                node.item.label = label.clone();
                cx.emit(TreeEvent::Rename {
                    id: renaming.id,
                    label,
                });
            }
        }
        cx.notify();
    }

    fn on_rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.cursor.clone() {
            self.start_rename(&id, window, cx);
        }
    }

    fn allowed(&self, moving: &str, target: &str, place: DropPlace) -> bool {
        let (Some(from), Some(to)) = (self.forest.find(moving), self.forest.find(target)) else {
            return false;
        };
        let inside_itself = self.forest.subtree(from).contains(&to);
        let unloaded = place == DropPlace::Into && self.forest.nodes[to].unloaded();
        let refused = self
            .can_drop
            .as_ref()
            .is_some_and(|rule| !rule(moving, target, place));
        !inside_itself && !unloaded && !refused
    }

    /**
     * Filters the tree to labels containing `query` (ignoring case) and the
     * items holding them, which open; an empty query clears it.
     */
    pub fn set_filter(&mut self, query: &str, cx: &mut Context<Self>) {
        let query = query.trim().to_lowercase();
        self.filter = (!query.is_empty()).then_some(query);
        self.refresh();
        if let Some(row) = self.cursor_row() {
            self.scroll_handle.scroll_to_item(row);
        }
        cx.notify();
    }

    /// The ids of the rows shown, top to bottom.
    #[must_use]
    pub fn visible_ids(&self) -> Vec<SharedString> {
        self.rows
            .iter()
            .map(|row| self.forest.nodes[row.node].item.id.clone())
            .collect()
    }

    /// The item with this id, without its children ([`Self::child_ids`]).
    #[must_use]
    pub fn item(&self, id: &str) -> Option<&TreeItem> {
        self.forest.find(id).map(|ix| &self.forest.nodes[ix].item)
    }

    /// The ids of an item's children.
    #[must_use]
    pub fn child_ids(&self, id: &str) -> Vec<SharedString> {
        self.forest.find(id).map_or_else(Vec::new, |ix| {
            self.forest.nodes[ix]
                .children
                .iter()
                .map(|&c| self.forest.nodes[c].item.id.clone())
                .collect()
        })
    }

    /**
     * The current item: the keyboard cursor, and the selection in
     * single-select mode.
     */
    #[must_use]
    pub fn current_id(&self) -> Option<&SharedString> {
        self.cursor.as_ref()
    }

    /// The selected items, in tree order.
    #[must_use]
    pub fn selected_ids(&self) -> Vec<SharedString> {
        self.ids_where(|id| self.selected.contains(id))
    }

    /**
     * The checked items, in tree order: checked leaves and the parents all
     * of whose leaves are checked.
     */
    #[must_use]
    pub fn checked_ids(&self) -> Vec<SharedString> {
        let states = self.forest.check_states(&self.checked);
        self.forest
            .nodes
            .iter()
            .zip(states)
            .filter(|(_, state)| *state == CheckState::Checked)
            .map(|(node, _)| node.item.id.clone())
            .collect()
    }

    /// An item's check state, or `None` if there's no such item.
    #[must_use]
    pub fn check_state(&self, id: &str) -> Option<CheckState> {
        let ix = self.forest.find(id)?;
        Some(self.forest.check_states(&self.checked)[ix])
    }

    /// Checks or unchecks an item and everything under it.
    pub fn set_checked(&mut self, id: &str, checked: bool, cx: &mut Context<Self>) {
        if let Some(ix) = self.forest.find(id) {
            self.forest.set_checked(ix, checked, &mut self.checked);
            cx.notify();
        }
    }

    /// Whether an item is open.
    #[must_use]
    pub fn is_expanded(&self, id: &str) -> bool {
        self.expanded.contains(id)
    }

    /// Opens or closes an item.
    pub fn set_expanded(&mut self, id: &str, open: bool, cx: &mut Context<Self>) {
        if let Some(ix) = self.forest.find(id) {
            self.expand_node(ix, open, cx);
        }
    }

    /// Opens every item that has children (lazy ones stay closed).
    pub fn expand_all(&mut self, cx: &mut Context<Self>) {
        for node in &self.forest.nodes {
            if !node.children.is_empty() {
                self.expanded.insert(node.item.id.clone());
            }
        }
        self.refresh();
        cx.notify();
    }

    /// Closes every item.
    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.clear();
        self.refresh();
        if self.cursor.is_some() && self.cursor_row().is_none() {
            let root = self
                .cursor
                .as_deref()
                .and_then(|id| self.forest.find(id))
                .map(|ix| self.forest.ancestors(ix).last().unwrap_or(ix));
            if let Some(row) = root.and_then(|ix| self.row_of(ix)) {
                self.move_to(row, false, false, cx);
            }
        }
        cx.notify();
    }

    /**
     * Makes item `id` current (and selected), opening its ancestors and
     * scrolling it into view. Returns whether it exists and is enabled.
     */
    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.forest.find(id) else {
            return false;
        };
        let ancestors: Vec<usize> = self.forest.ancestors(ix).collect();
        for a in ancestors {
            self.expanded.insert(self.forest.nodes[a].item.id.clone());
        }
        self.refresh();
        match self.row_of(ix) {
            Some(row) if !self.forest.nodes[ix].item.disabled => {
                self.move_to(row, false, false, cx);
                true
            }
            _ => false,
        }
    }

    /// Clears the selection and the current item.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        let had = !self.selected.is_empty();
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        if had && self.multi_select {
            cx.emit(TreeEvent::SelectionChange);
        }
        cx.notify();
    }

    fn ids_where(&self, keep: impl Fn(&SharedString) -> bool) -> Vec<SharedString> {
        self.forest
            .nodes
            .iter()
            .map(|n| &n.item.id)
            .filter(|id| keep(id))
            .cloned()
            .collect()
    }

    fn prune(&mut self) {
        let forest = &self.forest;
        self.selected.retain(|id| forest.find(id).is_some());
        self.checked.retain(|id| forest.find(id).is_some());
        self.expanded.retain(|id| forest.find(id).is_some());
        for slot in [&mut self.cursor, &mut self.anchor, &mut self.menu_target] {
            if slot.as_deref().is_some_and(|id| forest.find(id).is_none()) {
                *slot = None;
            }
        }
    }

    fn refresh(&mut self) {
        self.rows = self.forest.rows(&self.expanded, self.filter.as_deref());
        self.hovered = None;
    }

    fn row_of(&self, node: usize) -> Option<usize> {
        self.rows.iter().position(|r| r.node == node)
    }

    fn cursor_row(&self) -> Option<usize> {
        let ix = self.forest.find(self.cursor.as_deref()?)?;
        self.row_of(ix)
    }

    fn row_disabled(&self, row: usize) -> bool {
        self.forest.nodes[self.rows[row].node].item.disabled
    }

    fn expand_node(&mut self, ix: usize, open: bool, cx: &mut Context<Self>) {
        let node = &self.forest.nodes[ix];
        if !node.expandable() {
            return;
        }
        let id = node.item.id.clone();
        let unloaded = node.unloaded();
        let changed = if open {
            self.expanded.insert(id.clone())
        } else {
            self.expanded.remove(&id)
        };
        if !changed {
            return;
        }
        self.refresh();
        if open {
            cx.emit(TreeEvent::Expand(id.clone()));
            if unloaded {
                cx.emit(TreeEvent::LoadChildren(id));
            }
        } else {
            cx.emit(TreeEvent::Collapse(id));
            if self.cursor.is_some()
                && self.cursor_row().is_none()
                && let Some(row) = self.row_of(ix)
            {
                self.move_to(row, false, false, cx);
            }
        }
        cx.notify();
    }

    /**
     * Makes row `row` current. `extend` selects the range from the anchor,
     * `toggle` flips the row's selection (both only in multi-select).
     */
    fn move_to(&mut self, row: usize, extend: bool, toggle: bool, cx: &mut Context<Self>) {
        if row >= self.rows.len() || self.row_disabled(row) {
            return;
        }
        let id = self.forest.nodes[self.rows[row].node].item.id.clone();
        let extend = extend && self.multi_select;
        let toggle = toggle && self.multi_select;
        let before = self.selected.clone();

        if extend
            && let Some(anchor) = self
                .anchor
                .as_deref()
                .and_then(|a| self.forest.find(a))
                .and_then(|a| self.row_of(a))
        {
            let (from, to) = (anchor.min(row), anchor.max(row));
            self.selected = (from..=to)
                .filter(|&r| !self.row_disabled(r))
                .map(|r| self.forest.nodes[self.rows[r].node].item.id.clone())
                .collect();
        } else if toggle {
            if !self.selected.remove(&id) {
                self.selected.insert(id.clone());
            }
            self.anchor = Some(id.clone());
        } else {
            self.selected = HashSet::from([id.clone()]);
            self.anchor = Some(id.clone());
        }

        self.scroll_handle.scroll_to_item(row);
        if self.cursor.as_ref() != Some(&id) {
            self.cursor = Some(id.clone());
            cx.emit(TreeEvent::Select(id));
        }
        if self.multi_select && self.selected != before {
            cx.emit(TreeEvent::SelectionChange);
        }
        cx.notify();
    }

    /// With no current row, down starts at the top and up at the bottom.
    fn step(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        let target = match self.cursor_row() {
            Some(row) => row.saturating_add_signed(delta).min(last),
            None if delta > 0 => 0,
            None => last,
        };
        // Look past disabled rows in the direction of travel, then back.
        let forward: Box<dyn Iterator<Item = usize>> = if delta > 0 {
            Box::new(target..=last)
        } else {
            Box::new((0..=target).rev())
        };
        let found = forward
            .into_iter()
            .find(|&r| !self.row_disabled(r))
            .or_else(|| {
                if delta > 0 {
                    (0..target).rev().find(|&r| !self.row_disabled(r))
                } else {
                    (target + 1..=last).find(|&r| !self.row_disabled(r))
                }
            });
        if let Some(row) = found {
            self.move_to(row, extend, false, cx);
        }
    }

    fn toggle_check(&mut self, ix: usize, cx: &mut Context<Self>) {
        let node = &self.forest.nodes[ix];
        if node.item.disabled {
            return;
        }
        let id = node.item.id.clone();
        let on = self.forest.check_states(&self.checked)[ix] != CheckState::Checked;
        self.forest.set_checked(ix, on, &mut self.checked);
        cx.emit(TreeEvent::Check { id, checked: on });
        cx.notify();
    }

    fn activate(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(r) = self.rows.get(row) else {
            return;
        };
        let (ix, expanded) = (r.node, r.expanded);
        let id = self.forest.nodes[ix].item.id.clone();
        cx.emit(TreeEvent::Confirm(id));
        if self.confirm_toggles {
            self.expand_node(ix, !expanded, cx);
        }
    }

    fn on_select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, false, cx);
    }

    fn on_select_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, false, cx);
    }

    fn on_select_first(&mut self, _: &SelectFirst, _: &mut Window, cx: &mut Context<Self>) {
        self.cursor = None;
        self.step(1, false, cx);
    }

    fn on_select_last(&mut self, _: &SelectLast, _: &mut Window, cx: &mut Context<Self>) {
        self.cursor = None;
        self.step(-1, false, cx);
    }

    fn on_page_down(&mut self, _: &SelectPageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.step(PAGE_ROWS, false, cx);
    }

    fn on_page_up(&mut self, _: &SelectPageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-PAGE_ROWS, false, cx);
    }

    fn on_extend_next(&mut self, _: &ExtendNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, true, cx);
    }

    fn on_extend_prev(&mut self, _: &ExtendPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, true, cx);
    }

    fn on_select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multi_select {
            cx.propagate();
            return;
        }
        let all: HashSet<SharedString> = (0..self.rows.len())
            .filter(|&r| !self.row_disabled(r))
            .map(|r| self.forest.nodes[self.rows[r].node].item.id.clone())
            .collect();
        if all != self.selected {
            self.selected = all;
            cx.emit(TreeEvent::SelectionChange);
            cx.notify();
        }
    }

    fn on_expand(&mut self, _: &ExpandOrEnter, _: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.cursor_row() else {
            self.step(1, false, cx);
            return;
        };
        let r = &self.rows[row];
        if !r.expanded {
            self.expand_node(r.node, true, cx);
        } else if self
            .rows
            .get(row + 1)
            .is_some_and(|next| self.forest.nodes[next.node].parent == Some(r.node))
        {
            self.move_to(row + 1, false, false, cx);
        }
    }

    fn on_collapse(&mut self, _: &CollapseOrParent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.cursor_row() else {
            return;
        };
        let r = &self.rows[row];
        if r.expanded {
            self.expand_node(r.node, false, cx);
        } else if let Some(parent) = self.forest.nodes[r.node].parent
            && let Some(parent_row) = self.row_of(parent)
        {
            self.move_to(parent_row, false, false, cx);
        }
    }

    fn on_confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.cursor_row() {
            self.activate(row, cx);
        }
    }

    fn on_toggle(&mut self, _: &ToggleItem, _: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.cursor_row() else {
            return;
        };
        if self.checkable {
            self.toggle_check(self.rows[row].node, cx);
        } else if self.multi_select {
            self.move_to(row, false, true, cx);
        } else {
            cx.propagate();
        }
    }

    fn on_clear(&mut self, _: &ClearSelection, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() && self.cursor.is_none() {
            cx.propagate();
            return;
        }
        self.clear_selection(cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.is_some() {
            return;
        }
        let keystroke = &event.keystroke;
        let m = keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        let Some(typed) = keystroke.key_char.as_ref().filter(|text| {
            !text.is_empty() && !text.chars().any(|c| c.is_control() || c.is_whitespace())
        }) else {
            return;
        };
        // The executor's clock, so tests can advance it.
        let now = cx.background_executor().now();
        if self.typed_at.is_none_or(|at| now - at > TYPEAHEAD_TIMEOUT) {
            self.typeahead.clear();
        }
        self.typed_at = Some(now);
        self.typeahead.push_str(&typed.to_lowercase());

        let n = self.rows.len();
        /*
         * A fresh search starts after the current row, so repeating a letter
         * cycles through the items starting with it.
         */
        let start = self.cursor_row().map_or(0, |row| {
            if self.typeahead.chars().count() == 1 {
                row + 1
            } else {
                row
            }
        });
        let found = (0..n).map(|i| (start + i) % n).find(|&r| {
            !self.row_disabled(r)
                && self.forest.nodes[self.rows[r].node]
                    .item
                    .label
                    .to_lowercase()
                    .starts_with(&self.typeahead)
        });
        if let Some(row) = found {
            self.move_to(row, false, false, cx);
        }
        cx.stop_propagation();
    }

    fn on_row_click(
        &mut self,
        row: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GPUI's `on_click` fires for right clicks too.
        if !event.standard_click() {
            return;
        }
        window.focus(&self.focus_handle, cx);
        let modifiers: Modifiers = event.modifiers();
        self.move_to(row, modifiers.shift, modifiers.secondary(cx), cx);
        if event.click_count() >= 2 {
            self.activate(row, cx);
        }
    }

    fn open_menu(
        &mut self,
        row: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.row_disabled(row) {
            return;
        }
        // Items with nothing to offer get no menu, rather than an empty one.
        if let Some(build) = self.menu_build.clone() {
            let item = &self.forest.nodes[self.rows[row].node].item;
            if build(ContextMenu::new("tree-menu"), item, window, cx)
                .entries
                .is_empty()
            {
                return;
            }
        }
        /*
         * Focused first, so closing the menu gives focus back to the tree;
         * GPUI's focus-on-mouse-down would take it back from the menu.
         */
        window.focus(&self.focus_handle, cx);
        window.prevent_default();
        let id = self.forest.nodes[self.rows[row].node].item.id.clone();
        if self.selected.contains(&id) {
            if self.cursor.as_ref() != Some(&id) {
                self.cursor = Some(id.clone());
                cx.emit(TreeEvent::Select(id.clone()));
            }
        } else {
            self.move_to(row, false, false, cx);
        }
        self.menu_target = Some(id);
        self.menu_state
            .update(cx, |s, cx| s.open_at(position, window, cx));
        cx.notify();
    }

    fn render_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let build = self.menu_build.as_ref()?;
        let item = self.item(self.menu_target.as_deref()?)?;
        let (open, highlighted) = {
            let s = self.menu_state.read(cx);
            (s.open, s.highlighted)
        };
        if !open {
            return None;
        }
        let menu = build(ContextMenu::new("tree-menu"), item, window, cx);
        let panel = menu_panel(
            menu.entries,
            &self.menu_state,
            highlighted,
            menu.min_width,
            cx,
        );
        Some(render_layer(&self.menu_state, PopupAlign::Start, panel, cx).into_any_element())
    }

    fn row_height(&self) -> Pixels {
        self.size.control_height() - px(4.)
    }

    #[allow(clippy::too_many_lines)] // One row: guides, chevron, checkbox, icon, label, detail.
    fn render_row(
        &self,
        row: usize,
        checks: &[CheckState],
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let c = theme.colors;
        let labels = theme.labels;
        let r = &self.rows[row];
        let node = &self.forest.nodes[r.node];
        let item = &node.item;
        let selected = self.selected.contains(&item.id);
        let current = focused && self.cursor.as_ref() == Some(&item.id);
        let hovered = self.hovered == Some(row);
        let icon_size = self.size.icon_size();
        let image_size = match self.size {
            Size::XSmall => Size::Small,
            Size::Small | Size::Medium | Size::Large => Size::Large,
        }
        .icon_size();
        let (ix, expanded) = (r.node, r.expanded);
        let indent = |depth: usize| px(PADDING + INDENT * depth as f32);
        let columned = !self.columns.is_empty();
        // Raised: a pill inset from the edge, beside the accent's stripe; no tint, whose square band would clash with it.
        let pill = theme.style().is_raised() && !columned;
        // A heading only groups: picked, it stays quiet.
        let pick_fill = if item.heading {
            c.element_hover
        } else if focused {
            c.primary.opacity(crate::theme::PICKED)
        } else {
            c.element_selected
        };
        let accent = item.accent.or_else(|| {
            self.forest
                .ancestors(r.node)
                .find_map(|ancestor| self.forest.nodes[ancestor].item.accent)
        });

        let chevron = div()
            .id("chevron")
            .flex_none()
            .w(px(INDENT))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(c.muted_foreground)
            .map(|this| {
                if expanded && node.unloaded() {
                    this.child(spinner(Size::XSmall))
                } else if node.expandable() {
                    this.child(
                        Icon::new(if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .xsmall(),
                    )
                    .on_click(cx.listener(
                        move |this, event: &ClickEvent, window, cx| {
                            if event.standard_click() {
                                cx.stop_propagation();
                                window.focus(&this.focus_handle, cx);
                                this.expand_node(ix, !expanded, cx);
                            }
                        },
                    ))
                } else {
                    this
                }
            });

        let checkbox = self.checkable.then(|| {
            let state = checks[ix];
            let on = state != CheckState::Unchecked;
            div()
                .id("check")
                .flex_none()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(if on { c.primary } else { c.input })
                .when(on, |this| this.bg(c.primary))
                .rounded(theme.radius(Radius::Sm))
                .text_color(c.primary_foreground)
                .when(state == CheckState::Checked, |this| {
                    this.child(Icon::new(IconName::Check).size_px(px(10.)))
                })
                .when(state == CheckState::Mixed, |this| {
                    this.child(Icon::new(IconName::Minus).size_px(px(10.)))
                })
                .when(!item.disabled, |this| {
                    this.cursor_pointer().on_click(cx.listener(
                        move |this, event: &ClickEvent, window, cx| {
                            if event.standard_click() {
                                cx.stop_propagation();
                                window.focus(&this.focus_handle, cx);
                                this.toggle_check(ix, cx);
                            }
                        },
                    ))
                })
        });

        let icon = if expanded {
            item.open_icon.or(item.icon)
        } else {
            item.icon
        };
        let renaming_here = self.renaming.as_ref().filter(|r| r.id == item.id);
        let label: AnyElement = match renaming_here {
            Some(renaming) => div()
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.finish_rename(None, window, cx);
                    }
                }))
                .child(renaming.input.clone())
                .into_any_element(),
            None => self.render_label(item, r.matched, cx).into_any_element(),
        };
        let tree_id = cx.entity_id();
        let dragging = cx.has_active_drag();
        let drop_place = self
            .drop_target
            .as_ref()
            .filter(|(target, _)| dragging && *target == item.id)
            .map(|(_, place)| *place);
        let drag_payload = (self.draggable
            && !item.disabled
            && self.filter.is_none()
            && self.can_drag.as_ref().is_none_or(|rule| rule(&item.id)))
        .then(|| TreeDrag {
            tree: tree_id,
            id: item.id.clone(),
            label: item.label.clone(),
        });
        let accepts_into = node.expandable() && !node.unloaded();
        let (over_id, drop_id) = (item.id.clone(), item.id.clone());
        let ring = c.ring;
        let line = move |top: bool, depth: usize| drop_line(ring, top, indent(depth));

        let stripe = move |color: LabelColor, edge: Pixels| {
            div()
                .debug_selector(move || format!("tree-accent-{row}"))
                .absolute()
                .left(edge)
                .top(edge)
                .bottom(edge)
                .w(px(ACCENT_STRIPE))
                .bg(labels.get(color))
        };

        let element = div()
            .id(row)
            .debug_selector(move || format!("tree-row-{row}"))
            .relative()
            .w_full()
            .h(self.row_height())
            .flex()
            .items_center()
            .gap(if columned { px(0.) } else { self.size.gap() })
            .pl(if columned { px(0.) } else { indent(r.depth) })
            .pr_2()
            .text_size(self.size.text_size())
            .border_1()
            .border_color(if current && self.focus_ring {
                c.ring
            } else {
                gpui::transparent_black()
            })
            .when(!pill, |this| {
                this.when_some(accent.filter(|_| !selected), |this, color| {
                    this.bg(labels.get(color).opacity(ACCENT_TINT))
                })
                // Over the row's 1px border, so the stripes of a marked subtree join into one.
                .children(accent.map(|color| stripe(color, px(-1.))))
            })
            /*
             * Selected in the accent while the tree has focus, grey
             * otherwise, so it shows where the keys go.
             */
            .when(selected, |this| {
                this.bg(pick_fill).text_color(if item.heading {
                    c.foreground
                } else {
                    c.accent_foreground
                })
            })
            .when(!selected && hovered && !item.disabled, |this| {
                this.bg(c.element_hover)
            })
            .when(item.flagged && !selected, |this| {
                this.text_color(c.destructive)
            })
            .when(item.disabled, |this| this.opacity(DISABLED_OPACITY))
            .when(!item.disabled, Styled::cursor_pointer)
            .when(self.indent_guides, |this| {
                this.children((0..r.depth).map(|d| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(indent(d) + px(INDENT / 2. - 1.))
                        .w(px(1.))
                        .bg(c.border)
                }))
            })
            .when(drop_place == Some(DropPlace::Into), |this| {
                this.bg(c.element_hover).border_color(c.ring)
            })
            .when(drop_place == Some(DropPlace::Before), |this| {
                this.child(line(true, r.depth))
            })
            .when(drop_place == Some(DropPlace::After), |this| {
                this.child(line(false, r.depth))
            })
            .when_some(drag_payload, |this, payload| {
                let label = payload.label.clone();
                this.drag_source(payload, label)
            })
            .when(self.draggable, |this| {
                let (view, drop_view) = (cx.entity(), cx.entity());
                this.drop_zone::<TreeDrag>(
                    move |d| d.tree == tree_id,
                    move |drag, pointer, bounds, _, cx| {
                        let place = zone(
                            f32::from(pointer.y),
                            f32::from(bounds.top()),
                            f32::from(bounds.bottom()),
                            accepts_into,
                        );
                        view.update(cx, |this, cx| {
                            let target = this
                                .allowed(&drag.id, &over_id, place)
                                .then(|| (over_id.clone(), place));
                            if this.drop_target != target {
                                this.drop_target = target;
                                cx.notify();
                            }
                        });
                    },
                    move |drag, _, cx| {
                        drop_view.update(cx, |this, cx| {
                            let place = match this.drop_target.take() {
                                Some((target, place)) if target == drop_id => Some(place),
                                _ => None,
                            };
                            if let Some(place) = place {
                                this.move_item(&drag.id, &drop_id, place, cx);
                            }
                            cx.notify();
                        });
                    },
                )
            })
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered = Some(row);
                } else if this.hovered == Some(row) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, event, window, cx| {
                this.on_row_click(row, event, window, cx);
            }))
            .when(self.menu_build.is_some(), |this| {
                this.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_menu(row, event.position, window, cx);
                    }),
                )
            })
            .map(|this| {
                let parts: Vec<AnyElement> = std::iter::once(chevron.into_any_element())
                    .chain(checkbox.map(IntoElement::into_any_element))
                    .chain(match &item.image {
                        // Sharp on any display: see `SvgImage`.
                        Some(path) => Some(
                            crate::SvgImage::new(path.clone(), image_size)
                                .flex_none()
                                .into_any_element(),
                        ),
                        None => icon.map(|icon| {
                            Icon::new(icon)
                                .size_px(icon_size)
                                .color(match item.icon_color {
                                    Some(color) => labels.get(color),
                                    None if selected => c.accent_foreground,
                                    None => c.muted_foreground,
                                })
                                .into_any_element()
                        }),
                    })
                    .chain([div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .when(item.strong, |this| this.font_weight(FontWeight::BOLD))
                                .when(item.heading, |this| {
                                    this.font_weight(FontWeight::SEMIBOLD)
                                        .text_size(theme.metrics.font_size_sm)
                                })
                                .when((item.quiet || item.heading) && !selected, |this| {
                                    this.text_color(c.muted_foreground)
                                })
                                .child(label),
                        )
                        .children(item.dot.map(|color| {
                            div()
                                .flex_none()
                                .size(px(6.))
                                .rounded(theme.radius(Radius::Full))
                                .bg(labels.get(color))
                        }))
                        .into_any_element()])
                    .chain(item.alert.then(|| {
                        Icon::new(IconName::TriangleAlert)
                            .size_px(icon_size)
                            .color(c.destructive)
                            .into_any_element()
                    }))
                    .chain((item.menu_button && (hovered || selected)).then(|| {
                        div()
                            .id("tree-menu-button")
                            .debug_selector(move || format!("tree-menu-{row}"))
                            .flex_none()
                            .size(px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(theme.radius(Radius::Sm))
                            .text_color(c.muted_foreground)
                            .cursor_pointer()
                            .child(Icon::new(IconName::Ellipsis).size_px(icon_size))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.open_menu(row, event.position, window, cx);
                                }),
                            )
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .into_any_element()
                    }))
                    .chain(item.detail.clone().map(|detail| {
                        div()
                            .flex_none()
                            .text_size(theme.metrics.font_size_sm)
                            .text_color(c.muted_foreground)
                            .child(detail)
                            .into_any_element()
                    }))
                    .collect();
                let Some((tree_column, rest)) = self.columns.split_first() else {
                    return this.children(parts);
                };
                this.child(
                    tree_column
                        .cell()
                        .gap(self.size.gap())
                        .pl(indent(r.depth))
                        .children(parts),
                )
                .children(rest.iter().enumerate().map(|(n, column)| {
                    column
                        .cell()
                        .debug_selector(move || format!("tree-cell-{row}-{n}"))
                        .px(self.size.padding_x())
                        .children(item.cells.get(n).cloned())
                }))
            })
            .when(pill, |this| this.rounded(theme.radius(Radius::Md)));
        if pill {
            div()
                .relative()
                .w_full()
                .px(px(PILL_INSET))
                .children(accent.map(|color| stripe(color, px(0.))))
                .child(element)
                .into_any_element()
        } else {
            element.into_any_element()
        }
    }

    fn render_label(&self, item: &TreeItem, matched: bool, cx: &App) -> StyledText {
        let c = cx.theme().colors;
        let text = StyledText::new(item.label.clone());
        let Some(query) = self.filter.as_deref() else {
            return text;
        };
        if !matched {
            return StyledText::new(item.label.clone()).with_highlights([(
                0..item.label.len(),
                HighlightStyle {
                    color: Some(c.muted_foreground),
                    ..HighlightStyle::default()
                },
            )]);
        }
        let lower = item.label.to_lowercase();
        // Byte offsets only carry over when lowercasing kept the lengths.
        match lower
            .find(query)
            .filter(|_| lower.len() == item.label.len())
        {
            Some(start) => text.with_highlights([(
                start..start + query.len(),
                HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    ..HighlightStyle::default()
                },
            )]),
            None => text,
        }
    }
}

fn replace_children(items: &mut [TreeItem], id: &str, children: Vec<TreeItem>) -> bool {
    let mut children = Some(children);
    replace_in(items, id, &mut children)
}

fn replace_in(items: &mut [TreeItem], id: &str, children: &mut Option<Vec<TreeItem>>) -> bool {
    for item in items {
        if item.id == id {
            item.children = children.take().unwrap_or_default();
            return true;
        }
        if replace_in(&mut item.children, id, children) {
            return true;
        }
    }
    false
}

impl Sizable for Tree {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl EventEmitter<TreeEvent> for Tree {}

impl Focusable for Tree {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The top row in view.
fn top_row(scroll: &VirtualListScrollHandle, row_height: Pixels) -> usize {
    (-scroll.offset_y() / row_height).floor().max(0.) as usize
}

impl Render for Tree {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.focus_watch.is_none() {
            let handle = self.focus_handle.clone();
            self.focus_watch = Some([
                cx.on_focus_in(&handle, window, |_, _, cx| cx.notify()),
                cx.on_focus_out(&handle, window, |_, _, _, cx| cx.notify()),
            ]);
        }
        let c = cx.theme().colors;
        div()
            .id(("tree", cx.entity_id()))
            // While a name is being typed the tree's keys must not act.
            .key_context(if self.renaming.is_some() {
                "TreeRenaming"
            } else {
                KEY_CONTEXT
            })
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::on_rename))
            .on_action(cx.listener(Self::on_select_next))
            .on_action(cx.listener(Self::on_select_prev))
            .on_action(cx.listener(Self::on_select_first))
            .on_action(cx.listener(Self::on_select_last))
            .on_action(cx.listener(Self::on_page_down))
            .on_action(cx.listener(Self::on_page_up))
            .on_action(cx.listener(Self::on_extend_next))
            .on_action(cx.listener(Self::on_extend_prev))
            .on_action(cx.listener(Self::on_select_all))
            .on_action(cx.listener(Self::on_expand))
            .on_action(cx.listener(Self::on_collapse))
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_toggle))
            .on_action(cx.listener(Self::on_clear))
            .size_full()
            .flex()
            .flex_col()
            .text_color(c.foreground)
            .children(self.render_menu(window, cx))
            .map(|this| {
                if self.rows.is_empty() {
                    this.items_center().justify_center().child(
                        div()
                            .px_4()
                            .py_6()
                            .text_center()
                            .text_color(c.muted_foreground)
                            .child(if self.filter.is_some() {
                                "No matches".into()
                            } else {
                                self.empty_text.clone()
                            }),
                    )
                } else {
                    this.children(self.render_header(cx))
                        .child(self.render_list(window, cx))
                }
            })
    }
}

impl Tree {
    fn render_header(&self, cx: &App) -> Option<impl IntoElement> {
        let (tree_column, rest) = self.columns.split_first()?;
        let theme = cx.theme();
        let c = theme.colors;
        Some(
            div()
                .flex_none()
                .w_full()
                .h(self.row_height() + px(1.))
                .border_b_1()
                .border_color(c.border)
                .child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .pr_2()
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .text_size(theme.metrics.font_size_sm)
                        .text_color(c.muted_foreground)
                        .child(
                            tree_column
                                .cell()
                                .pl(px(PADDING))
                                .child(tree_column.title.clone()),
                        )
                        .children(rest.iter().enumerate().map(|(n, column)| {
                            column
                                .cell()
                                .debug_selector(move || format!("tree-head-{n}"))
                                .px(self.size.padding_x())
                                .child(column.title.clone())
                        })),
                ),
        )
    }

    fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let row_height = self.row_height();
        let top = top_row(&self.scroll_handle, row_height);
        self.sticky_top = top;
        let pinned = if self.sticky_scroll {
            model::sticky(&self.rows, top)
        } else {
            Vec::new()
        };
        let (tree, scroll) = (cx.entity(), self.scroll_handle.clone());
        let watch = self.sticky_scroll;
        let checks = if self.checkable && !pinned.is_empty() {
            self.forest.check_states(&self.checked)
        } else {
            Vec::new()
        };
        let focused = self.focus_handle.contains_focused(window, cx);
        let sticky: Vec<AnyElement> = pinned
            .iter()
            .map(|&row| self.render_row(row, &checks, focused, cx))
            .collect();
        div()
            .relative()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                VirtualList::new(
                    "tree-rows",
                    self.rows.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                        let checks = if this.checkable {
                            this.forest.check_states(&this.checked)
                        } else {
                            Vec::new()
                        };
                        let focused = this.focus_handle.contains_focused(window, cx);
                        range
                            .map(|row| this.render_row(row, &checks, focused, cx))
                            .collect()
                    }),
                )
                .track_scroll(&self.scroll_handle),
            )
            /*
             * Scrolling moves the list during paint, after the pinned rows
             * were chosen: when the top row has changed, render again.
             */
            .when(watch, |this| {
                this.child(
                    canvas(
                        move |_, window, cx| {
                            if top_row(&scroll, row_height) != tree.read(cx).sticky_top {
                                let tree = tree.clone();
                                window.on_next_frame(move |_, cx| {
                                    tree.update(cx, |_, cx| cx.notify());
                                });
                            }
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .when(!sticky.is_empty(), |this| {
                this.child(
                    div()
                        .id("tree-sticky")
                        .debug_selector(|| "tree-sticky".into())
                        .occlude()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .flex()
                        .flex_col()
                        .bg(c.background)
                        .border_b_1()
                        .border_color(c.border)
                        .children(
                            sticky
                                .into_iter()
                                .map(|row| div().h(row_height).w_full().child(row)),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod column_tests;
#[cfg(test)]
mod tests;
