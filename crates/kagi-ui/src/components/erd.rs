/*!
 * Entity-relationship diagram: tables with their columns, relations drawn
 * between columns with crow's-foot ends, pan and zoom.
 */

mod export;
mod layout;
mod scene;

use std::{cell::Cell, collections::HashSet, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, EventEmitter, FocusHandle, Focusable, Hitbox,
    HitboxBehavior, Hsla, IntoElement, KeyBinding, MouseButton, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, Point, Render, ScrollWheelEvent,
    SharedString, Window, actions, canvas, div, font, outline, point, prelude::*, px, size,
};

use self::{
    layout::{HEADER, ICON, PAD_X, ROW, Rect, Route},
    scene::{Card, Label, LinkShape, Paths},
};
use super::{Button, ContextMenu, chart::paint, menu::menu_panel};
use crate::{
    icon::IconName,
    overlay::{PopupAlign, PopupState, render_layer},
    styled::{FocusRingExt, Sizable, StyledExt},
    theme::{ActiveTheme, Radius},
};

actions!(
    erd,
    [
        /// Zooms in around the view's center.
        ZoomIn,
        /// Zooms out around the view's center.
        ZoomOut,
        /// Zooms to 100% around the view's center.
        ResetZoom,
        /// Fits every table in view.
        FitView,
        /// Pans the view up.
        PanUp,
        /// Pans the view down.
        PanDown,
        /// Pans the view left.
        PanLeft,
        /// Pans the view right.
        PanRight,
        /// Selects the next table and brings it into view.
        SelectNextTable,
        /// Selects the previous table and brings it into view.
        SelectPrevTable,
        /// Moves the selected table up.
        MoveUp,
        /// Moves the selected table down.
        MoveDown,
        /// Moves the selected table left.
        MoveLeft,
        /// Moves the selected table right.
        MoveRight,
        /// Confirms the selected table.
        Confirm,
        /// Selects the next column of the selected table.
        SelectNextColumn,
        /// Selects the previous column of the selected table.
        SelectPrevColumn,
        /// Clears the column selection, then the table selection.
        ClearSelection
    ]
);

const KEY_CONTEXT: &str = "Erd";
const MIN_ZOOM: f32 = 0.2;
const MAX_ZOOM: f32 = 2.5;
const ZOOM_STEP: f32 = 1.2;
/// Screen pixels panned by an arrow key.
const PAN_STEP: f32 = 48.;
/// World units moved by Shift+arrow.
const MOVE_STEP: f32 = 10.;
const FIT_MARGIN: f32 = 32.;
const GRID: f32 = 20.;
const DRAG_THRESHOLD: f32 = 3.;
const MINIMAP_W: f32 = 200.;
const MINIMAP_H: f32 = 132.;
const MINIMAP_PAD: f32 = 8.;
/// Labels aren't drawn below this zoom (their text would be unreadable).
const LABEL_MIN_ZOOM: f32 = 0.45;
/// How fast animated dashes flow, in screen pixels per second.
const FLOW_SPEED: f32 = 24.;

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("=", ZoomIn, ctx),
        KeyBinding::new("+", ZoomIn, ctx),
        KeyBinding::new("secondary-=", ZoomIn, ctx),
        KeyBinding::new("-", ZoomOut, ctx),
        KeyBinding::new("secondary--", ZoomOut, ctx),
        KeyBinding::new("0", ResetZoom, ctx),
        KeyBinding::new("secondary-0", ResetZoom, ctx),
        KeyBinding::new("f", FitView, ctx),
        KeyBinding::new("up", PanUp, ctx),
        KeyBinding::new("down", PanDown, ctx),
        KeyBinding::new("left", PanLeft, ctx),
        KeyBinding::new("right", PanRight, ctx),
        KeyBinding::new("]", SelectNextTable, ctx),
        KeyBinding::new("[", SelectPrevTable, ctx),
        KeyBinding::new("shift-up", MoveUp, ctx),
        KeyBinding::new("shift-down", MoveDown, ctx),
        KeyBinding::new("shift-left", MoveLeft, ctx),
        KeyBinding::new("shift-right", MoveRight, ctx),
        KeyBinding::new("alt-down", SelectNextColumn, ctx),
        KeyBinding::new("alt-up", SelectPrevColumn, ctx),
        KeyBinding::new("enter", Confirm, ctx),
        KeyBinding::new("escape", ClearSelection, ctx),
    ]);
}

/// How relation lines are drawn ([`Erd::line_style`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ErdLineStyle {
    /**
     * Smooth curves (the default); a curve that would pass behind a
     * table is routed around it with wide rounded bends instead.
     */
    #[default]
    Curved,
    /// Straight lines between the ends, never rerouted.
    Straight,
    /// Right angles, routed around the tables.
    Step,
    /// Right angles with rounded corners, routed around the tables.
    SmoothStep,
}

/**
 * How many rows one end of an [`ErdRelation`] stands for, drawn in
 * crow's-foot notation where the line meets that end's table.
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cardinality {
    /// Exactly one (two bars).
    One,
    /// Zero or one (a circle and a bar).
    ZeroOrOne,
    /// One or more (a bar and a crow's foot).
    OneOrMany,
    /// Zero or more (a circle and a crow's foot).
    ZeroOrMany,
}

/// Which key a column belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColumnKey {
    /// Not a key.
    #[default]
    None,
    /// Part of the primary key.
    Primary,
    /// References another table.
    Foreign,
}

/// A column of an [`ErdTable`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErdColumn {
    name: SharedString,
    data_type: SharedString,
    key: ColumnKey,
    nullable: bool,
}

impl ErdColumn {
    /// A column with its name and type (`uuid`, `varchar(255)`).
    #[must_use]
    pub fn new(name: impl Into<SharedString>, data_type: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            data_type: data_type.into(),
            key: ColumnKey::None,
            nullable: false,
        }
    }

    /// Marks the column as part of the primary key (a key icon).
    #[must_use]
    pub fn primary(mut self) -> Self {
        self.key = ColumnKey::Primary;
        self
    }

    /// Marks the column as a foreign key (a link icon).
    #[must_use]
    pub fn foreign(mut self) -> Self {
        self.key = ColumnKey::Foreign;
        self
    }

    /// Marks the column as nullable (a `?` after its type).
    #[must_use]
    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    /// The name.
    #[must_use]
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    fn type_text(&self) -> SharedString {
        if self.nullable {
            format!("{}?", self.data_type).into()
        } else {
            self.data_type.clone()
        }
    }
}

/// A table of an [`Erd`].
#[derive(Debug, Clone, PartialEq)]
pub struct ErdTable {
    id: SharedString,
    name: SharedString,
    columns: Vec<ErdColumn>,
    position: Option<Point<f32>>,
    color: Option<usize>,
}

impl ErdTable {
    /**
     * A table with an id (unique in the diagram, used by relations) and
     * the name shown in its title.
     */
    #[must_use]
    pub fn new(id: impl Into<SharedString>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            columns: Vec::new(),
            position: None,
            color: None,
        }
    }

    /// Adds a column.
    #[must_use]
    pub fn column(mut self, column: ErdColumn) -> Self {
        self.columns.push(column);
        self
    }

    /// Adds columns.
    #[must_use]
    pub fn columns(mut self, columns: impl IntoIterator<Item = ErdColumn>) -> Self {
        self.columns.extend(columns);
        self
    }

    /**
     * Places the table's top-left corner at (`x`, `y`) in diagram units
     * (pixels at 100%). Tables without a position are laid out
     * automatically, referenced tables left of the tables pointing at them.
     */
    #[must_use]
    pub fn position(mut self, x: f32, y: f32) -> Self {
        self.position = Some(point(x, y));
        self
    }

    /**
     * Tints the title bar with chart color `index` (`chart_1`..`chart_5`),
     * e.g. to group tables by schema.
     */
    #[must_use]
    pub fn color(mut self, index: usize) -> Self {
        self.color = Some(index);
        self
    }

    /// The id.
    #[must_use]
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// The name.
    #[must_use]
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// The columns.
    #[must_use]
    pub fn columns_ref(&self) -> &[ErdColumn] {
        &self.columns
    }
}

/// A relation from a column of one table to a column of another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErdRelation {
    from: (SharedString, SharedString),
    to: (SharedString, SharedString),
    from_end: Cardinality,
    to_end: Cardinality,
    dashed: bool,
    label: Option<SharedString>,
}

impl ErdRelation {
    /**
     * A relation from `from_column` of table `from_table` to `to_column`
     * of `to_table`, many-to-one by default (zero or more rows on the
     * `from` side for exactly one on the `to` side).
     */
    #[must_use]
    pub fn new(
        from_table: impl Into<SharedString>,
        from_column: impl Into<SharedString>,
        to_table: impl Into<SharedString>,
        to_column: impl Into<SharedString>,
    ) -> Self {
        Self {
            from: (from_table.into(), from_column.into()),
            to: (to_table.into(), to_column.into()),
            from_end: Cardinality::ZeroOrMany,
            to_end: Cardinality::One,
            dashed: false,
            label: None,
        }
    }

    /// Sets both ends.
    #[must_use]
    pub fn ends(mut self, from: Cardinality, to: Cardinality) -> Self {
        self.from_end = from;
        self.to_end = to;
        self
    }

    /// Zero or one on the `from` side, exactly one on the `to` side.
    #[must_use]
    pub fn one_to_one(self) -> Self {
        self.ends(Cardinality::ZeroOrOne, Cardinality::One)
    }

    /// Zero or more on both sides.
    #[must_use]
    pub fn many_to_many(self) -> Self {
        self.ends(Cardinality::ZeroOrMany, Cardinality::ZeroOrMany)
    }

    /// Draws the line dashed (a non-identifying or optional relation).
    #[must_use]
    pub fn dashed(mut self) -> Self {
        self.dashed = true;
        self
    }

    /**
     * A label shown halfway along the line (e.g. the constraint's name
     * or `ON DELETE CASCADE`).
     */
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

/// Emitted by [`Erd`]. Ids are [`ErdTable`] ids.
#[derive(Debug, Clone, PartialEq)]
pub enum ErdEvent {
    /// The selected table changed (`None`: cleared).
    Select(Option<SharedString>),
    /**
     * The selected column changed, as (table id, column name); `None`
     * when the whole table (or nothing) is selected again.
     */
    SelectColumn(Option<(SharedString, SharedString)>),
    /// A table was chosen: Enter, or a double-click.
    Confirm(SharedString),
    /**
     * A table was dragged (or moved with Shift+arrows) to a new top-left
     * corner, in diagram units. Store it to keep the layout.
     */
    Move {
        /// The table.
        id: SharedString,
        /// Its new position.
        position: Point<f32>,
    },
}

/// A relation with its tables and columns found.
#[derive(Clone, Copy)]
struct Link {
    relation: usize,
    from: (usize, usize),
    to: (usize, usize),
    from_end: Cardinality,
    to_end: Cardinality,
    dashed: bool,
}

/**
 * Each link's route in diagram units, for the positions and style they
 * were made with.
 */
struct RouteCache {
    positions: Vec<Point<f32>>,
    style: ErdLineStyle,
    routes: Vec<Route>,
}

/// What the plain relation paths were built for; any change rebuilds them.
#[derive(PartialEq)]
struct LinkKey {
    zoom: f32,
    layout: u64,
    colors: (Hsla, Hsla),
    markers: bool,
    phase: Option<f32>,
}

/**
 * Every relation drawn plain, batched into a few paths, for the links
 * within `region` (diagram units). They're built at the zoom but without
 * the pan, so panning within `region` reuses them; highlighted relations
 * are drawn over them each frame.
 */
struct LinkCache {
    key: LinkKey,
    region: Rect,
    paths: Rc<Paths>,
}

/**
 * The minimap's tables, grouped by color, for the mapping and layout
 * they were made with.
 */
struct MiniCache {
    key: (layout::MiniMap, u64, Vec<usize>, Hsla),
    groups: Rc<Vec<(Hsla, Vec<Rect>)>>,
}

enum Drag {
    Pan {
        last: Point<Pixels>,
    },
    Table {
        ix: usize,
        /// The pointer's offset from the table's corner, in diagram units.
        grab: Point<f32>,
        start: Point<Pixels>,
        moved: bool,
    },
    /**
     * Dragging the view's frame in the minimap, with the minimap's
     * mapping from when the drag started.
     */
    Minimap {
        map: layout::MiniMap,
        origin: Point<Pixels>,
    },
}

type MenuBuilder = Rc<dyn Fn(ContextMenu, &ErdTable, &mut Window, &mut App) -> ContextMenu>;

/**
 * An entity-relationship diagram: database tables as cards listing their
 * columns (key icons, types, nullability), and relations drawn from
 * column to column with crow's-foot ends. Stateful: create with `cx.new`
 * and give it a bounded size.
 *
 * Drag the background (or scroll) to pan; Cmd/Ctrl+scroll or pinch to
 * zoom around the pointer; drag a table to move it ([`ErdEvent::Move`]).
 * Selecting a table highlights it, its relations and their columns;
 * hovering one focuses it the same way while the pointer stays on it.
 * Clicking a column selects just that column and its relations.
 * Keys: `+`/`-`/`0` zoom, `f` fits everything in view, arrows pan,
 * `[`/`]` step through the tables, Alt+Up/Down through the selected
 * table's columns, Shift+arrows move the selected table, Enter confirms
 * it. Tables without a position are laid out automatically, and the view
 * fits them when first shown. Relations are drawn in an
 * [`ErdLineStyle`] and routed around tables; they can carry labels and
 * flow ([`Self::animated`]). [`Self::to_svg`] and [`Self::to_png`]
 * export the whole diagram.
 *
 * ```ignore
 * let erd = cx.new(|cx| {
 *     Erd::new(cx)
 *         .tables(vec![
 *             ErdTable::new("users", "users").column(ErdColumn::new("id", "uuid").primary()),
 *             ErdTable::new("posts", "posts")
 *                 .column(ErdColumn::new("id", "uuid").primary())
 *                 .column(ErdColumn::new("author_id", "uuid").foreign()),
 *         ])
 *         .relations(vec![ErdRelation::new("posts", "author_id", "users", "id")])
 * });
 * ```
 */
#[allow(clippy::struct_excessive_bools)] // Independent display options.
pub struct Erd {
    focus_handle: FocusHandle,
    /// Shared with the canvas that paints them.
    tables: Rc<[ErdTable]>,
    relations: Vec<ErdRelation>,
    links: Vec<Link>,
    positions: Vec<Point<f32>>,
    /**
     * Per table: whether it was put where it is by hand (a drag, a move,
     * [`Self::set_table_position`]). Those stay; the rest follow their own
     * position or the automatic layout.
     */
    pinned: Vec<bool>,
    sizes: Vec<(f32, f32)>,
    zoom: f32,
    pan: Point<f32>,
    selected: Option<usize>,
    selected_column: Option<usize>,
    hovered: Option<usize>,
    /// `None`: the title.
    hovered_column: Option<usize>,
    drag: Option<Drag>,
    /// The diagram's bounds in the last frame.
    viewport: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The minimap's bounds in the last frame.
    minimap_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    fit_pending: bool,
    show_grid: bool,
    show_controls: bool,
    show_minimap: bool,
    line_style: ErdLineStyle,
    animated: bool,
    routes: Option<RouteCache>,
    /// Bumped whenever a route or table rectangle changes.
    layout_gen: u64,
    link_cache: Option<LinkCache>,
    /// The zoom of the last render, to tell a zoom in progress.
    last_zoom: f32,
    minimap_cache: Option<MiniCache>,
    empty_text: SharedString,
    focus_ring: bool,
    loading: bool,
    menu_build: Option<MenuBuilder>,
    menu_state: gpui::Entity<PopupState>,
    menu_target: Option<usize>,
}

impl Erd {
    /// Creates an empty diagram.
    #[must_use]
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            tables: Rc::from([]),
            relations: Vec::new(),
            links: Vec::new(),
            positions: Vec::new(),
            pinned: Vec::new(),
            sizes: Vec::new(),
            zoom: 1.,
            pan: point(0., 0.),
            selected: None,
            selected_column: None,
            hovered: None,
            hovered_column: None,
            drag: None,
            viewport: Rc::default(),
            minimap_bounds: Rc::default(),
            fit_pending: true,
            show_grid: true,
            show_controls: true,
            show_minimap: false,
            line_style: ErdLineStyle::default(),
            animated: false,
            routes: None,
            layout_gen: 0,
            link_cache: None,
            last_zoom: 1.,
            minimap_cache: None,
            empty_text: "No tables.".into(),
            focus_ring: true,
            loading: false,
            menu_build: None,
            menu_state: {
                let state = cx.new(PopupState::new);
                // The menu's open state and highlight live in that entity.
                cx.observe(&state, |_, _, cx| cx.notify()).detach();
                state
            },
            menu_target: None,
        }
    }

    /// Sets the initial tables (builder form of [`Self::set_tables`]).
    #[must_use]
    pub fn tables(mut self, tables: Vec<ErdTable>) -> Self {
        self.replace(tables, None);
        self
    }

    /// Sets the initial relations (builder form of [`Self::set_relations`]).
    #[must_use]
    pub fn relations(mut self, relations: Vec<ErdRelation>) -> Self {
        self.relations = relations;
        self.resolve();
        self.place(None);
        self
    }

    /// Draws the dotted background (default on).
    #[must_use]
    pub fn grid(mut self, show: bool) -> Self {
        self.show_grid = show;
        self
    }

    /**
     * Outlines the diagram in the ring color while it has focus (default
     * on). Turn it off for a diagram that fills a pane: the selection
     * shows the focus.
     */
    #[must_use]
    pub fn focus_ring(mut self, show: bool) -> Self {
        self.focus_ring = show;
        self
    }

    /// Shows the zoom buttons in the bottom-right corner (default on).
    #[must_use]
    pub fn controls(mut self, show: bool) -> Self {
        self.show_controls = show;
        self
    }

    /**
     * Shows a minimap of the whole diagram in the bottom-left corner,
     * with the view's frame; click or drag in it to move the view
     * (default off).
     */
    #[must_use]
    pub fn minimap(mut self, show: bool) -> Self {
        self.show_minimap = show;
        self
    }

    /// How relation lines are drawn (default [`ErdLineStyle::Curved`]).
    #[must_use]
    pub fn line_style(mut self, style: ErdLineStyle) -> Self {
        self.line_style = style;
        self
    }

    /**
     * Animates the relation lines: dashes flow from the referencing
     * column to the referenced one (default off; still with reduced
     * motion).
     */
    #[must_use]
    pub fn animated(mut self, animated: bool) -> Self {
        self.animated = animated;
        self
    }

    /// Changes the line style.
    pub fn set_line_style(&mut self, style: ErdLineStyle, cx: &mut Context<Self>) {
        self.line_style = style;
        cx.notify();
    }

    /// Turns the line animation on or off.
    pub fn set_animated(&mut self, animated: bool, cx: &mut Context<Self>) {
        self.animated = animated;
        cx.notify();
    }

    /// Shows or hides the minimap.
    pub fn set_minimap(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_minimap = show;
        cx.notify();
    }

    /// Text shown when there are no tables (default "No tables.").
    #[must_use]
    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    /// Starts in the loading state (builder form of [`Self::set_loading`]).
    #[must_use]
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /**
     * Shows pulsing placeholder tables instead of the diagram, with
     * nothing to interact with. Turning it off fits the view to the
     * tables, as when the diagram first opens.
     */
    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        if self.loading == loading {
            return;
        }
        self.loading = loading;
        self.drag = None;
        self.clear_hover();
        if !loading {
            self.fit_pending = true;
        }
        cx.notify();
    }

    /// Whether the loading placeholder is showing.
    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.loading
    }

    /**
     * Adds a right-click menu to the tables. `build` adds items for the
     * clicked table, which is selected first; it runs on every render
     * while the menu is open.
     */
    #[must_use]
    pub fn context_menu(
        mut self,
        build: impl Fn(ContextMenu, &ErdTable, &mut Window, &mut App) -> ContextMenu + 'static,
    ) -> Self {
        self.menu_build = Some(Rc::new(build));
        self
    }

    /**
     * Replaces the tables. Tables still there (by id) keep where they
     * were dragged to unless the new table has its own position; the rest
     * are laid out again together. The selection stays on the same table.
     */
    pub fn set_tables(&mut self, tables: Vec<ErdTable>, cx: &mut Context<Self>) {
        let old = self.pinned_positions();
        let selected = self.selected_table().map(|t| t.id.clone());
        let column = self.selected_column().map(|(_, c)| c.name.clone());
        // The first tables of a diagram that opened empty get fitted.
        let first = self.tables.is_empty();
        self.replace(tables, Some(&old));
        if first && !self.tables.is_empty() {
            self.fit_pending = true;
        }
        self.selected = selected.and_then(|id| self.table_ix(&id));
        self.selected_column = self
            .selected
            .zip(column)
            .and_then(|(t, name)| self.tables[t].columns.iter().position(|c| c.name == name));
        cx.notify();
    }

    /**
     * Replaces the relations. Tables not dragged and without their own
     * position are laid out again around them.
     */
    pub fn set_relations(&mut self, relations: Vec<ErdRelation>, cx: &mut Context<Self>) {
        self.relations = relations;
        self.resolve();
        let old = self.pinned_positions();
        self.place(Some(&old));
        cx.notify();
    }

    /**
     * Lays every table out again, forgetting where tables were dragged
     * (but not positions the tables were given), and fits the view.
     */
    pub fn relayout(&mut self, cx: &mut Context<Self>) {
        self.place(None);
        self.fit_pending = true;
        cx.notify();
    }

    /// The tables placed by hand or by the caller, with where they are.
    fn pinned_positions(&self) -> Vec<(SharedString, Point<f32>)> {
        self.tables
            .iter()
            .zip(&self.positions)
            .zip(&self.pinned)
            .filter(|(_, pinned)| **pinned)
            .map(|((t, p), _)| (t.id.clone(), *p))
            .collect()
    }

    fn replace(&mut self, tables: Vec<ErdTable>, old: Option<&[(SharedString, Point<f32>)]>) {
        self.sizes = tables
            .iter()
            .map(|t| {
                let columns: Vec<(usize, usize)> = t
                    .columns
                    .iter()
                    .map(|c| (c.name.chars().count(), c.type_text().chars().count()))
                    .collect();
                layout::table_size(t.name.chars().count(), &columns)
            })
            .collect();
        self.tables = tables.into();
        self.selected = None;
        self.selected_column = None;
        self.clear_hover();
        self.drag = None;
        self.menu_target = None;
        self.resolve();
        self.place(old);
    }

    /**
     * Finds each relation's tables and columns; relations naming a
     * missing table or column are left out.
     */
    fn resolve(&mut self) {
        let find = |(table, column): &(SharedString, SharedString)| {
            let t = self.table_ix(table)?;
            let c = self.tables[t]
                .columns
                .iter()
                .position(|c| &c.name == column)?;
            Some((t, c))
        };
        self.links = self
            .relations
            .iter()
            .enumerate()
            .filter_map(|(relation, r)| {
                Some(Link {
                    relation,
                    from: find(&r.from)?,
                    to: find(&r.to)?,
                    from_end: r.from_end,
                    to_end: r.to_end,
                    dashed: r.dashed,
                })
            })
            .collect();
        self.routes = None;
    }

    /**
     * Positions: the table's own, else where it was put (`old`, the
     * pinned ones), else the automatic layout.
     */
    fn place(&mut self, old: Option<&[(SharedString, Point<f32>)]>) {
        let edges: Vec<(usize, usize)> = self.links.iter().map(|l| (l.from.0, l.to.0)).collect();
        let labels: Vec<f32> = self
            .links
            .iter()
            .map(|l| {
                self.relations[l.relation]
                    .label
                    .as_ref()
                    .map_or(0., |label| layout::label_width(label.chars().count()))
            })
            .collect();
        let auto = layout::auto_layout(&self.sizes, &edges, &labels);
        let (positions, pinned) = self
            .tables
            .iter()
            .zip(auto)
            .map(|(t, auto)| {
                let kept = old.and_then(|old| old.iter().find(|(id, _)| *id == t.id));
                match (t.position, kept) {
                    (Some(at), _) => (at, false),
                    (None, Some((_, at))) => (*at, true),
                    (None, None) => (auto, false),
                }
            })
            .unzip();
        self.positions = positions;
        self.pinned = pinned;
        self.routes = None;
    }

    /// The tables.
    #[must_use]
    pub fn tables_ref(&self) -> &[ErdTable] {
        &self.tables
    }

    /// Where table `id` is (its top-left corner, in diagram units).
    #[must_use]
    pub fn table_position(&self, id: &str) -> Option<Point<f32>> {
        self.table_ix(id).map(|ix| self.positions[ix])
    }

    /**
     * Where table `id` is on screen in the last frame (window
     * coordinates, border included), e.g. to anchor a popover to it.
     */
    #[must_use]
    pub fn table_bounds(&self, id: &str) -> Option<Bounds<Pixels>> {
        let origin = self.viewport.get()?.origin;
        let r = self.view_rect(self.table_ix(id)?);
        Some(Bounds::new(
            point(origin.x + px(r.x), origin.y + px(r.y)),
            size(px(r.w), px(r.h)),
        ))
    }

    /// Moves table `id`.
    pub fn set_table_position(&mut self, id: &str, position: Point<f32>, cx: &mut Context<Self>) {
        if let Some(ix) = self.table_ix(id) {
            self.positions[ix] = position;
            self.pinned[ix] = true;
            cx.notify();
        }
    }

    /// The selected table.
    #[must_use]
    pub fn selected_table(&self) -> Option<&ErdTable> {
        self.selected.map(|ix| &self.tables[ix])
    }

    /// The column selected on its own, with its table.
    #[must_use]
    pub fn selected_column(&self) -> Option<(&ErdTable, &ErdColumn)> {
        let table = self.selected_table()?;
        Some((table, &table.columns[self.selected_column?]))
    }

    /**
     * Selects column `column` of table `table` on its own and brings the
     * table into view. Returns whether both exist.
     */
    pub fn select_column(&mut self, table: &str, column: &str, cx: &mut Context<Self>) -> bool {
        let Some(t) = self.table_ix(table) else {
            return false;
        };
        let Some(c) = self.tables[t].columns.iter().position(|c| c.name == column) else {
            return false;
        };
        self.select_ix(Some(t), cx);
        self.set_column(Some(c), cx);
        self.reveal(t);
        true
    }

    /**
     * Exports the whole diagram as an SVG document, in the current
     * theme's colors at 100%, without selection or hover highlights.
     */
    #[must_use]
    pub fn to_svg(&self, cx: &App) -> String {
        export::svg(self, cx)
    }

    /**
     * Exports the whole diagram as a PNG image, like [`Self::to_svg`]
     * rendered at `scale` (2.0 for a sharp image on high-density
     * screens).
     *
     * # Errors
     *
     * If the image can't be rendered (e.g. it would be too large).
     */
    pub fn to_png(&self, scale: f32, cx: &App) -> anyhow::Result<Vec<u8>> {
        super::svg_to_png(&export::svg(self, cx), scale)
    }

    /**
     * Selects table `id` (`None` clears) and brings it into view. Returns
     * whether it exists.
     */
    pub fn select(&mut self, id: Option<&str>, cx: &mut Context<Self>) -> bool {
        match id {
            None => {
                self.select_ix(None, cx);
                true
            }
            Some(id) => match self.table_ix(id) {
                Some(ix) => {
                    self.select_ix(Some(ix), cx);
                    self.reveal(ix);
                    true
                }
                None => false,
            },
        }
    }

    /// The zoom factor (1.0 is 100%).
    #[must_use]
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Sets the zoom around the view's center, within 20%–250%.
    pub fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let center = self
            .view_size()
            .map_or(point(0., 0.), |(w, h)| point(w / 2., h / 2.));
        self.zoom_at(zoom, center);
        cx.notify();
    }

    /**
     * Fits every table in view (at most 100%). Before the first frame it
     * happens once the size is known.
     */
    pub fn fit_view(&mut self, cx: &mut Context<Self>) {
        let Some((w, h)) = self.view_size() else {
            self.fit_pending = true;
            return;
        };
        self.fit_pending = false;
        let rects = (0..self.tables.len()).map(|ix| self.world_rect(ix));
        if let Some(content) = layout::extent(rects) {
            (self.zoom, self.pan) = layout::fit(content, w, h, FIT_MARGIN, (MIN_ZOOM, MAX_ZOOM));
        }
        cx.notify();
    }

    fn table_ix(&self, id: &str) -> Option<usize> {
        self.tables.iter().position(|t| t.id == id)
    }

    fn view_size(&self) -> Option<(f32, f32)> {
        self.viewport
            .get()
            .map(|b| (f32::from(b.size.width), f32::from(b.size.height)))
    }

    fn world_rect(&self, ix: usize) -> Rect {
        let (w, h) = self.sizes[ix];
        Rect {
            x: self.positions[ix].x,
            y: self.positions[ix].y,
            w,
            h,
        }
    }

    /**
     * A table's rectangle relative to the diagram's top-left corner,
     * with its 1px border (which doesn't scale).
     */
    fn view_rect(&self, ix: usize) -> Rect {
        let r = self.world_rect(ix);
        Rect {
            x: self.pan.x + r.x * self.zoom,
            y: self.pan.y + r.y * self.zoom,
            w: r.w * self.zoom + 2.,
            h: r.h * self.zoom + 2.,
        }
    }

    /// A window position in diagram units.
    fn to_world(&self, position: Point<Pixels>) -> Point<f32> {
        let origin = self
            .viewport
            .get()
            .map_or(point(px(0.), px(0.)), |b| b.origin);
        point(
            (f32::from(position.x - origin.x) - self.pan.x) / self.zoom,
            (f32::from(position.y - origin.y) - self.pan.y) / self.zoom,
        )
    }

    /// Zooms keeping `anchor` (relative to the diagram's corner) still.
    fn zoom_at(&mut self, zoom: f32, anchor: Point<f32>) {
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        // Steps that land next to 100% stop there.
        let zoom = if (zoom - 1.).abs() < 0.03 { 1. } else { zoom };
        let k = zoom / self.zoom;
        self.pan = point(
            anchor.x - (anchor.x - self.pan.x) * k,
            anchor.y - (anchor.y - self.pan.y) * k,
        );
        self.zoom = zoom;
    }

    fn reveal(&mut self, ix: usize) {
        let Some((w, h)) = self.view_size() else {
            return;
        };
        let r = self.view_rect(ix);
        let m = FIT_MARGIN;
        let dx = if r.x < m {
            m - r.x
        } else if r.right() > w - m {
            (w - m - r.right()).max(m - r.x)
        } else {
            0.
        };
        let dy = if r.y < m {
            m - r.y
        } else if r.bottom() > h - m {
            (h - m - r.bottom()).max(m - r.y)
        } else {
            0.
        };
        self.pan = point(self.pan.x + dx, self.pan.y + dy);
    }

    fn select_ix(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        if self.selected != ix {
            self.set_column(None, cx);
            self.selected = ix;
            cx.emit(ErdEvent::Select(ix.map(|ix| self.tables[ix].id.clone())));
        }
        cx.notify();
    }

    /// Selects a column of the selected table (`None`: the whole table).
    fn set_column(&mut self, column: Option<usize>, cx: &mut Context<Self>) {
        if self.selected_column == column {
            return;
        }
        self.selected_column = column;
        let selected = self
            .selected_column()
            .map(|(t, c)| (t.id.clone(), c.name.clone()));
        cx.emit(ErdEvent::SelectColumn(selected));
        cx.notify();
    }

    fn step_column(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(t) = self.selected else {
            cx.propagate();
            return;
        };
        let n = self.tables[t].columns.len();
        if n == 0 {
            return;
        }
        let c = match self.selected_column {
            Some(c) => (c + n).saturating_add_signed(delta) % n,
            None if delta > 0 => 0,
            None => n - 1,
        };
        self.set_column(Some(c), cx);
    }

    fn step_table(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.tables.len();
        if n == 0 {
            return;
        }
        let ix = match self.selected {
            Some(ix) => (ix + n).saturating_add_signed(delta) % n,
            None if delta > 0 => 0,
            None => n - 1,
        };
        self.select_ix(Some(ix), cx);
        self.reveal(ix);
    }

    fn move_selected(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let Some(ix) = self.selected else {
            cx.propagate();
            return;
        };
        let p = self.positions[ix];
        self.positions[ix] = point(p.x + dx, p.y + dy);
        self.pinned[ix] = true;
        cx.emit(ErdEvent::Move {
            id: self.tables[ix].id.clone(),
            position: self.positions[ix],
        });
        cx.notify();
    }

    fn pan_by(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        self.pan = point(self.pan.x + dx, self.pan.y + dy);
        cx.notify();
    }

    fn on_zoom_in(&mut self, _: &ZoomIn, _: &mut Window, cx: &mut Context<Self>) {
        self.set_zoom(self.zoom * ZOOM_STEP, cx);
    }

    fn on_zoom_out(&mut self, _: &ZoomOut, _: &mut Window, cx: &mut Context<Self>) {
        self.set_zoom(self.zoom / ZOOM_STEP, cx);
    }

    fn on_reset_zoom(&mut self, _: &ResetZoom, _: &mut Window, cx: &mut Context<Self>) {
        self.set_zoom(1., cx);
    }

    fn on_fit(&mut self, _: &FitView, _: &mut Window, cx: &mut Context<Self>) {
        self.fit_view(cx);
    }

    fn on_pan_up(&mut self, _: &PanUp, _: &mut Window, cx: &mut Context<Self>) {
        self.pan_by(0., PAN_STEP, cx);
    }

    fn on_pan_down(&mut self, _: &PanDown, _: &mut Window, cx: &mut Context<Self>) {
        self.pan_by(0., -PAN_STEP, cx);
    }

    fn on_pan_left(&mut self, _: &PanLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.pan_by(PAN_STEP, 0., cx);
    }

    fn on_pan_right(&mut self, _: &PanRight, _: &mut Window, cx: &mut Context<Self>) {
        self.pan_by(-PAN_STEP, 0., cx);
    }

    fn on_next(&mut self, _: &SelectNextTable, _: &mut Window, cx: &mut Context<Self>) {
        self.step_table(1, cx);
    }

    fn on_prev(&mut self, _: &SelectPrevTable, _: &mut Window, cx: &mut Context<Self>) {
        self.step_table(-1, cx);
    }

    fn on_move_up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selected(0., -MOVE_STEP, cx);
    }

    fn on_move_down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selected(0., MOVE_STEP, cx);
    }

    fn on_move_left(&mut self, _: &MoveLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selected(-MOVE_STEP, 0., cx);
    }

    fn on_move_right(&mut self, _: &MoveRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selected(MOVE_STEP, 0., cx);
    }

    fn on_confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.selected {
            cx.emit(ErdEvent::Confirm(self.tables[ix].id.clone()));
        }
    }

    fn on_next_column(&mut self, _: &SelectNextColumn, _: &mut Window, cx: &mut Context<Self>) {
        self.step_column(1, cx);
    }

    fn on_prev_column(&mut self, _: &SelectPrevColumn, _: &mut Window, cx: &mut Context<Self>) {
        self.step_column(-1, cx);
    }

    fn on_clear(&mut self, _: &ClearSelection, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_column.is_some() {
            self.set_column(None, cx);
        } else if self.selected.is_some() {
            self.select_ix(None, cx);
        } else {
            cx.propagate();
        }
    }

    fn on_wheel(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        if event.modifiers.secondary() || event.modifiers.control {
            let anchor = self.anchor(event.position);
            self.zoom_at(self.zoom * (dy * 0.005).exp(), anchor);
        } else {
            self.pan = point(self.pan.x + dx, self.pan.y + dy);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_pinch(&mut self, event: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.anchor(event.position);
        self.zoom_at(self.zoom * (1. + event.delta), anchor);
        cx.stop_propagation();
        cx.notify();
    }

    /// A window position relative to the diagram's corner.
    fn anchor(&self, position: Point<Pixels>) -> Point<f32> {
        let origin = self
            .viewport
            .get()
            .map_or(point(px(0.), px(0.)), |b| b.origin);
        point(
            f32::from(position.x - origin.x),
            f32::from(position.y - origin.y),
        )
    }

    fn center_on(&mut self, at: Point<f32>) {
        if let Some((w, h)) = self.view_size() {
            self.pan = point(w / 2. - at.x * self.zoom, h / 2. - at.y * self.zoom);
        }
    }

    /// The part of the diagram in view, in diagram units.
    fn view_world(&self) -> Option<Rect> {
        let (w, h) = self.view_size()?;
        Some(Rect {
            x: -self.pan.x / self.zoom,
            y: -self.pan.y / self.zoom,
            w: w / self.zoom,
            h: h / self.zoom,
        })
    }

    /// The minimap's mapping: every table and the view.
    fn minimap_map(&self) -> Option<layout::MiniMap> {
        let rects = (0..self.tables.len())
            .map(|ix| self.world_rect(ix))
            .chain(self.view_world());
        let content = layout::extent(rects)?;
        Some(layout::MiniMap::new(
            content,
            MINIMAP_W,
            MINIMAP_H,
            MINIMAP_PAD,
        ))
    }

    fn on_minimap_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        let (Some(map), Some(bounds)) = (self.minimap_map(), self.minimap_bounds.get()) else {
            return;
        };
        self.center_on(map.to_world(layout::f32_point(event.position - bounds.origin)));
        self.drag = Some(Drag::Minimap {
            map,
            origin: bounds.origin,
        });
        cx.notify();
    }

    fn on_background_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.drag = Some(Drag::Pan {
            last: event.position,
        });
        self.select_ix(None, cx);
    }

    fn on_table_down(
        &mut self,
        ix: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        self.hover_column(ix, event.position, cx);
        self.select_ix(Some(ix), cx);
        let world = self.to_world(event.position);
        let p = self.positions[ix];
        /*
         * A press on a column's row selects that column; on the title,
         * the whole table.
         */
        let column = layout::column_at(world.y - p.y, self.tables[ix].columns.len());
        self.set_column(column, cx);
        if event.click_count >= 2 {
            cx.emit(ErdEvent::Confirm(self.tables[ix].id.clone()));
            return;
        }
        self.drag = Some(Drag::Table {
            ix,
            grab: point(world.x - p.x, world.y - p.y),
            start: event.position,
            moved: false,
        });
    }

    fn on_drag_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        // Released outside the window: the up never came.
        if !event.dragging() {
            self.end_drag(cx);
            return;
        }
        let world = self.to_world(event.position);
        match &mut self.drag {
            Some(Drag::Pan { last }) => {
                let d = event.position - *last;
                *last = event.position;
                self.pan = point(self.pan.x + f32::from(d.x), self.pan.y + f32::from(d.y));
            }
            Some(Drag::Table {
                ix,
                grab,
                start,
                moved,
            }) => {
                let travel = event.position - *start;
                if !*moved
                    && f32::from(travel.x).abs().max(f32::from(travel.y).abs()) < DRAG_THRESHOLD
                {
                    return;
                }
                *moved = true;
                self.positions[*ix] = point((world.x - grab.x).round(), (world.y - grab.y).round());
                self.pinned[*ix] = true;
            }
            Some(Drag::Minimap { map, origin }) => {
                let at = map.to_world(layout::f32_point(event.position - *origin));
                self.center_on(at);
            }
            None => return,
        }
        cx.notify();
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(Drag::Table {
            ix, moved: true, ..
        }) = self.drag
        {
            cx.emit(ErdEvent::Move {
                id: self.tables[ix].id.clone(),
                position: self.positions[ix],
            });
        }
        self.drag = None;
        cx.notify();
    }

    fn open_menu(
        &mut self,
        ix: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        /*
         * Focused first, so closing the menu gives focus back to the
         * diagram; GPUI's focus-on-mouse-down would take it back.
         */
        window.focus(&self.focus_handle, cx);
        window.prevent_default();
        self.select_ix(Some(ix), cx);
        self.menu_target = Some(ix);
        self.menu_state
            .update(cx, |s, cx| s.open_at(position, window, cx));
        cx.notify();
    }

    fn render_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let build = self.menu_build.as_ref()?;
        let table = self.tables.get(self.menu_target?)?;
        let (open, highlighted) = {
            let s = self.menu_state.read(cx);
            (s.open, s.highlighted)
        };
        if !open {
            return None;
        }
        let menu = build(ContextMenu::new("erd-menu"), table, window, cx);
        let panel = menu_panel(
            menu.entries,
            &self.menu_state,
            highlighted,
            menu.min_width,
            cx,
        );
        Some(render_layer(&self.menu_state, PopupAlign::Start, panel, cx).into_any_element())
    }

    /// The table and column under the pointer (`None` column: the title).
    fn hover_focus(&self) -> Option<(usize, Option<usize>)> {
        self.hovered.map(|t| (t, self.hovered_column))
    }

    /// The table and column selected (pinned by a click).
    fn select_focus(&self) -> Option<(usize, Option<usize>)> {
        self.selected.map(|t| (t, self.selected_column))
    }

    /**
     * The highlighted tables and columns: the selection stays lit while
     * the hover adds its own.
     */
    fn focuses(&self) -> impl Iterator<Item = (usize, Option<usize>)> {
        self.select_focus().into_iter().chain(self.hover_focus())
    }

    fn is_focused(&self, ix: usize) -> bool {
        self.focuses().any(|(t, _)| t == ix)
    }

    /**
     * Whether a relation is highlighted: it touches a focused column, or
     * a focused table when no column is (see [`Self::focuses`]).
     */
    fn lit_link(&self, link: &Link) -> bool {
        self.focuses().any(|focus| match focus {
            (t, Some(c)) => link.from == (t, c) || link.to == (t, c),
            (t, None) => link.from.0 == t || link.to.0 == t,
        })
    }

    fn clear_hover(&mut self) {
        self.hovered = None;
        self.hovered_column = None;
    }

    fn hover_column(&mut self, ix: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        let y = self.to_world(position).y - self.positions[ix].y;
        let column = layout::column_at(y, self.tables[ix].columns.len());
        if self.hovered != Some(ix) || self.hovered_column != column {
            self.hovered = Some(ix);
            self.hovered_column = column;
            cx.notify();
        }
    }

    fn hover_at(&mut self, ix: Option<usize>, position: Point<Pixels>, cx: &mut Context<Self>) {
        match ix {
            Some(ix) => self.hover_column(ix, position, cx),
            None if self.hovered.is_some() => {
                self.clear_hover();
                cx.notify();
            }
            None => {}
        }
    }

    /**
     * Brings the routes up to date with the positions and line style.
     * After a move only the relations the moved tables can affect are
     * routed again, so dragging stays cheap in a large diagram.
     */
    fn update_routes(&mut self) {
        let style = self.line_style;
        let moved: Option<Vec<usize>> = self
            .routes
            .as_ref()
            .filter(|cache| cache.style == style)
            .map(|cache| {
                (0..self.positions.len())
                    .filter(|&ix| cache.positions[ix] != self.positions[ix])
                    .collect()
            });
        if moved.as_ref().is_some_and(Vec::is_empty) {
            return;
        }
        self.layout_gen += 1;
        let rects: Vec<Rect> = (0..self.tables.len())
            .map(|ix| self.world_rect(ix))
            .collect();
        let route = |link: &Link| route_link(link, &rects, style);
        if let (Some(moved), Some(cache)) = (moved, &mut self.routes) {
            let changed: Vec<Rect> = moved
                .iter()
                .flat_map(|&ix| {
                    let old = cache.positions[ix];
                    [
                        Rect {
                            x: old.x,
                            y: old.y,
                            ..rects[ix]
                        },
                        rects[ix],
                    ]
                })
                .collect();
            for (link, r) in self.links.iter().zip(&mut cache.routes) {
                if moved.contains(&link.from.0)
                    || moved.contains(&link.to.0)
                    || changed.iter().any(|c| layout::affected(r, *c))
                {
                    *r = route(link);
                }
            }
            cache.positions.clone_from(&self.positions);
            return;
        }
        self.routes = Some(RouteCache {
            positions: self.positions.clone(),
            style,
            routes: self.links.iter().map(route).collect(),
        });
    }

    /**
     * A diagram point relative to the diagram's corner (inside its 1px
     * border, like the tables' content).
     */
    fn to_view(&self, p: Point<f32>) -> Point<f32> {
        point(
            self.pan.x + p.x * self.zoom + 1.,
            self.pan.y + p.y * self.zoom + 1.,
        )
    }

    /**
     * A route on screen but without the pan (see [`LinkCache`]); its
     * ends move out onto the tables' borders, which don't scale.
     */
    fn zoomed_route(&self, route: &Route) -> Route {
        let z = self.zoom;
        let map = |p: Point<f32>| point(p.x * z + 1., p.y * z + 1.);
        let mut line: Vec<Point<f32>> = route.line.iter().map(|p| map(*p)).collect();
        let nudge = |p: Point<f32>, dir: f32| point(p.x + dir, p.y);
        let start = nudge(map(route.start), route.start_dir);
        let end = nudge(map(route.end), route.end_dir);
        if let Some(first) = line.first_mut() {
            *first = start;
        }
        if let Some(last) = line.last_mut() {
            *last = end;
        }
        Route {
            start,
            start_dir: route.start_dir,
            end,
            end_dir: route.end_dir,
            line,
        }
    }

    fn link_shape(&self, link: &Link, route: &Route) -> LinkShape {
        LinkShape {
            route: self.zoomed_route(route),
            from_end: link.from_end,
            to_end: link.to_end,
            dashed: link.dashed,
        }
    }

    /**
     * The plain relation paths for the view and the scale to paint them
     * at. They're rebuilt when the layout, colors or flow change or the
     * view leaves the region they cover; while the zoom moves, the last
     * ones are scaled (lines a little thicker or thinner) until the scale
     * passes 80%–125% or the zoom settles.
     */
    fn plain_links(
        &mut self,
        view: Option<Rect>,
        phase: Option<f32>,
        cx: &App,
    ) -> (Rc<Paths>, f32) {
        let c = cx.theme().colors;
        let key = LinkKey {
            zoom: self.zoom,
            layout: self.layout_gen,
            colors: (c.muted_foreground, c.background),
            markers: self.zoom >= scene::DETAIL_ZOOM,
            phase,
        };
        // Markers reach a little past the line.
        let seen = view.map(|v| v.inflate(24.));
        #[allow(clippy::float_cmp)] // Any change, however small, is a zoom in progress.
        let zooming = self.last_zoom != self.zoom;
        self.last_zoom = self.zoom;
        if let Some(cache) = &self.link_cache
            && seen.is_none_or(|v| cache.region.encloses(v))
        {
            if cache.key == key {
                return (cache.paths.clone(), 1.);
            }
            let scale = key.zoom / cache.key.zoom;
            let same = LinkKey {
                zoom: cache.key.zoom,
                ..key
            };
            if zooming && cache.key == same && (0.8..=1.25).contains(&scale) {
                return (cache.paths.clone(), scale);
            }
        }
        /*
         * Built with room around the view, so panning reuses them; not
         * while zooming or flowing, when a rebuild must stay small.
         */
        let region = match seen {
            Some(v) if phase.is_none() && !zooming => v.inflate(v.w.max(v.h) * 0.3),
            Some(v) => v,
            None => Rect {
                x: f32::MIN / 4.,
                y: f32::MIN / 4.,
                w: f32::MAX / 2.,
                h: f32::MAX / 2.,
            },
        };
        let routes = self.routes.as_ref().map_or(&[][..], |r| &r.routes[..]);
        let shapes: Vec<LinkShape> = self
            .links
            .iter()
            .zip(routes)
            .filter(|(_, route)| region.overlaps(layout::bounds(route)))
            .map(|(link, route)| self.link_shape(link, route))
            .collect();
        let paths = Rc::new(scene::link_paths(
            &shapes,
            false,
            key.zoom,
            key.markers,
            phase,
            (c.muted_foreground.opacity(0.7), c.background),
        ));
        self.link_cache = Some(LinkCache {
            key,
            region,
            paths: paths.clone(),
        });
        (paths, 1.)
    }

    fn render_minimap(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let map = self.minimap_map()?;
        let c = cx.theme().colors;
        let focused: Vec<usize> = self.focuses().map(|(t, _)| t).collect();
        /*
         * Re-mapped only when the mapping, the layout, the focus or the
         * colors change (not on every pan inside the diagram).
         */
        let key = (map, self.layout_gen, focused, c.ring);
        let groups = match &self.minimap_cache {
            Some(cache) if cache.key == key => cache.groups.clone(),
            _ => {
                let mut groups: Vec<(Hsla, Vec<Rect>)> = Vec::new();
                for ix in 0..self.tables.len() {
                    let color = if key.2.contains(&ix) {
                        c.ring
                    } else {
                        self.tables[ix]
                            .color
                            .map_or(c.muted_foreground.opacity(0.4), |i| c.chart(i).opacity(0.6))
                    };
                    let r = map.rect(self.world_rect(ix));
                    match groups.iter_mut().find(|(g, _)| *g == color) {
                        Some((_, rects)) => rects.push(r),
                        None => groups.push((color, vec![r])),
                    }
                }
                // The focused tables last, over the others.
                groups.sort_by_key(|(g, _)| *g == c.ring);
                let groups = Rc::new(groups);
                self.minimap_cache = Some(MiniCache {
                    key,
                    groups: groups.clone(),
                });
                groups
            }
        };
        let view = self.view_world().map(|v| map.rect(v));
        let cell = self.minimap_bounds.clone();
        let frame = c.primary;
        let to_bounds = |origin: Point<Pixels>, r: Rect| {
            Bounds::new(
                point(origin.x + px(r.x), origin.y + px(r.y)),
                size(px(r.w.max(1.)), px(r.h.max(1.))),
            )
        };
        Some(
            div()
                .id("erd-minimap")
                .absolute()
                .left(px(12.))
                .bottom(px(12.))
                .w(px(MINIMAP_W + 2.))
                .h(px(MINIMAP_H + 2.))
                .border_1()
                .border_color(c.border)
                .bg(c.background)
                .radius(Radius::Md, cx)
                .overflow_hidden()
                .occlude()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_minimap_down))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            cell.set(Some(bounds));
                            let origin = bounds.origin;
                            window.with_content_mask(
                                Some(gpui::ContentMask { bounds }),
                                |window| {
                                    scene::paint_rects(&groups, layout::f32_point(origin), window);
                                    if let Some(v) = view {
                                        window.paint_quad(outline(
                                            to_bounds(origin, v),
                                            frame,
                                            gpui::BorderStyle::Solid,
                                        ));
                                    }
                                },
                            );
                        },
                    )
                    .size_full(),
                ),
        )
    }

    /**
     * Pulsing placeholder tables joined by two relations, centered on the
     * grid; the view has no handlers while loading.
     */
    fn render_loading(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        /**
         * Each card: left, top, width and its rows' name widths (as a
         * fraction of the room left of the type).
         */
        const CARDS: [(f32, f32, f32, &[f32]); 3] = [
            (0., 24., 176., &[0.35, 0.7, 0.5, 0.6]),
            (336., 0., 176., &[0.3, 0.75, 0.55]),
            (336., 148., 176., &[0.3, 0.65]),
        ];
        /// Relations from the first card's rows to the others' first rows.
        const LINKS: [(usize, usize); 2] = [(0, 1), (1, 2)];
        const SIZE: (f32, f32) = (512., 240.);

        let theme = cx.theme();
        let c = theme.colors;
        let pulse = if cx.reduce_motion() {
            0.5
        } else {
            window.request_animation_frame();
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0., |d| d.as_secs_f32());
            0.5 + 0.5 * (t * 3.).sin()
        };
        let shade = c.muted_foreground.opacity(0.12 + 0.12 * pulse);
        let line = c.muted_foreground.opacity(0.2 + 0.15 * pulse);
        let row_y = |top: f32, row: usize| top + 1. + HEADER + ROW * (row as f32 + 0.5);
        let cards = CARDS
            .iter()
            .map(|&(x, y, w, rows)| loading_card(point(x, y), w, rows, shade, cx));
        let lines: Vec<[Point<f32>; 4]> = LINKS
            .iter()
            .map(|&(from_row, to)| {
                let (x0, y0, w0, _) = CARDS[0];
                let (x1, y1, _, _) = CARDS[to];
                let (a, b) = (x0 + w0, x1);
                let mid = f32::midpoint(a, b);
                let (ya, yb) = (row_y(y0, from_row), row_y(y1, 0));
                [point(a, ya), point(mid, ya), point(mid, yb), point(b, yb)]
            })
            .collect();

        let viewport = self.viewport.clone();
        let grid = self.show_grid.then_some(c.border);
        div()
            .id(("erd", cx.entity_id()))
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .bg(c.background)
            .when(self.focus_ring, |this| {
                this.border_1()
                    .border_color(gpui::transparent_black())
                    .focus_ring(cx)
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        viewport.set(Some(bounds));
                        if let Some(color) = grid {
                            scene::paint_grid(bounds, GRID, point(0., 0.), color, window);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(SIZE.0))
                    .h(px(SIZE.1))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, _| {
                                let o = bounds.origin;
                                for points in &lines {
                                    let points: Vec<Point<f32>> = points
                                        .iter()
                                        .map(|p| point(f32::from(o.x) + p.x, f32::from(o.y) + p.y))
                                        .collect();
                                    paint::stroke(&points, 1.25, line, window);
                                }
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .children(cards),
            )
            .into_any_element()
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let button = |id: &'static str, icon: IconName, tip: &'static str| {
            Button::new(id).icon(icon).ghost().xsmall().tooltip(tip)
        };
        div()
            .id("erd-controls")
            .absolute()
            .right(px(12.))
            .bottom(px(12.))
            .flex()
            .items_center()
            .border_1()
            .border_color(c.border)
            .bg(c.background)
            .radius(Radius::Md, cx)
            .occlude()
            // Keeps presses from starting a pan underneath.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                button("zoom-out", IconName::ZoomOut, "Zoom out").on_click(
                    cx.listener(|this, _, _, cx| this.set_zoom(this.zoom / ZOOM_STEP, cx)),
                ),
            )
            .child(
                Button::new("zoom-reset")
                    .label(format!("{:.0}%", self.zoom * 100.))
                    .ghost()
                    .xsmall()
                    .tooltip("Reset to 100%")
                    .on_click(cx.listener(|this, _, _, cx| this.set_zoom(1., cx))),
            )
            .child(
                button("zoom-in", IconName::ZoomIn, "Zoom in").on_click(
                    cx.listener(|this, _, _, cx| this.set_zoom(this.zoom * ZOOM_STEP, cx)),
                ),
            )
            .child(
                button("fit", IconName::Maximize, "Fit to view")
                    .on_click(cx.listener(|this, _, _, cx| this.fit_view(cx))),
            )
    }
}

/// A relation's route in diagram units, around the tables at `rects`.
fn route_link(link: &Link, rects: &[Rect], style: ErdLineStyle) -> Route {
    let (a, b) = (rects[link.from.0], rects[link.to.0]);
    layout::route(
        a,
        a.y + layout::column_y(link.from.1),
        b,
        b.y + layout::column_y(link.to.1),
        style,
        rects,
    )
}

impl EventEmitter<ErdEvent> for Erd {}

impl Focusable for Erd {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Erd {
    #[allow(clippy::too_many_lines)] // The scene's parts, the canvas, then the layers.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.loading {
            return self.render_loading(window, cx);
        }
        let theme = cx.theme();
        let c = theme.colors;
        let style = scene::Style {
            colors: c,
            font: font(theme.mono_font_family.clone()),
            radius: theme.radius(Radius::Lg),
            label_radius: theme.radius(Radius::Sm),
            zoom: self.zoom,
        };
        self.update_routes();
        /*
         * Until the first fit, nothing is drawn, so the diagram never
         * shows a frame at the unfitted view.
         */
        let hidden = self.fit_pending && !self.tables.is_empty();
        let view = self.view_size();
        let view_world = self.view_world();
        let flowing = self.animated && !cx.reduce_motion() && !self.links.is_empty() && !hidden;
        let phase = flowing.then(|| {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0., |d| d.as_secs_f64());
            #[allow(clippy::cast_possible_truncation)] // A phase within one period.
            let phase = ((secs * f64::from(FLOW_SPEED)) % 10.) as f32;
            phase
        });
        let (plain, plain_scale) = if hidden {
            (Rc::default(), 1.)
        } else {
            self.plain_links(view_world, phase, cx)
        };

        /*
         * Highlighted relations (drawn over the plain ones), the rows they
         * light, and the labels in view.
         */
        let mut lit_rows: HashSet<(usize, usize)> = self
            .focuses()
            .filter_map(|(t, col)| Some((t, col?)))
            .collect();
        let mut lit_shapes = Vec::new();
        let mut labels = Vec::new();
        let routes = self.routes.as_ref().map_or(&[][..], |r| &r.routes[..]);
        let seen = view_world.map(|v| v.inflate(24.));
        for (link, route) in self.links.iter().zip(routes) {
            let on = self.lit_link(link);
            if on {
                lit_rows.insert(link.from);
                lit_rows.insert(link.to);
            }
            let label = self.relations[link.relation]
                .label
                .as_ref()
                .filter(|_| self.zoom >= LABEL_MIN_ZOOM);
            if hidden
                || (!on && label.is_none())
                || seen.is_some_and(|v| !v.overlaps(layout::bounds(route)))
            {
                continue;
            }
            if on {
                lit_shapes.push(self.link_shape(link, route));
            }
            if let Some(text) = label
                && let Some(mid) = layout::midpoint(&route.line)
            {
                let at = self.to_view(mid);
                if view.is_none_or(|(w, h)| {
                    at.x >= -200. && at.x <= w + 200. && at.y >= -20. && at.y <= h + 20.
                }) {
                    labels.push(Label {
                        text: text.clone(),
                        at,
                        lit: on,
                    });
                }
            }
        }
        let detail = self.zoom >= scene::DETAIL_ZOOM;
        let lit = scene::link_paths(
            &lit_shapes,
            true,
            self.zoom,
            detail,
            phase,
            (c.primary, c.background),
        );

        /*
         * Only tables overlapping the view are painted; the selected
         * table, then the hovered one, last, over their neighbors.
         */
        let mut order: Vec<usize> = if hidden {
            Vec::new()
        } else {
            (0..self.tables.len())
                .filter(|&ix| {
                    view.is_none_or(|(w, h)| {
                        let r = self.view_rect(ix);
                        r.right() >= 0. && r.x <= w && r.bottom() >= 0. && r.y <= h
                    })
                })
                .collect()
        };
        for (top, _) in self.focuses() {
            if let Some(pos) = order.iter().position(|&ix| ix == top) {
                let top = order.remove(pos);
                order.push(top);
            }
        }
        let cards: Vec<Card> = order
            .into_iter()
            .map(|ix| Card {
                ix,
                rect: self.view_rect(ix),
                focused: self.is_focused(ix),
                lit_rows: lit_rows
                    .iter()
                    .filter(|(t, _)| *t == ix)
                    .map(|&(_, col)| col)
                    .collect(),
            })
            .collect();
        let hit_rects: Vec<Rect> = cards.iter().map(|card| card.rect).collect();

        let entity = cx.entity().downgrade();
        let viewport = self.viewport.clone();
        let tables = self.tables.clone();
        let fit_pending = self.fit_pending;
        let dragging = self.drag.is_some();
        let menu = self.menu_build.is_some();
        let pan = self.pan;
        let grid = self
            .show_grid
            .then(|| (scene::grid_step(GRID, self.zoom), c.border));

        div()
            .id(("erd", cx.entity_id()))
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_zoom_in))
            .on_action(cx.listener(Self::on_zoom_out))
            .on_action(cx.listener(Self::on_reset_zoom))
            .on_action(cx.listener(Self::on_fit))
            .on_action(cx.listener(Self::on_pan_up))
            .on_action(cx.listener(Self::on_pan_down))
            .on_action(cx.listener(Self::on_pan_left))
            .on_action(cx.listener(Self::on_pan_right))
            .on_action(cx.listener(Self::on_next))
            .on_action(cx.listener(Self::on_prev))
            .on_action(cx.listener(Self::on_move_up))
            .on_action(cx.listener(Self::on_move_down))
            .on_action(cx.listener(Self::on_move_left))
            .on_action(cx.listener(Self::on_move_right))
            .on_action(cx.listener(Self::on_next_column))
            .on_action(cx.listener(Self::on_prev_column))
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_clear))
            .on_scroll_wheel(cx.listener(Self::on_wheel))
            .on_pinch(cx.listener(Self::on_pinch))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_background_down))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(c.background)
            .when(self.focus_ring, |this| {
                this.border_1()
                    .border_color(gpui::transparent_black())
                    .focus_ring(cx)
            })
            .when(dragging, Styled::cursor_grabbing)
            .child(
                canvas(
                    move |bounds, window, _| {
                        let o = layout::f32_point(bounds.origin);
                        hit_rects
                            .iter()
                            .map(|r| {
                                let at = point(px(o.x + r.x), px(o.y + r.y));
                                let b = Bounds::new(at, size(px(r.w), px(r.h)));
                                window.insert_hitbox(b, HitboxBehavior::Normal)
                            })
                            .collect::<Vec<Hitbox>>()
                    },
                    move |bounds, hitboxes, window, cx| {
                        viewport.set(Some(bounds));
                        if fit_pending {
                            /*
                             * After this frame, now that the size is known;
                             * a notify during paint would be dropped.
                             */
                            let entity = entity.clone();
                            cx.defer(move |cx| {
                                entity.update(cx, Erd::fit_view).ok();
                            });
                        }
                        let o = layout::f32_point(bounds.origin);
                        if let Some((step, color)) = grid {
                            scene::paint_grid(bounds, step, pan, color, window);
                        }
                        let by = point(o.x + pan.x, o.y + pan.y);
                        scene::paint_paths(&plain, plain_scale, by, window);
                        scene::paint_paths(&lit, 1., by, window);
                        for label in &labels {
                            style.paint_label(label, o, window);
                        }
                        for card in &cards {
                            /*
                             * One layer per table: its parts share one
                             * draw order (quads, then paths, then glyphs)
                             * instead of each taking a spot in the scene's
                             * bounds tree.
                             */
                            let r = card.rect;
                            let at = point(px(o.x + r.x), px(o.y + r.y));
                            window.paint_layer(Bounds::new(at, size(px(r.w), px(r.h))), |window| {
                                style.paint_table(&tables[card.ix], card, o, detail, window, cx);
                            });
                        }
                        if !dragging {
                            for hitbox in &hitboxes {
                                window.set_cursor_style(CursorStyle::OpenHand, hitbox);
                            }
                        }
                        let hits = cards.iter().map(|card| card.ix).zip(hitboxes).collect();
                        listen_tables(entity.clone(), Rc::new(hits), menu, window);
                        if phase.is_some() {
                            window.request_animation_frame();
                        }
                        if dragging {
                            listen_drag(entity.clone(), window);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .when(self.tables.is_empty(), |this| {
                this.flex().items_center().justify_center().child(
                    div()
                        .text_color(c.muted_foreground)
                        .child(self.empty_text.clone()),
                )
            })
            .when(self.show_controls && !self.tables.is_empty(), |this| {
                this.child(self.render_controls(cx))
            })
            .when(self.show_minimap && !self.tables.is_empty(), |this| {
                this.children(self.render_minimap(cx))
            })
            .children(self.render_menu(window, cx))
            .into_any_element()
    }
}

/**
 * A placeholder table at `at`: a title bar and one name/type bar pair
 * per row (`rows` holds the names' widths as fractions).
 */
fn loading_card(at: Point<f32>, w: f32, rows: &[f32], shade: Hsla, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    let bar = theme.radius(Radius::Sm);
    let room = w - 2. * PAD_X - ICON - 40.;
    div()
        .absolute()
        .left(px(at.x))
        .top(px(at.y))
        .w(px(w))
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(theme.colors.card)
        .border_1()
        .border_color(theme.colors.border)
        .rounded(theme.radius(Radius::Lg))
        .child(
            div()
                .h(px(HEADER))
                .px(px(PAD_X))
                .flex()
                .items_center()
                .bg(theme.colors.muted)
                .child(div().h(px(8.)).w(px(w * 0.45)).bg(shade).rounded(bar)),
        )
        .children(rows.iter().map(|&f| {
            div()
                .h(px(ROW))
                .pl(px(PAD_X + ICON))
                .pr(px(PAD_X))
                .flex()
                .items_center()
                .justify_between()
                .child(div().h(px(6.)).w(px(room * f)).bg(shade).rounded(bar))
                .child(div().h(px(6.)).w(px(32.)).bg(shade).rounded(bar))
        }))
}

/// While a drag runs, follows the pointer anywhere in the window.
fn listen_drag(entity: gpui::WeakEntity<Erd>, window: &mut Window) {
    window.on_mouse_event({
        let entity = entity.clone();
        move |event: &MouseMoveEvent, phase, _, cx| {
            if phase.bubble() {
                entity
                    .update(cx, |this, cx| this.on_drag_move(event, cx))
                    .ok();
            }
        }
    });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() {
            entity.update(cx, Erd::end_drag).ok();
        }
    });
}

/**
 * Hover, presses and right-clicks on the painted tables; `hits` are
 * their hitboxes in paint order, so the last one hovered is on top.
 */
fn listen_tables(
    entity: gpui::WeakEntity<Erd>,
    hits: Rc<Vec<(usize, Hitbox)>>,
    menu: bool,
    window: &mut Window,
) {
    fn top(hits: &[(usize, Hitbox)], window: &Window) -> Option<usize> {
        hits.iter()
            .rev()
            .find(|(_, hitbox)| hitbox.is_hovered(window))
            .map(|(ix, _)| *ix)
    }
    window.on_mouse_event({
        let entity = entity.clone();
        let hits = hits.clone();
        move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.bubble() {
                let hit = top(&hits, window);
                entity
                    .update(cx, |this, cx| this.hover_at(hit, event.position, cx))
                    .ok();
            }
        }
    });
    window.on_mouse_event({
        let entity = entity.clone();
        move |event: &MouseExitEvent, phase, _, cx| {
            if phase.bubble() {
                entity
                    .update(cx, |this, cx| this.hover_at(None, event.position, cx))
                    .ok();
            }
        }
    });
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if !phase.bubble() {
            return;
        }
        let Some(ix) = top(&hits, window) else {
            return;
        };
        match event.button {
            MouseButton::Left => {
                entity
                    .update(cx, |this, cx| this.on_table_down(ix, event, window, cx))
                    .ok();
            }
            MouseButton::Right if menu => {
                entity
                    .update(cx, |this, cx| {
                        this.open_menu(ix, event.position, window, cx);
                    })
                    .ok();
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests;
