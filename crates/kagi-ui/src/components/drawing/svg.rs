//! A [`Drawing`] as SVG, which the PNG is rendered from.

use std::fmt::Write as _;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use gpui::Hsla;

use super::{Anchor, Drawing, Mark, Stroke, Subpath, Weight};
use crate::components::svg::{escape, paint, path_data};

pub(super) fn write(drawing: &Drawing) -> String {
    let (width, height) = (drawing.width, drawing.height);
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">
"#
    );
    let mut clips = 0;
    for mark in &drawing.marks {
        write_mark(&mut out, mark, &mut clips);
    }
    out.push_str("</svg>\n");
    out
}

fn write_mark(out: &mut String, mark: &Mark, clips: &mut usize) {
    match mark {
        Mark::Rect {
            origin,
            size,
            fill,
            stroke,
        } => {
            let _ = writeln!(
                out,
                r#"<rect x="{}" y="{}" width="{}" height="{}" {}/>"#,
                origin.x,
                origin.y,
                size.0,
                size.1,
                paints(*fill, *stroke)
            );
        }
        Mark::Path {
            subpaths,
            fill,
            stroke,
            even_odd,
        } => {
            let d = data(subpaths);
            if d.is_empty() {
                return;
            }
            let rule = if *even_odd {
                r#" fill-rule="evenodd""#
            } else {
                ""
            };
            let _ = writeln!(out, r#"<path d="{d}"{rule} {}/>"#, paints(*fill, *stroke));
        }
        Mark::Dot {
            center,
            radius,
            fill,
        } => {
            let _ = writeln!(
                out,
                r#"<circle cx="{:.1}" cy="{:.1}" r="{radius}" {}/>"#,
                center.x,
                center.y,
                paint("fill", *fill)
            );
        }
        Mark::Text {
            at,
            size,
            anchor,
            weight,
            color,
            text,
        } => write_text(out, *at, *size, (*anchor, *weight), *color, text),
        Mark::Image {
            origin,
            size,
            image,
        } => {
            let mime = match image.format {
                gpui::ImageFormat::Png => "png",
                gpui::ImageFormat::Jpeg => "jpeg",
                gpui::ImageFormat::Webp => "webp",
                _ => return,
            };
            let _ = writeln!(
                out,
                r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" href="data:image/{mime};base64,{}"/>"#,
                origin.x,
                origin.y,
                size.0,
                size.1,
                BASE64.encode(&image.bytes)
            );
        }
        Mark::Group {
            offset,
            clip,
            marks,
        } => {
            let _ = write!(
                out,
                r#"<g transform="translate({} {})""#,
                offset.x, offset.y
            );
            if let Some((width, height)) = clip {
                *clips += 1;
                let _ = write!(
                    out,
                    r#" clip-path="url(#clip{clips})"><clipPath id="clip{clips}"><rect width="{width}" height="{height}"/></clipPath"#
                );
            }
            out.push_str(">\n");
            for mark in marks {
                write_mark(out, mark, clips);
            }
            out.push_str("</g>\n");
        }
    }
}

fn write_text(
    out: &mut String,
    at: gpui::Point<f32>,
    size: f32,
    (anchor, weight): (Anchor, Weight),
    color: Hsla,
    text: &str,
) {
    let anchor = match anchor {
        Anchor::Start => "start",
        Anchor::Middle => "middle",
        Anchor::End => "end",
    };
    let weight = match weight {
        Weight::Regular => "",
        Weight::Bold => r#" font-weight="bold""#,
    };
    let _ = writeln!(
        out,
        r#"<text x="{}" y="{}" font-family="JetBrains Mono, monospace" font-size="{size}"{weight} text-anchor="{anchor}" {}>{}</text>"#,
        at.x,
        at.y,
        paint("fill", color),
        escape(text)
    );
}

/// A fill and an edge as SVG attributes; `fill="none"` without a fill.
fn paints(fill: Option<Hsla>, stroke: Option<Stroke>) -> String {
    let mut out = fill.map_or_else(|| r#"fill="none""#.to_owned(), |c| paint("fill", c));
    if let Some(stroke) = stroke {
        let _ = write!(
            out,
            r#" stroke-width="{}" {}"#,
            stroke.width,
            paint("stroke", stroke.color)
        );
        if stroke.round {
            out.push_str(r#" stroke-linejoin="round" stroke-linecap="round""#);
        }
    }
    out
}

fn data(subpaths: &[Subpath]) -> String {
    subpaths
        .iter()
        .filter(|s| !s.points.is_empty())
        .map(|s| path_data(&s.points, s.closed))
        .collect::<Vec<_>>()
        .join(" ")
}
