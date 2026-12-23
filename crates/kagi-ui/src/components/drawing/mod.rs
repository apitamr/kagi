/*!
 * A picture as a list of marks, written as SVG (and from it a PNG) or as a vector PDF.
 * No GPUI windows: it can run on a background thread.
 */

mod pdf;
mod svg;

use std::sync::{Arc, OnceLock};

use gpui::{Hsla, Image, Point};

use crate::assets::FONTS;

/// How a path or rectangle's edge is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Stroke {
    pub color: Hsla,
    pub width: f32,
    /// Round joins and ends (lines), else mitred and cut (frames).
    pub round: bool,
}

/// Where a text's `at` is along it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Anchor {
    Start,
    Middle,
    End,
}

/// A bundled face of `JetBrains` Mono (ordered, so a PDF writes its fonts in a stable order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Weight {
    Regular,
    Bold,
}

impl Weight {
    /// The face, parsed once; `None` if the bundled file didn't parse.
    fn face(self) -> Option<&'static ttf_parser::Face<'static>> {
        static FACES: OnceLock<[Option<ttf_parser::Face<'static>>; 2]> = OnceLock::new();
        let faces = FACES.get_or_init(|| {
            [Self::Regular, Self::Bold].map(|w| ttf_parser::Face::parse(w.font(), 0).ok())
        });
        faces[usize::from(self == Self::Bold)].as_ref()
    }

    fn resource(self) -> pdf_writer::Name<'static> {
        match self {
            Self::Regular => pdf_writer::Name(b"F0"),
            Self::Bold => pdf_writer::Name(b"F1"),
        }
    }

    fn postscript(self) -> pdf_writer::Name<'static> {
        match self {
            Self::Regular => pdf_writer::Name(b"JetBrainsMono-Regular"),
            Self::Bold => pdf_writer::Name(b"JetBrainsMono-Bold"),
        }
    }

    fn font(self) -> &'static [u8] {
        match self {
            Self::Regular => FONTS[0],
            Self::Bold => FONTS[4],
        }
    }
}

/// A run of points, closed back to its first when `closed`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Subpath {
    pub points: Vec<Point<f32>>,
    pub closed: bool,
}

/// One thing drawn, in pixels (points on a page) from the top left.
#[derive(Debug, Clone)]
pub(crate) enum Mark {
    Rect {
        origin: Point<f32>,
        size: (f32, f32),
        fill: Option<Hsla>,
        stroke: Option<Stroke>,
    },
    Path {
        subpaths: Vec<Subpath>,
        fill: Option<Hsla>,
        stroke: Option<Stroke>,
        /// Filled even-odd, so a ring inside another is a hole.
        even_odd: bool,
    },
    Dot {
        center: Point<f32>,
        radius: f32,
        fill: Hsla,
    },
    /// One line of text, `at` on its baseline.
    Text {
        at: Point<f32>,
        size: f32,
        anchor: Anchor,
        weight: Weight,
        color: Hsla,
        text: String,
    },
    /// An image (PNG, JPEG or WebP) stretched over a box.
    Image {
        origin: Point<f32>,
        size: (f32, f32),
        image: Arc<Image>,
    },
    /// Marks moved by `offset`, cut to `clip` (a size from the offset) when given.
    Group {
        offset: Point<f32>,
        clip: Option<(f32, f32)>,
        marks: Vec<Mark>,
    },
}

/// A picture of `width` × `height` and the marks on it, first drawn first.
#[derive(Debug, Clone, Default)]
pub(crate) struct Drawing {
    pub width: f32,
    pub height: f32,
    pub marks: Vec<Mark>,
}

impl Drawing {
    /// An empty picture of `width` × `height`.
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            marks: Vec::new(),
        }
    }

    /// The picture as SVG.
    pub fn svg(&self) -> String {
        svg::write(self)
    }

    /// The picture as a PNG `scale` times its size.
    pub fn png(&self, scale: f32) -> anyhow::Result<Vec<u8>> {
        super::svg::svg_to_png(&self.svg(), scale)
    }

    /**
     * The picture as a one-page PDF, its size in points.
     *
     * # Errors
     * An image that can't be decoded.
     */
    pub fn pdf(&self) -> anyhow::Result<Vec<u8>> {
        pdf::write(self)
    }
}

/// How wide `text` is at `size` in `weight`, as both writers lay it out.
#[allow(clippy::cast_precision_loss)] // Font units are small.
pub(crate) fn text_width(text: &str, size: f32, weight: Weight) -> f32 {
    let Some(face) = weight.face() else {
        return 0.;
    };
    let units = f32::from(face.units_per_em());
    let advance: u32 = text
        .chars()
        .map(|ch| {
            face.glyph_index(ch)
                .and_then(|glyph| face.glyph_hor_advance(glyph))
                .map_or(0, u32::from)
        })
        .sum();
    advance as f32 * size / units
}

#[cfg(test)]
mod tests;
