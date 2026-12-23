/*!
 * Color helpers.
 *
 * The palette is authored in OKLCH, like shadcn/ui's CSS variables, so the
 * values can be copied from the web design system verbatim. GPUI works in
 * [`Hsla`], so we convert once when a theme is built.
 */

use gpui::{Hsla, Rgba};

/**
 * Converts an OKLCH color (as written in CSS: `oklch(l c h / alpha)`) to [`Hsla`].
 *
 * `l` is in `0.0..=1.0`, `c` is chroma, `h` is the hue in degrees.
 * Out-of-gamut results are clamped to sRGB.
 */
#[must_use]
#[allow(clippy::many_single_char_names)] // Mirrors the reference formulas.
pub fn oklch(l: f32, c: f32, h: f32, alpha: f32) -> Hsla {
    let h = h.to_radians();
    let (a, b) = (c * h.cos(), c * h.sin());

    // OKLab -> LMS (cube-rooted)
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_.powi(3), m_.powi(3), s_.powi(3));

    // LMS -> linear sRGB
    let r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
    let g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
    let b = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;

    Rgba {
        r: linear_to_srgb(r),
        g: linear_to_srgb(g),
        b: linear_to_srgb(b),
        a: alpha,
    }
    .into()
}

/// Shorthand for an opaque, achromatic OKLCH color (`oklch(l 0 0)`).
#[must_use]
pub fn gray(l: f32) -> Hsla {
    oklch(l, 0.0, 0.0, 1.0)
}

/// An opaque color written as `0xRRGGBB`, as terminal themes give them.
#[must_use]
pub(crate) fn hex(rgb: u32) -> Hsla {
    gpui::rgb(rgb).into()
}

/// `a` moved toward `b` by `t` (0 is `a`, 1 is `b`), in sRGB.
#[must_use]
pub(crate) fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    Rgba {
        r: lerp(a.r, b.r),
        g: lerp(a.g, b.g),
        b: lerp(a.b, b.b),
        a: lerp(a.a, b.a),
    }
    .into()
}

/// The WCAG contrast ratio of two opaque colors, from 1 to 21.
#[must_use]
pub(crate) fn contrast(a: Hsla, b: Hsla) -> f32 {
    let luminance = |color: Hsla| {
        let Rgba { r, g, b, .. } = Rgba::from(color);
        let linear = |x: f32| {
            if x <= 0.040_45 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn linear_to_srgb(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_rgb8(color: Hsla) -> [u8; 3] {
        let rgba = Rgba::from(color);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        [rgba.r, rgba.g, rgba.b].map(|c| (c * 255.0).round() as u8)
    }

    #[test]
    fn endpoints_are_black_and_white() {
        assert_eq!(to_rgb8(gray(0.0)), [0, 0, 0]);
        assert_eq!(to_rgb8(gray(1.0)), [255, 255, 255]);
    }

    #[test]
    fn matches_tailwind_neutral_scale() {
        // Tailwind v4 neutral-950 / neutral-200 (#0a0a0a / #e5e5e5).
        assert_eq!(to_rgb8(gray(0.145)), [10, 10, 10]);
        assert_eq!(to_rgb8(gray(0.922)), [229, 229, 229]);
    }

    #[test]
    fn chromatic_red_is_reddish() {
        let [r, g, b] = to_rgb8(oklch(0.577, 0.245, 27.325, 1.0));
        assert!(r > 200 && g < 60 && b < 60, "got {r},{g},{b}");
    }

    #[test]
    fn preserves_alpha() {
        assert!((oklch(1.0, 0.0, 0.0, 0.1).a - 0.1).abs() < f32::EPSILON);
    }
}
