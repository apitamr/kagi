/*!
 * Everything the diagram draws, painted in its one background canvas: painting instead of a
 * div per table keeps a frame cheap with hundreds of tables in view.
 */

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Edges, Font, FontWeight, Hsla, Path,
    PathBuilder, Pixels, Point, SharedString, TextAlign, TextRun, TransformationMatrix, Window,
    point, px, quad, size,
};

use super::{
    Cardinality, ColumnKey, ErdTable,
    layout::{self, FONT, HEADER, ICON, PAD_X, ROW, Rect, Route},
};
use crate::{components::chart::curve, icon::IconName, theme::ThemeColors};

/// Below this zoom, tables lose their text and icons and relations their end markers.
pub(super) const DETAIL_ZOOM: f32 = 0.4;
const GRID_MIN_STEP: f32 = 12.;
const LINE: f32 = 1.25;
const LIT_LINE: f32 = 2.;
/// How far from a relation's end its marker reaches; a dashed line is solid up to there.
const MARKER_END: f32 = 21.;
const DASH: (f32, f32) = (6., 4.);

fn to_px(p: Point<f32>) -> Point<Pixels> {
    point(px(p.x), px(p.y))
}

fn bounds(r: Rect) -> Bounds<Pixels> {
    Bounds::new(to_px(point(r.x, r.y)), size(px(r.w), px(r.h)))
}

/// The screen spacing of the dots for a grid of `base` units at `zoom`.
pub(super) fn grid_step(base: f32, zoom: f32) -> f32 {
    let mut step = base * zoom;
    while step < GRID_MIN_STEP {
        step *= 2.;
    }
    step
}

/**
 * Rectangles of one color collected into one path: every primitive painted costs an insert
 * into the scene's bounds tree, so thousands of quads would dominate the frame.
 */
#[derive(Default)]
struct Rects(Option<Path<Pixels>>);

impl Rects {
    fn push(&mut self, r: Rect) {
        let st = (point(0., 1.), point(0., 1.), point(0., 1.));
        let (top_left, top_right) = (to_px(point(r.x, r.y)), to_px(point(r.right(), r.y)));
        let (bottom_right, bottom_left) = (
            to_px(point(r.right(), r.bottom())),
            to_px(point(r.x, r.bottom())),
        );
        let path = self.0.get_or_insert_with(|| Path::new(top_left));
        path.push_triangle((top_left, top_right, bottom_right), st);
        path.push_triangle((top_left, bottom_right, bottom_left), st);
    }

    fn paint(self, color: Hsla, window: &mut Window) {
        if let Some(path) = self.0 {
            window.paint_path(path, color);
        }
    }
}

/// Paints 1px dots `step` apart over `area`, shifted by `offset`.
pub(super) fn paint_grid(
    area: Bounds<Pixels>,
    step: f32,
    offset: Point<f32>,
    color: Hsla,
    window: &mut Window,
) {
    let origin = layout::f32_point(area.origin);
    let (w, h) = (f32::from(area.size.width), f32::from(area.size.height));
    let mut dots = Rects::default();
    let mut y = offset.y.rem_euclid(step);
    while y < h {
        let mut x = offset.x.rem_euclid(step);
        while x < w {
            dots.push(Rect {
                x: origin.x + x,
                y: origin.y + y,
                w: 1.,
                h: 1.,
            });
            x += step;
        }
        y += step;
    }
    dots.paint(color, window);
}

/// A relation to draw, on screen but without the pan (see [`paint_paths`]).
pub(super) struct LinkShape {
    pub route: Route,
    pub from_end: Cardinality,
    pub to_end: Cardinality,
    pub dashed: bool,
}

/// Paths and their colors, in paint order.
pub(super) type Paths = Vec<(Path<Pixels>, Hsla)>;

/**
 * Collects many lines or polygons into as few paths as it can. GPUI tessellates a path with
 * 16-bit indices, so one past 65,535 vertices fails to build: a new path starts before that.
 */
struct Batch {
    width: Option<f32>,
    builder: PathBuilder,
    points: usize,
    paths: Vec<Path<Pixels>>,
}

impl Batch {
    /// Points per path; a stroke makes a handful of vertices per point.
    const BUDGET: usize = 8_000;

    fn stroke(width: f32) -> Self {
        Self {
            width: Some(width),
            builder: PathBuilder::stroke(px(width)),
            points: 0,
            paths: Vec::new(),
        }
    }

    fn fill() -> Self {
        Self {
            width: None,
            builder: PathBuilder::fill(),
            points: 0,
            paths: Vec::new(),
        }
    }

    fn flush(&mut self) {
        if self.points == 0 {
            return;
        }
        let next = match self.width {
            Some(width) => PathBuilder::stroke(px(width)),
            None => PathBuilder::fill(),
        };
        let builder = std::mem::replace(&mut self.builder, next);
        self.points = 0;
        if let Ok(path) = builder.build() {
            self.paths.push(path);
        }
    }

    fn line(&mut self, line: &[Point<f32>], closed: bool) {
        let [first, rest @ ..] = line else {
            return;
        };
        if rest.is_empty() {
            return;
        }
        if self.points + line.len() + 4 > Self::BUDGET {
            self.flush();
        }
        self.points += line.len() + 4;
        self.builder.move_to(to_px(*first));
        for p in rest {
            self.builder.line_to(to_px(*p));
        }
        if closed {
            self.builder.close();
        }
    }

    fn push_to(mut self, paths: &mut Paths, color: Hsla) {
        self.flush();
        paths.extend(self.paths.into_iter().map(|path| (path, color)));
    }
}

type Line = Vec<Point<f32>>;

/// `None` when `line` is too short to have a middle.
fn split_ends(line: &[Point<f32>], len: f32) -> Option<(Line, Line, Line)> {
    let dist = |a: Point<f32>, b: Point<f32>| (a.x - b.x).hypot(a.y - b.y);
    let total: f32 = line.windows(2).map(|w| dist(w[0], w[1])).sum();
    if total <= len * 2. {
        return None;
    }
    let cut = |at: f32| {
        let mut walked = 0.;
        for (i, w) in line.windows(2).enumerate() {
            let d = dist(w[0], w[1]);
            if walked + d >= at && d > 0. {
                let t = (at - walked) / d;
                let p = point(
                    w[0].x + (w[1].x - w[0].x) * t,
                    w[0].y + (w[1].y - w[0].y) * t,
                );
                return (p, i + 1);
            }
            walked += d;
        }
        (line[line.len() - 1], line.len() - 1)
    };
    let (a, ia) = cut(len);
    let (b, ib) = cut(total - len);
    let mut start = line[..ia].to_vec();
    start.push(a);
    let mut middle = vec![a];
    middle.extend_from_slice(&line[ia..ib]);
    middle.push(b);
    let mut end = vec![b];
    end.extend_from_slice(&line[ib..]);
    Some((start, middle, end))
}

fn circle(center: Point<f32>, r: f32) -> Vec<Point<f32>> {
    const STEPS: usize = 16;
    (0..STEPS)
        .map(|i| {
            let a = i as f32 / STEPS as f32 * std::f32::consts::TAU;
            point(center.x + r * a.cos(), center.y + r * a.sin())
        })
        .collect()
}

/**
 * Batches relations into a few paths, in paint order. With a `phase`, every line flows in
 * dashes shifted by it.
 */
pub(super) fn link_paths(
    shapes: &[LinkShape],
    lit: bool,
    zoom: f32,
    markers: bool,
    phase: Option<f32>,
    (color, fill): (Hsla, Hsla),
) -> Paths {
    let width = if lit { LIT_LINE } else { LINE };
    let mut solid = Batch::stroke(width);
    let mut dashes = Batch::stroke(width);
    let mut insides = Batch::fill();
    let mut marks = Batch::stroke(width);
    for shape in shapes {
        let line = &shape.route.line;
        let phase = match phase {
            Some(phase) => Some(phase),
            None if shape.dashed => Some(0.),
            None => None,
        };
        match phase {
            Some(phase) => {
                // The ends stay solid past the marker, so dashes don't run through it.
                let split = if markers {
                    split_ends(line, MARKER_END * zoom)
                } else {
                    None
                };
                let middle = match &split {
                    Some((start, middle, end)) => {
                        solid.line(start, false);
                        solid.line(end, false);
                        middle
                    }
                    None => line,
                };
                for dash in curve::dash(middle, DASH.0, DASH.1, phase) {
                    dashes.line(&dash, false);
                }
            }
            None => solid.line(line, false),
        }
        if !markers {
            continue;
        }
        let r = &shape.route;
        for (end, p, dir) in [
            (shape.from_end, r.start, r.start_dir),
            (shape.to_end, r.end, r.end_dir),
        ] {
            let marker = layout::marker(end, p, dir, zoom);
            for segment in &marker.lines {
                marks.line(segment, false);
            }
            if let Some((center, radius)) = marker.circle {
                let ring = circle(center, radius);
                insides.line(&ring, true);
                marks.line(&ring, true);
            }
        }
    }
    let mut paths = Vec::new();
    solid.push_to(&mut paths, color);
    dashes.push_to(&mut paths, color);
    insides.push_to(&mut paths, fill);
    marks.push_to(&mut paths, color);
    paths
}

/**
 * Paints `paths` scaled by `scale` and moved by `by`. They're built without the pan and the
 * canvas's origin, so panning and zooming can reuse them; the 1px border offset doesn't scale.
 */
pub(super) fn paint_paths(paths: &Paths, scale: f32, by: Point<f32>, window: &mut Window) {
    let map = |p: Point<Pixels>| {
        let p = layout::f32_point(p);
        to_px(point(
            (p.x - 1.) * scale + 1. + by.x,
            (p.y - 1.) * scale + 1. + by.y,
        ))
    };
    for (path, color) in paths {
        let mut path = path.clone();
        for v in &mut path.vertices {
            v.xy_position = map(v.xy_position);
        }
        path.bounds.origin = map(path.bounds.origin);
        path.bounds.size = size(
            path.bounds.size.width * scale,
            path.bounds.size.height * scale,
        );
        window.paint_path(path, *color);
    }
}

/// A relation label, centered on `at` (relative to the diagram's corner).
pub(super) struct Label {
    pub text: SharedString,
    pub at: Point<f32>,
    pub lit: bool,
}

/// A table to paint, its rectangle relative to the diagram's corner (with the border).
pub(super) struct Card {
    pub ix: usize,
    pub rect: Rect,
    pub focused: bool,
    pub lit_rows: Vec<usize>,
}

/// What tables and labels are painted with.
pub(super) struct Style {
    pub colors: ThemeColors,
    pub font: Font,
    /// Corner radii of tables and labels.
    pub radius: Pixels,
    pub label_radius: Pixels,
    pub zoom: f32,
}

impl Style {
    fn run(&self, text: &str, weight: FontWeight, color: Hsla) -> TextRun {
        TextRun {
            len: text.len(),
            font: Font {
                weight,
                ..self.font.clone()
            },
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    /**
     * Paints `text` aligned at `x`, centered in the band `line_height` tall from `top`. Shaped
     * once at [`FONT`] and its glyphs placed scaled (the font is monospace): shaping every
     * string again on each frame of a zoom would dominate the frame.
     */
    #[allow(clippy::too_many_arguments)] // A text run's parts.
    fn text(
        &self,
        text: SharedString,
        size: f32,
        (x, top, line_height): (f32, f32, f32),
        align: TextAlign,
        (weight, color): (FontWeight, Hsla),
        window: &mut Window,
    ) {
        let mask = window.content_mask().bounds;
        if top > f32::from(mask.bottom()) || top + line_height < f32::from(mask.top()) {
            return;
        }
        let run = self.run(&text, weight, color);
        let line = window
            .text_system()
            .shape_line(text, px(FONT), &[run], None);
        let k = size / FONT;
        let width = f32::from(line.width) * k;
        let left = match align {
            TextAlign::Right => x - width,
            TextAlign::Center => x - width / 2.,
            TextAlign::Left => x,
        };
        let (ascent, descent) = (f32::from(line.ascent) * k, f32::from(line.descent) * k);
        let baseline = top + (line_height - ascent - descent) / 2. + ascent;
        let (min_x, max_x) = (f32::from(mask.left()) - size, f32::from(mask.right()));
        for run in &line.runs {
            for glyph in &run.glyphs {
                let gx = left + f32::from(glyph.position.x) * k;
                if gx < min_x || gx > max_x {
                    continue;
                }
                let at = to_px(point(gx, baseline + f32::from(glyph.position.y) * k));
                let _ = if glyph.is_emoji {
                    window.paint_emoji(at, run.font_id, glyph.id, px(size))
                } else {
                    window.paint_glyph(at, run.font_id, glyph.id, px(size), color)
                };
            }
        }
    }

    pub fn paint_label(&self, label: &Label, origin: Point<f32>, window: &mut Window) {
        let c = &self.colors;
        let z = self.zoom;
        let size = FONT * 0.9 * z;
        let (pad_x, height) = (5. * z, size * 1.6);
        let width = layout::text_width(label.text.chars().count(), size) + pad_x * 2. + 2.;
        let r = Rect {
            x: origin.x + label.at.x - width / 2.,
            y: origin.y + label.at.y - height / 2.,
            w: width,
            h: height,
        };
        window.paint_quad(quad(
            bounds(r),
            self.label_radius,
            c.background,
            px(1.),
            if label.lit { c.primary } else { c.border },
            BorderStyle::Solid,
        ));
        let color = if label.lit {
            c.foreground
        } else {
            c.muted_foreground
        };
        self.text(
            label.text.clone(),
            size,
            (r.x + width / 2., r.y, height),
            TextAlign::Center,
            (FontWeight::NORMAL, color),
            window,
        );
    }

    /// Paints a table card; without `detail`, bars stand in for the text and icons are left out.
    #[allow(clippy::too_many_lines)] // Title, then one row per column.
    pub fn paint_table(
        &self,
        table: &ErdTable,
        card: &Card,
        origin: Point<f32>,
        detail: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let c = &self.colors;
        let z = self.zoom;
        let r = Rect {
            x: origin.x + card.rect.x,
            y: origin.y + card.rect.y,
            ..card.rect
        };
        let inner = r.inflate(-1.);
        let inner_radius = (self.radius - px(1.)).max(px(0.));
        let accent = table.color.map(|i| c.chart(i));
        let (header_h, row_h) = (HEADER * z, ROW * z);
        let size = FONT * z;
        let last = table.columns.len().checked_sub(1);

        window.paint_quad(quad(
            bounds(r),
            self.radius,
            c.card,
            px(1.),
            if card.focused { c.ring } else { c.border },
            BorderStyle::Solid,
        ));
        let top_corners = Corners {
            top_left: inner_radius,
            top_right: inner_radius,
            ..Corners::default()
        };
        window.paint_quad(quad(
            bounds(Rect {
                h: header_h.min(inner.h),
                ..inner
            }),
            top_corners,
            accent.map_or(c.muted, |a| a.opacity(0.14)),
            Edges::default(),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));
        let mut title_x = inner.x + PAD_X * z;
        if let Some(a) = accent
            && detail
        {
            let d = 8. * z;
            let dot = Rect {
                x: title_x,
                y: inner.y + (header_h - d) / 2.,
                w: d,
                h: d,
            };
            window.paint_quad(quad(
                bounds(dot),
                px(d / 2.),
                a,
                Edges::default(),
                gpui::transparent_black(),
                BorderStyle::Solid,
            ));
            title_x += d + 6. * z;
        }
        // One path per table, as a quad each would be thousands of primitives.
        let mut bars = Rects::default();
        let mut bar = |x: f32, y: f32, chars: usize| {
            let h = (size * 0.5).max(1.);
            bars.push(Rect {
                x,
                y: y - h / 2.,
                w: layout::text_width(chars, size),
                h,
            });
        };
        window.with_content_mask(
            Some(ContentMask {
                bounds: bounds(inner),
            }),
            |window| {
                if detail {
                    self.text(
                        table.name.clone(),
                        size,
                        (title_x, inner.y, header_h),
                        TextAlign::Left,
                        (FontWeight::SEMIBOLD, c.card_foreground),
                        window,
                    );
                } else {
                    bar(title_x, inner.y + header_h / 2., table.name.chars().count());
                }
                for (col, column) in table.columns.iter().enumerate() {
                    let top = inner.y + header_h + row_h * col as f32;
                    let highlighted = card.lit_rows.contains(&col);
                    if highlighted {
                        let bottom = if Some(col) == last {
                            inner_radius
                        } else {
                            px(0.)
                        };
                        let corners = Corners {
                            bottom_left: bottom,
                            bottom_right: bottom,
                            ..Corners::default()
                        };
                        window.paint_quad(quad(
                            bounds(Rect {
                                y: top,
                                h: row_h,
                                ..inner
                            }),
                            corners,
                            c.accent,
                            Edges::default(),
                            gpui::transparent_black(),
                            BorderStyle::Solid,
                        ));
                    }
                    let name_x = inner.x + (PAD_X + ICON) * z;
                    let right = inner.right() - PAD_X * z;
                    if !detail {
                        let mid = top + row_h / 2.;
                        bar(name_x, mid, column.name.chars().count());
                        let chars = column.data_type.chars().count() + usize::from(column.nullable);
                        bar(right - layout::text_width(chars, size), mid, chars);
                        continue;
                    }
                    let type_text = column.type_text();
                    let icon = match column.key {
                        ColumnKey::Primary => Some(IconName::Key),
                        ColumnKey::Foreign => Some(IconName::Link),
                        ColumnKey::None => None,
                    };
                    if let Some(icon) = icon {
                        let s = 12. * z;
                        let color = if column.key == ColumnKey::Primary {
                            c.foreground
                        } else {
                            c.muted_foreground
                        };
                        let at = Rect {
                            x: inner.x + PAD_X * z,
                            y: top + (row_h - s) / 2.,
                            w: s,
                            h: s,
                        };
                        let _ = window.paint_svg(
                            bounds(at),
                            icon.path().into(),
                            None,
                            TransformationMatrix::unit(),
                            color,
                            cx,
                        );
                    }
                    let (name_color, type_color) = if highlighted {
                        (c.accent_foreground, c.accent_foreground)
                    } else {
                        (c.card_foreground, c.muted_foreground)
                    };
                    let weight = if column.key == ColumnKey::Primary {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    };
                    self.text(
                        column.name.clone(),
                        size,
                        (name_x, top, row_h),
                        TextAlign::Left,
                        (weight, name_color),
                        window,
                    );
                    self.text(
                        type_text,
                        size,
                        (right, top, row_h),
                        TextAlign::Right,
                        (FontWeight::NORMAL, type_color),
                        window,
                    );
                }
            },
        );
        bars.paint(c.muted_foreground.opacity(0.35), window);
    }
}

/// Rectangles filled one path per color (the minimap's tables), at least 1px wide and tall.
pub(super) fn paint_rects(groups: &[(Hsla, Vec<Rect>)], origin: Point<f32>, window: &mut Window) {
    for (color, rects) in groups {
        let mut path = Rects::default();
        for r in rects {
            path.push(Rect {
                x: origin.x + r.x,
                y: origin.y + r.y,
                w: r.w.max(1.),
                h: r.h.max(1.),
            });
        }
        path.paint(*color, window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_ends_cuts_along_the_line() {
        let line = [point(0., 0.), point(30., 0.), point(30., 30.)];
        let (start, middle, end) = split_ends(&line, 10.).expect("long enough");
        assert_eq!(start, vec![point(0., 0.), point(10., 0.)]);
        assert_eq!(
            middle,
            vec![point(10., 0.), point(30., 0.), point(30., 20.)]
        );
        assert_eq!(end, vec![point(30., 20.), point(30., 30.)]);
        assert!(split_ends(&line, 30.).is_none(), "no middle left");
    }
}
