/*!
 * `ShapeMap`: many features' shapes (a table's rows, say) on one pannable,
 * zoomable view, with an area tool and an optional map under geographic ones.
 */

mod globe;
mod hit;
mod layout;
mod outlines;
mod picture;
mod scene;
#[cfg(test)]
mod tests;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Bounds, Context, EntityId, EventEmitter, FocusHandle, Focusable, Image,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, Point, Render,
    ScrollWheelEvent, SharedString, Task, WeakEntity, Window, canvas, div, img, point, prelude::*,
    px,
};

use super::shape_view::{Extent, Fit, ShapeViewPart, paint_part};
use crate::{
    components::{Button, Toggle},
    icon::IconName,
    styled::{Disableable as _, Sizable as _, StyledExt as _},
    theme::{ActiveTheme, Radius, Size},
};
pub use globe::{MapTiles, Tile};
use hit::Placed;
pub use layout::{MapLayout, MapPage, PageOrientation, Paper};
use outlines::Land;
pub use outlines::MapOutlines;
pub use picture::MapPicture;
use scene::{PlacedTile, Scene, SceneParts};

const CLICK_SLOP: f32 = 3.;
const ZOOM_RANGE: (f64, f64) = (0.125, 1e6);
const ZOOM_STEP: f64 = 1.5;
const SELECTED_WEIGHT: f32 = 1.5;
/// As tile servers ask of apps (OpenStreetMap's two connections).
const TILES_AT_ONCE: usize = 2;
const TILE_BATCH: Duration = Duration::from_millis(30);
const TILE_RETRY: Duration = Duration::from_secs(30);
const TILES_KEPT: usize = 256;
const DARK_TILES_DIM: f32 = 0.3;
const LAND_ALPHA: f32 = 0.8;
const EDGE_ALPHA: f32 = 0.35;

/// One feature: its caller's id (a row index) and its parts.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeFeature {
    /// The caller's id, reported when it is picked.
    pub id: usize,
    /// What it is drawn as.
    pub parts: Arc<[ShapeViewPart]>,
}

/// Emitted by [`ShapeMap`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShapeMapEvent {
    /**
     * A press (not a drag) on the view: the feature under it, if any, and
     * whether Shift or Cmd/Ctrl was held, to add to the selection.
     */
    Picked {
        /// The feature's id; `None` on empty ground.
        id: Option<usize>,
        /// Whether to add to the selection rather than replace it.
        extend: bool,
    },
    /**
     * Save as image was pressed: write [`ShapeMap::picture`]'s PNG where
     * the user says.
     */
    SaveImage,
    /**
     * Print layout was pressed: ask for a [`MapLayout`] and write
     * [`MapPicture::layout`]'s page where the user says.
     */
    SaveLayout,
    /// A box drawn with the area tool, in the shapes' units.
    Area {
        /// Its west and south edges.
        min: (f64, f64),
        /// Its east and north edges.
        max: (f64, f64),
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct View {
    scale: f64,
    center: (f64, f64),
}

impl View {
    /// A lone point gets a unit (a degree, a metre) a hundred pixels across.
    fn fitting(extent: Extent, width: f32, height: f32) -> Self {
        Self {
            scale: extent.scale_in(width, height).unwrap_or(100.),
            center: extent.center(),
        }
    }

    fn now(panned: Option<Self>, extent: Option<Extent>, width: f32, height: f32) -> Option<Self> {
        panned.or_else(|| Some(Self::fitting(extent?, width, height)))
    }
}

#[derive(Default)]
struct Due {
    batch: bool,
    retry: bool,
}

enum TileState {
    /**
     * On its way: dropping the task gives it up, and the caller's fetch
     * may then skip the download if it hasn't begun.
     */
    Loading {
        _task: Task<()>,
    },
    Ready(Arc<Image>),
    Failed(Instant),
}

impl TileState {
    fn settled(&self) -> bool {
        !matches!(self, Self::Failed(at) if at.elapsed() >= TILE_RETRY)
    }
}

struct TileLayer {
    source: MapTiles,
    tiles: HashMap<Tile, TileState>,
}

impl TileLayer {
    fn in_flight(&self) -> usize {
        self.tiles
            .values()
            .filter(|state| matches!(state, TileState::Loading { .. }))
            .count()
    }
}

struct Drag {
    start: Point<Pixels>,
    last: Point<Pixels>,
    moved: bool,
    extend: bool,
    area: bool,
}

/// Features drawn north up with one scale for both axes, in their own
/// units (longitude and latitude, or metres). Stateful: create with
/// `cx.new`, give it a bounded size, feed it with [`Self::set_features`]
/// and [`Self::set_selected`], and follow [`ShapeMapEvent`].
///
/// It starts fitted to every feature. Drag to pan; Cmd/Ctrl+scroll or
/// pinch to zoom around the pointer, plain scroll to pan; the corner's
/// buttons zoom, fit everything and zoom to the selection. With
/// [`Self::set_area_tool`], one more button arms a drag that draws a box,
/// [`ShapeMapEvent::Area`].
///
/// ```ignore
/// let map = cx.new(ShapeMap::new);
/// map.update(cx, |map, cx| {
///     map.set_features(vec![ShapeFeature { id: 0, parts: parts.into() }], cx)
/// });
/// cx.subscribe(&map, |this, _, event: &ShapeMapEvent, cx| { /* ... */ }).detach();
/// ```
pub struct ShapeMap {
    features: Arc<[ShapeFeature]>,
    geographic: bool,
    drawn: Arc<[ShapeFeature]>,
    extent: Option<Extent>,
    outlines: MapOutlines,
    land: Rc<RefCell<Land>>,
    tiles: Option<TileLayer>,
    /// Counts tile sources set, so a tile from an old one is dropped.
    tile_source: u64,
    due: Due,
    selected: HashSet<usize>,
    /// `None` while fitted to every feature, which follows resizes.
    view: Option<View>,
    viewport: Rc<Cell<Option<Bounds<Pixels>>>>,
    drag: Option<Drag>,
    area_tool: Option<SharedString>,
    drawing: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<ShapeMapEvent> for ShapeMap {}

impl Focusable for ShapeMap {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ShapeMap {
    /// An empty map.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            features: Arc::from([]),
            geographic: false,
            drawn: Arc::from([]),
            extent: None,
            outlines: MapOutlines::default(),
            land: Rc::default(),
            tiles: None,
            tile_source: 0,
            due: Due::default(),
            selected: HashSet::new(),
            view: None,
            viewport: Rc::default(),
            drag: None,
            area_tool: None,
            drawing: false,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Shows `features` (drawn in order, later ones on top) and fits them.
    pub fn set_features(&mut self, features: Vec<ShapeFeature>, cx: &mut Context<Self>) {
        self.features = features.into();
        self.project();
        cx.notify();
    }

    /**
     * Takes the features as longitude and latitude (or not): drawn in Web
     * Mercator, as web maps are, with the outlines and tiles under them.
     */
    pub fn set_geographic(&mut self, geographic: bool, cx: &mut Context<Self>) {
        if geographic != self.geographic {
            self.geographic = geographic;
            self.project();
            cx.notify();
        }
    }

    /**
     * Land and borders (longitude and latitude) drawn faintly under
     * geographic features: polygons filled, lines stroked.
     */
    pub fn set_outlines(&mut self, outlines: MapOutlines, cx: &mut Context<Self>) {
        self.outlines = outlines;
        self.land = Rc::default();
        cx.notify();
    }

    /**
     * Tiles from `source` under geographic features, credited in the
     * corner, or none. Fetched as the view needs them, a few at a time,
     * nearest the middle first.
     */
    pub fn set_tiles(&mut self, source: Option<MapTiles>, cx: &mut Context<Self>) {
        // The same source again keeps the tiles had and on their way.
        if self.tiles.as_ref().map(|layer| &layer.source) == source.as_ref() {
            return;
        }
        self.tile_source += 1;
        self.tiles = source.map(|source| TileLayer {
            source,
            tiles: HashMap::new(),
        });
        cx.notify();
    }

    /// Nearest the middle first; `None` without tiles or before the first paint.
    fn wanted_tiles(&self) -> Option<(Fit, Vec<Tile>)> {
        if !self.geographic {
            return None;
        }
        self.tiles.as_ref()?;
        let (width, height) = self.size()?;
        let view = self.view_now(width, height)?;
        let fit = Self::fit_at(view, width, height);
        let shown = fit.shown(width, height);
        let zoom = globe::zoom_for(view.scale);
        Some((fit, globe::covering(shown.min, shown.max, zoom)))
    }

    fn fetch_tiles(&mut self, wanted: &[Tile], cx: &mut Context<Self>) {
        let source = self.tile_source;
        let Some(layer) = &mut self.tiles else {
            return;
        };
        let wanted_set: HashSet<Tile> = wanted.iter().copied().collect();
        /*
         * Tiles on their way that the view has left are given up, so they
         * don't keep the ones it now shows waiting.
         */
        layer.tiles.retain(|tile, state| {
            !matches!(state, TileState::Loading { .. }) || wanted_set.contains(tile)
        });
        if layer.tiles.len() > TILES_KEPT {
            layer.tiles.retain(|tile, _| wanted_set.contains(tile));
        }
        let mut in_flight = layer.in_flight();
        for &tile in wanted {
            if in_flight >= TILES_AT_ONCE {
                break;
            }
            if layer.tiles.get(&tile).is_some_and(TileState::settled) {
                continue;
            }
            in_flight += 1;
            let fetch = layer.source.fetch.clone();
            let task = cx.spawn(async move |this, cx| {
                let bytes = fetch(tile).await;
                this.update(cx, |this, cx| this.tile_arrived(tile, source, bytes, cx))
                    .ok();
            });
            layer.tiles.insert(tile, TileState::Loading { _task: task });
        }
        // Drawn again once failed tiles may be asked for again, idle or not.
        let waiting = layer
            .tiles
            .values()
            .any(|state| matches!(state, TileState::Failed(_)));
        if waiting {
            self.repaint_after(TILE_RETRY, |map| &mut map.due.retry, cx);
        }
    }

    fn tile_arrived(
        &mut self,
        tile: Tile,
        source: u64,
        bytes: Option<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        let Some(layer) = self.tiles.as_mut().filter(|_| source == self.tile_source) else {
            return;
        };
        let image = bytes.and_then(super::value_view::image_from);
        layer.tiles.insert(
            tile,
            image.map_or_else(|| TileState::Failed(Instant::now()), TileState::Ready),
        );
        // The next tiles are asked for now, not at the repaint.
        if let Some((_, wanted)) = self.wanted_tiles() {
            self.fetch_tiles(&wanted, cx);
        }
        // One repaint for every tile that comes in within the batch.
        self.repaint_after(TILE_BATCH, |map| &mut map.due.batch, cx);
    }

    /// One timer per `due` flag, however many ask.
    fn repaint_after(
        &mut self,
        delay: Duration,
        due: fn(&mut Self) -> &mut bool,
        cx: &mut Context<Self>,
    ) {
        if std::mem::replace(due(self), true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, cx| {
                *due(this) = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Boxes are rounded so neighbours meet without a seam.
    fn placed_tiles(&self, fit: &Fit, wanted: &[Tile]) -> Vec<PlacedTile> {
        let Some(layer) = &self.tiles else {
            return Vec::new();
        };
        wanted
            .iter()
            .filter_map(|tile| match layer.tiles.get(tile)? {
                TileState::Ready(image) => {
                    let a = fit.place(tile.corner());
                    let b = fit.place(tile.far_corner());
                    Some((
                        [a.x.round(), a.y.round(), b.x.round(), b.y.round()],
                        image.clone(),
                    ))
                }
                _ => None,
            })
            .collect()
    }

    fn project(&mut self) {
        self.drawn = if self.geographic {
            self.features
                .iter()
                .map(|f| ShapeFeature {
                    id: f.id,
                    parts: f.parts.iter().map(globe::project_part).collect(),
                })
                .collect()
        } else {
            self.features.clone()
        };
        self.extent = Extent::of(self.drawn.iter().flat_map(|f| f.parts.iter()));
        self.view = None;
    }

    /// The features shown.
    #[must_use]
    pub fn features(&self) -> &[ShapeFeature] {
        &self.features
    }

    /// Whether the features are taken as longitude and latitude.
    #[must_use]
    pub fn is_geographic(&self) -> bool {
        self.geographic
    }

    /// The land and borders drawn under geographic features.
    #[must_use]
    pub fn outlines(&self) -> &MapOutlines {
        &self.outlines
    }

    /// Where the tiles under geographic features come from, if any.
    #[must_use]
    pub fn tiles(&self) -> Option<&MapTiles> {
        self.tiles.as_ref().map(|layer| &layer.source)
    }

    /// Whether the feature with this id is marked selected.
    #[must_use]
    pub fn is_selected(&self, id: usize) -> bool {
        self.selected.contains(&id)
    }

    /**
     * Offers the area tool, `tooltip` saying what its box does (filter
     * by it, say), or takes it away.
     */
    pub fn set_area_tool(&mut self, tooltip: Option<SharedString>, cx: &mut Context<Self>) {
        if tooltip.is_none() {
            self.drawing = false;
        }
        self.area_tool = tooltip;
        cx.notify();
    }

    /// Arms the area tool, so the next drag draws a box (or disarms it).
    pub fn set_drawing(&mut self, drawing: bool, cx: &mut Context<Self>) {
        self.drawing = drawing && self.area_tool.is_some();
        cx.notify();
    }

    /// Marks the features with these ids as selected.
    pub fn set_selected(&mut self, ids: impl IntoIterator<Item = usize>, cx: &mut Context<Self>) {
        let ids: HashSet<usize> = ids.into_iter().collect();
        if ids != self.selected {
            self.selected = ids;
            cx.notify();
        }
    }

    /// Fits every feature in view.
    pub fn fit(&mut self, cx: &mut Context<Self>) {
        self.view = None;
        cx.notify();
    }

    /**
     * Fits the selected features in view; one point is centred at the
     * scale shown now.
     */
    pub fn zoom_to_selected(&mut self, cx: &mut Context<Self>) {
        let Some((width, height)) = self.size() else {
            return;
        };
        let parts = self
            .drawn
            .iter()
            .filter(|f| self.selected.contains(&f.id))
            .flat_map(|f| f.parts.iter());
        let (Some(extent), Some(now)) = (Extent::of(parts), self.view_now(width, height)) else {
            return;
        };
        let scale = extent.scale_in(width, height).unwrap_or(now.scale);
        self.view = Some(View {
            scale: self.clamped(scale, width, height),
            center: extent.center(),
        });
        cx.notify();
    }

    /// Zooms by `factor` around the view's middle.
    pub fn zoom_by(&mut self, factor: f64, cx: &mut Context<Self>) {
        if let Some((width, height)) = self.size() {
            self.zoom_at(factor, point(width / 2., height / 2.), width, height);
            cx.notify();
        }
    }

    fn size(&self) -> Option<(f32, f32)> {
        self.viewport
            .get()
            .map(|b| (f32::from(b.size.width), f32::from(b.size.height)))
    }

    fn fitted(&self, width: f32, height: f32) -> Option<View> {
        Some(View::fitting(self.extent?, width, height))
    }

    fn view_now(&self, width: f32, height: f32) -> Option<View> {
        View::now(self.view, self.extent, width, height)
    }

    /// Geographic features may also zoom out to the whole world.
    fn clamped(&self, scale: f64, width: f32, height: f32) -> f64 {
        let fit = self.fitted(width, height).map_or(scale, |v| v.scale);
        let mut least = fit * ZOOM_RANGE.0;
        if self.geographic {
            least = least.min(f64::from(width.min(height)) / 360.);
        }
        scale.clamp(least, fit * ZOOM_RANGE.1)
    }

    fn fit_at(view: View, width: f32, height: f32) -> Fit {
        Fit {
            scale: view.scale,
            center: view.center,
            middle: (width / 2., height / 2.),
        }
    }

    fn zoom_at(&mut self, factor: f64, anchor: Point<f32>, width: f32, height: f32) {
        let Some(view) = self.view_now(width, height) else {
            return;
        };
        let before = Self::fit_at(view, width, height);
        let under = before.unplace(anchor);
        let scale = self.clamped(view.scale * factor, width, height);
        let after = Fit { scale, ..before };
        // Shift the centre so `under` lands back on `anchor`.
        let drift = after.unplace(anchor);
        self.view = Some(View {
            scale,
            center: (
                view.center.0 + under.0 - drift.0,
                view.center.1 + under.1 - drift.1,
            ),
        });
    }

    fn pan_by(&mut self, dx: f32, dy: f32) {
        let Some((width, height)) = self.size() else {
            return;
        };
        if let Some(view) = self.view_now(width, height) {
            self.view = Some(View {
                scale: view.scale,
                center: (
                    view.center.0 - f64::from(dx) / view.scale,
                    view.center.1 + f64::from(dy) / view.scale,
                ),
            });
        }
    }

    fn local(&self, position: Point<Pixels>) -> Point<f32> {
        let origin = self
            .viewport
            .get()
            .map_or(point(px(0.), px(0.)), |b| b.origin);
        point(
            f32::from(position.x - origin.x),
            f32::from(position.y - origin.y),
        )
    }

    /// A dot over a line over an area, then the one drawn last.
    fn feature_at(&self, p: Point<f32>) -> Option<usize> {
        let (width, height) = self.size()?;
        let fit = Self::fit_at(self.view_now(width, height)?, width, height);
        let at = |c: (f64, f64)| fit.place(c);
        self.drawn
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(order, feature)| {
                let rank = feature
                    .parts
                    .iter()
                    .filter_map(|part| Placed::of(part, &at))
                    .filter(|placed| placed.hit(p))
                    .map(|placed| placed.rank())
                    .max()?;
                Some((rank, order, feature.id))
            })
            .max_by_key(|(rank, order, _)| (*rank, *order))
            .map(|(_, _, id)| id)
    }

    fn on_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        let modifiers = event.modifiers;
        self.drag = Some(Drag {
            start: event.position,
            last: event.position,
            moved: false,
            extend: modifiers.shift || modifiers.secondary(),
            area: self.drawing,
        });
        cx.notify();
    }

    fn on_drag_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        // Released outside the window: the up never came.
        if !event.dragging() {
            self.drag = None;
            cx.notify();
            return;
        }
        let Some(drag) = &mut self.drag else {
            return;
        };
        let travel = event.position - drag.start;
        if !drag.moved && f32::from(travel.x).abs().max(f32::from(travel.y).abs()) < CLICK_SLOP {
            return;
        }
        drag.moved = true;
        let step = event.position - drag.last;
        drag.last = event.position;
        if !drag.area {
            self.pan_by(f32::from(step.x), f32::from(step.y));
        }
        cx.notify();
    }

    fn on_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        match (drag.area, drag.moved) {
            (true, true) => {
                if let Some((min, max)) = self.area_between(drag.start, event.position) {
                    self.drawing = false;
                    cx.emit(ShapeMapEvent::Area { min, max });
                }
            }
            (false, false) => {
                let id = self.feature_at(self.local(event.position));
                cx.emit(ShapeMapEvent::Picked {
                    id,
                    extend: drag.extend,
                });
            }
            /*
             * A pan ends; a press without a drag draws nothing, the tool
             * staying armed.
             */
            (false, true) | (true, false) => {}
        }
        cx.notify();
    }

    fn area_between(&self, a: Point<Pixels>, b: Point<Pixels>) -> Option<((f64, f64), (f64, f64))> {
        let (width, height) = self.size()?;
        let fit = Self::fit_at(self.view_now(width, height)?, width, height);
        let (mut a, mut b) = (fit.unplace(self.local(a)), fit.unplace(self.local(b)));
        if self.geographic {
            (a, b) = (globe::unproject(a), globe::unproject(b));
        }
        Some(((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1))))
    }

    fn rubber_band(&self) -> Option<(Point<f32>, Point<f32>)> {
        let drag = self.drag.as_ref().filter(|d| d.area && d.moved)?;
        let (a, b) = (self.local(drag.start), self.local(drag.last));
        Some((
            point(a.x.min(b.x), a.y.min(b.y)),
            point((a.x - b.x).abs(), (a.y - b.y).abs()),
        ))
    }

    fn on_wheel(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        if event.modifiers.secondary() || event.modifiers.control {
            if let Some((width, height)) = self.size() {
                let anchor = self.local(event.position);
                self.zoom_at(f64::from(dy * 0.005).exp(), anchor, width, height);
            }
        } else {
            self.pan_by(dx, dy);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_pinch(&mut self, event: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((width, height)) = self.size() {
            let anchor = self.local(event.position);
            self.zoom_at(1. + f64::from(event.delta), anchor, width, height);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = &cx.theme().colors;
        let button = |id: &'static str, icon: IconName, tip: &'static str| {
            Button::new(id).icon(icon).ghost().xsmall().tooltip(tip)
        };
        div()
            .absolute()
            .top_2()
            .left_2()
            .flex()
            .items_center()
            .gap_0p5()
            .p_0p5()
            .radius(Radius::Lg, cx)
            .border_1()
            .border_color(c.border)
            .bg(c.popover)
            .child(
                button("shape-map-zoom-in", IconName::ZoomIn, "Zoom in")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(ZOOM_STEP, cx))),
            )
            .child(
                button("shape-map-zoom-out", IconName::ZoomOut, "Zoom out")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1. / ZOOM_STEP, cx))),
            )
            .child(
                button("shape-map-fit", IconName::Maximize, "Fit everything")
                    .on_click(cx.listener(|this, _, _, cx| this.fit(cx))),
            )
            .child(
                button(
                    "shape-map-zoom-selected",
                    IconName::LocateFixed,
                    "Zoom to the selection",
                )
                .disabled(self.selected.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.zoom_to_selected(cx))),
            )
            .child(
                div().debug_selector(|| "shape-map-save".into()).child(
                    button("shape-map-save", IconName::Download, "Save as image")
                        .disabled(self.drawn.is_empty())
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ShapeMapEvent::SaveImage))),
                ),
            )
            .child(
                div().debug_selector(|| "shape-map-layout".into()).child(
                    button("shape-map-layout", IconName::Printer, "Print layout")
                        .disabled(self.drawn.is_empty())
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ShapeMapEvent::SaveLayout))),
                ),
            )
            .children(self.area_tool.clone().map(|tip| {
                Toggle::new("shape-map-area")
                    .icon(IconName::Square)
                    .xsmall()
                    .pressed(self.drawing)
                    .tooltip(tip)
                    .on_change(cx.listener(|this, on: &bool, _, cx| this.set_drawing(*on, cx)))
            }))
    }
}

impl ShapeMap {
    fn scene_now(&mut self, cx: &mut Context<Self>) -> Scene {
        let wanted = self.wanted_tiles();
        if let Some((_, tiles)) = &wanted {
            self.fetch_tiles(tiles, cx);
        }
        self.scene_with(wanted, cx)
    }

    fn scene(&self, cx: &App) -> Scene {
        self.scene_with(self.wanted_tiles(), cx)
    }

    fn scene_with(&self, wanted: Option<(Fit, Vec<Tile>)>, cx: &App) -> Scene {
        let tiles = wanted.map_or_default(|(fit, wanted)| self.placed_tiles(&fit, &wanted));
        Scene::new(
            SceneParts {
                view: self.view,
                extent: self.extent,
                geographic: self.geographic,
                outlines: &self.outlines,
                tiles,
                attribution: self
                    .tiles
                    .as_ref()
                    .map(|layer| layer.source.attribution.clone()),
                features: &self.drawn,
                selected: &self.selected,
            },
            cx,
        )
    }

    /// Takes its layers out of `scene`, which is drawn once.
    fn render_ground(
        &self,
        scene: &mut Scene,
        map_id: EntityId,
    ) -> (AnyElement, Option<AnyElement>) {
        let (view, extent) = (scene.view, scene.extent);
        let made = self.land.clone();
        let drawn = made.clone();
        let ground = div()
            .absolute()
            .size_full()
            .children(scene.land.take().map(|(outlines, colors)| {
                canvas(
                    /*
                     * Decided before painting: new paths for this view are
                     * made off the UI thread; until then the last ones
                     * show, stretched.
                     */
                    move |bounds, _, cx| {
                        let (fit, size) = land_fit((view, extent), bounds)?;
                        let build = made.borrow_mut().prepare(&outlines, &fit, size, colors);
                        if let Some(build) = build {
                            let land = made.clone();
                            let task = cx.background_spawn(async move { build.run() });
                            cx.spawn(async move |cx| {
                                let made = task.await;
                                land.borrow_mut().built(made);
                                cx.update(|cx| cx.notify(map_id));
                            })
                            .detach();
                        }
                        Some((fit, size))
                    },
                    move |bounds, fitted, window, _| {
                        let Some((fit, size)) = fitted else {
                            return;
                        };
                        let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                            drawn.borrow().paint(&fit, (size, origin), window);
                        });
                    },
                )
                .absolute()
                .size_full()
            }))
            .children(std::mem::take(&mut scene.tiles).into_iter().map(
                |([left, top, right, bottom], image)| {
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        /*
                         * A pixel over the next tile, so no seam shows
                         * where the images' edges are sampled.
                         */
                        .w(px(right - left + 1.))
                        .h(px(bottom - top + 1.))
                        .child(img(image).size_full())
                },
            ))
            .when_some(scene.dim, |this, dim| {
                this.child(div().absolute().size_full().bg(dim))
            });
        let credit = scene.credit.take().map(|credit| {
            div()
                .debug_selector(|| "shape-map-credit".into())
                .absolute()
                .bottom_0()
                .right_0()
                .px(Size::XSmall.padding_x())
                .bg(credit.background)
                .text_size(Size::XSmall.text_size())
                .text_color(credit.color)
                .child(credit.text)
                .into_any_element()
        });
        (ground.into_any_element(), credit)
    }
}

impl Render for ShapeMap {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scene = self.scene_now(cx);
        let map_id = cx.entity_id();
        let mut scene = scene;
        let (ground, credit) = self.render_ground(&mut scene, map_id);
        let colors = &cx.theme().colors;
        let (view, extent) = (scene.view, scene.extent);
        let viewport = self.viewport.clone();
        let dragging = self.drag.is_some();
        let entity = cx.entity().downgrade();
        div()
            .debug_selector(|| "shape-map".into())
            .id("shape-map")
            .key_context("ShapeMap")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(scene.background)
            .on_scroll_wheel(cx.listener(Self::on_wheel))
            .on_pinch(cx.listener(Self::on_pinch))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_down))
            .when(self.drawing, Styled::cursor_crosshair)
            .child(ground)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        // Which tiles it wants follows the size: draw again.
                        if viewport.replace(Some(bounds)).map(|b| b.size) != Some(bounds.size) {
                            cx.notify(map_id);
                        }
                    },
                    move |bounds, (), window, _| {
                        let (width, height) =
                            (f32::from(bounds.size.width), f32::from(bounds.size.height));
                        if let Some(view) = View::now(view, extent, width, height) {
                            paint(&scene, view, bounds, window);
                        }
                        if dragging {
                            listen_drag(entity.clone(), window);
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(self.rubber_band().map(|(corner, size)| {
                div()
                    .absolute()
                    .left(px(corner.x))
                    .top(px(corner.y))
                    .w(px(size.x))
                    .h(px(size.y))
                    .border_1()
                    .border_color(colors.ring)
                    .bg(colors.ring.opacity(0.1))
            }))
            .child(self.render_controls(cx))
            .children(credit)
    }
}

fn land_fit(
    (view, extent): (Option<View>, Option<Extent>),
    bounds: Bounds<Pixels>,
) -> Option<(Fit, (f32, f32))> {
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let view = View::now(view, extent, width, height)?;
    Some((ShapeMap::fit_at(view, width, height), (width, height)))
}

fn paint(scene: &Scene, view: View, bounds: Bounds<Pixels>, window: &mut Window) {
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let fit = ShapeMap::fit_at(view, width, height);
    let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let at = |c: (f64, f64)| {
        let p = fit.place(c);
        point(p.x + origin.x, p.y + origin.y)
    };
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        for (feature, color, weight) in scene.drawn() {
            for part in feature.parts.iter() {
                paint_part(part, &at, color, weight, window);
            }
        }
    });
}

fn listen_drag(entity: WeakEntity<ShapeMap>, window: &mut Window) {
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
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() {
            entity.update(cx, |this, cx| this.on_up(event, cx)).ok();
        }
    });
}
