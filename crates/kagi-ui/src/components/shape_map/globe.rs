/*!
 * Shapes in longitude and latitude drawn as web maps draw them: Web
 * Mercator, its y kept in degrees so one scale serves both axes and the
 * world is a square 360 wide; and the map tiles covering a view.
 */

use std::{f64::consts::PI, fmt, future::Future, pin::Pin, sync::Arc};

use gpui::SharedString;

use super::super::shape_view::ShapeViewPart;

/**
 * The latitude Web Mercator stops at, north and south, where the world
 * becomes a square.
 */
const MAX_LATITUDE: f64 = 85.051_128_779_806_59;
const TILE_SIZE: f64 = 256.;
/// The deepest zoom level tile servers commonly serve.
const MAX_ZOOM: u8 = 19;

/// `(longitude, latitude)` in Web Mercator, both in degrees.
pub(super) fn project((lon, lat): (f64, f64)) -> (f64, f64) {
    let lat = lat.clamp(-MAX_LATITUDE, MAX_LATITUDE).to_radians();
    (lon, (PI / 4. + lat / 2.).tan().ln().to_degrees())
}

/// The longitude and latitude at a Web Mercator position.
pub(super) fn unproject((x, y): (f64, f64)) -> (f64, f64) {
    (x, (2. * y.to_radians().exp().atan() - PI / 2.).to_degrees())
}

/// `part` in Web Mercator.
pub(super) fn project_part(part: &ShapeViewPart) -> ShapeViewPart {
    let path = |coords: &[(f64, f64)]| coords.iter().map(|c| project(*c)).collect();
    match part {
        ShapeViewPart::Point(x, y) => {
            let (x, y) = project((*x, *y));
            ShapeViewPart::Point(x, y)
        }
        ShapeViewPart::Line(coords) => ShapeViewPart::Line(path(coords)),
        ShapeViewPart::Polygon(rings) => {
            ShapeViewPart::Polygon(rings.iter().map(|ring| path(ring)).collect())
        }
    }
}

/**
 * One map tile: its zoom level, and its column and row counted from the
 * north-west corner, as tile servers' `{z}/{x}/{y}` name them.
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tile {
    /// Zoom level: the world is `2^z` tiles across.
    pub z: u8,
    /// Column, from the west.
    pub x: u32,
    /// Row, from the north.
    pub y: u32,
}

impl Tile {
    /// Its side, in projected degrees.
    pub(super) fn span(self) -> f64 {
        360. / f64::from(1_u32 << self.z)
    }

    /**
     * Its south-east corner: the next tile's north-west one, worked out
     * the same way so neighbours meet exactly.
     */
    pub(super) fn far_corner(self) -> (f64, f64) {
        Tile {
            x: self.x + 1,
            y: self.y + 1,
            ..self
        }
        .corner()
    }

    /// Its north-west corner, in projected degrees.
    pub(super) fn corner(self) -> (f64, f64) {
        let span = self.span();
        (
            -180. + f64::from(self.x) * span,
            180. - f64::from(self.y) * span,
        )
    }
}

/**
 * One tile's image bytes (PNG, JPEG or WebP) on their way; `None` when
 * they can't be had.
 */
type TileBytes = Pin<Box<dyn Future<Output = Option<Vec<u8>>> + Send>>;

/**
 * Starts fetching one tile. Awaited on the UI thread, so the work itself
 * belongs elsewhere (the caller's own threads); waiting holds no thread.
 */
type FetchTile = dyn Fn(Tile) -> TileBytes + Send + Sync;

/**
 * Where a [`super::ShapeMap`]'s tiles come from: the caller's fetch (a
 * tile server, a cache) and the credit the map shows for them.
 */
#[derive(Clone)]
pub struct MapTiles {
    pub(super) attribution: SharedString,
    pub(super) fetch: Arc<FetchTile>,
}

impl fmt::Debug for MapTiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MapTiles")
            .field("attribution", &self.attribution)
            .finish_non_exhaustive()
    }
}

/// The very same source (a clone of it), not merely one alike.
impl PartialEq for MapTiles {
    fn eq(&self, other: &Self) -> bool {
        Arc::as_ptr(&self.fetch).cast::<()>() == Arc::as_ptr(&other.fetch).cast::<()>()
            && self.attribution == other.attribution
    }
}

impl MapTiles {
    /**
     * Tiles from `fetch`, credited with `attribution` (as the tiles'
     * terms ask, "© OpenStreetMap contributors", say). `fetch` starts a
     * tile's download and gives back its bytes when they come; the map
     * awaits it without holding a thread, so the download itself runs
     * where the caller says.
     */
    pub fn new<F>(
        attribution: impl Into<SharedString>,
        fetch: impl Fn(Tile) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = Option<Vec<u8>>> + Send + 'static,
    {
        Self {
            attribution: attribution.into(),
            fetch: Arc::new(move |tile| Box::pin(fetch(tile)) as TileBytes),
        }
    }
}

/**
 * The zoom level whose tiles, at `scale` pixels per degree, show nearest
 * their own size.
 */
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Clamped.
pub(super) fn zoom_for(scale: f64) -> u8 {
    let level = (scale * 360. / TILE_SIZE).log2().round();
    level.clamp(0., f64::from(MAX_ZOOM)) as u8
}

/**
 * The tiles at zoom `z` covering the box from `min` to `max` (projected
 * degrees), the ones nearest its middle first, as they are wanted first.
 */
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Clamped.
pub(super) fn covering(min: (f64, f64), max: (f64, f64), z: u8) -> Vec<Tile> {
    let count = 1_u32 << z;
    let span = 360. / f64::from(count);
    let last = f64::from(count - 1);
    let column = |x: f64| ((x + 180.) / span).floor().clamp(0., last) as u32;
    let row = |y: f64| ((180. - y) / span).floor().clamp(0., last) as u32;
    let outside = max.0 < -180. || min.0 > 180. || max.1 < -180. || min.1 > 180.;
    if outside
        || !(min.0.is_finite() && max.0.is_finite() && min.1.is_finite() && max.1.is_finite())
    {
        return Vec::new();
    }
    let (columns, rows) = (column(min.0)..=column(max.0), row(max.1)..=row(min.1));
    let middle = (f64::midpoint(min.0, max.0), f64::midpoint(min.1, max.1));
    let mut tiles: Vec<Tile> = rows
        .flat_map(|y| columns.clone().map(move |x| Tile { z, x, y }))
        .collect();
    let off = |tile: &Tile| {
        let (west, north) = tile.corner();
        let half = tile.span() / 2.;
        (west + half - middle.0).hypot(north - half - middle.1)
    };
    tiles.sort_by(|a, b| off(a).total_cmp(&off(b)));
    tiles
}

#[cfg(test)]
#[allow(clippy::float_cmp)] // Exact values where they are exact.
mod tests {
    use super::*;

    #[test]
    fn mercator_keeps_the_equator_and_squares_the_world() {
        let (lon, lat) = project((10., 0.));
        assert!(lon == 10. && lat.abs() < 1e-9, "the equator stays put");
        let (_, top) = project((0., 90.));
        assert!((top - 180.).abs() < 1e-6, "the pole clamps to the square");
        let (lon, lat) = unproject(project((106.8272, -6.1754)));
        assert!((lon - 106.8272).abs() < 1e-9 && (lat + 6.1754).abs() < 1e-9);
        assert!(project((0., 60.)).1 > 60.);
    }

    #[test]
    fn tiles_follow_the_zoom_and_cover_the_view() {
        assert_eq!(zoom_for(256. / 360.), 0, "the world in one tile");
        assert_eq!(zoom_for(1e9), 19, "no deeper than the server");
        assert_eq!(zoom_for(1e-9), 0);
        let world = covering((-180., -180.), (180., 180.), 1);
        assert_eq!(world.len(), 4);
        let (x, y) = project((106.8272, -6.1754));
        let near = covering((x - 0.01, y - 0.01), (x + 0.01, y + 0.01), 10);
        assert_eq!(
            near.first(),
            Some(&Tile {
                z: 10,
                x: 815,
                y: 529
            })
        );
        assert!(
            covering((200., 0.), (210., 1.), 3).is_empty(),
            "off the world"
        );
        assert!(covering((f64::NAN, 0.), (1., 1.), 3).is_empty());
    }

    #[test]
    fn a_tiles_corner_and_span_place_it() {
        let tile = Tile { z: 1, x: 1, y: 1 };
        assert_eq!(tile.span(), 180.);
        assert_eq!(tile.corner(), (0., 0.));
    }
}
