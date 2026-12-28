/*!
 * The faint map under the features when there are no tiles: land as
 * polygons, borders as lines, in Web Mercator. Points are kept for the scale
 * they were placed at: a pan shifts them, only a zoom or a resize remakes them.
 */

use std::sync::Arc;

use gpui::{Bounds, Hsla, Point, Window, point, px};

use super::super::{
    chart::paint::{KeptLine, Placement, placed, ribbons},
    drawing::Subpath,
    shape_view::{Extent, Fit, ShapeViewPart, fill_path, holes_against_outer},
};
use super::globe::project_part;

const EDGE_WIDTH: f32 = 1.;
/// How far apart two kept points must be, in pixels across plus down.
const MIN_STEP: f32 = 1.;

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
 * `line` without its points far out: those with the ones before and after them past the same
 * side of the box `min` to `max`. The straight line drawn instead stays out there too, so a
 * fill or a line within the box is the same.
 */
fn without_far(line: &[Point<f32>], (min, max): (Point<f32>, Point<f32>)) -> Vec<Point<f32>> {
    let mut kept: Vec<Point<f32>> = Vec::new();
    for (ix, p) in line.iter().enumerate() {
        let far = kept.last().zip(line.get(ix + 1)).is_some_and(|(a, b)| {
            let all = |past: &dyn Fn(&Point<f32>) -> bool| past(a) && past(p) && past(b);
            all(&|p| p.x < min.x)
                || all(&|p| p.x > max.x)
                || all(&|p| p.y < min.y)
                || all(&|p| p.y > max.y)
        });
        if !far {
            kept.push(*p);
        }
    }
    kept
}

/**
 * The outlines' points, placed for one scale, size and colours, covering a view's
 * width and height past each side so panning within that reuses them.
 */
pub(super) struct Made {
    scale: f64,
    size: (f32, f32),
    colors: (Hsla, Hsla),
    center: (f64, f64),
    covers: Extent,
    /// The land in a grid of pieces, each painted as a path: GPUI searches a smaller one faster.
    cells: Vec<Cell>,
}

#[derive(Default)]
struct Cell {
    /// The land: filled, and stroked for its coast.
    rings: Vec<KeptLine>,
    borders: Vec<KeptLine>,
}

const GRID: usize = 6;

/// The outlines' points as last made, and whether new ones are being made.
#[derive(Default)]
pub(super) struct Land {
    made: Option<Made>,
    building: bool,
}

/// Points to place off the UI thread: everything [`Made::new`] needs, owned.
pub(super) struct Build {
    outlines: MapOutlines,
    fit: Fit,
    size: (f32, f32),
    colors: (Hsla, Hsla),
}

impl Build {
    /**
     * Places the points; `None` if that failed. `Made::new` neither indexes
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
     * Places the first points here; after that a view the last ones don't fit gets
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

    /// Paints what is in view.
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
        let view = Bounds::new(
            point(px(origin.x), px(origin.y)),
            gpui::size(px(size.0), px(size.1)),
        );
        for cell in &made.cells {
            let rings = placed(&cell.rings, placement, view);
            let borders = placed(&cell.borders, placement, view);
            if let Some(fill) = fill_path(&rings) {
                window.paint_path(fill, land);
            }
            if let Some(stroke) = ribbons(rings.iter().chain(&borders), EDGE_WIDTH) {
                window.paint_path(stroke, edge);
            }
        }
    }

    /// Takes the points a [`Build`] made, if any; either way the next view may ask again.
    pub(super) fn built(&mut self, made: Option<Made>) {
        if let Some(made) = made {
            self.made = Some(made);
        }
        self.building = false;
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
        let mut cells: Vec<Cell> = (0..GRID * GRID).map(|_| Cell::default()).collect();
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
                    cells[cell].rings.extend(
                        rings
                            .iter()
                            .map(|ring| without_far(ring, (corner, far)))
                            .filter(|ring| ring.len() >= 3)
                            .map(KeptLine::new),
                    );
                }
                ShapeViewPart::Line(coords) => {
                    let line = thinned(coords, &at);
                    let line = without_far(&line, (corner, far));
                    cells[cell_of(&line)].borders.push(KeptLine::new(line));
                }
                ShapeViewPart::Point(..) => {}
            }
        }
        cells.retain(|cell| !cell.rings.is_empty() || !cell.borders.is_empty());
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
        assert_eq!(made.cells[0].rings.len(), 1, "the land");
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
    fn points_far_out_are_dropped_and_the_shape_within_the_box_is_kept() {
        let within = (point(0., 0.), point(10., 10.));
        // Land around the whole box: a corner past each two sides has to stay.
        let around = [
            point(-5., -5.),
            point(5., -9.),
            point(15., -5.),
            point(19., 5.),
            point(15., 15.),
            point(5., 19.),
            point(-5., 15.),
            point(-9., 5.),
        ];
        let corners = [around[0], around[2], around[4], around[6], around[7]];
        assert_eq!(without_far(&around, within), corners);
        // A coast through the box, then far off to one side and back.
        let coast = [
            point(5., 5.),
            point(12., 5.),
            point(500., 80.),
            point(900., -80.),
            point(12., 6.),
            point(5., 6.),
        ];
        let kept = [coast[0], coast[1], coast[4], coast[5]];
        assert_eq!(without_far(&coast, within), kept);
        assert_eq!(without_far(&coast[..1], within), coast[..1]);
        assert!(without_far(&[], within).is_empty());
    }

    #[test]
    fn land_is_in_pieces_and_stretches_with_the_zoom() {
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
            .find(|cell| cell.rings.is_empty())
            .expect("the line's piece");
        let placed: Vec<Point<f32>> = line.borders[0]
            .points
            .iter()
            .map(|p| placement.point(*p))
            .collect();
        let length = placed[placed.len() - 1].x - placed[0].x;
        assert!(length > 190., "twice as long: {length}");
    }
}
