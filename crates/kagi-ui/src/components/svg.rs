/*!
 * Writing SVG and rendering it: what the ERD, the map and exported rows
 * share. Text escaped, colours as CSS, path data, and a PNG drawn with the
 * bundled fonts. No GPUI windows: it can run on a background thread.
 */

use std::{
    fmt::Write as _,
    sync::{Arc, OnceLock},
};

use gpui::{Hsla, Point, Rgba};

use crate::assets::FONTS;

/// `text` safe inside an SVG element or attribute, on one line.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' | '\r' | '\t' => out.push(' '),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

/// `color`'s red, green and blue, each 0–1 (its opacity dropped).
pub(crate) fn rgb(color: Hsla) -> [f32; 3] {
    let rgba = Rgba::from(color);
    [rgba.r, rgba.g, rgba.b].map(|c| c.clamp(0., 1.))
}

/// `color` as CSS `#rrggbb` (its opacity dropped).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0–255.
pub(crate) fn css(color: Hsla) -> String {
    let [r, g, b] = rgb(color).map(|c| (c * 255.).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/**
 * `name="#rrggbb"` for `color`, plus `name-opacity` when it isn't
 * opaque: an SVG fill or stroke.
 */
pub(crate) fn paint(name: &str, color: Hsla) -> String {
    let mut out = format!(r#"{name}="{}""#, css(color));
    if color.a < 0.999 {
        let _ = write!(out, r#" {name}-opacity="{:.3}""#, color.a);
    }
    out
}

/**
 * `points` as path data (`M x y L x y …`, closed with `Z` when `close`),
 * to a tenth of a pixel.
 */
pub(crate) fn path_data(points: &[Point<f32>], close: bool) -> String {
    let mut d = String::new();
    for (n, p) in points.iter().enumerate() {
        let _ = write!(
            d,
            "{}{:.1} {:.1} ",
            if n == 0 { 'M' } else { 'L' },
            p.x,
            p.y
        );
    }
    if close {
        d.push('Z');
    }
    d
}

/**
 * Renders `svg` to a PNG `scale` times its size (2 for a sharp picture
 * on a high-density screen), with the bundled fonts, so it looks the same
 * on any machine. No GPUI: it can run on a background thread.
 *
 * # Errors
 * When `svg` doesn't parse or the picture would be too large to hold.
 */
pub fn svg_to_png(svg: &str, scale: f32) -> anyhow::Result<Vec<u8>> {
    use anyhow::Context as _;
    use resvg::{tiny_skia, usvg};

    // The fonts are read once, then shared by every picture.
    static FONT_DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fonts = FONT_DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        for font in FONTS {
            db.load_font_data(font.to_vec());
        }
        Arc::new(db)
    });
    let options = usvg::Options {
        fontdb: fonts.clone(),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(svg, &options)?;
    let size = tree
        .size()
        .to_int_size()
        .scale_by(scale)
        .context("invalid picture scale")?;
    let mut pixmap =
        tiny_skia::Pixmap::new(size.width(), size.height()).context("picture too large")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap.encode_png()?)
}
