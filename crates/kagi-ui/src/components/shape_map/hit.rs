/*!
 * Which feature is under the pointer, in pixels: a dot or a line within
 * reach, a polygon's inside (its holes left out) or its outline.
 */

use gpui::Point;

use super::super::shape_view::{DOT_RADIUS, LINE_WIDTH, ShapeViewPart, finite, placed};

const REACH: f32 = 4.;

/// What a feature's parts are drawn as, placed in pixels.
pub(super) enum Placed {
    Dot(Point<f32>),
    Path(Vec<Point<f32>>),
    Area(Vec<Vec<Point<f32>>>),
}

impl Placed {
    /// `part` placed by `at`, positions that can't be drawn left out.
    pub(super) fn of(part: &ShapeViewPart, at: &dyn Fn((f64, f64)) -> Point<f32>) -> Option<Self> {
        match part {
            ShapeViewPart::Point(x, y) => finite(&(*x, *y)).then(|| Self::Dot(at((*x, *y)))),
            ShapeViewPart::Line(coords) => match placed(coords, at).as_slice() {
                [] => None,
                [only] => Some(Self::Dot(*only)),
                path => Some(Self::Path(path.to_vec())),
            },
            ShapeViewPart::Polygon(rings) => Some(Self::Area(
                rings.iter().map(|ring| placed(ring, at)).collect(),
            )),
        }
    }

    /// Whether a press at `p` takes it.
    pub(super) fn hit(&self, p: Point<f32>) -> bool {
        match self {
            Self::Dot(c) => distance(p, *c) <= DOT_RADIUS + REACH,
            Self::Path(path) => near_path(p, path),
            Self::Area(rings) => inside(p, rings) || rings.iter().any(|ring| near_ring(p, ring)),
        }
    }

    /**
     * How sure a hit is, to pick among overlapping ones: a dot over a
     * line over an area.
     */
    pub(super) fn rank(&self) -> u8 {
        match self {
            Self::Dot(_) => 2,
            Self::Path(_) => 1,
            Self::Area(_) => 0,
        }
    }
}

fn distance(a: Point<f32>, b: Point<f32>) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn to_segment(p: Point<f32>, a: Point<f32>, b: Point<f32>) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = dx * dx + dy * dy;
    if length == 0. {
        return distance(p, a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / length).clamp(0., 1.);
    distance(p, gpui::point(a.x + t * dx, a.y + t * dy))
}

fn near_path(p: Point<f32>, path: &[Point<f32>]) -> bool {
    path.windows(2)
        .any(|pair| to_segment(p, pair[0], pair[1]) <= LINE_WIDTH / 2. + REACH)
}

fn near_ring(p: Point<f32>, ring: &[Point<f32>]) -> bool {
    near_path(p, ring)
        || matches!((ring.first(), ring.last()), (Some(a), Some(b)) if to_segment(p, *b, *a) <= LINE_WIDTH / 2. + REACH)
}

/// Even-odd over every ring: inside the outer ring and outside its holes.
fn inside(p: Point<f32>, rings: &[Vec<Point<f32>>]) -> bool {
    let mut crossings = 0;
    for ring in rings.iter().filter(|ring| ring.len() >= 3) {
        let mut previous = ring[ring.len() - 1];
        for &current in ring {
            if (current.y > p.y) != (previous.y > p.y)
                && p.x
                    < (previous.x - current.x) * (p.y - current.y) / (previous.y - current.y)
                        + current.x
            {
                crossings += 1;
            }
            previous = current;
        }
    }
    crossings % 2 == 1
}

#[cfg(test)]
mod tests {
    use gpui::point;

    use super::*;

    fn at((x, y): (f64, f64)) -> Point<f32> {
        #[allow(clippy::cast_possible_truncation)]
        point(x as f32, y as f32)
    }

    fn placed(part: &ShapeViewPart) -> Placed {
        Placed::of(part, &at).expect("drawable")
    }

    #[test]
    fn a_dot_and_a_line_are_hit_within_reach() {
        let dot = placed(&ShapeViewPart::Point(10., 10.));
        assert!(dot.hit(point(13., 14.)));
        assert!(!dot.hit(point(30., 10.)));
        let line = placed(&ShapeViewPart::Line(vec![(0., 0.), (100., 0.)]));
        assert!(line.hit(point(50., 4.)));
        assert!(!line.hit(point(50., 20.)));
        assert!(!line.hit(point(120., 0.)), "past its end");
    }

    #[test]
    fn a_polygon_is_hit_inside_but_not_in_its_hole() {
        let square = |a: f64, b: f64| vec![(a, a), (b, a), (b, b), (a, b), (a, a)];
        let area = placed(&ShapeViewPart::Polygon(vec![
            square(0., 100.),
            square(40., 60.),
        ]));
        assert!(area.hit(point(20., 20.)));
        assert!(!area.hit(point(50., 50.)), "the hole");
        assert!(area.hit(point(41., 50.)), "the hole's edge");
        assert!(!area.hit(point(200., 50.)));
    }

    #[test]
    fn nothing_drawable_places_nothing_and_a_one_point_line_is_a_dot() {
        assert!(Placed::of(&ShapeViewPart::Point(f64::NAN, 1.), &at).is_none());
        assert!(Placed::of(&ShapeViewPart::Line(vec![]), &at).is_none());
        let dot = placed(&ShapeViewPart::Line(vec![(5., 5.)]));
        assert_eq!(dot.rank(), 2);
    }
}
