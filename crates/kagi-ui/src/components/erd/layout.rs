/*!
 * The diagram's geometry, free of GPUI views: sizes, placement, routes, fitting the view.
 * In world units (pixels at 100% zoom) unless a function takes a zoom.
 */

use std::{cmp::Reverse, collections::BinaryHeap};

use gpui::{Pixels, Point, point};

use super::{Cardinality, ErdLineStyle as LineStyle};

/// Height of a table's title bar.
pub(super) const HEADER: f32 = 32.;
/// Height of one column row.
pub(super) const ROW: f32 = 26.;
/// Horizontal padding inside a table.
pub(super) const PAD_X: f32 = 10.;
/// Text size in tables.
pub(super) const FONT: f32 = 12.;
/// Advance of one character of the (monospace) theme font at [`FONT`].
const CHAR: f32 = FONT * 0.6;
/// Room for the key icon and its gap.
pub(super) const ICON: f32 = 20.;
const NAME_GAP: f32 = 24.;
const MIN_WIDTH: f32 = 160.;
/// Straight part of a relation at each end, where its marker sits.
pub(super) const STUB: f32 = 24.;
const MARKER: f32 = 18.;
const CURVE_STEPS: usize = 24;
const CORNER_STEPS: usize = 6;
const CLEAR: f32 = 12.;
/// What a bend costs when routing, as extra length.
const BEND: f32 = 40.;
/// How far around its ends a route looks for tables to go around.
const REACH: f32 = 320.;
const MAX_OBSTACLES: usize = 32;
const SMOOTH_RADIUS: f32 = 10.;
const CURVE_RADIUS: f32 = 32.;
const GAP_X: f32 = 96.;
const GAP_Y: f32 = 40.;

/// An axis-aligned rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// The rectangle spanning two points.
    pub fn around(a: Point<f32>, b: Point<f32>) -> Rect {
        Rect {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            w: (a.x - b.x).abs(),
            h: (a.y - b.y).abs(),
        }
    }

    /// Grown by `d` on every side (shrunk when negative).
    pub fn inflate(self, d: f32) -> Rect {
        Rect {
            x: self.x - d,
            y: self.y - d,
            w: self.w + d * 2.,
            h: self.h + d * 2.,
        }
    }

    /// Whether `p` is strictly inside.
    pub fn contains(&self, p: Point<f32>) -> bool {
        p.x > self.x && p.x < self.right() && p.y > self.y && p.y < self.bottom()
    }

    /// Whether `other` lies entirely inside.
    pub fn encloses(&self, other: Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    pub fn overlaps(&self, other: Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    fn union(self, other: Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect {
            x,
            y,
            w: self.right().max(other.right()) - x,
            h: self.bottom().max(other.bottom()) - y,
        }
    }
}

/// A table's size from its name's and its columns' (name, type) lengths in characters.
pub(super) fn table_size(name_chars: usize, columns: &[(usize, usize)]) -> (f32, f32) {
    let widest_column = columns
        .iter()
        .map(|&(name, ty)| ICON + name as f32 * CHAR + NAME_GAP + ty as f32 * CHAR)
        .fold(0., f32::max);
    let width = (name_chars as f32 * CHAR + ICON).max(widest_column) + PAD_X * 2.;
    (
        width.max(MIN_WIDTH).ceil(),
        HEADER + ROW * columns.len() as f32,
    )
}

/// The middle of column `column`'s row, from the table's top.
pub(super) fn column_y(column: usize) -> f32 {
    HEADER + ROW * (column as f32 + 0.5)
}

/// The column whose row is `y` below the table's top (`None` on the title).
pub(super) fn column_at(y: f32, columns: usize) -> Option<usize> {
    if y < HEADER {
        return None;
    }
    let column = ((y - HEADER) / ROW) as usize;
    (column < columns).then_some(column)
}

/// The width of `chars` characters of the theme font at `font` pixels.
pub(super) fn text_width(chars: usize, font: f32) -> f32 {
    chars as f32 * font * 0.6
}

pub(super) fn f32_point(p: Point<Pixels>) -> Point<f32> {
    point(f32::from(p.x), f32::from(p.y))
}

/**
 * Places tables automatically (`edges` go from the referencing table to the referenced one):
 * related groups in columns, a table right of every table it references, then packed in rows.
 * `labels` holds each edge's label width ([`label_width`], 0 without one).
 */
pub(super) fn auto_layout(
    sizes: &[(f32, f32)],
    edges: &[(usize, usize)],
    labels: &[f32],
) -> Vec<Point<f32>> {
    let n = sizes.len();
    let edges: Vec<(usize, usize, f32)> = edges
        .iter()
        .enumerate()
        .filter(|&(_, &(from, to))| from != to && from < n && to < n)
        .map(|(i, &(from, to))| (from, to, labels.get(i).copied().unwrap_or(0.)))
        .collect();
    let pairs: Vec<(usize, usize)> = edges.iter().map(|&(from, to, _)| (from, to)).collect();
    let mut groups = components(n, &pairs);
    // Biggest groups first; ties keep their order. Lone tables last.
    groups.sort_by_key(|group| std::cmp::Reverse(group.len().min(2)));
    let (related, alone): (Vec<_>, Vec<_>) = groups.into_iter().partition(|g| g.len() > 1);
    let mut related = related;
    related.sort_by_key(|group| std::cmp::Reverse(group.len()));

    let mut items: Vec<Placed> = related
        .iter()
        .map(|group| layered(group, sizes, &edges))
        .collect();
    items.extend(
        alone
            .iter()
            .flatten()
            .map(|&ix| (vec![(ix, point(0., 0.))], sizes[ix])),
    );

    let area: f32 = items
        .iter()
        .map(|(_, (w, h))| (w + GAP_X) * (h + GAP_Y))
        .sum();
    let widest = items.iter().map(|(_, (w, _))| *w).fold(0., f32::max);
    let row_width = widest.max((area * ASPECT).sqrt());

    let mut positions = vec![point(0., 0.); n];
    let (mut x, mut y, mut row_height) = (0f32, 0f32, 0f32);
    for (tables, (w, h)) in items {
        if x > 0. && x + w > row_width {
            x = 0.;
            y += row_height + GAP_Y * 2.;
            row_height = 0.;
        }
        for (ix, at) in tables {
            positions[ix] = point(x + at.x, y + at.y);
        }
        x += w + GAP_X;
        row_height = row_height.max(h);
    }
    positions
}

/// The width of a relation's label of `chars` characters at 100%.
pub(super) fn label_width(chars: usize) -> f32 {
    text_width(chars, FONT * 0.9) + 12.
}

/// Tables placed from a block's top-left corner, and the block's size.
type Placed = (Vec<(usize, Point<f32>)>, (f32, f32));

const ASPECT: f32 = 1.6;
const SWEEPS: usize = 4;

fn root(parent: &mut [usize], mut ix: usize) -> usize {
    while parent[ix] != ix {
        parent[ix] = parent[parent[ix]];
        ix = parent[ix];
    }
    ix
}

fn components(n: usize, edges: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..n).collect();
    for &(a, b) in edges {
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        if ra != rb {
            parent[ra.max(rb)] = ra.min(rb);
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut group_of = vec![usize::MAX; n];
    for ix in 0..n {
        let r = root(&mut parent, ix);
        if group_of[r] == usize::MAX {
            group_of[r] = groups.len();
            groups.push(Vec::new());
        }
        groups[group_of[r]].push(ix);
    }
    groups
}

fn layered(group: &[usize], sizes: &[(f32, f32)], labelled: &[(usize, usize, f32)]) -> Placed {
    let inside = |ix: usize| group.contains(&ix);
    let labelled: Vec<(usize, usize, f32)> = labelled
        .iter()
        .copied()
        .filter(|&(from, to, _)| inside(from) && inside(to))
        .collect();
    let edges: Vec<(usize, usize)> = labelled.iter().map(|&(from, to, _)| (from, to)).collect();
    let (layer, mut columns) = layers(group, sizes.len(), &edges);
    order_columns(&mut columns, &layer, &edges);
    let wrapped = wrap_columns(columns, group, sizes);
    place_columns(&wrapped, sizes, &labelled)
}

/// Each table's column: right of every table it references, by the longest path.
fn layers(group: &[usize], n: usize, edges: &[(usize, usize)]) -> (Vec<usize>, Vec<Vec<usize>>) {
    let mut layer = vec![0usize; n];
    // Stopped after as many rounds as tables, so cycles end.
    for _ in 0..group.len() {
        let mut changed = false;
        for &(from, to) in edges {
            if layer[from] < layer[to] + 1 && layer[to] + 1 < group.len() {
                layer[from] = layer[to] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let count = group.iter().map(|&ix| layer[ix]).max().unwrap_or(0) + 1;
    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); count];
    for &ix in group {
        columns[layer[ix]].push(ix);
    }
    (layer, columns)
}

/// Orders each column by the mean rank of its tables' neighbours, so fewer lines cross.
fn order_columns(columns: &mut [Vec<usize>], layer: &[usize], edges: &[(usize, usize)]) {
    let mut rank = vec![0f32; layer.len()];
    for column in columns.iter() {
        for (i, &ix) in column.iter().enumerate() {
            rank[ix] = i as f32;
        }
    }
    let neighbours = |ix: usize| {
        edges.iter().filter_map(move |&(from, to)| match () {
            () if from == ix => Some(to),
            () if to == ix => Some(from),
            () => None,
        })
    };
    let count = columns.len();
    for sweep in 0..SWEEPS * 2 {
        let rightward = sweep % 2 == 0;
        let order: Vec<usize> = if rightward {
            (1..count).collect()
        } else {
            (0..count.saturating_sub(1)).rev().collect()
        };
        for l in order {
            let next_to = if rightward { l - 1 } else { l + 1 };
            let mut keyed: Vec<(usize, f32)> = columns[l]
                .iter()
                .map(|&ix| {
                    let near: Vec<f32> = neighbours(ix)
                        .filter(|&other| layer[other] == next_to)
                        .map(|other| rank[other])
                        .collect();
                    let key = if near.is_empty() {
                        rank[ix]
                    } else {
                        near.iter().sum::<f32>() / near.len() as f32
                    };
                    (ix, key)
                })
                .collect();
            keyed.sort_by(|a, b| a.1.total_cmp(&b.1));
            columns[l] = keyed.into_iter().map(|(ix, _)| ix).collect();
            for (i, &ix) in columns[l].iter().enumerate() {
                rank[ix] = i as f32;
            }
        }
    }
}

fn wrap_columns(
    columns: Vec<Vec<usize>>,
    group: &[usize],
    sizes: &[(f32, f32)],
) -> Vec<Vec<usize>> {
    let area: f32 = group
        .iter()
        .map(|&ix| (sizes[ix].0 + GAP_X) * (sizes[ix].1 + GAP_Y))
        .sum();
    let tallest_table = group.iter().map(|&ix| sizes[ix].1).fold(0., f32::max);
    let limit = tallest_table.max((area / ASPECT).sqrt());
    let mut wrapped: Vec<Vec<usize>> = Vec::new();
    for column in columns {
        let mut current: Vec<usize> = Vec::new();
        let mut height = 0.;
        for ix in column {
            let h = sizes[ix].1;
            if !current.is_empty() && height + h > limit {
                wrapped.push(std::mem::take(&mut current));
                height = 0.;
            }
            height += h + GAP_Y;
            current.push(ix);
        }
        if !current.is_empty() {
            wrapped.push(current);
        }
    }
    wrapped
}

fn place_columns(
    columns: &[Vec<usize>],
    sizes: &[(f32, f32)],
    labelled: &[(usize, usize, f32)],
) -> Placed {
    let heights: Vec<f32> = columns
        .iter()
        .map(|c| {
            c.iter().map(|&ix| sizes[ix].1).sum::<f32>() + GAP_Y * c.len().saturating_sub(1) as f32
        })
        .collect();
    let tallest = heights.iter().copied().fold(0., f32::max);
    let mut column_of = vec![usize::MAX; sizes.len()];
    for (c, column) in columns.iter().enumerate() {
        for &ix in column {
            column_of[ix] = c;
        }
    }
    let gap_after = |c: usize| {
        labelled
            .iter()
            .filter(|&&(from, to, _)| {
                let (a, b) = (column_of[from], column_of[to]);
                a.min(b) == c && a.max(b) == c + 1
            })
            .map(|&(_, _, w)| w + (STUB + MARKER) * 2.)
            .fold(GAP_X, f32::max)
            .ceil()
    };
    let mut placed = Vec::new();
    let (mut x, mut gap) = (0., 0.);
    for (c, (column, height)) in columns.iter().zip(heights).enumerate() {
        let mut y = ((tallest - height) / 2.).round();
        for &ix in column {
            placed.push((ix, point(x, y)));
            y += sizes[ix].1 + GAP_Y;
        }
        gap = gap_after(c);
        x += column.iter().map(|&ix| sizes[ix].0).fold(0., f32::max) + gap;
    }
    (placed, ((x - gap).max(0.), tallest))
}

/// The bounds around every rectangle.
pub(super) fn extent(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    rects.into_iter().reduce(Rect::union)
}

/// Zoom and pan that show `content` centered in the viewport, no larger than 100%.
pub(super) fn fit(
    content: Rect,
    view_w: f32,
    view_h: f32,
    margin: f32,
    zoom_range: (f32, f32),
) -> (f32, Point<f32>) {
    let zoom = ((view_w - margin * 2.) / content.w)
        .min((view_h - margin * 2.) / content.h)
        .clamp(zoom_range.0, zoom_range.1.min(1.));
    let pan = point(
        (view_w - content.w * zoom) / 2. - content.x * zoom,
        (view_h - content.h * zoom) / 2. - content.y * zoom,
    );
    (zoom, pan)
}

/// Maps the diagram into a minimap: `content` scaled to fit a `w` × `h` box, centered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MiniMap {
    origin: Point<f32>,
    scale: f32,
    offset: Point<f32>,
}

impl MiniMap {
    pub fn new(content: Rect, w: f32, h: f32, pad: f32) -> Self {
        let scale = ((w - pad * 2.) / content.w.max(1.)).min((h - pad * 2.) / content.h.max(1.));
        Self {
            origin: point(content.x, content.y),
            scale,
            offset: point((w - content.w * scale) / 2., (h - content.h * scale) / 2.),
        }
    }

    /// A diagram rectangle in the minimap.
    pub fn rect(self, r: Rect) -> Rect {
        Rect {
            x: self.offset.x + (r.x - self.origin.x) * self.scale,
            y: self.offset.y + (r.y - self.origin.y) * self.scale,
            w: r.w * self.scale,
            h: r.h * self.scale,
        }
    }

    /// The diagram point under minimap point `p`.
    pub fn to_world(self, p: Point<f32>) -> Point<f32> {
        point(
            self.origin.x + (p.x - self.offset.x) / self.scale,
            self.origin.y + (p.y - self.offset.y) / self.scale,
        )
    }
}

/**
 * Whether moving a table to or from `r` should reroute `route`: its line passes through or
 * hugs `r`. Near misses keep their route, so a drag stays cheap in a large diagram.
 */
pub(super) fn affected(route: &Route, r: Rect) -> bool {
    crosses(&route.line, r.inflate(CLEAR + 4.))
}

/// The bounds of a route's line.
pub(super) fn bounds(route: &Route) -> Rect {
    route
        .line
        .iter()
        .fold(Rect::around(route.start, route.end), |b, p| {
            b.union(Rect::around(*p, *p))
        })
}

/**
 * A relation's route: where it leaves each table and which way (`+1.`
 * right, `-1.` left), and the line itself, from `start` to `end`.
 */
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Route {
    pub start: Point<f32>,
    pub start_dir: f32,
    pub end: Point<f32>,
    pub end_dir: f32,
    pub line: Vec<Point<f32>>,
}

/**
 * Routes a relation from a row of table `a` (at height `ya`) to a row of table `b` (at `yb`),
 * going around `tables` where the style allows. Overlapping tables (or the same one) are
 * joined on their right sides; straight lines are never rerouted.
 */
pub(super) fn route(
    a: Rect,
    ya: f32,
    b: Rect,
    yb: f32,
    style: LineStyle,
    tables: &[Rect],
) -> Route {
    let (start, start_dir, end, end_dir) = if b.x >= a.right() + STUB * 2. {
        (point(a.right(), ya), 1., point(b.x, yb), -1.)
    } else if a.x >= b.right() + STUB * 2. {
        (point(a.x, ya), -1., point(b.right(), yb), 1.)
    } else {
        (point(a.right(), ya), 1., point(b.right(), yb), 1.)
    };
    let s0 = point(start.x + start_dir * STUB, start.y);
    let s1 = point(end.x + end_dir * STUB, end.y);
    let routed = |radius: f32| {
        let path = orthogonal(s0, start_dir, s1, end_dir, tables)
            .unwrap_or_else(|| simple_step(s0, start_dir, s1, end_dir));
        round_corners(&simplify(&[&[start][..], &path, &[end]].concat()), radius)
    };
    let line = match style {
        LineStyle::Straight => vec![start, s0, s1, end],
        LineStyle::Step => routed(0.),
        LineStyle::SmoothStep => routed(SMOOTH_RADIUS),
        LineStyle::Curved => {
            let curve = bezier(s0, start_dir, s1, end_dir);
            if tables.iter().any(|r| crosses(&curve, *r)) {
                routed(CURVE_RADIUS)
            } else {
                [&[start][..], &curve, &[end]].concat()
            }
        }
    };
    Route {
        start,
        start_dir,
        end,
        end_dir,
        line,
    }
}

fn bezier(s0: Point<f32>, d0: f32, s1: Point<f32>, d1: f32) -> Vec<Point<f32>> {
    let pull = ((s1.x - s0.x).abs() / 2.).max(40.);
    let (c0, c1) = if d0 > 0. && d1 > 0. {
        // Both on the right: bow out past the wider of the two.
        let out = s0.x.max(s1.x) + pull;
        (point(out, s0.y), point(out, s1.y))
    } else {
        (point(s0.x + d0 * pull, s0.y), point(s1.x + d1 * pull, s1.y))
    };
    (0..=CURVE_STEPS)
        .map(|i| cubic(s0, c0, c1, s1, i as f32 / CURVE_STEPS as f32))
        .collect()
}

fn cubic(p0: Point<f32>, p1: Point<f32>, p2: Point<f32>, p3: Point<f32>, t: f32) -> Point<f32> {
    let rest = 1. - t;
    let weights = [
        rest * rest * rest,
        3. * rest * rest * t,
        3. * rest * t * t,
        t * t * t,
    ];
    let points = [p0, p1, p2, p3];
    let sum = |axis: fn(&Point<f32>) -> f32| {
        weights
            .iter()
            .zip(&points)
            .map(|(weight, p)| weight * axis(p))
            .sum()
    };
    point(sum(|p| p.x), sum(|p| p.y))
}

/// The fallback when no route around the tables is found.
fn simple_step(s0: Point<f32>, d0: f32, s1: Point<f32>, d1: f32) -> Vec<Point<f32>> {
    let x = if (d0 > 0.) == (d1 > 0.) {
        if d0 > 0. {
            s0.x.max(s1.x)
        } else {
            s0.x.min(s1.x)
        }
    } else {
        f32::midpoint(s0.x, s1.x)
    };
    vec![s0, point(x, s0.y), point(x, s1.y), s1]
}

/**
 * The shortest right-angled path from `s0` to `s1` that stays [`CLEAR`] away from the tables,
 * each bend costing [`BEND`]; `None` if it's walled in.
 */
fn orthogonal(
    s0: Point<f32>,
    d0: f32,
    s1: Point<f32>,
    d1: f32,
    tables: &[Rect],
) -> Option<Vec<Point<f32>>> {
    let obstacles = obstacles_near(s0, s1, tables);
    let mut xs = vec![
        s0.x,
        s1.x,
        f32::midpoint(s0.x, s1.x),
        s0.x + d0 * STUB,
        s1.x + d1 * STUB,
    ];
    let mut ys = vec![s0.y, s1.y, f32::midpoint(s0.y, s1.y)];
    for r in &obstacles {
        xs.extend([r.x, r.right()]);
        ys.extend([r.y, r.bottom()]);
    }
    let (xs, ys) = (grid_lines(xs), grid_lines(ys));
    let (nx, ny) = (xs.len(), ys.len());
    let find = |lines: &[f32], v: f32| lines.iter().position(|&l| (l - v).abs() < 0.5);
    let from = (find(&xs, s0.x)?, find(&ys, s0.y)?);
    let goal = (find(&xs, s1.x)?, find(&ys, s1.y)?);
    let at = |(i, j): (usize, usize)| point(xs[i], ys[j]);

    let neighbor = |(i, j): (usize, usize), h: usize| match h {
        0 => (i + 1 < nx).then(|| (i + 1, j)),
        1 => i.checked_sub(1).map(|i| (i, j)),
        2 => (j + 1 < ny).then(|| (i, j + 1)),
        _ => j.checked_sub(1).map(|j| (i, j)),
    };
    let id = |(i, j): (usize, usize), h: usize| (j * nx + i) * 4 + h;
    let node = |id: usize| ((id / 4) % nx, id / 4 / nx);
    let start_heading = usize::from(d0 < 0.);
    // Entering the end's table: toward -d1.
    let arrive = usize::from(d1 > 0.);
    let remaining = |p: Point<f32>| (p.x - s1.x).abs() + (p.y - s1.y).abs();

    let mut cost = vec![f32::INFINITY; nx * ny * 4];
    let mut prev = vec![usize::MAX; nx * ny * 4];
    let mut open = BinaryHeap::new();
    let first = id(from, start_heading);
    cost[first] = 0.;
    open.push(Reverse((Ordered(remaining(s0)), first)));
    let mut found = None;
    while let Some(Reverse((_, state))) = open.pop() {
        let (here, heading) = (node(state), state % 4);
        if here == goal {
            found = Some(state);
            break;
        }
        for turn in 0..4 {
            if turn == REVERSE[heading] {
                continue;
            }
            let Some(there) = neighbor(here, turn) else {
                continue;
            };
            let (from_p, to_p) = (at(here), at(there));
            let mid = point(
                f32::midpoint(from_p.x, to_p.x),
                f32::midpoint(from_p.y, to_p.y),
            );
            if obstacles.iter().any(|r| r.contains(mid)) {
                continue;
            }
            let mut total = cost[state] + (to_p.x - from_p.x).abs() + (to_p.y - from_p.y).abs();
            if turn != heading {
                total += BEND;
            }
            // The goal is kept with the heading into its table.
            let next = if there == goal {
                if turn == REVERSE[arrive] {
                    continue;
                }
                if turn != arrive {
                    total += BEND;
                }
                id(there, arrive)
            } else {
                id(there, turn)
            };
            if total < cost[next] {
                cost[next] = total;
                prev[next] = state;
                open.push(Reverse((Ordered(total + remaining(to_p)), next)));
            }
        }
    }

    let mut path = Vec::new();
    let mut state = found?;
    while state != usize::MAX {
        path.push(at(node(state)));
        state = prev[state];
    }
    path.reverse();
    // The grid may have merged the ends into lines half a unit away.
    *path.first_mut()? = s0;
    *path.last_mut()? = s1;
    Some(simplify(&path))
}

/// The opposite of each search heading: 0 +x, 1 -x, 2 +y, 3 -y.
const REVERSE: [usize; 4] = [1, 0, 3, 2];

fn obstacles_near(s0: Point<f32>, s1: Point<f32>, tables: &[Rect]) -> Vec<Rect> {
    let region = Rect::around(s0, s1).inflate(REACH);
    let mut obstacles: Vec<Rect> = tables
        .iter()
        .map(|r| r.inflate(CLEAR))
        .filter(|r| r.overlaps(region) && !r.contains(s0) && !r.contains(s1))
        .collect();
    // The grid grows with the square of the tables, so only the nearest to the line are kept.
    if obstacles.len() > MAX_OBSTACLES {
        let far = |r: &Rect| {
            let center = point(r.x + r.w / 2., r.y + r.h / 2.);
            segment_distance(center, s0, s1) - r.w.max(r.h) / 2.
        };
        obstacles.sort_by(|a, b| far(a).total_cmp(&far(b)));
        obstacles.truncate(MAX_OBSTACLES);
    }
    obstacles
}

fn grid_lines(mut lines: Vec<f32>) -> Vec<f32> {
    lines.sort_by(f32::total_cmp);
    lines.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    lines
}

/// An `f32` ordered for the search's heap (costs are never NaN).
#[derive(Clone, Copy, PartialEq)]
struct Ordered(f32);

impl Eq for Ordered {}

impl PartialOrd for Ordered {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ordered {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

fn simplify(line: &[Point<f32>]) -> Vec<Point<f32>> {
    let mut out: Vec<Point<f32>> = Vec::with_capacity(line.len());
    for &p in line {
        if out
            .last()
            .is_some_and(|q| (q.x - p.x).abs() < 0.01 && (q.y - p.y).abs() < 0.01)
        {
            continue;
        }
        if let [.., a, b] = out[..] {
            let cross = (b.x - a.x) * (p.y - b.y) - (b.y - a.y) * (p.x - b.x);
            if cross.abs() < 0.01 {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

/// Rounds each bend, never cutting into the markers' room at either end.
fn round_corners(line: &[Point<f32>], radius: f32) -> Vec<Point<f32>> {
    if radius <= 0. || line.len() < 3 {
        return line.to_vec();
    }
    let last = line.len() - 2;
    let mut out = vec![line[0]];
    for (k, w) in line.windows(3).enumerate() {
        let (before, corner, after) = (w[0], w[1], w[2]);
        let (len_in, len_out) = (distance(before, corner), distance(corner, after));
        let room_in = if k == 0 { len_in - MARKER } else { len_in / 2. };
        let room_out = if k == last - 1 {
            len_out - MARKER
        } else {
            len_out / 2.
        };
        let cut = radius.min(room_in).min(room_out);
        if cut < 0.5 {
            out.push(corner);
            continue;
        }
        let along = |to: Point<f32>, len: f32| {
            point(
                corner.x + (to.x - corner.x) / len * cut,
                corner.y + (to.y - corner.y) / len * cut,
            )
        };
        let (enter, leave) = (along(before, len_in), along(after, len_out));
        for i in 0..=CORNER_STEPS {
            let t = i as f32 / CORNER_STEPS as f32;
            let rest = 1. - t;
            out.push(point(
                rest * rest * enter.x + 2. * rest * t * corner.x + t * t * leave.x,
                rest * rest * enter.y + 2. * rest * t * corner.y + t * t * leave.y,
            ));
        }
    }
    out.push(line[line.len() - 1]);
    out
}

fn distance(a: Point<f32>, b: Point<f32>) -> f32 {
    (b.x - a.x).hypot(b.y - a.y)
}

fn segment_distance(p: Point<f32>, a: Point<f32>, b: Point<f32>) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0. {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0., 1.)
    } else {
        0.
    };
    distance(p, point(a.x + dx * t, a.y + dy * t))
}

fn crosses(line: &[Point<f32>], r: Rect) -> bool {
    let inner = r.inflate(-1.);
    line.windows(2).any(|w| {
        // Cheap bounds check first: most tables are nowhere near.
        Rect::around(w[0], w[1]).inflate(0.5).overlaps(inner) && segment_hits(w[0], w[1], inner)
    })
}

/// Whether the segment `a`–`b` meets `r` (Liang–Barsky clipping).
fn segment_hits(a: Point<f32>, b: Point<f32>, r: Rect) -> bool {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let (mut t0, mut t1) = (0f32, 1f32);
    for (p, q) in [
        (-dx, a.x - r.x),
        (dx, r.right() - a.x),
        (-dy, a.y - r.y),
        (dy, r.bottom() - a.y),
    ] {
        if p == 0. {
            if q < 0. {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0. {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// The point halfway along `line`, where a relation's label goes.
pub(super) fn midpoint(line: &[Point<f32>]) -> Option<Point<f32>> {
    let total: f32 = line.windows(2).map(|w| distance(w[0], w[1])).sum();
    let mut left = total / 2.;
    for w in line.windows(2) {
        let len = distance(w[0], w[1]);
        if len >= left && len > 0. {
            let t = left / len;
            return Some(point(
                w[0].x + (w[1].x - w[0].x) * t,
                w[0].y + (w[1].y - w[0].y) * t,
            ));
        }
        left -= len;
    }
    line.first().copied()
}

/// A crow's-foot marker: segments and, for the "zero" ends, a circle (center, radius).
pub(super) struct Marker {
    pub lines: Vec<[Point<f32>; 2]>,
    pub circle: Option<(Point<f32>, f32)>,
}

/// The marker at a relation's end `p`, whose line leaves the table in direction `dir`.
pub(super) fn marker(end: Cardinality, p: Point<f32>, dir: f32, zoom: f32) -> Marker {
    let at = |d: f32| p.x + dir * d * zoom;
    let bar = |d: f32| [point(at(d), p.y - 6. * zoom), point(at(d), p.y + 6. * zoom)];
    let crow = || {
        let tip = point(at(12.), p.y);
        [
            [tip, point(p.x, p.y - 6. * zoom)],
            [tip, point(p.x, p.y + 6. * zoom)],
        ]
    };
    let circle = |d: f32| Some((point(at(d), p.y), 4. * zoom));
    let (lines, circle) = match end {
        Cardinality::One => (vec![bar(6.), bar(11.)], None),
        Cardinality::ZeroOrOne => (vec![bar(6.)], circle(15.)),
        Cardinality::OneOrMany => {
            let mut lines = crow().to_vec();
            lines.push(bar(16.));
            (lines, None)
        }
        Cardinality::ZeroOrMany => (crow().to_vec(), circle(17.)),
    };
    Marker { lines, circle }
}

#[cfg(test)]
#[allow(clippy::float_cmp)] // Whole or exactly representable values.
mod tests {
    use super::*;

    fn rect(x: f32, y: f32) -> Rect {
        Rect {
            x,
            y,
            w: 100.,
            h: 80.,
        }
    }

    #[test]
    fn sizes_grow_with_text() {
        assert_eq!(table_size(5, &[(2, 4)]), (MIN_WIDTH, HEADER + ROW));
        let (w, h) = table_size(5, &[(20, 30), (2, 4)]);
        assert_eq!(w, (ICON + 50. * CHAR + NAME_GAP + PAD_X * 2.).ceil());
        assert_eq!(h, HEADER + ROW * 2.);
    }

    #[test]
    fn referenced_tables_go_left_and_cycles_end() {
        // 0 references 1, 1 references 2, 3 references 2, 4 stands alone.
        let sizes = vec![(100., 80.); 5];
        let positions = auto_layout(&sizes, &[(0, 1), (1, 2), (3, 2)], &[]);
        assert_eq!(positions[2].x, 0.);
        assert!(positions[1].x > 0. && positions[3].x == positions[1].x);
        assert!(positions[0].x > positions[1].x);
        let group_right = positions[0].x + 100.;
        assert!(positions[4].x > group_right || positions[4].y > 80. * 2.);
        let positions = auto_layout(&sizes[..2], &[(0, 1), (1, 0)], &[]);
        assert!(positions.iter().all(|p| p.x.is_finite()));
    }

    #[test]
    fn layouts_separate_groups_wrap_hubs_and_pack_in_rows() {
        let overlap = |positions: &[Point<f32>], sizes: &[(f32, f32)]| {
            let rects: Vec<Rect> = positions
                .iter()
                .zip(sizes)
                .map(|(p, (w, h))| Rect {
                    x: p.x,
                    y: p.y,
                    w: *w,
                    h: *h,
                })
                .collect();
            rects
                .iter()
                .enumerate()
                .any(|(i, a)| rects.iter().skip(i + 1).any(|b| a.overlaps(*b)))
        };
        let sizes = vec![(120., 100.); 31];
        let edges: Vec<_> = (1..31).map(|ix| (ix, 0)).collect();
        let positions = auto_layout(&sizes, &edges, &[]);
        assert!(!overlap(&positions, &sizes));
        let bottom = positions.iter().map(|p| p.y + 100.).fold(0., f32::max);
        let right = positions.iter().map(|p| p.x + 120.).fold(0., f32::max);
        assert!(
            bottom < right,
            "wrapped, wider than tall: {right} x {bottom}"
        );
        assert!(
            positions[1..].iter().all(|p| p.x > positions[0].x),
            "the hub leads"
        );

        let sizes = vec![(120., 100.); 40];
        let positions = auto_layout(&sizes, &[], &[]);
        assert!(!overlap(&positions, &sizes));
        let bottom = positions.iter().map(|p| p.y + 100.).fold(0., f32::max);
        let right = positions.iter().map(|p| p.x + 120.).fold(0., f32::max);
        assert!(right < bottom * 3. && bottom < right, "{right} x {bottom}");

        let sizes = vec![(100., 60.); 6];
        let positions = auto_layout(&sizes, &[(0, 3), (1, 2), (2, 4), (3, 5)], &[]);
        assert_eq!(
            positions[4].y < positions[5].y,
            positions[2].y < positions[3].y,
            "no crossing between the last two columns"
        );
        assert!(auto_layout(&[], &[], &[]).is_empty());

        let sizes = vec![(100., 60.); 2];
        let plain = auto_layout(&sizes, &[(1, 0)], &[]);
        let long = auto_layout(&sizes, &[(1, 0)], &[label_width(40)]);
        assert_eq!(plain[1].x, 100. + GAP_X);
        assert!(long[1].x - 100. >= label_width(40) + (STUB + MARKER) * 2.);
    }

    #[test]
    fn routes_leave_on_the_facing_sides() {
        let curved = LineStyle::Curved;
        let r = route(rect(0., 0.), 40., rect(300., 0.), 60., curved, &[]);
        assert_eq!((r.start, r.start_dir), (point(100., 40.), 1.));
        assert_eq!((r.end, r.end_dir), (point(300., 60.), -1.));
        let r = route(rect(300., 0.), 40., rect(0., 0.), 60., curved, &[]);
        assert_eq!((r.start.x, r.end.x), (300., 100.));
        let r = route(rect(0., 0.), 40., rect(20., 200.), 240., curved, &[]);
        assert_eq!((r.start_dir, r.end_dir), (1., 1.));
        assert!(r.line.iter().all(|p| p.x >= 100. - 0.01));
        assert_eq!(r.line.last(), Some(&point(120., 240.)));
    }

    #[test]
    fn routes_go_around_tables_in_the_way() {
        let (a, b) = (rect(0., 0.), rect(400., 0.));
        let wall = Rect {
            x: 200.,
            y: -40.,
            w: 100.,
            h: 160.,
        };
        let tables = [a, b, wall];
        let r = route(a, 40., b, 40., LineStyle::Step, &[a, b]);
        assert_eq!(r.line, vec![point(100., 40.), point(400., 40.)]);
        for style in [LineStyle::Step, LineStyle::SmoothStep, LineStyle::Curved] {
            let r = route(a, 40., b, 40., style, &tables);
            assert!(!crosses(&r.line, wall), "{style:?} goes around");
            assert!(!crosses(&r.line, a) && !crosses(&r.line, b));
            assert_eq!((r.line[0], *r.line.last().unwrap()), (r.start, r.end));
        }
        let r = route(a, 40., b, 40., LineStyle::Step, &tables);
        assert!(
            r.line
                .windows(2)
                .all(|w| w[0].x == w[1].x || w[0].y == w[1].y)
        );
        let r = route(a, 40., b, 40., LineStyle::Straight, &tables);
        assert!(crosses(&r.line, wall));
        let r = route(a, 40., a, 60., LineStyle::Step, &tables);
        assert!(r.line.iter().all(|p| p.x >= 100.));
        assert!(!crosses(&r.line, a));
    }

    #[test]
    fn minimap_round_trips() {
        let content = Rect {
            x: -100.,
            y: 50.,
            w: 1000.,
            h: 400.,
        };
        let map = MiniMap::new(content, 200., 120., 10.);
        let r = map.rect(content);
        assert!((r.w - 180.).abs() < 1e-3 && r.h <= 100.);
        assert!((r.x - 10.).abs() < 1e-3);
        let p = map.to_world(point(r.x + r.w, r.y + r.h));
        assert!((p.x - 900.).abs() < 1e-2 && (p.y - 450.).abs() < 1e-2);
        assert_eq!(column_at(10., 3), None);
        assert_eq!(column_at(HEADER + ROW * 1.5, 3), Some(1));
        assert_eq!(column_at(HEADER + ROW * 3.5, 3), None);
    }

    #[test]
    fn corners_round_and_labels_sit_halfway() {
        let line = [
            point(0., 0.),
            point(40., 0.),
            point(40., 40.),
            point(80., 40.),
        ];
        let round = round_corners(&line, 10.);
        assert!(round.len() > line.len());
        assert_eq!((round[0], *round.last().unwrap()), (line[0], line[3]));
        assert!(round[1].x >= MARKER);
        assert_eq!(midpoint(&line), Some(point(40., 20.)));
    }

    #[test]
    fn fit_centers_and_caps_at_full_size() {
        let (zoom, pan) = fit(rect(0., 0.), 1000., 800., 20., (0.1, 2.));
        assert_eq!(zoom, 1.);
        assert_eq!(pan, point(450., 360.));
        let big = Rect {
            x: 100.,
            y: 0.,
            w: 2000.,
            h: 400.,
        };
        let (zoom, pan) = fit(big, 1040., 800., 20., (0.1, 2.));
        assert_eq!(zoom, 0.5);
        // (1040 - 2000 * 0.5) / 2, less the content's left edge at 50%.
        assert_eq!(pan.x, 20. - 50.);
    }

    #[test]
    fn markers_by_cardinality() {
        let p = point(0., 0.);
        assert_eq!(marker(Cardinality::One, p, 1., 1.).lines.len(), 2);
        let m = marker(Cardinality::ZeroOrMany, p, -1., 1.);
        assert_eq!(m.lines.len(), 2);
        assert_eq!(m.circle.map(|c| c.0.x), Some(-17.));
    }
}
