//! PostGIS shapes read back from the EWKT a spatial cell shows, as what a preview draws.

use crate::geo::geometry::{Kind, MAX_DEPTH};

/// A position, x then y, in the shape's own units.
pub type Coord = (f64, f64);

/// One drawable piece of a shape.
#[derive(Debug, Clone, PartialEq)]
pub enum ShapePart {
    /// A position.
    Point(Coord),
    /// A path through its positions.
    Line(Vec<Coord>),
    /// An area: its outer ring, then the holes in it.
    Polygon(Vec<Vec<Coord>>),
}

/// A shape as drawn: its parts (none for an empty one) and its SRID.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// The spatial reference system's id, when the text names one.
    pub srid: Option<u32>,
    /// Every point, line and polygon in it.
    pub parts: Vec<ShapePart>,
}

/// `text` (EWKT, or plain WKT) as a shape; `None` when it isn't one this reads.
#[must_use]
pub fn parse_shape(text: &str) -> Option<Shape> {
    let mut parser = Parser { rest: text.trim() };
    let srid = parser.srid().ok()?;
    let mut parts = Vec::new();
    parser.geometry(&mut parts, 0)?;
    parser
        .rest
        .trim()
        .is_empty()
        .then_some(Shape { srid, parts })
}

/// The SRID of WGS 84's longitude and latitude, as GPS and web maps use.
pub(crate) const WGS84: u32 = 4326;

struct Parser<'a> {
    rest: &'a str,
}

impl Parser<'_> {
    fn eat(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start();
        let found = self
            .rest
            .get(..token.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(token));
        if found {
            self.rest = &self.rest[token.len()..];
        }
        found
    }

    fn expect(&mut self, token: &str) -> Option<()> {
        self.eat(token).then_some(())
    }

    fn srid(&mut self) -> Result<Option<u32>, ()> {
        if !self.eat("SRID=") {
            return Ok(None);
        }
        let (digits, rest) = self.rest.split_once(';').ok_or(())?;
        self.rest = rest;
        digits.trim().parse().map(Some).map_err(|_| ())
    }

    /// Dimension letters come joined (`POINTZM`) or apart (`POINT ZM`).
    fn tag(&mut self) -> Option<Kind> {
        self.rest = self.rest.trim_start();
        let end = self
            .rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(self.rest.len());
        let word = self.rest[..end].to_ascii_uppercase();
        let kind = Kind::from_tag(&word).or_else(|| {
            ["ZM", "Z", "M"]
                .into_iter()
                .find_map(|letters| Kind::from_tag(word.strip_suffix(letters)?))
        })?;
        self.rest = &self.rest[end..];
        for letters in ["ZM", "Z", "M"] {
            if self.eat(letters) {
                break;
            }
        }
        Some(kind)
    }

    fn geometry(&mut self, parts: &mut Vec<ShapePart>, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let kind = self.tag()?;
        if self.eat("EMPTY") {
            return Some(());
        }
        match kind {
            Kind::Point => {
                self.expect("(")?;
                parts.push(ShapePart::Point(self.coord()?));
                self.expect(")")
            }
            Kind::LineString => {
                parts.push(ShapePart::Line(self.coords()?));
                Some(())
            }
            Kind::Polygon => {
                parts.push(ShapePart::Polygon(self.rings()?));
                Some(())
            }
            Kind::MultiPoint => self.list(|parser| {
                // Each point bare (`1 2`) or in parentheses (`(1 2)`).
                if parser.eat("EMPTY") {
                    return Some(());
                }
                let bracketed = parser.eat("(");
                parts.push(ShapePart::Point(parser.coord()?));
                if bracketed {
                    parser.expect(")")?;
                }
                Some(())
            }),
            Kind::MultiLineString => self.list(|parser| {
                if !parser.eat("EMPTY") {
                    parts.push(ShapePart::Line(parser.coords()?));
                }
                Some(())
            }),
            Kind::MultiPolygon => self.list(|parser| {
                if !parser.eat("EMPTY") {
                    parts.push(ShapePart::Polygon(parser.rings()?));
                }
                Some(())
            }),
            Kind::Collection => self.list(|parser| parser.geometry(parts, depth + 1)),
        }
    }

    fn list(&mut self, mut item: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        self.expect("(")?;
        loop {
            item(self)?;
            if !self.eat(",") {
                return self.expect(")");
            }
        }
    }

    fn coords(&mut self) -> Option<Vec<Coord>> {
        let mut coords = Vec::new();
        self.list(|parser| {
            coords.push(parser.coord()?);
            Some(())
        })?;
        Some(coords)
    }

    fn rings(&mut self) -> Option<Vec<Vec<Coord>>> {
        let mut rings = Vec::new();
        self.list(|parser| {
            rings.push(parser.coords()?);
            Some(())
        })?;
        Some(rings)
    }

    fn coord(&mut self) -> Option<Coord> {
        let x = self.number()?;
        let y = self.number()?;
        for _ in 0..2 {
            let before = self.rest;
            if self.number().is_none() {
                self.rest = before;
                break;
            }
        }
        Some((x, y))
    }

    fn number(&mut self) -> Option<f64> {
        self.rest = self.rest.trim_start();
        let end = self
            .rest
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
            .unwrap_or(self.rest.len());
        let number: f64 = self.rest[..end].parse().ok()?;
        if !number.is_finite() {
            return None;
        }
        self.rest = &self.rest[end..];
        Some(number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(x: f64, y: f64) -> Coord {
        (x, y)
    }

    fn parts(text: &str) -> Vec<ShapePart> {
        parse_shape(text)
            .unwrap_or_else(|| panic!("{text} reads"))
            .parts
    }

    #[test]
    fn a_point_keeps_its_srid_and_drops_z_and_m() {
        let shape = parse_shape("SRID=4326;POINT(106.8272 -6.1754)").unwrap();
        assert_eq!(shape.srid, Some(4326));
        assert_eq!(shape.parts, [ShapePart::Point(c(106.8272, -6.1754))]);
        for text in [
            "POINT(1 2 3)",
            "POINTM(1 2 4)",
            "POINT Z (1 2 3)",
            "point zm (1 2 3 4)",
            "  POINT ( 1   2 )  ",
        ] {
            assert_eq!(parts(text), [ShapePart::Point(c(1., 2.))], "{text}");
        }
        assert_eq!(parse_shape("POINT(1 2)").unwrap().srid, None);
    }

    #[test]
    fn lines_polygons_and_their_multis_become_parts() {
        assert_eq!(
            parts("LINESTRING(0 0,1 1)"),
            [ShapePart::Line(vec![c(0., 0.), c(1., 1.)])]
        );
        assert_eq!(
            parts("POLYGON((0 0,4 0,4 4,0 0),(1 1,2 1,2 2,1 1))"),
            [ShapePart::Polygon(vec![
                vec![c(0., 0.), c(4., 0.), c(4., 4.), c(0., 0.)],
                vec![c(1., 1.), c(2., 1.), c(2., 2.), c(1., 1.)],
            ])]
        );
        let points = [ShapePart::Point(c(1., 2.)), ShapePart::Point(c(3., 4.))];
        assert_eq!(parts("MULTIPOINT(1 2,3 4)"), points);
        assert_eq!(parts("MULTIPOINT((1 2),(3 4))"), points, "bracketed");
        assert_eq!(
            parts("MULTILINESTRING((0 0,1 1),(2 2,3 3))").len(),
            2,
            "a line each"
        );
        assert_eq!(
            parts("MULTIPOLYGON(((0 0,1 0,1 1,0 0)),((5 5,6 5,6 6,5 5)))").len(),
            2
        );
    }

    #[test]
    fn a_collection_lists_every_member_nested_or_not() {
        assert_eq!(
            parts(
                "SRID=4326;GEOMETRYCOLLECTION(POINT(1 2),LINESTRING(0 0,1 1),\
                 GEOMETRYCOLLECTION(POINT(3 4)))"
            ),
            [
                ShapePart::Point(c(1., 2.)),
                ShapePart::Line(vec![c(0., 0.), c(1., 1.)]),
                ShapePart::Point(c(3., 4.)),
            ]
        );
    }

    #[test]
    fn empties_have_no_parts_and_no_bounds() {
        for text in [
            "POINT EMPTY",
            "LINESTRING EMPTY",
            "SRID=4326;GEOMETRYCOLLECTION EMPTY",
            "MULTIPOINT(EMPTY)",
            "MULTILINESTRING(EMPTY)",
        ] {
            let shape = parse_shape(text).unwrap_or_else(|| panic!("{text}"));
            assert!(shape.parts.is_empty(), "{text}");
        }
        assert_eq!(
            parts("MULTIPOINT(EMPTY,1 2)"),
            [ShapePart::Point(c(1., 2.))]
        );
    }

    #[test]
    fn what_this_text_reads_is_ewkt_from_kagi_itself() {
        for text in [
            "SRID=4326;POINT(1 2)",
            "SRID=4326;LINESTRING(106.82 -6.17,106.83 -6.18)",
            "MULTIPOLYGON(((0 0,1 0,1 1,0 0)))",
            "SRID=3857;GEOMETRYCOLLECTION(POINT(1 2),LINESTRING(0 0,1 1))",
            "POINTM(1 2 4)",
            "POINT(1 2 3 4)",
        ] {
            assert!(parse_shape(text).is_some(), "{text}");
        }
    }

    #[test]
    fn garbage_is_refused() {
        for text in [
            "",
            "hello",
            "POINT",
            "POINT(1)",
            "POINT(1 2",
            "POINT(1 2) trailing",
            "POINT(a b)",
            "POINT(1 2 3 4 5)",
            "POINT(NaN 2)",
            "POINT(inf 2)",
            "SRID=x;POINT(1 2)",
            "SRID=4326POINT(1 2)",
            "CIRCULARSTRING(0 0,1 1,2 0)",
            "LINESTRING(0 0,)",
            "POLYGON(0 0,1 1)",
            "0101000000000000000000F03F0000000000000040",
        ] {
            assert_eq!(parse_shape(text), None, "{text:?}");
        }
        let deep = format!(
            "{}POINT(1 2){}",
            "GEOMETRYCOLLECTION(".repeat(MAX_DEPTH + 2),
            ")".repeat(MAX_DEPTH + 2)
        );
        assert_eq!(parse_shape(&deep), None, "nested past the limit");
    }
}
