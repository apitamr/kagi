/*!
 * The map as a page to print: a title, the view in a framed box (all the
 * window showed, its middle kept), a north arrow and, for geographic
 * features, a scale bar of the distance at the view's latitude; under it
 * a legend (one entry per kind of shape and colour drawn) and the credit.
 * Sized in points for a paper, written as SVG, PNG or a vector PDF.
 */

use gpui::{Hsla, SharedString, point};

use super::{MapPicture, globe::unproject};
use crate::components::{
    drawing::{Anchor, Drawing, Mark, Stroke, Subpath, Weight, text_width},
    shape_view::{DOT_RADIUS, FILL_ALPHA, LINE_WIDTH, ShapeViewPart},
};

/// The page's margin, in points (half an inch).
const MARGIN: f32 = 36.;
const TITLE_SIZE: f32 = 18.;
const TITLE_GAP: f32 = 12.;
/**
 * The band under the frame holding the legend and the credit: room for
 * two rows of the legend.
 */
const FOOTER: f32 = 34.;
const LEGEND_ROW: f32 = 14.;
const LABEL_SIZE: f32 = 9.;
const CREDIT_SIZE: f32 = 7.;
const INSET: f32 = 12.;
const SCALE_SHARE: f32 = 0.25;
const PANEL_ALPHA: f32 = 0.85;
/**
 * WGS 84's semi-major axis and eccentricity squared, for the length of a
 * degree of longitude.
 */
const WGS84_A: f64 = 6_378_137.;
const WGS84_E2: f64 = 0.006_694_379_990_14;

/// A paper size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Paper {
    /// ISO A4, 210 × 297 mm.
    #[default]
    A4,
    /// ISO A3, 297 × 420 mm.
    A3,
    /// US Letter, 8.5 × 11 in.
    Letter,
}

impl Paper {
    /// Every size, in the order a picker lists them.
    pub const ALL: [Self; 3] = [Self::A4, Self::A3, Self::Letter];

    /// Its name.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::A3 => "A3",
            Self::Letter => "Letter",
        }
    }

    /// Its width and height upright, in points.
    fn portrait(self) -> (f32, f32) {
        match self {
            Self::A4 => (595.28, 841.89),
            Self::A3 => (841.89, 1190.55),
            Self::Letter => (612., 792.),
        }
    }
}

/// Which way up the paper is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageOrientation {
    /// Wider than tall: most maps.
    #[default]
    Landscape,
    /// Taller than wide.
    Portrait,
}

impl PageOrientation {
    /// Both, in the order a picker lists them.
    pub const ALL: [Self; 2] = [Self::Landscape, Self::Portrait];

    /// Its name.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Landscape => "Landscape",
            Self::Portrait => "Portrait",
        }
    }
}

/// What a printed map says around it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapLayout {
    /// Its title, over the map.
    pub title: SharedString,
    /// The paper it is printed on.
    pub paper: Paper,
    /// Which way up the paper is.
    pub orientation: PageOrientation,
    /// What the features are (a table's column), heading the legend.
    pub subject: Option<SharedString>,
    /**
     * Credit for what lies under the features beyond the tiles' own (the
     * land's source), at the foot.
     */
    pub credit: Option<SharedString>,
}

impl MapLayout {
    /// The page's width and height in points.
    #[must_use]
    pub fn page_size(&self) -> (f32, f32) {
        let (width, height) = self.paper.portrait();
        match self.orientation {
            PageOrientation::Portrait => (width, height),
            PageOrientation::Landscape => (height, width),
        }
    }
}

/// A map laid out on a page (see [`MapPicture::layout`]), to write.
#[derive(Debug, Clone)]
pub struct MapPage(Drawing);

impl MapPage {
    /// The page's marks, for tests to measure.
    #[cfg(test)]
    pub(super) fn drawing(&self) -> &Drawing {
        &self.0
    }

    /// The page as SVG, in points.
    #[must_use]
    pub fn svg(&self) -> String {
        self.0.svg()
    }

    /**
     * The page as a PNG at `dpi` dots per inch.
     *
     * # Errors
     * When the page can't be rendered.
     */
    pub fn png(&self, dpi: f32) -> anyhow::Result<Vec<u8>> {
        self.0.png(dpi / 72.)
    }

    /**
     * The page as a one-page vector PDF, its fonts and tiles embedded.
     *
     * # Errors
     * A tile that can't be decoded.
     */
    pub fn pdf(&self) -> anyhow::Result<Vec<u8>> {
        self.0.pdf()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Point,
    Line,
    Area,
}

impl MapPicture {
    /// The map as it shows now, laid out on a page as `layout` says.
    #[must_use]
    pub fn layout(&self, layout: &MapLayout) -> MapPage {
        let scene = &self.scene;
        let (width, height) = layout.page_size();
        let mut page = Drawing::new(width, height);
        let marks = &mut page.marks;
        marks.push(Mark::Rect {
            origin: point(0., 0.),
            size: (width, height),
            fill: Some(scene.background),
            stroke: None,
        });
        marks.push(Mark::Text {
            at: point(MARGIN, MARGIN + TITLE_SIZE),
            size: TITLE_SIZE,
            anchor: Anchor::Start,
            weight: Weight::Bold,
            color: scene.ink,
            text: layout.title.to_string(),
        });
        let top = MARGIN + TITLE_SIZE + TITLE_GAP;
        let frame = (width - 2. * MARGIN, height - top - MARGIN - FOOTER);
        let mut inside = self.marks(frame);
        inside.extend(self.north_arrow(frame));
        inside.extend(self.scale_bar(frame));
        marks.push(Mark::Group {
            offset: point(MARGIN, top),
            clip: Some(frame),
            marks: inside,
        });
        marks.push(Mark::Rect {
            origin: point(MARGIN, top),
            size: frame,
            fill: None,
            stroke: Some(Stroke {
                color: scene.rule,
                width: 0.75,
                round: false,
            }),
        });
        let baseline = top + frame.1 + LEGEND_ROW;
        let credit = scene
            .credit
            .iter()
            .map(|c| c.text.as_ref())
            .chain(layout.credit.as_deref())
            .collect::<Vec<&str>>()
            .join(" · ");
        // The legend stops short of the credit, running onto a second row.
        let credit_width = text_width(&credit, CREDIT_SIZE, Weight::Regular);
        let limit = width - MARGIN - credit_width - 16.;
        self.legend(marks, layout.subject.as_ref(), (baseline, limit));
        if !credit.is_empty() {
            marks.push(Mark::Text {
                at: point(width - MARGIN, baseline),
                size: CREDIT_SIZE,
                anchor: Anchor::End,
                weight: Weight::Regular,
                color: scene.muted_ink,
                text: credit,
            });
        }
        MapPage(page)
    }

    fn north_arrow(&self, (width, _): (f32, f32)) -> Vec<Mark> {
        let scene = &self.scene;
        let (x, y) = (width - INSET - 12., INSET + 14.);
        let at = |dx: f32, dy: f32| point(x + dx, y + dy);
        vec![
            Mark::Dot {
                center: at(0., 0.),
                radius: 14.,
                fill: scene.background.opacity(PANEL_ALPHA),
            },
            Mark::Path {
                subpaths: vec![Subpath {
                    points: vec![at(0., -10.), at(5., 2.), at(0., -1.), at(-5., 2.)],
                    closed: true,
                }],
                fill: Some(scene.ink),
                stroke: None,
                even_odd: false,
            },
            Mark::Text {
                at: at(0., 10.),
                size: LABEL_SIZE - 1.,
                anchor: Anchor::Middle,
                weight: Weight::Bold,
                color: scene.ink,
                text: "N".into(),
            },
        ]
    }

    /**
     * A bar a round distance long at the view's middle latitude, in the
     * frame's bottom left corner; none when the features aren't
     * geographic, as their units' length isn't known.
     */
    fn scale_bar(&self, frame: (f32, f32)) -> Vec<Mark> {
        let scene = &self.scene;
        if !scene.geographic {
            return Vec::new();
        }
        let (view, _) = self.view_in(frame);
        let Some(per_point) = metres_per_point(view.scale, view.center.1) else {
            return Vec::new();
        };
        let (distance, label) = round_distance(per_point * f64::from(frame.0 * SCALE_SHARE));
        #[allow(clippy::cast_possible_truncation)] // A bar's points.
        let length = (distance / per_point) as f32;
        let (x, y) = (INSET + 8., frame.1 - INSET - 10.);
        let half = length / 2.;
        let piece = |start: f32, fill: Hsla| Mark::Rect {
            origin: point(x + start, y),
            size: (half, 4.),
            fill: Some(fill),
            stroke: Some(Stroke {
                color: scene.ink,
                width: 0.75,
                round: false,
            }),
        };
        let label_at = |dx: f32, text: String| Mark::Text {
            at: point(x + dx, y - 4.),
            size: LABEL_SIZE - 1.,
            anchor: Anchor::Middle,
            weight: Weight::Regular,
            color: scene.ink,
            text,
        };
        let label_width = text_width(&label, LABEL_SIZE - 1., Weight::Regular);
        vec![
            Mark::Rect {
                origin: point(INSET, y - 16.),
                size: (length + 16. + label_width / 2., 26.),
                fill: Some(scene.background.opacity(PANEL_ALPHA)),
                stroke: None,
            },
            piece(0., scene.ink),
            piece(half, scene.background),
            label_at(0., "0".into()),
            label_at(length, label),
        ]
    }

    /**
     * The legend on the footer's `baseline`, up to `limit` across:
     * `subject`, then a swatch and name for each kind of shape in each
     * colour drawn, an entry that would pass `limit` starting a row under
     * the first, after the subject.
     */
    fn legend(
        &self,
        marks: &mut Vec<Mark>,
        subject: Option<&SharedString>,
        (mut baseline, limit): (f32, f32),
    ) {
        let scene = &self.scene;
        let mut x = MARGIN;
        if let Some(subject) = subject {
            marks.push(Mark::Text {
                at: point(x, baseline),
                size: LABEL_SIZE,
                anchor: Anchor::Start,
                weight: Weight::Bold,
                color: scene.ink,
                text: subject.to_string(),
            });
            x += text_width(subject, LABEL_SIZE, Weight::Bold) + 16.;
        }
        let row_start = x;
        for (selected, color) in [(false, scene.color), (true, scene.selected_color)] {
            for kind in [Kind::Point, Kind::Line, Kind::Area] {
                let drawn = scene.features.iter().any(|f| {
                    scene.selected.contains(&f.id) == selected
                        && f.parts.iter().any(|p| kind_of(p) == kind)
                });
                if !drawn {
                    continue;
                }
                let name = kind.name(selected);
                let entry = 18. + text_width(name, LABEL_SIZE, Weight::Regular);
                if x > row_start && x + entry > limit {
                    x = row_start;
                    baseline += LEGEND_ROW;
                }
                let middle = point(x + 7., baseline - LABEL_SIZE / 3.);
                marks.push(swatch(kind, middle, color));
                marks.push(Mark::Text {
                    at: point(x + 18., baseline),
                    size: LABEL_SIZE,
                    anchor: Anchor::Start,
                    weight: Weight::Regular,
                    color: scene.ink,
                    text: name.into(),
                });
                x += entry + 14.;
            }
        }
    }
}

impl Kind {
    fn name(self, selected: bool) -> &'static str {
        let (plain, picked) = match self {
            Self::Point => ("Points", "Selected points"),
            Self::Line => ("Lines", "Selected lines"),
            Self::Area => ("Areas", "Selected areas"),
        };
        if selected { picked } else { plain }
    }
}

fn kind_of(part: &ShapeViewPart) -> Kind {
    match part {
        ShapeViewPart::Point(..) => Kind::Point,
        ShapeViewPart::Line(..) => Kind::Line,
        ShapeViewPart::Polygon(..) => Kind::Area,
    }
}

fn swatch(kind: Kind, middle: gpui::Point<f32>, color: Hsla) -> Mark {
    let at = |dx: f32, dy: f32| point(middle.x + dx, middle.y + dy);
    match kind {
        Kind::Point => Mark::Dot {
            center: middle,
            radius: DOT_RADIUS - 1.,
            fill: color,
        },
        Kind::Line => Mark::Path {
            subpaths: vec![Subpath {
                points: vec![at(-7., 3.), at(-2., -3.), at(2., 2.), at(7., -3.)],
                closed: false,
            }],
            fill: None,
            stroke: Some(Stroke {
                color,
                width: LINE_WIDTH,
                round: true,
            }),
            even_odd: false,
        },
        Kind::Area => Mark::Rect {
            origin: at(-7., -5.),
            size: (14., 10.),
            fill: Some(color.opacity(FILL_ALPHA)),
            stroke: Some(Stroke {
                color,
                width: LINE_WIDTH / 2.,
                round: false,
            }),
        },
    }
}

/**
 * Metres a point spans at the middle of a Web Mercator view of `scale`
 * points per degree centred at Mercator `y`: a degree of longitude's
 * length on WGS 84 at that latitude, over the points it takes.
 */
fn metres_per_point(scale: f64, y: f64) -> Option<f64> {
    let latitude = unproject((0., y)).1.to_radians();
    let parallel = WGS84_A * latitude.cos() / (1. - WGS84_E2 * latitude.sin().powi(2)).sqrt();
    let degree = parallel * std::f64::consts::PI / 180.;
    (scale > 0. && degree > 0.).then_some(degree / scale)
}

/**
 * The longest round distance (1, 2 or 5 times a power of ten metres) no
 * longer than `most` metres, and its label (`500 m`, `20 km`).
 */
fn round_distance(most: f64) -> (f64, String) {
    let power = 10_f64.powf(most.max(1.).log10().floor());
    let step = [5., 2., 1.]
        .into_iter()
        .map(|n| n * power)
        .find(|d| *d <= most)
        .unwrap_or(power);
    let label = if step >= 1000. {
        format!("{} km", step / 1000.)
    } else {
        format!("{step} m")
    };
    (step, label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_distances_are_one_two_or_five_of_a_power_of_ten() {
        assert_eq!(round_distance(740.), (500., "500 m".into()));
        assert_eq!(round_distance(2_400.), (2_000., "2 km".into()));
        assert_eq!(round_distance(1_000.), (1_000., "1 km".into()));
        assert_eq!(round_distance(99_999.), (50_000., "50 km".into()));
        assert_eq!(round_distance(0.3), (1., "1 m".into()));
    }

    #[test]
    fn a_degree_of_longitude_shrinks_towards_the_poles() {
        let equator = metres_per_point(1., 0.).unwrap();
        assert!((equator - 111_319.49).abs() < 0.1, "{equator}");
        let y = super::super::globe::project((0., 60.)).1;
        let north = metres_per_point(1., y).unwrap();
        assert!((north - 55_799.98).abs() < 1., "{north}");
        assert!(metres_per_point(0., 0.).is_none());
    }

    #[test]
    fn landscape_pages_lie_on_their_side() {
        let layout = MapLayout {
            paper: Paper::Letter,
            ..MapLayout::default()
        };
        assert_eq!(layout.page_size(), (792., 612.));
        let upright = MapLayout {
            orientation: PageOrientation::Portrait,
            ..layout
        };
        assert_eq!(upright.page_size(), (612., 792.));
    }
}
