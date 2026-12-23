//! A `.shp` file's shapes as EWKT, heights (Z) and measures (M) kept; every read is bounds checked.

use std::ops::Range;

use super::bytes::Bytes;
use crate::geo::geometry::{Dims, write_coords as write_numbers};

const FILE_CODE: i32 = 9994;
const HEADER: usize = 100;
/// Measures below this are "no data", as the format spells a missing one.
const NO_MEASURE: f64 = -1e38;

/// x, y, height and measure (the last two 0 where its shape has none).
type Pt = [f64; 4];

impl Dims {
    fn of_kind(kind: i32) -> Self {
        let z = matches!(kind, 11 | 13 | 15 | 18 | 31);
        Self {
            z,
            m: z || matches!(kind, 21 | 23 | 25 | 28),
        }
    }

    fn write(self, text: &mut String, point: &Pt) {
        let mut numbers = [point[0], point[1], 0., 0.];
        let mut len = 2;
        for (has, value) in [(self.z, point[2]), (self.m, point[3])] {
            if has {
                numbers[len] = value;
                len += 1;
            }
        }
        write_numbers(text, &numbers[..len]);
    }

    /// `M` for measures without heights, as EWKT spells it; heights show by their third number.
    fn suffix(self) -> &'static str {
        if self.m && !self.z { "M" } else { "" }
    }
}

impl Bytes<'_> {
    fn number(&self, at: usize) -> Result<f64, String> {
        let n = self.le_f64(at)?;
        if n.is_finite() {
            Ok(n)
        } else {
            Err("a position that isn't a number in the .shp file.".into())
        }
    }

    fn point(&self, at: usize) -> Result<Pt, String> {
        Ok([self.number(at)?, self.number(at + 8)?, 0., 0.])
    }

    /// Measures are optional, at a record's end.
    fn extra(&self, at: usize, n: usize) -> Option<Vec<f64>> {
        (0..n).map(|i| self.le_f64(at + 16 + i * 8).ok()).collect()
    }
}

/// Every record's shape as EWKT (no SRID), in order; `None` for a null shape.
pub(super) fn read_shapes(bytes: &[u8], keep: Dims) -> Result<Vec<Option<String>>, String> {
    let file = Bytes::new(bytes, ".shp");
    if file.be_i32(0)? != FILE_CODE {
        return Err("this isn't a .shp file.".into());
    }
    // The header says how long the file is, in 16-bit words.
    let declared = usize::try_from(file.be_i32(24)?)
        .ok()
        .and_then(|words| words.checked_mul(2))
        .ok_or("a .shp file of negative length.")?;
    if declared < HEADER || declared > bytes.len() {
        return Err("the .shp file is cut short.".into());
    }
    let bytes = &bytes[..declared];
    let mut shapes = Vec::new();
    let mut at = HEADER;
    while at < bytes.len() {
        // Record number, then the content's length in 16-bit words.
        let words = usize::try_from(file.be_i32(at + 4)?)
            .map_err(|_| "a record of negative length in the .shp file.")?;
        let content = at + 8;
        let end = words
            .checked_mul(2)
            .and_then(|len| content.checked_add(len))
            .filter(|end| *end <= bytes.len())
            .ok_or("the .shp file is cut short.")?;
        let record = Bytes::new(&bytes[content..end], ".shp");
        shapes.push(shape(&record, keep)?);
        at = end;
    }
    Ok(shapes)
}

fn shape(record: &Bytes, keep: Dims) -> Result<Option<String>, String> {
    let kind = record.le_i32(0)?;
    match kind {
        0 => Ok(None),
        // Point; PointZ: x y z, then m when there is room; PointM: x y m.
        1 | 11 | 21 => {
            let mut point = record.point(4)?;
            let dims = match kind {
                11 => {
                    point[2] = record.number(20)?;
                    let m = record.le_f64(28).ok().filter(|m| *m > NO_MEASURE);
                    point[3] = m.unwrap_or_default();
                    Dims {
                        z: true,
                        m: m.is_some(),
                    }
                }
                21 => match record.le_f64(20).ok().filter(|m| *m > NO_MEASURE) {
                    Some(m) => {
                        point[3] = m;
                        Dims { z: false, m: true }
                    }
                    None => Dims { z: false, m: false },
                },
                _ => Dims { z: false, m: false },
            };
            let dims = dims.within(keep);
            let mut text = format!("POINT{}(", dims.suffix());
            dims.write(&mut text, &point);
            text.push(')');
            Ok(Some(text))
        }
        // MultiPoint and its Z and M kinds: a box, then the points.
        8 | 18 | 28 => {
            let count = record.count(36)?;
            let (points, dims) = points(record, kind, 40, count)?;
            let dims = dims.within(keep);
            let mut text = format!("MULTIPOINT{}", dims.suffix());
            write_list(&mut text, &points, |text, point| {
                text.push('(');
                dims.write(text, point);
                text.push(')');
            });
            Ok(Some(text))
        }
        // PolyLine and Polygon, their Z and M kinds, and MultiPatch.
        3 | 5 | 13 | 15 | 23 | 25 | 31 => {
            let (part_count, point_count) = (record.count(36)?, record.count(40)?);
            let starts = (0..part_count)
                .map(|n| record.count(44 + n * 4))
                .collect::<Result<Vec<_>, _>>()?;
            // A MultiPatch says what each part is, after the starts.
            let types_at = 44 + part_count * 4;
            let points_at = types_at + if kind == 31 { part_count * 4 } else { 0 };
            let (points, dims) = points(record, kind, points_at, point_count)?;
            let dims = dims.within(keep);
            /*
             * Each part with its type (a MultiPatch's; 0 for the rest), so
             * an empty part dropped takes its own type with it.
             */
            let types = (0..part_count)
                .map(|n| {
                    if kind == 31 {
                        record.le_i32(types_at + n * 4)
                    } else {
                        Ok(0)
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            let (parts, types): (Vec<Vec<Pt>>, Vec<i32>) = ranges(&starts, point_count)?
                .into_iter()
                .zip(types)
                .filter(|(range, _)| !range.is_empty())
                .map(|(range, kind)| Some((points.get(range)?.to_vec(), kind)))
                .collect::<Option<Vec<_>>>()
                .ok_or("a part outside its points in the .shp file.")?
                .into_iter()
                .unzip();
            if parts.is_empty() {
                return Ok(None);
            }
            Ok(Some(match kind {
                3 | 13 | 23 => lines(&parts, dims),
                31 => write_polygons(patches(&parts, &types)?, dims),
                _ => write_polygons(rings_to_polygons(parts), dims),
            }))
        }
        other => Err(format!("an unknown shape type ({other}) in the .shp file.")),
    }
}

/// Measures are kept only when every one is there.
fn points(record: &Bytes, kind: i32, at: usize, count: usize) -> Result<(Vec<Pt>, Dims), String> {
    let mut points = (0..count)
        .map(|n| record.point(at + n * 16))
        .collect::<Result<Vec<_>, _>>()?;
    let after = at + count * 16;
    let Dims { z, m: has_measures } = Dims::of_kind(kind);
    let m_at = if z {
        let heights = record
            .extra(after, count)
            .ok_or("the .shp file is cut short.")?;
        for (point, z) in points.iter_mut().zip(heights) {
            point[2] = z;
        }
        after + 16 + count * 8
    } else {
        after
    };
    let measures = has_measures
        .then(|| record.extra(m_at, count))
        .flatten()
        .filter(|m| m.iter().all(|m| *m > NO_MEASURE));
    let dims = Dims {
        z,
        m: measures.is_some(),
    };
    if let Some(measures) = measures {
        for (point, m) in points.iter_mut().zip(measures) {
            point[3] = m;
        }
    }
    Ok((points, dims))
}

fn ranges(starts: &[usize], count: usize) -> Result<Vec<Range<usize>>, String> {
    starts
        .iter()
        .enumerate()
        .map(|(n, &start)| {
            let end = starts.get(n + 1).copied().unwrap_or(count);
            (start <= end && end <= count)
                .then_some(start..end)
                .ok_or_else(|| "a part outside its points in the .shp file.".to_owned())
        })
        .collect()
}

fn lines(parts: &[Vec<Pt>], dims: Dims) -> String {
    let mut text = String::new();
    if let [line] = parts {
        text.push_str("LINESTRING");
        text.push_str(dims.suffix());
        write_coords(&mut text, line, dims);
    } else {
        text.push_str("MULTILINESTRING");
        text.push_str(dims.suffix());
        write_list(&mut text, parts, |text, line| {
            write_coords(text, line, dims);
        });
    }
    text
}

/**
 * Rings as polygons: a Shapefile's outer rings run clockwise and its
 * holes counter-clockwise, each hole after its outer ring.
 */
fn rings_to_polygons(rings: Vec<Vec<Pt>>) -> Vec<Vec<Vec<Pt>>> {
    let mut polygons: Vec<Vec<Vec<Pt>>> = Vec::new();
    for ring in rings {
        match polygons.last_mut() {
            Some(polygon) if !clockwise(&ring) => polygon.push(ring),
            _ => polygons.push(vec![ring]),
        }
    }
    polygons
}

/**
 * A `MultiPatch`'s parts as polygons: each triangle of a strip (0) or a fan
 * (1) its own, an outer (2), first (4) or plain (5) ring starting one, an
 * inner ring (3) a hole in the last.
 */
fn patches(parts: &[Vec<Pt>], types: &[i32]) -> Result<Vec<Vec<Vec<Pt>>>, String> {
    let triangle = |a: Pt, b: Pt, c: Pt| vec![vec![a, b, c, a]];
    let mut polygons: Vec<Vec<Vec<Pt>>> = Vec::new();
    for (part, kind) in parts.iter().zip(types) {
        match kind {
            0 => polygons.extend(part.windows(3).map(|t| triangle(t[0], t[1], t[2]))),
            1 => {
                if let Some((&hub, rest)) = part.split_first() {
                    polygons.extend(rest.windows(2).map(|t| triangle(hub, t[0], t[1])));
                }
            }
            3 => match polygons.last_mut() {
                Some(polygon) => polygon.push(part.clone()),
                None => polygons.push(vec![part.clone()]),
            },
            2 | 4 | 5 => polygons.push(vec![part.clone()]),
            other => {
                return Err(format!(
                    "an unknown MultiPatch part ({other}) in the .shp file."
                ));
            }
        }
    }
    Ok(polygons)
}

fn write_polygons(polygons: Vec<Vec<Vec<Pt>>>, dims: Dims) -> String {
    let write_polygon = |text: &mut String, polygon: &Vec<Vec<Pt>>| {
        write_list(text, polygon, |text, ring| write_coords(text, ring, dims));
    };
    let mut text = String::new();
    if let [polygon] = polygons.as_slice() {
        text.push_str("POLYGON");
        text.push_str(dims.suffix());
        write_polygon(&mut text, polygon);
    } else {
        text.push_str("MULTIPOLYGON");
        text.push_str(dims.suffix());
        write_list(&mut text, &polygons, write_polygon);
    }
    text
}

fn clockwise(ring: &[Pt]) -> bool {
    let twice_area: f64 = ring
        .windows(2)
        .map(|pair| (pair[1][0] - pair[0][0]) * (pair[1][1] + pair[0][1]))
        .sum();
    twice_area > 0.
}

fn write_list<T>(text: &mut String, items: &[T], mut write: impl FnMut(&mut String, &T)) {
    text.push('(');
    for (n, item) in items.iter().enumerate() {
        if n > 0 {
            text.push(',');
        }
        write(text, item);
    }
    text.push(')');
}

fn write_coords(text: &mut String, points: &[Pt], dims: Dims) {
    write_list(text, points, |text, point| {
        dims.write(text, point);
    });
}
