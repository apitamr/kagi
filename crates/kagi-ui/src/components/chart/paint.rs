//! Painting primitives shared by the charts.

use gpui::{
    App, Background, Bounds, FillOptions, FillRule, Font, Hsla, Path, PathBuilder, PathStyle,
    Pixels, Point, ShapedLine, SharedString, TextAlign, TextRun, Window, fill, font, point, px,
    size,
};

use super::curve;
use crate::theme::ActiveTheme;

/// Converts a pure-geometry point to window pixels.
pub(super) fn to_px(p: Point<f32>) -> Point<Pixels> {
    point(px(p.x), px(p.y))
}

/// Strokes an open polyline.
pub(crate) fn stroke(
    line: &[Point<f32>],
    width: f32,
    color: impl Into<Background>,
    window: &mut Window,
) {
    if let Some(path) = stroke_path(line, width) {
        window.paint_path(path, color);
    }
}

/**
 * The path stroking an open polyline, for painting now or later; `None`
 * for fewer than two points.
 */
pub(crate) fn stroke_path(line: &[Point<f32>], width: f32) -> Option<Path> {
    stroke_lines([line], width)
}

/**
 * One path stroking every open polyline in `lines` (those of two points
 * or more), so many lines paint as one; `None` with none to draw.
 */
pub(crate) fn stroke_lines<'a>(
    lines: impl IntoIterator<Item = &'a [Point<f32>]>,
    width: f32,
) -> Option<Path> {
    let mut builder = PathBuilder::stroke(px(width));
    let mut any = false;
    for line in lines {
        let Some((first, rest)) = line.split_first().filter(|(_, rest)| !rest.is_empty()) else {
            continue;
        };
        builder.move_to(to_px(*first));
        for p in rest {
            builder.line_to(to_px(*p));
        }
        any = true;
    }
    if any { builder.build().ok() } else { None }
}

/// The two sides of `line` as one ring, `width` apart.
fn ribbon(line: &[Point<f32>], width: f32) -> Vec<Point<f32>> {
    // Across the way from `a` to `b`, one long; none where they meet.
    let across = |a: Point<f32>, b: Point<f32>| {
        let (x, y) = (a.y - b.y, b.x - a.x);
        let long = x.hypot(y).max(f32::EPSILON);
        point(x / long, y / long)
    };
    let side = |ix: usize| {
        let p = line[ix];
        let before = across(line[ix.saturating_sub(1)], p);
        let after = across(p, line[(ix + 1).min(line.len() - 1)]);
        let sum = before + after;
        // Longer in a bend, to keep the width; at most twice, or a sharp one would spike.
        let share = 2. / (sum.x * sum.x + sum.y * sum.y).max(1.);
        let ends = ix == 0 || ix + 1 == line.len();
        sum * (width / 2. * if ends { 1. } else { share })
    };
    let sides: Vec<Point<f32>> = (0..line.len()).map(side).collect();
    let left = line.iter().zip(&sides).map(|(p, side)| *p + *side);
    let right = line.iter().zip(&sides).map(|(p, side)| *p - *side);
    left.chain(right.rev()).collect()
}

/**
 * [`stroke_lines`] for the many lines drawn again on every frame of a pan: GPUI's cost is per
 * edge, and its stroke gives a point about seven to a ribbon's two. Sharp corners come out thinner.
 */
pub(crate) fn ribbons<'a>(
    lines: impl IntoIterator<Item = &'a [Point<f32>]>,
    width: f32,
) -> Option<Path> {
    let mut builder = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
        // A line that crosses itself, or another, has no hole there.
        fill_rule: FillRule::NonZero,
    }));
    for line in lines.into_iter().filter(|line| line.len() > 1) {
        let ring: Vec<_> = ribbon(line, width).into_iter().map(to_px).collect();
        builder.add_polygon(&ring, true);
    }
    builder.build().ok()
}

/// Strokes `line` in dashes, `phase` shifting them along it.
pub(crate) fn stroke_dashed(
    line: &[Point<f32>],
    width: f32,
    phase: f32,
    color: Hsla,
    window: &mut Window,
) {
    let dashes = curve::dash(line, 6., 4., phase);
    if dashes.is_empty() {
        return;
    }
    let mut builder = PathBuilder::stroke(px(width));
    for dash in &dashes {
        builder.move_to(to_px(dash[0]));
        for p in &dash[1..] {
            builder.line_to(to_px(*p));
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// Fills a closed polygon.
pub(crate) fn fill_polygon(
    points: &[Point<f32>],
    background: impl Into<Background>,
    window: &mut Window,
) {
    if points.len() < 3 {
        return;
    }
    let mut builder = PathBuilder::fill();
    builder.move_to(to_px(points[0]));
    for p in &points[1..] {
        builder.line_to(to_px(*p));
    }
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, background);
    }
}

/// A soft glow under a line: wider, fainter strokes of its color.
pub(super) fn glow_line(line: &[Point<f32>], width: f32, color: Hsla, window: &mut Window) {
    for (extra, alpha) in [(10., 0.06), (6., 0.1), (3., 0.18)] {
        stroke(line, width + extra, color.opacity(alpha), window);
    }
}

/// A soft glow around a box: growing, fainter boxes of its color.
pub(super) fn glow_box(bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    for (grow, alpha) in [(4., 0.04), (2.5, 0.07), (1., 0.1)] {
        let grow = px(grow);
        window.paint_quad(fill(
            Bounds::new(
                point(bounds.left() - grow, bounds.top() - grow),
                size(
                    bounds.size.width + grow * 2.,
                    bounds.size.height + grow * 2.,
                ),
            ),
            color.opacity(alpha),
        ));
    }
}

/**
 * Points around a ring sector between radii `inner` (`0` for a pie
 * slice) and `outer`, from angle `a` to `b` (radians clockwise from 12
 * o'clock).
 */
pub(super) fn ring_sector(
    center: Point<f32>,
    inner: f32,
    outer: f32,
    a: f32,
    b: f32,
) -> Vec<Point<f32>> {
    let at = |r: f32, t: f32| point(center.x + r * t.sin(), center.y - r * t.cos());
    let steps = ((b - a) * outer / 3.).ceil().max(2.) as usize;
    let mut points: Vec<Point<f32>> = (0..=steps)
        .map(|i| at(outer, a + (b - a) * i as f32 / steps as f32))
        .collect();
    if inner > 0. {
        points.extend(
            (0..=steps)
                .rev()
                .map(|i| at(inner, a + (b - a) * i as f32 / steps as f32)),
        );
    } else {
        points.push(center);
    }
    points
}

/// Many small dots (hexagons) in one path.
pub(super) fn dots(centers: &[Point<f32>], radius: f32, color: Hsla, window: &mut Window) {
    if centers.is_empty() {
        return;
    }
    let mut builder = PathBuilder::fill();
    for c in centers {
        for i in 0..6 {
            let a = i as f32 / 6. * std::f32::consts::TAU;
            let p = to_px(point(c.x + radius * a.cos(), c.y + radius * a.sin()));
            if i == 0 {
                builder.move_to(p);
            } else {
                builder.line_to(p);
            }
        }
        builder.close();
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// Many separate straight lines in one stroked path.
pub(super) fn lines(
    lines: &[(Point<f32>, Point<f32>)],
    width: f32,
    color: Hsla,
    window: &mut Window,
) {
    if lines.is_empty() {
        return;
    }
    let mut builder = PathBuilder::stroke(px(width));
    for (a, b) in lines {
        builder.move_to(to_px(*a));
        builder.line_to(to_px(*b));
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// A filled circle.
pub(crate) fn dot(
    center: Point<f32>,
    radius: f32,
    color: impl Into<Background>,
    window: &mut Window,
) {
    let steps = 24;
    let points: Vec<Point<f32>> = (0..steps)
        .map(|i| {
            let a = i as f32 / steps as f32 * std::f32::consts::TAU;
            point(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect();
    fill_polygon(&points, color, window);
}

/**
 * A dashed horizontal (`vertical == false`) or vertical 1px grid line
 * from `from` spanning `len`.
 */
pub(crate) fn grid_line(
    from: Point<Pixels>,
    len: Pixels,
    vertical: bool,
    color: Hsla,
    window: &mut Window,
) {
    const DASH: f32 = 3.;
    let len = f32::from(len);
    let mut at = 0.;
    while at < len {
        let run = px(DASH.min(len - at));
        let origin = if vertical {
            point(from.x, from.y + px(at))
        } else {
            point(from.x + px(at), from.y)
        };
        let dash = if vertical {
            size(px(1.), run)
        } else {
            size(run, px(1.))
        };
        window.paint_quad(fill(Bounds::new(origin, dash), color));
        at += DASH * 2.;
    }
}

/// Axis and label text: shapes lines in the theme font at the small size.
#[derive(Clone)]
pub(crate) struct Text {
    font: Font,
    size: Pixels,
    pub line_height: Pixels,
    color: Hsla,
}

impl Text {
    pub fn new(cx: &App) -> Self {
        let theme = cx.theme();
        let size = theme.metrics.font_size_sm;
        Self {
            font: font(theme.font_family.clone()),
            size,
            line_height: (size * 1.4).round(),
            color: theme.colors.muted_foreground,
        }
    }

    pub fn with_color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }

    pub fn shape(&self, text: &SharedString, window: &Window) -> ShapedLine {
        let run = TextRun {
            len: text.len(),
            font: self.font.clone(),
            color: self.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(text.clone(), self.size, &[run], None)
    }

    /**
     * Paints `line` with its left edge, center or right edge at `x`
     * (by `align`), vertically centered on `y`.
     */
    pub fn paint(
        &self,
        line: &ShapedLine,
        x: Pixels,
        y: Pixels,
        align: TextAlign,
        window: &mut Window,
        cx: &mut App,
    ) {
        let width = line.width();
        let left = match align {
            TextAlign::Left => x,
            TextAlign::Center => x - width / 2.,
            TextAlign::Right => x - width,
        };
        let origin = point(left, y - self.line_height / 2.);
        let _ = line.paint(origin, self.line_height, TextAlign::Left, None, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_as_wide_in_a_bend_and_has_no_spikes() {
        let straight = ribbon(&[point(0., 0.), point(10., 0.)], 1.);
        assert_eq!(
            straight,
            [
                point(0., 0.5),
                point(10., 0.5),
                point(10., -0.5),
                point(0., -0.5)
            ]
        );
        let bend = ribbon(&[point(0., 0.), point(10., 0.), point(10., 10.)], 1.);
        assert_eq!((bend[1], bend[4]), (point(9.5, 0.5), point(10.5, -0.5)));
        // There and back, and a point twice: no corner far off, nothing that isn't a number.
        for line in [
            [point(0., 0.), point(10., 0.), point(0., 0.1)],
            [point(0., 0.), point(10., 0.), point(10., 0.)],
        ] {
            assert!(
                ribbon(&line, 1.)
                    .iter()
                    .all(|p| (-1. ..=11.).contains(&p.x) && (-1. ..=1.1).contains(&p.y)),
                "{line:?}"
            );
        }
    }
}
