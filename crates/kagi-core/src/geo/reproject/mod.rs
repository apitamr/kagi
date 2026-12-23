/*!
 * Converting shapes in metres to longitude and latitude and back, offline, for the systems in `table.rs`.
 * NAD83's and ETRS89's degrees (4269, 4258) are drawn as WGS 84's: within a couple of metres, less than a map shows.
 */

mod ellipsoid;
mod helmert;
mod projection;
mod table;

pub(crate) use self::table::{WEB_MERCATOR, WORLD_MERCATOR, srid_named};
use self::{ellipsoid::Ellipsoid, helmert::Helmert, projection::Projection};
use crate::Area;
use crate::geo::shapes::{Coord, Shape, ShapePart, WGS84};

/// NAD83's and ETRS89's longitude and latitude, drawn as WGS 84's.
const ALSO_DEGREES: [u32; 2] = [4269, 4258];

/// The datum a UTM zone's SRID belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Datum {
    Wgs84,
    Nad83,
    Etrs89,
}

/// The SRID of `datum`'s UTM `zone`, north or `south` of the equator, if EPSG names one.
pub(crate) fn utm_srid(datum: Datum, zone: u32, south: bool) -> Option<u32> {
    match (datum, south) {
        (Datum::Wgs84, _) if (1..=60).contains(&zone) => {
            Some(if south { 32700 } else { 32600 } + zone)
        }
        (Datum::Nad83, false) if (1..=23).contains(&zone) => Some(26900 + zone),
        (Datum::Etrs89, false) if (28..=38).contains(&zone) => Some(25800 + zone),
        _ => None,
    }
}

fn in_degrees(srid: Option<u32>) -> bool {
    srid.is_none_or(|srid| srid == WGS84 || ALSO_DEGREES.contains(&srid))
}

/// What a column's shapes are drawn on a world map from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapSource {
    /// Longitude and latitude already: drawn as they are.
    Degrees,
    /// In this SRID's units: converted to longitude and latitude first ([`shapes_on_map`]).
    Converted(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct System {
    projection: Projection,
    ellipsoid: Ellipsoid,
    datum: Option<Helmert>,
}

impl System {
    fn of(srid: u32) -> Option<Self> {
        table::system(srid)
    }

    /// `(x, y)` in its units as `(longitude, latitude)` in WGS 84 degrees.
    fn unproject(self, place: Coord) -> Coord {
        let (lon, lat) = self.projection.inverse(self.ellipsoid, place);
        let (lon, lat) = match self.datum {
            Some(datum) => datum.onto_wgs84((lon, lat)),
            None => (lon, lat),
        };
        (projection::wrap(lon).to_degrees(), lat.to_degrees())
    }

    /// `(longitude, latitude)` in WGS 84 degrees as `(x, y)` in its units.
    fn project(self, (lon, lat): Coord) -> Coord {
        let place = (lon.to_radians(), lat.to_radians());
        let place = match self.datum {
            Some(datum) => datum.off_wgs84(place),
            None => place,
        };
        self.projection.forward(self.ellipsoid, place)
    }
}

fn on_globe((lon, lat): Coord) -> bool {
    (-180. ..=180.).contains(&lon) && (-90. ..=90.).contains(&lat)
}

/// Shapes, each with its key (a row's id).
pub type Keyed<T> = Vec<(T, Shape)>;

/**
 * The shapes of a column (of SRID `declared` if its type says) as a world map draws them, and what they were drawn from.
 *
 * # Errors
 * The shapes back, untouched, when no map goes under them: mixed or unconverted SRIDs, no position, or one off the globe.
 */
pub fn shapes_on_map<T>(
    declared: Option<u32>,
    shapes: Vec<(T, Shape)>,
) -> Result<(MapSource, Keyed<T>), Keyed<T>> {
    let Some((source, system)) = source_of(declared, &shapes) else {
        return Err(shapes);
    };
    let place = |c: &Coord| -> Option<Coord> {
        let place = system.map_or(*c, |system| system.unproject(*c));
        on_globe(place).then_some(place)
    };
    let line = |coords: &[Coord]| coords.iter().map(place).collect::<Option<Vec<_>>>();
    let convert = |shape: &Shape| -> Option<Shape> {
        let parts = shape
            .parts
            .iter()
            .map(|part| {
                Some(match part {
                    ShapePart::Point(c) => ShapePart::Point(place(c)?),
                    ShapePart::Line(coords) => ShapePart::Line(line(coords)?),
                    ShapePart::Polygon(rings) => ShapePart::Polygon(
                        rings.iter().map(|ring| line(ring)).collect::<Option<_>>()?,
                    ),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let srid = if system.is_some() {
            Some(WGS84)
        } else {
            shape.srid
        };
        Some(Shape { srid, parts })
    };
    let converted: Option<Vec<Shape>> = shapes.iter().map(|(_, shape)| convert(shape)).collect();
    match converted {
        Some(converted) if converted.iter().any(|shape| !shape.parts.is_empty()) => Ok((
            source,
            shapes
                .into_iter()
                .map(|(id, _)| id)
                .zip(converted)
                .collect(),
        )),
        _ => Err(shapes),
    }
}

fn source_of<T>(
    declared: Option<u32>,
    shapes: &[(T, Shape)],
) -> Option<(MapSource, Option<System>)> {
    let mut srid = declared;
    for (_, shape) in shapes {
        match (srid, shape.srid) {
            (Some(known), Some(own)) if known != own => return None,
            (None, own) => srid = own,
            _ => {}
        }
    }
    // No SRID at all counts as degrees: plain WKT often is.
    match srid {
        Some(other) if !in_degrees(srid) => {
            Some((MapSource::Converted(other), Some(System::of(other)?)))
        }
        _ => Some((MapSource::Degrees, None)),
    }
}

impl MapSource {
    /// A box drawn on the map as the column's own filter takes it: the smallest box in the column's units that holds it.
    #[must_use]
    pub fn column_area(self, drawn: Area) -> Option<Area> {
        match self {
            Self::Degrees => Some(drawn),
            Self::Converted(srid) => area_in(srid, drawn),
        }
    }
}

/// Points along each side of a box, to find its bounds once converted (a UTM box's sides bow).
const EDGE_STEPS: u32 = 8;

fn area_in(srid: u32, degrees: Area) -> Option<Area> {
    let system = System::of(srid)?;
    let along = |from: f64, to: f64, step: u32| {
        from + (to - from) * f64::from(step) / f64::from(EDGE_STEPS)
    };
    let edge = (0..=EDGE_STEPS).flat_map(|step| {
        let lon = along(degrees.west, degrees.east, step);
        let lat = along(degrees.south, degrees.north, step);
        [
            (lon, degrees.south),
            (lon, degrees.north),
            (degrees.west, lat),
            (degrees.east, lat),
        ]
    });
    let (mut min, mut max) = (
        (f64::INFINITY, f64::INFINITY),
        (f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for (x, y) in edge.map(|c| system.project(c)) {
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x), max.1.max(y));
    }
    Some(Area::between(min, max))
}

#[cfg(test)]
mod tests;
