/*!
 * The map as a picture: its [`Scene`] as the window shows it now, written as
 * SVG or rendered to a PNG. A [`MapPicture`] is taken on the UI thread (cheap:
 * shared values) and drawn wherever the caller likes.
 */

use gpui::{App, Hsla, Point, point};

use super::{ShapeMap, View, outlines::land_subpaths, scene::Scene};
use crate::components::{
    drawing::{Anchor, Drawing, Mark, Stroke, Subpath, Weight},
    shape_view::{DOT_RADIUS, FILL_ALPHA, LINE_WIDTH, ShapeViewPart, placed},
};

const CREDIT_SIZE: f32 = 10.;

/**
 * The map's view as it shows now, to draw as SVG or PNG off the UI
 * thread (see [`ShapeMap::picture`]).
 */
#[derive(Clone)]
pub struct MapPicture {
    pub(super) scene: Scene,
    pub(super) view: View,
    pub(super) size: (f32, f32),
}

impl ShapeMap {
    /**
     * The view as it shows now, as a picture to draw; `None` before the
     * map has been drawn.
     */
    #[must_use]
    pub fn picture(&self, cx: &App) -> Option<MapPicture> {
        let size = self.size()?;
        let view = self.view_now(size.0, size.1)?;
        Some(MapPicture {
            scene: self.scene(cx),
            view,
            size,
        })
    }
}

impl MapPicture {
    /// The picture as SVG, at the map's size on screen.
    #[must_use]
    pub fn svg(&self) -> String {
        self.drawing().svg()
    }

    /**
     * The picture as a PNG `scale` times its size.
     *
     * # Errors
     * When the picture can't be rendered.
     */
    pub fn png(&self, scale: f32) -> anyhow::Result<Vec<u8>> {
        self.drawing().png(scale)
    }

    fn drawing(&self) -> Drawing {
        let (width, height) = self.size;
        let mut drawing = Drawing::new(width, height);
        drawing.marks = self.marks((width, height));
        if let Some(credit) = &self.scene.credit {
            drawing.marks.push(Mark::Text {
                at: point(width - 4., height - 4.),
                size: CREDIT_SIZE,
                anchor: Anchor::End,
                weight: Weight::Regular,
                color: credit.color,
                text: credit.text.to_string(),
            });
        }
        drawing
    }

    /**
     * The view drawn in a `frame` (width, height): the middle kept, the
     * scale changed so all the window showed still shows; and that change.
     */
    pub(super) fn view_in(&self, (width, height): (f32, f32)) -> (View, f32) {
        let (w, h) = self.size;
        let stretch = (width / w).min(height / h);
        let view = View {
            scale: self.view.scale * f64::from(stretch),
            center: self.view.center,
        };
        (view, stretch)
    }

    /// Everything but the credit, drawn in `frame` from its corner.
    pub(super) fn marks(&self, frame: (f32, f32)) -> Vec<Mark> {
        let scene = &self.scene;
        let (width, height) = frame;
        let (view, stretch) = self.view_in(frame);
        let fit = ShapeMap::fit_at(view, width, height);
        let at = |c: (f64, f64)| fit.place(c);
        let mut marks = vec![Mark::Rect {
            origin: point(0., 0.),
            size: frame,
            fill: Some(scene.background),
            stroke: None,
        }];
        if let Some((outlines, (land, edge))) = &scene.land {
            let (fills, edges) = land_subpaths(&outlines.0, &fit.shown(width, height), &at);
            marks.push(Mark::Path {
                subpaths: fills,
                fill: Some(*land),
                stroke: None,
                even_odd: true,
            });
            marks.push(Mark::Path {
                subpaths: edges,
                fill: None,
                stroke: Some(Stroke {
                    color: *edge,
                    width: 1.,
                    round: false,
                }),
                even_odd: false,
            });
        }
        /*
         * Tiles were placed for the window: moved and stretched as the
         * view was.
         */
        let (w, h) = self.size;
        let moved = |x: f32, y: f32| {
            point(
                (x - w / 2.) * stretch + width / 2.,
                (y - h / 2.) * stretch + height / 2.,
            )
        };
        for ([left, top, right, bottom], image) in &scene.tiles {
            let origin = moved(*left, *top);
            let end = moved(*right + 1., *bottom + 1.);
            marks.push(Mark::Image {
                origin,
                size: (end.x - origin.x, end.y - origin.y),
                image: image.clone(),
            });
        }
        if let Some(dim) = scene.dim {
            marks.push(Mark::Rect {
                origin: point(0., 0.),
                size: frame,
                fill: Some(dim),
                stroke: None,
            });
        }
        for (feature, color, weight) in scene.drawn() {
            for part in feature.parts.iter() {
                part_marks(&mut marks, part, &at, color, weight);
            }
        }
        marks
    }
}

fn part_marks(
    marks: &mut Vec<Mark>,
    part: &ShapeViewPart,
    at: &dyn Fn((f64, f64)) -> Point<f32>,
    color: Hsla,
    weight: f32,
) {
    let radius = DOT_RADIUS * weight;
    let dot = |center| Mark::Dot {
        center,
        radius,
        fill: color,
    };
    let stroke = Some(Stroke {
        color,
        width: LINE_WIDTH * weight,
        round: true,
    });
    match part {
        ShapeViewPart::Point(x, y) if x.is_finite() && y.is_finite() => {
            marks.push(dot(at((*x, *y))));
        }
        ShapeViewPart::Point(..) => {}
        ShapeViewPart::Line(coords) => {
            let line = placed(coords, at);
            match line.as_slice() {
                [] => {}
                [only] => marks.push(dot(*only)),
                _ => marks.push(Mark::Path {
                    subpaths: vec![Subpath {
                        points: line,
                        closed: false,
                    }],
                    fill: None,
                    stroke,
                    even_odd: false,
                }),
            }
        }
        ShapeViewPart::Polygon(rings) => {
            let subpaths: Vec<Subpath> = rings
                .iter()
                .map(|ring| placed(ring, at))
                .filter(|ring| ring.len() >= 3)
                .map(|points| Subpath {
                    points,
                    closed: true,
                })
                .collect();
            if !subpaths.is_empty() {
                marks.push(Mark::Path {
                    subpaths,
                    fill: Some(color.opacity(FILL_ALPHA)),
                    stroke,
                    even_odd: true,
                });
            }
        }
    }
}
