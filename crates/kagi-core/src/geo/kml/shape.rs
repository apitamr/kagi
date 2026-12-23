//! A placemark's geometry read from its `coordinates` and written as EWKT.

use roxmltree::Node;

use super::is;
use crate::geo::geometry::write_coords;

/// A point: longitude, latitude and its height, if it has one.
type Pt = (f64, f64, Option<f64>);

/// A shape as KML gives it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Shape {
    Point(Pt),
    Line(Vec<Pt>),
    /// Its outer ring, then its holes, each closed.
    Polygon(Vec<Vec<Pt>>),
    /// A `MultiGeometry`'s members, nested ones flattened.
    Multi(Vec<Shape>),
}

/**
 * The shape `node` is, or `None` when it is no shape Kagi reads.
 *
 * # Errors
 * A coordinate that isn't a number.
 */
pub(super) fn read(node: Node) -> Result<Option<Shape>, String> {
    let coordinates = || {
        node.children()
            .find(|n| is(*n, "coordinates"))
            .map_or(Ok(Vec::new()), |n| points(n.text().unwrap_or_default()))
    };
    let shape = if is(node, "Point") {
        coordinates()?.into_iter().next().map(Shape::Point)
    } else if is(node, "LineString") || is(node, "LinearRing") {
        Some(Shape::Line(coordinates()?)).filter(|s| !s.is_empty())
    } else if is(node, "Polygon") {
        polygon(node)?
    } else if is(node, "MultiGeometry") {
        let mut members = Vec::new();
        for child in node.children() {
            match read(child)? {
                Some(Shape::Multi(inner)) => members.extend(inner),
                Some(member) => members.push(member),
                None => {}
            }
        }
        Some(Shape::Multi(members)).filter(|s| !s.is_empty())
    } else {
        None
    };
    Ok(shape)
}

/// Each ring closed if the file left it open.
fn polygon(node: Node) -> Result<Option<Shape>, String> {
    let ring = |boundary: Node| -> Result<Vec<Pt>, String> {
        let coordinates = boundary
            .descendants()
            .find(|n| is(*n, "coordinates"))
            .and_then(|n| n.text())
            .unwrap_or_default();
        let mut ring = points(coordinates)?;
        if let (Some(first), Some(last)) = (ring.first(), ring.last())
            && first != last
        {
            ring.push(*first);
        }
        Ok(ring)
    };
    let Some(outer) = node.children().find(|n| is(*n, "outerBoundaryIs")) else {
        return Ok(None);
    };
    let outer = ring(outer)?;
    if outer.is_empty() {
        return Ok(None);
    }
    let mut rings = vec![outer];
    for inner in node.children().filter(|n| is(*n, "innerBoundaryIs")) {
        let inner = ring(inner)?;
        if !inner.is_empty() {
            rings.push(inner);
        }
    }
    Ok(Some(Shape::Polygon(rings)))
}

/// `lon,lat[,height]` tuples apart by white space.
fn points(text: &str) -> Result<Vec<Pt>, String> {
    text.split_whitespace()
        .map(|tuple| {
            let mut numbers = tuple.split(',').filter(|n| !n.is_empty()).map(|n| {
                n.parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| format!("a KML coordinate isn't a number: {tuple}"))
            });
            let lon = numbers.next().transpose()?;
            let lat = numbers.next().transpose()?;
            let height = numbers.next().transpose()?;
            match (lon, lat) {
                (Some(lon), Some(lat)) => Ok((lon, lat, height)),
                _ => Err(format!(
                    "a KML coordinate needs a longitude and a latitude: {tuple}"
                )),
            }
        })
        .collect()
}

impl Shape {
    fn is_empty(&self) -> bool {
        match self {
            Self::Point(_) => false,
            Self::Line(points) => points.is_empty(),
            Self::Polygon(rings) => rings.is_empty(),
            Self::Multi(members) => members.is_empty(),
        }
    }

    fn points(&self) -> Box<dyn Iterator<Item = &Pt> + '_> {
        match self {
            Self::Point(point) => Box::new(std::iter::once(point)),
            Self::Line(points) => Box::new(points.iter()),
            Self::Polygon(rings) => Box::new(rings.iter().flatten()),
            Self::Multi(members) => Box::new(members.iter().flat_map(Self::points)),
        }
    }

    /**
     * The shape as EWKT (no SRID): heights only when every point has one, as EWKT wants them
     * alike. A `MultiGeometry` of one kind is that kind's multi-shape, of mixed kinds a collection.
     */
    pub(super) fn ewkt(&self, heights: bool) -> String {
        let z = heights && self.points().all(|(_, _, h)| h.is_some());
        let mut text = String::new();
        match self {
            Self::Multi(members) => {
                let kind = members.first().map(Self::tag);
                let same = members.iter().all(|m| Some(m.tag()) == kind);
                if same && let Some(kind) = kind {
                    text.push_str("MULTI");
                    text.push_str(kind);
                    text.push('(');
                    for (ix, member) in members.iter().enumerate() {
                        if ix > 0 {
                            text.push(',');
                        }
                        match member {
                            Self::Point(point) => write_point(&mut text, point, z),
                            other => other.write_body(&mut text, z),
                        }
                    }
                    text.push(')');
                } else {
                    text.push_str("GEOMETRYCOLLECTION(");
                    for (ix, member) in members.iter().enumerate() {
                        if ix > 0 {
                            text.push(',');
                        }
                        text.push_str(member.tag());
                        member.write_body(&mut text, z);
                    }
                    text.push(')');
                }
            }
            single => {
                text.push_str(single.tag());
                single.write_body(&mut text, z);
            }
        }
        text
    }

    fn tag(&self) -> &'static str {
        match self {
            Self::Point(_) => "POINT",
            Self::Line(_) => "LINESTRING",
            Self::Polygon(_) => "POLYGON",
            Self::Multi(_) => "GEOMETRYCOLLECTION",
        }
    }

    fn write_body(&self, text: &mut String, z: bool) {
        match self {
            Self::Point(point) => {
                text.push('(');
                write_point(text, point, z);
                text.push(')');
            }
            Self::Line(points) => write_ring(text, points, z),
            Self::Polygon(rings) => {
                text.push('(');
                for (ix, ring) in rings.iter().enumerate() {
                    if ix > 0 {
                        text.push(',');
                    }
                    write_ring(text, ring, z);
                }
                text.push(')');
            }
            // Flattened when read, so never a member.
            Self::Multi(_) => text.push_str(" EMPTY"),
        }
    }
}

fn write_ring(text: &mut String, points: &[Pt], z: bool) {
    text.push('(');
    for (ix, point) in points.iter().enumerate() {
        if ix > 0 {
            text.push(',');
        }
        write_point(text, point, z);
    }
    text.push(')');
}

fn write_point(text: &mut String, &(lon, lat, height): &Pt, z: bool) {
    match height.filter(|_| z) {
        Some(height) => write_coords(text, &[lon, lat, height]),
        None => write_coords(text, &[lon, lat]),
    }
}
