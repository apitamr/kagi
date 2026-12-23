/*!
 * The faint map under the features when there are no tiles: land as
 * polygons, borders as lines, in Web Mercator. Paths are kept for the scale
 * they were made at: a pan shifts them, only a zoom or a resize remakes them.
 */

use std::sync::Arc;

use gpui::{Bounds, Hsla, Path, Pixels, Point, Window, point, px};

use super::super::{
    chart::paint::stroke_lines,
    drawing::Subpath,
    shape_view::{Extent, Fit, ShapeViewPart, fill_path, holes_against_outer},
};
use super::globe::project_part;

const EDGE_WIDTH: f32 = 1.;
/// How far apart two kept points must be, in pixels across plus down.
const MIN_STEP: f32 = 0.75;

/// One outline, projected, with its box to skip it when out of view.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Outline {
    part: ShapeViewPart,
    extent: Extent,
}

/**
 * Land and borders for [`super::ShapeMap::set_outlines`], projected once
 * and shared (cloning copies nothing), so many maps can draw them.
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapOutlines(pub(super) Arc<[Outline]>);

impl MapOutlines {
    /**
     * `parts` in longitude and latitude: polygons are land, filled;
     * lines are borders. Those with nothing to draw are left out.
     */
    #[must_use]
    pub fn new(parts: &[ShapeViewPart]) -> Self {
        Self(
            parts
                .iter()
                .filter_map(|part| {
                    let part = project_part(part);
                    let extent = Extent::of([&part])?;
                    Some(Outline { part, extent })
                })
                .collect(),
        )
    }

    /// Whether there is nothing to draw.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The outlines overlapping `shown`, placed by `at`: rings to fill, lines to stroke.
pub(super) fn land_subpaths(
    outlines: &[Outline],
    shown: &Extent,
    at: &dyn Fn((f64, f64)) -> Point<f32>,
) -> (Vec<Subpath>, Vec<Subpath>) {
    let (mut fills, mut edges) = (Vec::new(), Vec::new());
    for outline in outlines.iter().filter(|o| o.extent.overlaps(shown)) {
        match &outline.part {
            ShapeViewPart::Polygon(rings) => {
                for ring in rings
                    .iter()
                    .map(|ring| thinned(ring, at))
                    .filter(|r| r.len() >= 3)
                {
                    edges.push(Subpath {
                        points: ring.clone(),
                        closed: true,
                    });
                    fills.push(Subpath {
                        points: ring,
                        closed: true,
                    });
                }
            }
            ShapeViewPart::Line(coords) => {
                let line = thinned(coords, at);
                if line.len() >= 2 {
                    edges.push(Subpath {
                        points: line,
                        closed: false,
                    });
                }
            }
            ShapeViewPart::Point(..) => {}
        }
    }
    (fills, edges)
}

fn thinned(coords: &[(f64, f64)], at: &dyn Fn((f64, f64)) -> Point<f32>) -> Vec<Point<f32>> {
    let mut out: Vec<Point<f32>> = Vec::with_capacity(coords.len().min(4096));
    for c in coords {
        let p = at(*c);
        match out.last() {
            Some(last) if (p.x - last.x).abs() + (p.y - last.y).abs() < MIN_STEP => {}
            _ => out.push(p),
        }
    }
    out
}

/**
 * The outlines' paths, made for one scale, size and colours, covering a view's
 * width and height past each side so panning within that reuses them.
 */
pub(super) struct Made {
    scale: f64,
    size: (f32, f32),
    colors: (Hsla, Hsla),
    center: (f64, f64),
    covers: Extent,
    /// The land in a grid of pieces, so a pan copies only those in view.
    cells: Vec<Cell>,
}

/// Keeps the lines its stroke came from, to stroke again at their own width when stretched.
struct Cell {
    fill: Option<Path<Pixels>>,
    stroke: Option<Path<Pixels>>,
    lines: Vec<Vec<Point<f32>>>,
    bounds: Bounds<Pixels>,
}

const GRID: usize = 6;

/// The outlines' paths as last made, and whether new ones are being made.
#[derive(Default)]
pub(super) struct Land {
    made: Option<Made>,
    building: bool,
}

/// Paths to make off the UI thread: everything [`Made::new`] needs, owned.
pub(super) struct Build {
    outlines: MapOutlines,
    fit: Fit,
    size: (f32, f32),
    colors: (Hsla, Hsla),
}

impl Build {
    /**
     * Makes the paths; `None` if that failed. `Made::new` neither indexes
     * nor unwraps, so a panic would be a bug in it; caught all the same, as
     * one must not leave the land stretched for good (`building` set).
     */
    pub(super) fn run(self) -> Option<Made> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Made::new(&self.outlines.0, &self.fit, self.size, self.colors)
        }))
        .ok()
    }
}

impl Land {
    /**
     * Makes the first paths here; after that a view the last ones don't fit gets
     * back a [`Build`] to make off the UI thread and hand to [`Self::built`].
     */
    pub(super) fn prepare(
        &mut self,
        outlines: &MapOutlines,
        fit: &Fit,
        size: (f32, f32),
        colors: (Hsla, Hsla),
    ) -> Option<Build> {
        let made = self
            .made
            .get_or_insert_with(|| Made::new(&outlines.0, fit, size, colors));
        if made.serves(fit, size, colors) || self.building {
            return None;
        }
        self.building = true;
        Some(Build {
            outlines: outlines.clone(),
            fit: *fit,
            size,
            colors,
        })
    }

    /**
     * Paints the pieces in view; paths drawn stretched get their lines stroked
     * again so coasts and borders keep their width.
     */
    pub(super) fn paint(
        &self,
        fit: &Fit,
        (size, origin): ((f32, f32), Point<f32>),
        window: &mut Window,
    ) {
        let Some(made) = &self.made else {
            return;
        };
        let (land, edge) = made.colors;
        let placement = made.placement(fit, size, origin);
        let stretched = (placement.scale - 1.).abs() > 1e-4;
        let view = Bounds::new(
            point(px(origin.x), px(origin.y)),
            gpui::size(px(size.0), px(size.1)),
        );
        for cell in made
            .cells
            .iter()
            .filter(|cell| placement.bounds(cell.bounds).intersects(&view))
        {
            if let Some(fill) = &cell.fill {
                window.paint_path(placement.path(fill), land);
            }
            let stroke = if stretched {
                let lines: Vec<Vec<Point<f32>>> = cell
                    .lines
                    .iter()
                    .map(|line| line.iter().map(|p| placement.point(*p)).collect())
                    .collect();
                stroke_lines(lines.iter().map(Vec::as_slice), EDGE_WIDTH)
            } else {
                cell.stroke.as_ref().map(|stroke| placement.path(stroke))
            };
            if let Some(stroke) = stroke {
                window.paint_path(stroke, edge);
            }
        }
    }

    /// Takes the paths a [`Build`] made, if any; either way the next view may ask again.
    pub(super) fn built(&mut self, made: Option<Made>) {
        if let Some(made) = made {
            self.made = Some(made);
        }
        self.building = false;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Placement {
    scale: f32,
    offset: Point<f32>,
}

impl Placement {
    fn bounds(self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            bounds.origin * self.scale + point(px(self.offset.x), px(self.offset.y)),
            gpui::size(
                bounds.size.width * self.scale,
                bounds.size.height * self.scale,
            ),
        )
    }

    fn point(self, p: Point<f32>) -> Point<f32> {
        p * self.scale + self.offset
    }

    fn path(self, path: &Path<Pixels>) -> Path<Pixels> {
        let offset = point(px(self.offset.x), px(self.offset.y));
        let mut path = path.clone();
        path.bounds = self.bounds(path.bounds);
        for vertex in &mut path.vertices {
            vertex.xy_position = vertex.xy_position * self.scale + offset;
        }
        path
    }
}

impl Made {
    fn new(outlines: &[Outline], fit: &Fit, size: (f32, f32), colors: (Hsla, Hsla)) -> Self {
        let (width, height) = size;
        let shown = fit.shown(width, height);
        let (wide, tall) = (shown.max.0 - shown.min.0, shown.max.1 - shown.min.1);
        let covers = Extent {
            min: (shown.min.0 - wide, shown.min.1 - tall),
            max: (shown.max.0 + wide, shown.max.1 + tall),
        };
        let at = |c: (f64, f64)| fit.place(c);
        // Each ring or line goes to the grid cell its first point is in.
        let (corner, far) = (
            at((covers.min.0, covers.max.1)),
            at((covers.max.0, covers.min.1)),
        );
        let cell_of = |points: &[Point<f32>]| -> usize {
            let Some(first) = points.first() else {
                return 0;
            };
            let along = |v: f32, from: f32, to: f32| {
                let share = ((v - from) / (to - from).max(1.)).clamp(0., 0.999);
                // GRID columns: a share below 1 picks one.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    (share * GRID as f32) as usize
                }
            };
            along(first.y, corner.y, far.y) * GRID + along(first.x, corner.x, far.x)
        };
        /*
         * The fill is even-odd (lyon's default), so
         * rings winding either way fill alike; only land overlapping land
         * would leave a gap, and Natural Earth's doesn't.
         */
        let mut fills: Vec<Vec<Vec<Point<f32>>>> = (0..GRID * GRID).map(|_| Vec::new()).collect();
        let mut borders: Vec<Vec<Vec<Point<f32>>>> = (0..GRID * GRID).map(|_| Vec::new()).collect();
        for outline in outlines.iter().filter(|o| o.extent.overlaps(&covers)) {
            match &outline.part {
                ShapeViewPart::Polygon(rings) => {
                    /*
                     * Holes turned against the outer ring as drawn, as
                     * `ShapeView` does, before the rings too small to fill go.
                     */
                    let rings =
                        holes_against_outer(rings.iter().map(|ring| thinned(ring, &at)).collect());
                    let cell = rings.first().map_or(0, |ring| cell_of(ring));
                    fills[cell].extend(rings.into_iter().filter(|r| r.len() >= 3));
                }
                ShapeViewPart::Line(coords) => {
                    let line = thinned(coords, &at);
                    borders[cell_of(&line)].push(line);
                }
                ShapeViewPart::Point(..) => {}
            }
        }
        let cells = fills
            .into_iter()
            .zip(borders)
            .filter(|(fills, borders)| !fills.is_empty() || !borders.is_empty())
            .filter_map(|(fills, borders)| {
                let fill = fill_path(&fills);
                // Coasts are the land's rings: stroked from them, not copies.
                let lines: Vec<Vec<Point<f32>>> = fills.into_iter().chain(borders).collect();
                let stroke = stroke_lines(lines.iter().map(Vec::as_slice), EDGE_WIDTH);
                let bounds = [&fill, &stroke]
                    .into_iter()
                    .flatten()
                    .map(|path| path.bounds)
                    .reduce(|a, b| a.union(&b))?;
                Some(Cell {
                    fill,
                    stroke,
                    lines,
                    bounds,
                })
            })
            .collect();
        Self {
            scale: fit.scale,
            size,
            colors,
            center: fit.center,
            covers,
            cells,
        }
    }

    #[allow(clippy::float_cmp)] // The very scale they were made at.
    fn serves(&self, fit: &Fit, size: (f32, f32), colors: (Hsla, Hsla)) -> bool {
        let shown = fit.shown(size.0, size.1);
        self.scale == fit.scale
            && self.size == size
            && self.colors == colors
            && shown.min.0 >= self.covers.min.0
            && shown.min.1 >= self.covers.min.1
            && shown.max.0 <= self.covers.max.0
            && shown.max.1 <= self.covers.max.1
    }

    #[allow(clippy::cast_possible_truncation)] // Pixels within a few views.
    fn placement(&self, fit: &Fit, size: (f32, f32), origin: Point<f32>) -> Placement {
        let scale = (fit.scale / self.scale) as f32;
        let (old_middle, new_middle) = (
            point(self.size.0 / 2., self.size.1 / 2.),
            point(size.0 / 2., size.1 / 2.),
        );
        let pan = point(
            ((self.center.0 - fit.center.0) * fit.scale) as f32,
            ((fit.center.1 - self.center.1) * fit.scale) as f32,
        );
        Placement {
            scale,
            offset: origin + new_middle - old_middle * scale + pan,
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::point;

    use super::*;

    #[test]
    fn outlines_are_projected_and_boxed_and_empty_ones_dropped() {
        let MapOutlines(outlines) = MapOutlines::new(&[
            ShapeViewPart::Line(vec![(0., 0.), (10., 60.)]),
            ShapeViewPart::Line(vec![]),
        ]);
        assert_eq!(outlines.len(), 1);
        assert!(
            outlines[0].extent.max.1 > 60.,
            "Mercator stretches the north"
        );
        let far = Extent {
            min: (100., 0.),
            max: (110., 10.),
        };
        assert!(!outlines[0].extent.overlaps(&far));
        assert!(outlines[0].extent.overlaps(&outlines[0].extent));
    }

    #[test]
    fn paths_are_kept_through_a_pan_and_made_again_on_a_zoom() {
        let MapOutlines(outlines) = MapOutlines::new(&[ShapeViewPart::Polygon(vec![vec![
            (0., 0.),
            (10., 0.),
            (10., 10.),
            (0., 0.),
        ]])]);
        let colors = (gpui::black(), gpui::white());
        let fit = |center: (f64, f64), scale: f64| Fit {
            scale,
            center,
            middle: (200., 150.),
        };
        let size = (400., 300.);
        let made = Made::new(&outlines, &fit((5., 5.), 10.), size, colors);
        assert_eq!(made.cells.len(), 1, "one piece");
        assert!(
            made.cells[0].fill.is_some() && made.cells[0].stroke.is_some(),
            "the land and its coast"
        );
        assert!(made.serves(&fit((6., 5.), 10.), size, colors), "a pan");
        assert!(!made.serves(&fit((5., 5.), 20.), size, colors), "a zoom");
        assert!(
            !made.serves(&fit((5., 5.), 10.), (500., 300.), colors),
            "a resize"
        );
        assert!(
            !made.serves(&fit((500., 5.), 10.), size, colors),
            "panned far off"
        );
        let pan = made.placement(&fit((6., 5.), 10.), size, point(0., 0.));
        assert_eq!(
            pan,
            Placement {
                scale: 1.,
                offset: point(-10., 0.)
            }
        );
        let new = Fit {
            scale: 25.,
            center: (4., 7.),
            middle: (250., 150.),
        };
        let placement = made.placement(&new, (500., 300.), point(30., 40.));
        for c in [(0., 0.), (10., 10.), (3.5, -2.)] {
            let old = fit((5., 5.), 10.).place(c);
            let want = new.place(c) + point(30., 40.);
            let got = old * placement.scale + placement.offset;
            assert!(
                (got.x - want.x).abs() < 1e-3 && (got.y - want.y).abs() < 1e-3,
                "{c:?}: {got:?} vs {want:?}"
            );
        }
    }

    #[test]
    fn a_view_the_paths_dont_fit_asks_for_new_ones_once() {
        let outlines = MapOutlines::new(&[ShapeViewPart::Polygon(vec![vec![
            (0., 0.),
            (10., 0.),
            (10., 10.),
            (0., 0.),
        ]])]);
        let mut land = Land::default();
        let colors = (gpui::black(), gpui::white());
        let size = (400., 300.);
        let fit = Fit {
            scale: 10.,
            center: (5., 5.),
            middle: (200., 150.),
        };
        assert!(land.prepare(&outlines, &fit, size, colors).is_none());
        assert!(land.made.is_some());
        let zoomed = Fit { scale: 20., ..fit };
        let build = land
            .prepare(&outlines, &zoomed, size, colors)
            .expect("a build");
        assert!(
            land.prepare(&outlines, &zoomed, size, colors).is_none(),
            "one at a time"
        );
        land.built(None);
        assert!(land.made.is_some());
        assert!(land.prepare(&outlines, &zoomed, size, colors).is_some());
        land.built(build.run());
        assert!(
            land.prepare(&outlines, &zoomed, size, colors).is_none(),
            "made"
        );
    }

    #[test]
    fn points_within_a_pixel_of_the_last_are_skipped() {
        #[allow(clippy::cast_possible_truncation)]
        let at = |(x, y): (f64, f64)| point(x as f32, y as f32);
        let kept = thinned(&[(0., 0.), (0.2, 0.2), (1., 0.), (1.1, 0.), (5., 5.)], &at);
        assert_eq!(kept, [point(0., 0.), point(1., 0.), point(5., 5.)]);
    }

    #[test]
    fn land_is_in_pieces_and_keeps_its_line_width_when_stretched() {
        let MapOutlines(outlines) = MapOutlines::new(&[
            ShapeViewPart::Line(vec![(0., 0.), (10., 0.)]),
            ShapeViewPart::Polygon(vec![vec![(30., 30.), (31., 30.), (31., 31.), (30., 30.)]]),
        ]);
        let colors = (gpui::black(), gpui::white());
        let fit = Fit {
            scale: 10.,
            center: (15., 15.),
            middle: (200., 150.),
        };
        let made = Made::new(&outlines, &fit, (400., 300.), colors);
        assert_eq!(made.cells.len(), 2, "the line and the land far apart");
        let zoomed = Fit { scale: 20., ..fit };
        let placement = made.placement(&zoomed, (400., 300.), point(0., 0.));
        let line = made
            .cells
            .iter()
            .find(|cell| cell.fill.is_none())
            .expect("the line's piece");
        let placed: Vec<Point<f32>> = line.lines[0].iter().map(|p| placement.point(*p)).collect();
        let stroke = stroke_lines([placed.as_slice()], EDGE_WIDTH).expect("a stroke");
        let height = f32::from(stroke.bounds.size.height);
        assert!((height - EDGE_WIDTH).abs() < 0.1, "{height}");
        assert!(f32::from(stroke.bounds.size.width) > 190., "twice as long");
    }
}
