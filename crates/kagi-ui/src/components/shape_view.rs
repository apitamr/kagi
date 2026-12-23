/*!
 * `ShapeView`: spatial shapes (points, lines, polygons) drawn scaled to fit
 * their own bounds, north up, with no map underneath, so it works offline:
 * a preview of a spatial database cell, a route, a zone.
 */

use std::sync::Arc;

use gpui::{
    App, Bounds, Hsla, IntoElement, Path, PathBuilder, Pixels, Point, StyleRefinement, Window,
    canvas, div, point, prelude::*, px,
};

use super::chart::paint;
use crate::theme::ActiveTheme;

/// Room kept around the shapes so strokes and dots aren't clipped.
pub(super) const PAD: f32 = 10.;
/// Width of a line or a polygon's outline.
pub(super) const LINE_WIDTH: f32 = 2.;
/// Radius of a point's dot.
pub(super) const DOT_RADIUS: f32 = 4.;
/// Opacity of a polygon's fill.
pub(super) const FILL_ALPHA: f32 = 0.2;
const DEFAULT_HEIGHT: f32 = 160.;

/**
 * One piece of what a [`ShapeView`] draws, in the shapes' own units
 * (longitude and latitude, or metres): x grows east, y grows north.
 */
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeViewPart {
    /// A position, drawn as a dot.
    Point(f64, f64),
    /// A path through its positions.
    Line(Vec<(f64, f64)>),
    /// An area: its outer ring, then the holes in it, left unfilled.
    Polygon(Vec<Vec<(f64, f64)>>),
}

/// Whether a position can be drawn.
pub(super) fn finite(&(x, y): &(f64, f64)) -> bool {
    x.is_finite() && y.is_finite()
}

/**
 * Shapes drawn to fit their box with one scale for both axes (so a square
 * stays square), centred, y flipped so north is up. Stateless; 160px
 * tall and as wide as its parent unless the caller sizes it. The parts
 * are shared (`Arc`), so redrawing a big polygon copies nothing.
 * Positions that aren't finite are left out; with nothing to draw it
 * draws nothing.
 *
 * ```ignore
 * ShapeView::new([
 *     ShapeViewPart::Polygon(vec![vec![(0., 0.), (4., 0.), (4., 3.), (0., 0.)]]),
 *     ShapeViewPart::Point(1., 1.),
 * ])
 * ```
 */
#[derive(IntoElement)]
pub struct ShapeView {
    parts: Arc<[ShapeViewPart]>,
    color: Option<Hsla>,
    style: StyleRefinement,
}

impl ShapeView {
    /// A view of `parts`, drawn in order (later ones on top).
    #[must_use]
    pub fn new(parts: impl Into<Arc<[ShapeViewPart]>>) -> Self {
        Self {
            parts: parts.into(),
            color: None,
            style: StyleRefinement::default(),
        }
    }

    /// Overrides the color (default: the theme's `chart_1`).
    #[must_use]
    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }
}

impl Styled for ShapeView {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// The smallest box, in the shapes' units, holding every finite position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Extent {
    /// West and south edges.
    pub min: (f64, f64),
    /// East and north edges.
    pub max: (f64, f64),
}

impl Extent {
    /// The extent of `parts`; `None` with no finite position.
    pub(super) fn of<'a>(parts: impl IntoIterator<Item = &'a ShapeViewPart>) -> Option<Self> {
        let mut extent: Option<Self> = None;
        let mut take = |&(x, y): &(f64, f64)| {
            if !finite(&(x, y)) {
                return;
            }
            let e = extent.get_or_insert(Self {
                min: (x, y),
                max: (x, y),
            });
            e.min = (e.min.0.min(x), e.min.1.min(y));
            e.max = (e.max.0.max(x), e.max.1.max(y));
        };
        for part in parts {
            match part {
                ShapeViewPart::Point(x, y) => take(&(*x, *y)),
                ShapeViewPart::Line(coords) => coords.iter().for_each(&mut take),
                ShapeViewPart::Polygon(rings) => rings.iter().flatten().for_each(&mut take),
            }
        }
        extent
    }

    /// Whether it and `other` share any ground.
    pub(super) fn overlaps(&self, other: &Self) -> bool {
        self.min.0 <= other.max.0
            && other.min.0 <= self.max.0
            && self.min.1 <= other.max.1
            && other.min.1 <= self.max.1
    }

    /// Its middle.
    pub(super) fn center(&self) -> (f64, f64) {
        (
            f64::midpoint(self.min.0, self.max.0),
            f64::midpoint(self.min.1, self.max.1),
        )
    }

    /**
     * The scale that fits it in a `width` × `height` box, padded; `None`
     * for a single position, which any scale fits.
     */
    pub(super) fn scale_in(&self, width: f32, height: f32) -> Option<f64> {
        let room = (
            f64::from((width - 2. * PAD).max(1.)),
            f64::from((height - 2. * PAD).max(1.)),
        );
        let span = (self.max.0 - self.min.0, self.max.1 - self.min.1);
        // The tighter axis sets the scale; a zero span takes the other's.
        match (span.0 > 0., span.1 > 0.) {
            (true, true) => Some((room.0 / span.0).min(room.1 / span.1)),
            (true, false) => Some(room.0 / span.0),
            (false, true) => Some(room.1 / span.1),
            (false, false) => None,
        }
    }
}

/**
 * Maps the shapes' units to pixels in a box: one scale for both axes,
 * `center` in the box's middle, y flipped.
 */
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Fit {
    /// Pixels per unit.
    pub scale: f64,
    /// The position in the box's middle, in the shapes' units.
    pub center: (f64, f64),
    /// The box's centre, in pixels from its origin.
    pub middle: (f32, f32),
}

impl Fit {
    /// A single position (or a flat line) sits in the middle.
    fn of(parts: &[ShapeViewPart], width: f32, height: f32) -> Option<Self> {
        let extent = Extent::of(parts)?;
        Some(Self {
            scale: extent.scale_in(width, height).unwrap_or(1.),
            center: extent.center(),
            middle: (width / 2., height / 2.),
        })
    }

    /// Where `(x, y)` lands, in pixels from the box's origin.
    #[allow(clippy::cast_possible_truncation)] // Pixels near the box.
    pub(super) fn place(&self, (x, y): (f64, f64)) -> Point<f32> {
        point(
            self.middle.0 + ((x - self.center.0) * self.scale) as f32,
            self.middle.1 - ((y - self.center.1) * self.scale) as f32,
        )
    }

    /// The box it shows in a `width` × `height` view, in its units.
    pub(super) fn shown(&self, width: f32, height: f32) -> Extent {
        let (west, north) = self.unplace(point(0., 0.));
        let (east, south) = self.unplace(point(width, height));
        Extent {
            min: (west, south),
            max: (east, north),
        }
    }

    /// The position at `p`, in pixels from the box's origin.
    pub(super) fn unplace(&self, p: Point<f32>) -> (f64, f64) {
        (
            self.center.0 + f64::from(p.x - self.middle.0) / self.scale,
            self.center.1 - f64::from(p.y - self.middle.1) / self.scale,
        )
    }
}

impl RenderOnce for ShapeView {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color.unwrap_or_else(|| cx.theme().colors.chart(0));
        let mut root = div()
            .debug_selector(|| "shape-view".into())
            .w_full()
            .h(px(DEFAULT_HEIGHT))
            .flex_none();
        root.style().refine(&self.style);
        root.child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| paint_parts(&self.parts, bounds, color, window),
            )
            .size_full(),
        )
    }
}

fn paint_parts(parts: &[ShapeViewPart], bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let Some(fit) = Fit::of(parts, width, height) else {
        return;
    };
    let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let at = |coord: (f64, f64)| {
        let p = fit.place(coord);
        point(p.x + origin.x, p.y + origin.y)
    };
    for part in parts {
        paint_part(part, &at, color, 1., window);
    }
}

/// Paints `part`, placed by `at`, strokes and dots `weight` times their usual size.
pub(super) fn paint_part(
    part: &ShapeViewPart,
    at: &dyn Fn((f64, f64)) -> Point<f32>,
    color: Hsla,
    weight: f32,
    window: &mut Window,
) {
    let (line_width, radius) = (LINE_WIDTH * weight, DOT_RADIUS * weight);
    match part {
        ShapeViewPart::Point(x, y) if finite(&(*x, *y)) => {
            paint::dot(at((*x, *y)), radius, color, window);
        }
        ShapeViewPart::Point(..) => {}
        ShapeViewPart::Line(coords) => {
            let line = placed(coords, at);
            if let [only] = line.as_slice() {
                paint::dot(*only, radius, color, window);
            } else {
                paint::stroke(&line, line_width, color, window);
            }
        }
        ShapeViewPart::Polygon(rings) => {
            let rings = holes_against_outer(rings.iter().map(|ring| placed(ring, at)).collect());
            fill_rings(&rings, color.opacity(FILL_ALPHA), window);
            for ring in &rings {
                paint::stroke(ring, line_width, color, window);
            }
        }
    }
}

/// `coords` placed by `at`, those that can't be drawn left out.
pub(super) fn placed(
    coords: &[(f64, f64)],
    at: &dyn Fn((f64, f64)) -> Point<f32>,
) -> Vec<Point<f32>> {
    coords
        .iter()
        .filter(|c| finite(c))
        .map(|c| at(*c))
        .collect()
}

/// Twice a ring's signed area: its sign says which way it winds.
fn winding(ring: &[Point<f32>]) -> f32 {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum()
}

/**
 * A polygon's rings with every hole turned to wind against the outer
 * ring, as filling needs to leave holes empty; data needn't come that way.
 */
pub(super) fn holes_against_outer(mut rings: Vec<Vec<Point<f32>>>) -> Vec<Vec<Point<f32>>> {
    let outer = rings.first().map_or(0., |ring| winding(ring));
    for hole in rings.iter_mut().skip(1) {
        if winding(hole) * outer > 0. {
            hole.reverse();
        }
    }
    rings
}

fn fill_rings(rings: &[Vec<Point<f32>>], color: Hsla, window: &mut Window) {
    if let Some(path) = fill_path(rings) {
        window.paint_path(path, color);
    }
}

/**
 * The path filling a polygon's rings as one, its holes left empty; `None`
 * with no ring of three points or more.
 */
pub(super) fn fill_path(rings: &[Vec<Point<f32>>]) -> Option<Path<Pixels>> {
    let mut builder = PathBuilder::fill();
    let mut any = false;
    for ring in rings.iter().filter(|ring| ring.len() >= 3) {
        builder.move_to(point(px(ring[0].x), px(ring[0].y)));
        for p in &ring[1..] {
            builder.line_to(point(px(p.x), px(p.y)));
        }
        builder.close();
        any = true;
    }
    any.then(|| builder.build().ok()).flatten()
}

#[cfg(test)]
#[allow(clippy::float_cmp)] // Whole or exactly representable values.
mod tests {
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;

    #[test]
    fn shapes_fill_the_tighter_axis_centred_north_up() {
        /*
         * 4 wide, 2 tall, in a 120 × 60 box: 100 × 40 of room, so the
         * height sets the scale (20 px per unit).
         */
        let parts = [ShapeViewPart::Line(vec![(0., 0.), (4., 2.)])];
        let fit = Fit::of(&parts, 120., 60.).unwrap();
        assert_eq!(fit.scale, 20.);
        assert_eq!(fit.place((0., 0.)), point(20., 50.), "south-west, low left");
        assert_eq!(
            fit.place((4., 2.)),
            point(100., 10.),
            "north-east, high right"
        );
        assert_eq!(fit.place((2., 1.)), point(60., 30.), "the middle");
    }

    #[test]
    fn a_point_or_a_flat_line_sits_in_the_middle() {
        let fit = Fit::of(&[ShapeViewPart::Point(106.8, -6.2)], 100., 50.).unwrap();
        assert_eq!(fit.place((106.8, -6.2)), point(50., 25.));
        let flat = [ShapeViewPart::Line(vec![(0., 5.), (10., 5.)])];
        let fit = Fit::of(&flat, 100., 50.).unwrap();
        assert_eq!(fit.place((0., 5.)), point(PAD, 25.));
        assert_eq!(fit.place((10., 5.)), point(90., 25.));
    }

    #[test]
    fn nothing_to_draw_has_no_fit_and_bad_positions_are_left_out() {
        assert_eq!(Fit::of(&[], 100., 50.), None);
        let bad = [
            ShapeViewPart::Point(f64::NAN, 1.),
            ShapeViewPart::Line(vec![(f64::INFINITY, 0.)]),
        ];
        assert_eq!(Fit::of(&bad, 100., 50.), None);
        let line = [ShapeViewPart::Line(vec![
            (0., 0.),
            (f64::NAN, 9.),
            (1., 1.),
        ])];
        assert_eq!(
            Fit::of(&line, 100., 50.),
            Fit::of(&[ShapeViewPart::Line(vec![(0., 0.), (1., 1.)])], 100., 50.),
            "the NaN's 9 doesn't stretch the box"
        );
    }

    #[test]
    fn a_hole_winding_with_its_outer_ring_is_turned_around() {
        let square = vec![point(0., 0.), point(4., 0.), point(4., 4.), point(0., 4.)];
        let hole = vec![point(1., 1.), point(2., 1.), point(2., 2.)];
        assert!(winding(&square) * winding(&hole) > 0., "the same way");
        let rings = holes_against_outer(vec![square.clone(), hole.clone()]);
        assert_eq!(rings[0], square, "the outer ring as it was");
        assert!(
            winding(&rings[0]) * winding(&rings[1]) < 0.,
            "now against it"
        );
        let reversed: Vec<_> = hole.iter().rev().copied().collect();
        let rings = holes_against_outer(vec![square, reversed.clone()]);
        assert_eq!(rings[1], reversed, "already against it, kept");
    }

    struct Host(Vec<ShapeViewPart>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().w(px(300.)).child(ShapeView::new(self.0.clone()))
        }
    }

    #[gpui::test]
    fn it_takes_its_default_size_and_paints_every_kind(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let parts = vec![
            ShapeViewPart::Polygon(vec![
                vec![(0., 0.), (4., 0.), (4., 4.), (0., 4.), (0., 0.)],
                vec![(1., 1.), (2., 1.), (2., 2.), (1., 1.)],
            ]),
            ShapeViewPart::Line(vec![(0., 0.), (4., 4.)]),
            ShapeViewPart::Line(vec![(2., 3.)]),
            ShapeViewPart::Point(3., 1.),
        ];
        let (_, cx) = cx.add_window_view(|_, _| Host(parts));
        let cx: &mut VisualTestContext = cx;
        cx.run_until_parked();
        let bounds = cx.debug_bounds("shape-view").expect("drawn");
        assert_eq!(bounds.size.width, px(300.));
        assert_eq!(bounds.size.height, px(DEFAULT_HEIGHT));
    }
}
