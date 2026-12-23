//! PostGIS geometries: the EWKB a spatial column sends, written as the EWKT PostGIS reads back.

use std::fmt::Write as _;

/// The EWKB type word's flags (PostGIS's own extension of WKB).
const HAS_Z: u32 = 0x8000_0000;
const HAS_M: u32 = 0x4000_0000;
const HAS_SRID: u32 = 0x2000_0000;
/// How deep geometry collections may nest before their source is taken for garbage.
pub(crate) const MAX_DEPTH: usize = 32;

/// Whether a column declared as `data_type` holds PostGIS shapes.
#[must_use]
pub fn is_spatial(data_type: &str) -> bool {
    let base = base_type(data_type);
    base.eq_ignore_ascii_case("geometry") || base.eq_ignore_ascii_case("geography")
}

/// Whether a column declared as `data_type` holds PostGIS geography rather than geometry.
#[must_use]
pub fn is_geography(data_type: &str) -> bool {
    base_type(data_type).eq_ignore_ascii_case("geography")
}

/// The first of `types` (columns' declared types, in order) that holds shapes.
pub fn first_spatial<'a>(types: impl IntoIterator<Item = Option<&'a str>>) -> Option<usize> {
    types.into_iter().position(|t| t.is_some_and(is_spatial))
}

/// The modifiers inside a type's parentheses (`Point,4326` of `geometry(Point,4326)`).
pub(crate) fn type_modifiers(data_type: &str) -> Option<&str> {
    let (_, inside) = data_type.split_once('(')?;
    inside.trim_end().strip_suffix(')')
}

/// Which of height and measure a shape's points carry, or a column takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dims {
    /// Heights.
    pub(crate) z: bool,
    /// Measures.
    pub(crate) m: bool,
}

impl Dims {
    /// Heights and measures both.
    pub(crate) const ALL: Self = Self { z: true, m: true };

    /// Only what `keep` keeps too (what the target column takes).
    pub(crate) fn within(self, keep: Dims) -> Self {
        Self {
            z: self.z && keep.z,
            m: self.m && keep.m,
        }
    }
}

/// What a spatial column takes beyond x and y; a type naming no shape takes whatever comes.
pub(crate) fn column_dims(data_type: Option<&str>) -> Dims {
    let shape = data_type
        .and_then(type_modifiers)
        .and_then(|inside| inside.split(',').next())
        .map(|shape| shape.trim().to_ascii_uppercase())
        // `geometry(4326)`-like: no shape named, so no limit.
        .filter(|shape| !shape.is_empty() && !shape.chars().all(|c| c.is_ascii_digit()));
    match shape {
        Some(shape) => Dims {
            z: shape.ends_with('Z') || shape.ends_with("ZM"),
            m: shape.ends_with('M'),
        },
        None => Dims::ALL,
    }
}

fn base_type(data_type: &str) -> &str {
    let base = data_type.split('(').next().unwrap_or_default().trim();
    base.rsplit('.').next().unwrap_or(base)
}

/// `raw` (EWKB, or plain or ISO WKB) as EWKT; `None` when it isn't a geometry this reads.
#[must_use]
pub fn ewkt(raw: &[u8]) -> Option<String> {
    ewkt_keeping(raw, Dims::ALL)
}

/// `raw` as EWKT with heights and measures only where `keep` has them.
pub(crate) fn ewkt_keeping(raw: &[u8], keep: Dims) -> Option<String> {
    let mut reader = Reader { raw, at: 0, keep };
    let mut text = String::new();
    write_geometry(&mut reader, &mut text, true, 0)?;
    (reader.at == raw.len()).then_some(text)
}

struct Reader<'a> {
    raw: &'a [u8],
    at: usize,
    keep: Dims,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let bytes = self.raw.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N;
        Some(bytes)
    }

    fn u32(&mut self, little: bool) -> Option<u32> {
        let bytes = self.take::<4>()?;
        Some(if little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    }

    fn f64(&mut self, little: bool) -> Option<f64> {
        let bytes = self.take::<8>()?;
        Some(if little {
            f64::from_le_bytes(bytes)
        } else {
            f64::from_be_bytes(bytes)
        })
    }

    /// Refused when the bytes left can't hold `count` items, so a garbled count allocates nothing.
    fn count(&mut self, little: bool, item: usize) -> Option<usize> {
        let count = usize::try_from(self.u32(little)?).ok()?;
        (count.checked_mul(item)? <= self.raw.len() - self.at).then_some(count)
    }
}

/// The kinds of geometry read, by their WKB code or their WKT tag.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Point,
    LineString,
    Polygon,
    MultiPoint,
    MultiLineString,
    MultiPolygon,
    Collection,
}

impl Kind {
    const ALL: [Self; 7] = [
        Self::Point,
        Self::LineString,
        Self::Polygon,
        Self::MultiPoint,
        Self::MultiLineString,
        Self::MultiPolygon,
        Self::Collection,
    ];

    fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            1 => Self::Point,
            2 => Self::LineString,
            3 => Self::Polygon,
            4 => Self::MultiPoint,
            5 => Self::MultiLineString,
            6 => Self::MultiPolygon,
            7 => Self::Collection,
            _ => return None,
        })
    }

    /// The kind `tag` (upper case, no dimension letters) names.
    pub(crate) fn from_tag(tag: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.tag() == tag)
    }

    fn tag(self) -> &'static str {
        match self {
            Self::Point => "POINT",
            Self::LineString => "LINESTRING",
            Self::Polygon => "POLYGON",
            Self::MultiPoint => "MULTIPOINT",
            Self::MultiLineString => "MULTILINESTRING",
            Self::MultiPolygon => "MULTIPOLYGON",
            Self::Collection => "GEOMETRYCOLLECTION",
        }
    }
}

struct Header {
    kind: Kind,
    z: bool,
    m: bool,
    srid: Option<u32>,
    little: bool,
}

impl Header {
    fn dims(&self) -> usize {
        2 + usize::from(self.z) + usize::from(self.m)
    }

    /// Of a point's coordinates as read, those `keep` writes.
    fn kept(&self, coords: &[f64; 4], keep: Dims) -> ([f64; 4], usize) {
        let mut out = [coords[0], coords[1], 0., 0.];
        let mut len = 2;
        let m_at = 2 + usize::from(self.z);
        for (has, at) in [(self.z && keep.z, 2), (self.m && keep.m, m_at)] {
            if has {
                out[len] = coords[at];
                len += 1;
            }
        }
        (out, len)
    }
}

fn read_header(reader: &mut Reader) -> Option<Header> {
    let little = match reader.take::<1>()? {
        [0] => false,
        [1] => true,
        _ => return None,
    };
    let word = reader.u32(little)?;
    // EWKB's flags, or ISO WKB's thousands (1001 a point with z).
    let iso = (word & 0x0FFF_FFFF) / 1000;
    let code = (word & 0x0FFF_FFFF) % 1000;
    let z = word & HAS_Z != 0 || matches!(iso, 1 | 3);
    let m = word & HAS_M != 0 || matches!(iso, 2 | 3);
    let srid = if word & HAS_SRID != 0 {
        Some(reader.u32(little)?)
    } else {
        None
    };
    Some(Header {
        kind: Kind::from_code(code)?,
        z,
        m,
        srid,
        little,
    })
}

/// `POINTM` for one with m but no z, as EWKT spells it.
fn write_geometry(reader: &mut Reader, text: &mut String, top: bool, depth: usize) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    let header = read_header(reader)?;
    if top && let Some(srid) = header.srid.filter(|srid| *srid != 0) {
        let _ = write!(text, "SRID={srid};");
    }
    text.push_str(header.kind.tag());
    if header.m && reader.keep.m && !(header.z && reader.keep.z) {
        text.push('M');
    }
    write_body(reader, text, &header, depth, false)
}

/// `bare` for a multi-geometry's member: a point without parentheses, `EMPTY` without the space.
fn write_body(
    reader: &mut Reader,
    text: &mut String,
    header: &Header,
    depth: usize,
    bare: bool,
) -> Option<()> {
    let (little, dims) = (header.little, header.dims());
    let point = 8 * dims;
    let empty = if bare { "EMPTY" } else { " EMPTY" };
    match header.kind {
        Kind::Point => {
            let coords = read_point(reader, little, dims)?;
            let (kept, len) = header.kept(&coords, reader.keep);
            // An empty point is all NaN.
            if coords[..dims].iter().all(|c| c.is_nan()) {
                text.push_str(empty);
            } else if bare {
                write_coords(text, &kept[..len]);
            } else {
                text.push('(');
                write_coords(text, &kept[..len]);
                text.push(')');
            }
        }
        Kind::LineString => {
            let count = reader.count(little, point)?;
            write_list(text, count, empty, |text| {
                for_points(reader, text, header, count)
            })?;
        }
        Kind::Polygon => {
            let rings = reader.count(little, 4)?;
            write_list(text, rings, empty, |text| {
                for ring in 0..rings {
                    if ring > 0 {
                        text.push(',');
                    }
                    let count = reader.count(little, point)?;
                    text.push('(');
                    for_points(reader, text, header, count)?;
                    text.push(')');
                }
                Some(())
            })?;
        }
        Kind::MultiPoint | Kind::MultiLineString | Kind::MultiPolygon | Kind::Collection => {
            // A collection's members carry their tag, a multi-geometry's are bare.
            let collection = matches!(header.kind, Kind::Collection);
            let count = reader.count(little, 5)?;
            write_list(text, count, empty, |text| {
                for member in 0..count {
                    if member > 0 {
                        text.push(',');
                    }
                    if collection {
                        write_geometry(reader, text, false, depth + 1)?;
                    } else {
                        let inner = read_header(reader)?;
                        if !matches!(inner.kind, Kind::Point | Kind::LineString | Kind::Polygon) {
                            return None;
                        }
                        write_body(reader, text, &inner, depth + 1, true)?;
                    }
                }
                Some(())
            })?;
        }
    }
    Some(())
}

fn write_list(
    text: &mut String,
    count: usize,
    empty: &str,
    items: impl FnOnce(&mut String) -> Option<()>,
) -> Option<()> {
    if count == 0 {
        text.push_str(empty);
        return Some(());
    }
    text.push('(');
    items(text)?;
    text.push(')');
    Some(())
}

fn for_points(reader: &mut Reader, text: &mut String, header: &Header, count: usize) -> Option<()> {
    for ix in 0..count {
        if ix > 0 {
            text.push(',');
        }
        let coords = read_point(reader, header.little, header.dims())?;
        let (kept, len) = header.kept(&coords, reader.keep);
        write_coords(text, &kept[..len]);
    }
    Some(())
}

fn read_point(reader: &mut Reader, little: bool, dims: usize) -> Option<[f64; 4]> {
    let mut coords = [0.0; 4];
    for coord in coords.iter_mut().take(dims) {
        *coord = reader.f64(little)?;
    }
    Some(coords)
}

/// `x y[ z][ m]`, each number in its shortest exact form (`106.82`, `3`).
pub(crate) fn write_coords(text: &mut String, coords: &[f64]) {
    for (ix, coord) in coords.iter().enumerate() {
        if ix > 0 {
            text.push(' ');
        }
        // -0 reads as 0, as PostGIS writes it.
        let coord = if *coord == 0.0 { 0.0 } else { *coord };
        let _ = write!(text, "{coord}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Wkb(Vec<u8>);

    impl Wkb {
        fn header(mut self, code: u32, srid: Option<u32>) -> Self {
            self.0.push(1);
            let word = code | if srid.is_some() { HAS_SRID } else { 0 };
            self.0.extend(word.to_le_bytes());
            if let Some(srid) = srid {
                self.0.extend(srid.to_le_bytes());
            }
            self
        }

        fn count(mut self, count: u32) -> Self {
            self.0.extend(count.to_le_bytes());
            self
        }

        fn coords(mut self, coords: &[f64]) -> Self {
            for coord in coords {
                self.0.extend(coord.to_le_bytes());
            }
            self
        }

        fn then(mut self, other: Wkb) -> Self {
            self.0.extend(other.0);
            self
        }
    }

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|ix| u8::from_str_radix(&text[ix..ix + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn spatial_types_are_told_by_their_base_name() {
        for spatial in [
            "geometry",
            "geometry(Point,4326)",
            "GEOGRAPHY(MultiPolygon, 4326)",
            "public.geometry",
        ] {
            assert!(is_spatial(spatial), "{spatial}");
        }
        for other in ["text", "point", "integer", "geometry_columns", ""] {
            assert!(!is_spatial(other), "{other}");
        }
        assert!(is_geography("public.geography(Point,4326)"));
        assert!(!is_geography("geometry(Point,4326)"));
        assert_eq!(
            first_spatial([Some("integer"), None, Some("geography"), Some("geometry")]),
            Some(2)
        );
        assert_eq!(first_spatial([Some("text")]), None);
    }

    #[test]
    fn a_point_from_postgis_keeps_its_srid() {
        // SELECT ST_AsEWKB('SRID=4326;POINT(1 2)')
        let raw = hex("0101000020E6100000000000000000F03F0000000000000040");
        assert_eq!(ewkt(&raw).as_deref(), Some("SRID=4326;POINT(1 2)"));
        let raw = hex("00000000013FF00000000000004000000000000000");
        assert_eq!(ewkt(&raw).as_deref(), Some("POINT(1 2)"));
    }

    #[test]
    fn lines_polygons_and_their_multis() {
        let line = Wkb::default()
            .header(2, Some(4326))
            .count(2)
            .coords(&[106.82, -6.17, 106.83, -6.18]);
        assert_eq!(
            ewkt(&line.0).as_deref(),
            Some("SRID=4326;LINESTRING(106.82 -6.17,106.83 -6.18)")
        );
        let square = [0., 0., 1., 0., 1., 1., 0., 0.];
        let polygon = Wkb::default()
            .header(3, None)
            .count(1)
            .count(4)
            .coords(&square);
        assert_eq!(
            ewkt(&polygon.0).as_deref(),
            Some("POLYGON((0 0,1 0,1 1,0 0))")
        );
        let points = Wkb::default()
            .header(4, None)
            .count(2)
            .then(Wkb::default().header(1, None).coords(&[1., 2.]))
            .then(Wkb::default().header(1, None).coords(&[3., 4.]));
        assert_eq!(ewkt(&points.0).as_deref(), Some("MULTIPOINT(1 2,3 4)"));
        let polygons = Wkb::default().header(6, None).count(1).then(
            Wkb::default()
                .header(3, None)
                .count(1)
                .count(4)
                .coords(&square),
        );
        assert_eq!(
            ewkt(&polygons.0).as_deref(),
            Some("MULTIPOLYGON(((0 0,1 0,1 1,0 0)))")
        );
        let lines = Wkb::default().header(5, None).count(1).then(
            Wkb::default()
                .header(2, None)
                .count(2)
                .coords(&[0., 0., 1., 1.]),
        );
        assert_eq!(
            ewkt(&lines.0).as_deref(),
            Some("MULTILINESTRING((0 0,1 1))")
        );
    }

    #[test]
    fn a_collection_lists_whole_geometries() {
        let collection = Wkb::default()
            .header(7, Some(3857))
            .count(2)
            .then(Wkb::default().header(1, None).coords(&[1., 2.]))
            .then(
                Wkb::default()
                    .header(2, None)
                    .count(2)
                    .coords(&[0., 0., 1., 1.]),
            );
        assert_eq!(
            ewkt(&collection.0).as_deref(),
            Some("SRID=3857;GEOMETRYCOLLECTION(POINT(1 2),LINESTRING(0 0,1 1))")
        );
    }

    #[test]
    fn z_and_m_coordinates_and_iso_codes() {
        let z = Wkb::default().header(1 | HAS_Z, None).coords(&[1., 2., 3.]);
        assert_eq!(ewkt(&z.0).as_deref(), Some("POINT(1 2 3)"));
        let m = Wkb::default().header(1 | HAS_M, None).coords(&[1., 2., 4.]);
        assert_eq!(ewkt(&m.0).as_deref(), Some("POINTM(1 2 4)"));
        let zm = Wkb::default().header(3001, None).coords(&[1., 2., 3., 4.]);
        assert_eq!(ewkt(&zm.0).as_deref(), Some("POINT(1 2 3 4)"), "ISO WKB");
    }

    #[test]
    fn empties_say_so() {
        let point = Wkb::default().header(1, None).coords(&[f64::NAN, f64::NAN]);
        assert_eq!(ewkt(&point.0).as_deref(), Some("POINT EMPTY"));
        let line = Wkb::default().header(2, None).count(0);
        assert_eq!(ewkt(&line.0).as_deref(), Some("LINESTRING EMPTY"));
        let points = Wkb::default()
            .header(4, None)
            .count(2)
            .then(Wkb::default().header(1, None).coords(&[f64::NAN, f64::NAN]))
            .then(Wkb::default().header(1, None).coords(&[1., 2.]));
        assert_eq!(ewkt(&points.0).as_deref(), Some("MULTIPOINT(EMPTY,1 2)"));
        let lines = Wkb::default()
            .header(5, None)
            .count(1)
            .then(Wkb::default().header(2, None).count(0));
        assert_eq!(ewkt(&lines.0).as_deref(), Some("MULTILINESTRING(EMPTY)"));
        let collection = Wkb::default().header(7, Some(4326)).count(0);
        assert_eq!(
            ewkt(&collection.0).as_deref(),
            Some("SRID=4326;GEOMETRYCOLLECTION EMPTY")
        );
    }

    #[test]
    fn garbage_is_refused_not_trusted() {
        assert_eq!(ewkt(&[]), None);
        assert_eq!(ewkt(b"POINT(1 2)"), None, "text isn't WKB");
        let point = Wkb::default().header(1, None).coords(&[1., 2.]);
        assert_eq!(ewkt(&point.0[..point.0.len() - 1]), None);
        let mut long = point.0.clone();
        long.push(0);
        assert_eq!(ewkt(&long), None);
        let huge = Wkb::default().header(2, None).count(u32::MAX);
        assert_eq!(ewkt(&huge.0), None);
        let curve = Wkb::default().header(8, None).count(0);
        assert_eq!(ewkt(&curve.0), None);
        let mut deep = Wkb::default().header(1, None).coords(&[1., 2.]);
        for _ in 0..=MAX_DEPTH + 1 {
            deep = Wkb::default().header(7, None).count(1).then(deep);
        }
        assert_eq!(ewkt(&deep.0), None);
    }
}
