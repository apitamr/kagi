/*!
 * Curve interpolation and dashing: pure geometry, no painting.
 *
 * Curves follow d3-shape's definitions (which Recharts, and so Evil
 * Charts, use), flattened into polylines so dashes can be laid along them.
 */

use gpui::{Point, point};

use super::Curve;

const STEPS: usize = 16;

/**
 * The curve through `points` (sorted by x), one polyline per interval:
 * `segments[i]` runs from `points[i]` to `points[i + 1]`, both included.
 */
pub(crate) fn segments(points: &[Point<f32>], curve: Curve) -> Vec<Vec<Point<f32>>> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let pair = |i: usize| (points[i], points[i + 1]);
    match curve {
        Curve::Linear => (0..n - 1).map(|i| vec![points[i], points[i + 1]]).collect(),
        Curve::Step => (0..n - 1)
            .map(|i| {
                let (a, b) = pair(i);
                let mid = f32::midpoint(a.x, b.x);
                vec![a, point(mid, a.y), point(mid, b.y), b]
            })
            .collect(),
        Curve::StepBefore => (0..n - 1)
            .map(|i| {
                let (a, b) = pair(i);
                vec![a, point(a.x, b.y), b]
            })
            .collect(),
        Curve::StepAfter => (0..n - 1)
            .map(|i| {
                let (a, b) = pair(i);
                vec![a, point(b.x, a.y), b]
            })
            .collect(),
        Curve::Bump => (0..n - 1)
            .map(|i| {
                let (a, b) = pair(i);
                let mid = f32::midpoint(a.x, b.x);
                cubic(a, point(mid, a.y), point(mid, b.y), b)
            })
            .collect(),
        Curve::Monotone => {
            let tangents = monotone_tangents(points);
            (0..n - 1)
                .map(|i| {
                    let (a, b) = pair(i);
                    let dx = (b.x - a.x) / 3.;
                    cubic(
                        a,
                        point(a.x + dx, a.y + dx * tangents[i]),
                        point(b.x - dx, b.y - dx * tangents[i + 1]),
                        b,
                    )
                })
                .collect()
        }
        Curve::Natural => {
            if n == 2 {
                return vec![vec![points[0], points[1]]];
            }
            let xs: Vec<f32> = points.iter().map(|p| p.x).collect();
            let ys: Vec<f32> = points.iter().map(|p| p.y).collect();
            let (ax, bx) = natural_controls(&xs);
            let (ay, by) = natural_controls(&ys);
            (0..n - 1)
                .map(|i| {
                    let (a, b) = pair(i);
                    cubic(a, point(ax[i], ay[i]), point(bx[i], by[i]), b)
                })
                .collect()
        }
    }
}

/// Joins [`segments`] into one polyline.
pub(crate) fn polyline(points: &[Point<f32>], curve: Curve) -> Vec<Point<f32>> {
    join(&segments(points, curve))
}

/// Joins consecutive segments, dropping each one's repeated first point.
pub(crate) fn join(segments: &[Vec<Point<f32>>]) -> Vec<Point<f32>> {
    let mut out: Vec<Point<f32>> = Vec::new();
    for segment in segments {
        let skip = usize::from(!out.is_empty());
        out.extend(segment.iter().skip(skip));
    }
    out
}

/// A cubic Bézier from `a` to `b`, flattened into [`STEPS`] lines.
pub(super) fn cubic(
    a: Point<f32>,
    c1: Point<f32>,
    c2: Point<f32>,
    b: Point<f32>,
) -> Vec<Point<f32>> {
    (0..=STEPS)
        .map(|step| {
            let t = step as f32 / STEPS as f32;
            let u = 1. - t;
            let (w0, w1, w2, w3) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
            point(
                w0 * a.x + w1 * c1.x + w2 * c2.x + w3 * b.x,
                w0 * a.y + w1 * c1.y + w2 * c2.y + w3 * b.y,
            )
        })
        .collect()
}

/**
 * Tangents of d3's `curveMonotoneX` (Steffen's method): the curve never
 * overshoots, so it stays between neighboring values.
 */
fn monotone_tangents(points: &[Point<f32>]) -> Vec<f32> {
    let n = points.len();
    let slope = |i: usize| {
        let h = points[i + 1].x - points[i].x;
        if h.abs() > f32::EPSILON {
            (points[i + 1].y - points[i].y) / h
        } else {
            0.
        }
    };
    let mut t = vec![0.; n];
    for i in 1..n - 1 {
        let (h0, h1) = (points[i].x - points[i - 1].x, points[i + 1].x - points[i].x);
        let (s0, s1) = (slope(i - 1), slope(i));
        let p = (s0 * h1 + s1 * h0) / (h0 + h1);
        t[i] = (s0.signum() + s1.signum()) * s0.abs().min(s1.abs()).min(0.5 * p.abs());
        if t[i].is_nan() {
            t[i] = 0.;
        }
    }
    if n == 2 {
        t[0] = slope(0);
        t[1] = slope(0);
    } else {
        t[0] = (3. * slope(0) - t[1]) / 2.;
        t[n - 1] = (3. * slope(n - 2) - t[n - 2]) / 2.;
    }
    t
}

/**
 * Control points of d3's `curveNatural` along one coordinate: a natural
 * cubic spline, solved as a tridiagonal system. Needs three values or more.
 */
#[allow(clippy::many_single_char_names)] // Mirrors d3's formulas.
fn natural_controls(x: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let n = x.len() - 1;
    let mut a = vec![0.; n];
    let mut b = vec![0.; n];
    let mut r = vec![0.; n];
    b[0] = 2.;
    r[0] = x[0] + 2. * x[1];
    for i in 1..n - 1 {
        a[i] = 1.;
        b[i] = 4.;
        r[i] = 4. * x[i] + 2. * x[i + 1];
    }
    a[n - 1] = 2.;
    b[n - 1] = 7.;
    r[n - 1] = 8. * x[n - 1] + x[n];
    for i in 1..n {
        let m = a[i] / b[i - 1];
        b[i] -= m;
        r[i] -= m * r[i - 1];
    }
    a[n - 1] = r[n - 1] / b[n - 1];
    for i in (0..n - 1).rev() {
        a[i] = (r[i] - a[i + 1]) / b[i];
    }
    b[n - 1] = f32::midpoint(x[n], a[n - 1]);
    for i in 0..n - 1 {
        b[i] = 2. * x[i + 1] - a[i + 1];
    }
    (a, b)
}

/**
 * The y of `line` at `x`: interpolated on the first segment spanning
 * `x` (in either direction), skipping vertical ones.
 */
pub(crate) fn y_at(line: &[Point<f32>], x: f32) -> Option<f32> {
    line.windows(2).find_map(|pair| {
        let (a, b) = (pair[0], pair[1]);
        let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
        if x < lo || x > hi || hi - lo <= f32::EPSILON {
            return None;
        }
        Some(a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x))
    })
}

/**
 * Cuts `line` into dashes `on` long with `off` gaps, the pattern shifted
 * back by `phase` (so a growing phase moves the dashes forward).
 */
pub(crate) fn dash(line: &[Point<f32>], on: f32, off: f32, phase: f32) -> Vec<Vec<Point<f32>>> {
    let period = on + off;
    let mut dashes = Vec::new();
    if line.len() < 2 || on <= 0. || period <= 0. {
        return dashes;
    }
    // Distance into the current period, and whether that's inside a dash.
    let mut pos = (period - phase.rem_euclid(period)) % period;
    let mut current: Vec<Point<f32>> = Vec::new();
    if pos < on {
        current.push(line[0]);
    }
    for pair in line.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let len = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
        let mut done = 0.;
        while done < len {
            let in_dash = pos < on;
            let boundary = if in_dash { on } else { period };
            let step = (boundary - pos).min(len - done);
            done += step;
            pos += step;
            let t = done / len;
            let at = point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            if pos >= boundary - 1e-4 {
                if in_dash {
                    current.push(at);
                    dashes.push(std::mem::take(&mut current));
                } else {
                    current.push(at);
                    pos = 0.;
                }
            } else if pos < on {
                current.push(at);
            }
        }
    }
    if current.len() >= 2 {
        dashes.push(current);
    }
    dashes.retain(|d| d.len() >= 2);
    dashes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(values: &[(f32, f32)]) -> Vec<Point<f32>> {
        values.iter().map(|&(x, y)| point(x, y)).collect()
    }

    #[test]
    fn every_curve_passes_through_the_points() {
        let points = pts(&[(0., 10.), (10., 0.), (20., 30.), (30., 20.)]);
        for curve in [
            Curve::Linear,
            Curve::Monotone,
            Curve::Natural,
            Curve::Step,
            Curve::StepBefore,
            Curve::StepAfter,
            Curve::Bump,
        ] {
            let segments = segments(&points, curve);
            assert_eq!(segments.len(), 3, "{curve:?}");
            for (i, segment) in segments.iter().enumerate() {
                let (first, last) = (segment[0], *segment.last().unwrap());
                assert!((first - points[i]).x.abs() < 1e-3 && (first - points[i]).y.abs() < 1e-3);
                assert!((last - points[i + 1]).x.abs() < 1e-3);
                assert!((last - points[i + 1]).y.abs() < 1e-3, "{curve:?} {i}");
            }
        }
    }

    #[test]
    fn monotone_never_overshoots() {
        let points = pts(&[(0., 0.), (10., 100.), (20., 100.), (30., 0.)]);
        for p in polyline(&points, Curve::Monotone) {
            assert!((-1e-3..=100.001).contains(&p.y), "{p:?}");
        }
    }

    #[test]
    fn y_at_follows_either_direction() {
        let line = pts(&[(0., 0.), (10., 10.), (10., 20.), (20., 20.)]);
        assert_eq!(y_at(&line, 5.), Some(5.));
        assert_eq!(y_at(&line, 15.), Some(20.));
        assert_eq!(y_at(&line, 25.), None);
        let back = pts(&[(20., 0.), (0., 20.)]);
        assert_eq!(y_at(&back, 5.), Some(15.));
    }

    #[test]
    fn step_corners() {
        let points = pts(&[(0., 0.), (10., 5.)]);
        assert_eq!(
            polyline(&points, Curve::Step),
            pts(&[(0., 0.), (5., 0.), (5., 5.), (10., 5.)])
        );
        assert_eq!(
            polyline(&points, Curve::StepAfter),
            pts(&[(0., 0.), (10., 0.), (10., 5.)])
        );
        assert_eq!(
            polyline(&points, Curve::StepBefore),
            pts(&[(0., 0.), (0., 5.), (10., 5.)])
        );
    }

    #[test]
    fn too_few_points_draw_nothing() {
        assert!(segments(&pts(&[(0., 0.)]), Curve::Natural).is_empty());
        assert_eq!(
            polyline(&pts(&[(0., 0.), (1., 1.)]), Curve::Natural).len(),
            2
        );
    }

    #[test]
    fn dashes_follow_the_line_and_the_phase() {
        let line = pts(&[(0., 0.), (10., 0.), (10., 10.)]);
        let dashes = dash(&line, 4., 2., 0.);
        let spans: Vec<(f32, f32)> = dashes
            .iter()
            .map(|d| (d[0].x + d[0].y, d.last().unwrap().x + d.last().unwrap().y))
            .collect();
        // Distances along the line: 0-4, 6-10, 12-16, 18-20 (the corner at 10).
        assert_eq!(spans, vec![(0., 4.), (6., 10.), (12., 16.), (18., 20.)]);
        assert_eq!(dashes[1].len(), 2);
        let shifted = dash(&line, 4., 2., 1.);
        assert_eq!((shifted[0][0].x, shifted[0][1].x), (1., 5.));
    }
}
