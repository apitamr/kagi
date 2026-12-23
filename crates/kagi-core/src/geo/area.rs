//! A box on a map in a shape's own units: what "is in area" filters a spatial column by.

use std::fmt;

/// A box, `west <= east` and `south <= north`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    /// Its west edge (smallest x).
    pub west: f64,
    /// Its south edge (smallest y).
    pub south: f64,
    /// Its east edge (largest x).
    pub east: f64,
    /// Its north edge (largest y).
    pub north: f64,
}

impl Area {
    /// The box with corners `a` and `b`, either way round.
    #[must_use]
    pub fn between(a: (f64, f64), b: (f64, f64)) -> Self {
        Self {
            west: a.0.min(b.0),
            south: a.1.min(b.1),
            east: a.0.max(b.0),
            north: a.1.max(b.1),
        }
    }

    /// `text` as `x y, x y`, two corners either way round; `None` unless two pairs of finite numbers.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (a, b) = text.split_once(',')?;
        let corner = |pair: &str| -> Option<(f64, f64)> {
            let mut numbers = pair.split_whitespace().map(str::parse::<f64>);
            let (x, y) = (numbers.next()?.ok()?, numbers.next()?.ok()?);
            (numbers.next().is_none() && x.is_finite() && y.is_finite()).then_some((x, y))
        };
        Some(Self::between(corner(a)?, corner(b)?))
    }
}

/// `west south, east north`, to six decimals at most, as [`Area::parse`] reads it.
impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = |v: f64| {
            let text = format!("{v:.6}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            // `-0.000000` trims to `-0`.
            if text == "-0" {
                "0".to_owned()
            } else {
                text.to_owned()
            }
        };
        write!(
            f,
            "{} {}, {} {}",
            n(self.west),
            n(self.south),
            n(self.east),
            n(self.north)
        )
    }
}

/// The SRID a column's type declares (`geometry(Point,4326)`), if any.
#[must_use]
pub fn declared_srid(data_type: &str) -> Option<u32> {
    crate::geo::geometry::type_modifiers(data_type)?
        .rsplit(',')
        .next()?
        .trim()
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_reads_either_way_round_and_writes_back() {
        let area = Area::parse("106.84 -6.16, 106.80 -6.21").unwrap();
        assert_eq!(
            area,
            Area {
                west: 106.80,
                south: -6.21,
                east: 106.84,
                north: -6.16
            }
        );
        assert_eq!(area.to_string(), "106.8 -6.21, 106.84 -6.16");
        assert_eq!(Area::parse(&area.to_string()), Some(area));
        assert_eq!(
            Area::between((1.234_567_89, -0.000_000_1), (2., 3.)).to_string(),
            "1.234568 0, 2 3"
        );
    }

    #[test]
    fn anything_but_two_corners_is_refused() {
        for text in [
            "",
            "1 2",
            "1 2,",
            "1 2, 3",
            "1 2 3, 4 5",
            "a b, c d",
            "1 2, 3 4, 5 6",
            "NaN 2, 3 4",
            "inf 2, 3 4",
        ] {
            assert_eq!(Area::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_srid_comes_from_the_type() {
        assert_eq!(declared_srid("geometry(Point,4326)"), Some(4326));
        assert_eq!(declared_srid("geography(Polygon, 3857)"), Some(3857));
        assert_eq!(declared_srid("geometry(Point)"), None);
        assert_eq!(declared_srid("geometry"), None);
    }
}
