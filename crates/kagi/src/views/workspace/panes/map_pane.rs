//! The map of a result's shapes (ui's `ShapeMap`), in place of its grid or beside it.

use gpui::{
    AnyElement, App, Context, Entity, SharedString, Subscription, WeakEntity, Window, prelude::*,
};
use kagi_core::{
    Area, MapSource, ResultSet, Shape, Value, declared_srid, parse_shape, shapes_on_map,
};
use ui::{SegmentedControl, ShapeFeature, ShapeMap, ShapeMapEvent, Table, ToggleItem, prelude::*};

use super::{
    map_ground,
    values::{SidePanel, view_parts, with_panels},
};
use crate::state::app_settings;
use crate::views::workspace::io::save_as::PICTURE_SCALE;

const MAP_SHARE: f32 = 50.;

/// How a result with shapes is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Layout {
    /// The grid alone.
    #[default]
    Grid,
    /// The map alone.
    Map,
    /// The grid and the map side by side.
    Split,
}

impl Layout {
    const ALL: [Self; 3] = [Self::Grid, Self::Map, Self::Split];

    fn label(self) -> &'static str {
        match self {
            Self::Grid => "Grid",
            Self::Map => "Map",
            Self::Split => "Split",
        }
    }
}

/// What a box drawn on the map does in the tab, given the spatial column's name and the box.
pub type OnArea<T> = fn(&mut T, &str, Area, &mut Window, &mut Context<T>);

const AREA_TOOL: &str = "Draw a box to filter the rows by it";

/// Tells the user there is no map to print.
pub fn no_map(window: &mut Window, cx: &mut App) {
    window.push_toast(
        cx,
        Toast::new("No map to print")
            .description("Show the rows' shapes as a map (Map or Split) first."),
    );
}

/// A tab's map: how its result shows, and the map while it does.
#[derive(Default)]
pub struct MapPane {
    layout: Layout,
    /// The spatial column drawn; `None` when the result has none.
    column: Option<usize>,
    map: Option<Entity<ShapeMap>>,
    picked: Option<Subscription>,
    /// Follows the street map being turned on or off in Settings.
    street_map: Option<Subscription>,
}

impl MapPane {
    /// Whether the result shown has shapes to map.
    pub fn has_shapes(&self) -> bool {
        self.column.is_some()
    }

    /// The map, while it shows.
    #[cfg(any(test, feature = "snapshot"))]
    pub fn map(&self) -> Option<&Entity<ShapeMap>> {
        self.map.as_ref()
    }

    /// Asks how to print the map and saves it; whether it shows.
    pub fn print_layout(&self, result: &ResultSet, window: &mut Window, cx: &mut App) -> bool {
        let Some(map) = &self.map else {
            return false;
        };
        let column = self
            .column
            .and_then(|ix| result.columns.get(ix))
            .map_or_default(|c| c.name.clone());
        super::map_layout::ask(map, &column, window, cx);
        true
    }

    /// Whether the map shows (Map or Split).
    pub fn shows_map(&self) -> bool {
        self.map.is_some()
    }

    /// Follows a new result in `grid`; `on_area` offers the area tool.
    pub fn show<T: 'static>(
        &mut self,
        rows: (&Entity<Table>, &ResultSet),
        on_area: Option<OnArea<T>>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) {
        self.column = rows.1.spatial_column();
        if self.column.is_none() {
            self.layout = Layout::Grid;
        }
        self.fill(rows, on_area, window, cx);
    }

    /// Shows the result as `layout` (the grid alone when it has no shapes).
    pub fn set_layout<T: 'static>(
        &mut self,
        layout: Layout,
        rows: (&Entity<Table>, &ResultSet),
        on_area: Option<OnArea<T>>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) {
        self.layout = if self.column.is_some() {
            layout
        } else {
            Layout::Grid
        };
        // Map and Split share the map made for either: nothing to read again.
        if self.map.is_none() || self.layout == Layout::Grid {
            self.fill(rows, on_area, window, cx);
        }
        cx.notify();
    }

    fn fill<T: 'static>(
        &mut self,
        (grid, result): (&Entity<Table>, &ResultSet),
        on_area: Option<OnArea<T>>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) {
        let Some(column) = self.column.filter(|_| self.layout != Layout::Grid) else {
            self.map = None;
            self.picked = None;
            self.street_map = None;
            return;
        };
        let map = self
            .map
            .get_or_insert_with(|| cx.new(ShapeMap::new))
            .clone();
        let (source, features) = features_of(result, column);
        let geographic = source.is_some();
        let street_map = app_settings::map(cx).street_map;
        self.street_map = Some(map.update(cx, |map, cx| {
            // Features first: a change of projection then works on these.
            map.set_features(features, cx);
            map.set_geographic(geographic, cx);
            map.set_area_tool(on_area.map(|_| AREA_TOOL.into()), cx);
            map.set_tiles(street_map.then(map_ground::street_tiles), cx);
            // The same source again changes nothing, so any change may set it.
            cx.observe_global::<app_settings::AppSettings>(|map, cx| {
                let on = app_settings::map(cx).street_map;
                map.set_tiles(on.then(map_ground::street_tiles), cx);
            })
        }));
        if geographic {
            Self::lay_outlines(&map, cx);
        }
        let weak = grid.downgrade();
        let name = result
            .columns
            .get(column)
            .map_or_default(|c| c.name.clone());
        self.picked = Some(cx.subscribe_in(
            &map,
            window,
            move |this, map, event: &ShapeMapEvent, window, cx| match *event {
                ShapeMapEvent::Picked { id, extend } => {
                    weak.update(cx, |grid, cx| match id {
                        Some(row) => {
                            grid.select_row(row, extend, cx);
                        }
                        None if !extend => grid.clear_selection(cx),
                        None => {}
                    })
                    .ok();
                }
                ShapeMapEvent::SaveImage => save_map(map, &name, window, cx),
                ShapeMapEvent::SaveLayout => super::map_layout::ask(map, &name, window, cx),
                ShapeMapEvent::Area { min, max } => {
                    /*
                     * A box drawn over converted shapes goes back into the
                     * column's own units, so its spatial index serves it.
                     */
                    let drawn = Area::between(min, max);
                    let area = match source {
                        Some(source) => source.column_area(drawn),
                        None => Some(drawn),
                    };
                    match (on_area, area) {
                        (Some(apply), Some(area)) => apply(this, &name, area, window, cx),
                        (Some(_), None) => {
                            window.push_toast(
                                cx,
                                Toast::new("Couldn't filter by that box").description(
                                    "Its shapes' coordinate system can't be converted.",
                                ),
                            );
                        }
                        (None, _) => {}
                    }
                }
            },
        ));
        self.follow(grid, cx);
    }

    /// Read off the UI thread the first time.
    fn lay_outlines<T: 'static>(map: &Entity<ShapeMap>, cx: &mut Context<T>) {
        if let Some(outlines) = map_ground::outlines_read() {
            map.update(cx, |map, cx| map.set_outlines(outlines, cx));
            return;
        }
        let map = map.downgrade();
        cx.spawn(async move |_, cx| {
            let outlines = cx.background_spawn(async { map_ground::outlines() }).await;
            map.update(cx, |map, cx| map.set_outlines(outlines, cx))
                .ok();
        })
        .detach();
    }

    /// Marks the grid's selected rows on the map, while it shows.
    pub fn follow(&self, grid: &Entity<Table>, cx: &mut App) {
        if let Some(map) = &self.map {
            let rows = grid.read(cx).selected_rows();
            map.update(cx, |map, cx| map.set_selected(rows, cx));
        }
    }

    /// `grid` as the layout shows it.
    pub fn wrap(&self, grid: AnyElement) -> AnyElement {
        match (&self.map, self.layout) {
            (Some(map), Layout::Map) => map.clone().into_any_element(),
            (Some(map), Layout::Split) => with_panels(
                "map-split",
                grid,
                vec![SidePanel {
                    content: map.clone().into_any_element(),
                    width: MAP_SHARE,
                }],
            ),
            _ => grid,
        }
    }

    /// Grid | Map | Split, while the result has shapes; the pick goes to `set`.
    pub fn switcher<T: 'static>(
        &self,
        tab: WeakEntity<T>,
        set: fn(&mut T, Layout, &mut Window, &mut Context<T>),
    ) -> Option<AnyElement> {
        self.has_shapes().then(|| {
            SegmentedControl::new("map-layout")
                .xsmall()
                .items(
                    Layout::ALL.map(|layout| ToggleItem::new(layout.label()).label(layout.label())),
                )
                .value(self.layout.label())
                .on_change(move |value: &SharedString, window, cx| {
                    if let Some(layout) = Layout::ALL
                        .into_iter()
                        .find(|layout| layout.label() == value.as_ref())
                    {
                        tab.update(cx, |tab, cx| set(tab, layout, window, cx)).ok();
                    }
                })
                .into_any_element()
        })
    }
}

fn features_of(result: &ResultSet, column: usize) -> (Option<MapSource>, Vec<ShapeFeature>) {
    let shapes: Vec<(usize, Shape)> = result
        .rows
        .iter()
        .enumerate()
        .filter_map(|(id, row)| match row.get(column)? {
            Value::Text(text) => Some((id, parse_shape(text)?)),
            _ => None,
        })
        .filter(|(_, shape)| !shape.parts.is_empty())
        .collect();
    let declared = result
        .columns
        .get(column)
        .and_then(|c| c.data_type.as_deref())
        .and_then(declared_srid);
    /*
     * Shapes in Web Mercator or a UTM zone come converted to degrees, so a
     * map can go under them.
     */
    let (source, shapes) = match shapes_on_map(declared, shapes) {
        Ok((source, converted)) => (Some(source), converted),
        Err(shapes) => (None, shapes),
    };
    let features = shapes
        .into_iter()
        .map(|(id, shape)| ShapeFeature {
            id,
            parts: view_parts(shape),
        })
        .collect();
    (source, features)
}

fn save_map(map: &Entity<ShapeMap>, column: &str, window: &mut Window, cx: &mut App) {
    let failed = |error: String, window: &mut Window, cx: &mut App| {
        window.push_toast(
            cx,
            Toast::new("Could not draw the map")
                .description(error)
                .variant(ToastVariant::Destructive),
        );
    };
    let Some(picture) = map.read(cx).picture(cx) else {
        failed("It hasn't been drawn yet.".into(), window, cx);
        return;
    };
    let png = cx
        .background_executor()
        .spawn(async move { picture.png(PICTURE_SCALE) });
    let name = format!("{column}.png");
    window
        .spawn(cx, async move |cx| {
            let png = png.await;
            cx.update(|window, cx| match png {
                Ok(bytes) => crate::views::workspace::io::save_as::save_as(
                    &name, bytes, "the map", window, cx,
                ),
                Err(error) => failed(error.to_string(), window, cx),
            })
            .ok();
        })
        .detach();
}
