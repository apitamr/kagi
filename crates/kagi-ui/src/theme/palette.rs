/*!
 * The palettes a theme is built from: a base (the grays, maybe tinted) and
 * an accent (the color of primary actions, checked controls and the focus
 * ring), both from shadcn/ui and both defined for light and dark, so every
 * pair reads in either mode.
 */

use gpui::Hsla;

use super::{
    ThemeMode,
    color::{gray, oklch},
};

/// The grays of every surface, text and border: shadcn/ui's base colors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BaseColor {
    /// Pure gray.
    #[default]
    Neutral,
    /// Gray with a hint of blue-violet.
    Zinc,
    /// Blue-gray.
    Slate,
    /// Warm, brownish gray.
    Stone,
    /// Gray with a hint of blue.
    Gray,
}

impl BaseColor {
    /// Every base, in picker order.
    pub const ALL: [Self; 5] = [
        Self::Neutral,
        Self::Zinc,
        Self::Slate,
        Self::Stone,
        Self::Gray,
    ];

    /// The base's name in pickers.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Neutral => "Neutral",
            Self::Zinc => "Zinc",
            Self::Slate => "Slate",
            Self::Stone => "Stone",
            Self::Gray => "Gray",
        }
    }

    /// The base named `name` (see [`Self::name`]), if any.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|base| base.name() == name)
    }

    /// A color that shows the base's tint in a swatch.
    #[must_use]
    pub fn swatch(self, mode: ThemeMode) -> Hsla {
        self.tones(mode).muted_foreground
    }

    /// The base's tones in `mode`.
    pub(super) fn tones(self, mode: ThemeMode) -> Tones {
        let t = self.stops(mode).map(|(l, c, h)| oklch(l, c, h, 1.0));
        match mode {
            // Ink, primary, subtle, muted text, border, ring.
            ThemeMode::Light => Tones {
                background: gray(1.0),
                foreground: t[0],
                surface: gray(1.0),
                primary: t[1],
                primary_foreground: gray(0.985),
                subtle: t[2],
                subtle_foreground: t[1],
                muted_foreground: t[3],
                border: t[4],
                input: t[4],
                ring: t[5],
            },
            // Background, surface, primary, subtle, muted text, ring.
            ThemeMode::Dark => Tones {
                background: t[0],
                foreground: gray(0.985),
                surface: t[1],
                primary: t[2],
                primary_foreground: t[1],
                subtle: t[3],
                subtle_foreground: gray(0.985),
                muted_foreground: t[4],
                border: oklch(1.0, 0.0, 0.0, 0.10),
                input: oklch(1.0, 0.0, 0.0, 0.15),
                ring: t[5],
            },
        }
    }

    /**
     * The six OKLCH tones (lightness, chroma, hue) that vary by base, as
     * [`Self::tones`] reads them for `mode`; shadcn/ui's values.
     */
    fn stops(self, mode: ThemeMode) -> [(f32, f32, f32); 6] {
        match (self, mode) {
            (Self::Neutral, ThemeMode::Light) => [
                (0.145, 0.0, 0.0),
                (0.205, 0.0, 0.0),
                (0.97, 0.0, 0.0),
                (0.556, 0.0, 0.0),
                (0.922, 0.0, 0.0),
                (0.708, 0.0, 0.0),
            ],
            (Self::Neutral, ThemeMode::Dark) => [
                (0.145, 0.0, 0.0),
                (0.205, 0.0, 0.0),
                (0.922, 0.0, 0.0),
                (0.269, 0.0, 0.0),
                (0.708, 0.0, 0.0),
                (0.556, 0.0, 0.0),
            ],
            (Self::Zinc, ThemeMode::Light) => [
                (0.141, 0.005, 285.823),
                (0.21, 0.006, 285.885),
                (0.967, 0.001, 286.375),
                (0.552, 0.016, 285.938),
                (0.92, 0.004, 286.32),
                (0.705, 0.015, 286.067),
            ],
            (Self::Zinc, ThemeMode::Dark) => [
                (0.141, 0.005, 285.823),
                (0.21, 0.006, 285.885),
                (0.92, 0.004, 286.32),
                (0.274, 0.006, 286.033),
                (0.705, 0.015, 286.067),
                (0.552, 0.016, 285.938),
            ],
            (Self::Slate, ThemeMode::Light) => [
                (0.129, 0.042, 264.695),
                (0.208, 0.042, 265.755),
                (0.968, 0.007, 247.896),
                (0.554, 0.046, 257.417),
                (0.929, 0.013, 255.508),
                (0.704, 0.04, 256.788),
            ],
            (Self::Slate, ThemeMode::Dark) => [
                (0.129, 0.042, 264.695),
                (0.208, 0.042, 265.755),
                (0.929, 0.013, 255.508),
                (0.279, 0.041, 260.031),
                (0.704, 0.04, 256.788),
                (0.551, 0.027, 264.364),
            ],
            (Self::Stone, ThemeMode::Light) => [
                (0.147, 0.004, 49.25),
                (0.216, 0.006, 56.043),
                (0.97, 0.001, 106.424),
                (0.553, 0.013, 58.071),
                (0.923, 0.003, 48.717),
                (0.709, 0.01, 56.259),
            ],
            (Self::Stone, ThemeMode::Dark) => [
                (0.147, 0.004, 49.25),
                (0.216, 0.006, 56.043),
                (0.923, 0.003, 48.717),
                (0.268, 0.007, 34.298),
                (0.709, 0.01, 56.259),
                (0.553, 0.013, 58.071),
            ],
            (Self::Gray, ThemeMode::Light) => [
                (0.13, 0.028, 261.692),
                (0.21, 0.034, 264.665),
                (0.967, 0.003, 264.542),
                (0.551, 0.027, 264.364),
                (0.928, 0.006, 264.531),
                (0.707, 0.022, 261.325),
            ],
            (Self::Gray, ThemeMode::Dark) => [
                (0.13, 0.028, 261.692),
                (0.21, 0.034, 264.665),
                (0.928, 0.006, 264.531),
                (0.278, 0.033, 256.848),
                (0.707, 0.022, 261.325),
                (0.551, 0.027, 264.364),
            ],
        }
    }
}

/// The tones of a base in one mode, before they fill the shadcn/ui slots.
pub(super) struct Tones {
    pub background: Hsla,
    pub foreground: Hsla,
    /// Cards and popovers.
    pub surface: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    /// Secondary, muted and accent backgrounds.
    pub subtle: Hsla,
    pub subtle_foreground: Hsla,
    pub muted_foreground: Hsla,
    pub border: Hsla,
    pub input: Hsla,
    pub ring: Hsla,
}

/// What an accent sets in a theme.
pub(super) struct AccentTones {
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub ring: Hsla,
}

/// The color of primary buttons, checked controls and the focus ring.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AccentColor {
    /// The base's own ink: near black in light mode, near white in dark.
    #[default]
    Default,
    /// Blue.
    Blue,
    /// Green.
    Green,
    /// Rose.
    Rose,
    /// Orange.
    Orange,
    /// Violet.
    Violet,
    /// Yellow.
    Yellow,
}

impl AccentColor {
    /// Every accent, in picker order.
    pub const ALL: [Self; 7] = [
        Self::Default,
        Self::Blue,
        Self::Green,
        Self::Rose,
        Self::Orange,
        Self::Violet,
        Self::Yellow,
    ];

    /// The accent's name in pickers.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Blue => "Blue",
            Self::Green => "Green",
            Self::Rose => "Rose",
            Self::Orange => "Orange",
            Self::Violet => "Violet",
            Self::Yellow => "Yellow",
        }
    }

    /// The accent named `name` (see [`Self::name`]), if any.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|accent| accent.name() == name)
    }

    /// The accent's color over a `base` in `mode`, for a swatch.
    #[must_use]
    pub fn swatch(self, base: BaseColor, mode: ThemeMode) -> Hsla {
        self.colors(&base.tones(mode), mode).primary
    }

    /**
     * The accent over a base's `tones` in `mode`: Default keeps the
     * base's own ink and ring; a colored accent also rings what has focus,
     * as the base's gray ring suits only its own ink.
     */
    pub(super) fn colors(self, tones: &Tones, mode: ThemeMode) -> AccentTones {
        match self.own(mode) {
            None => AccentTones {
                primary: tones.primary,
                primary_foreground: tones.primary_foreground,
                ring: tones.ring,
            },
            Some((primary, primary_foreground)) => AccentTones {
                primary,
                primary_foreground,
                ring: primary,
            },
        }
    }

    /**
     * The accent's own color and the text on it in `mode` (Tailwind's 600
     * in light, 500 in dark, with dark text on the bright ones); `None` for
     * Default.
     */
    fn own(self, mode: ThemeMode) -> Option<(Hsla, Hsla)> {
        let white = gray(0.985);
        let (primary, text) = match (self, mode) {
            (Self::Default, _) => return None,
            (Self::Blue, _) => (oklch(0.546, 0.245, 262.881, 1.0), white),
            (Self::Green, ThemeMode::Light) => (oklch(0.627, 0.194, 149.214, 1.0), white),
            (Self::Green, ThemeMode::Dark) => (
                oklch(0.723, 0.219, 149.579, 1.0),
                oklch(0.266, 0.065, 152.934, 1.0),
            ),
            (Self::Rose, ThemeMode::Light) => (oklch(0.586, 0.253, 17.585, 1.0), white),
            (Self::Rose, ThemeMode::Dark) => (oklch(0.645, 0.246, 16.439, 1.0), white),
            (Self::Orange, ThemeMode::Light) => (oklch(0.646, 0.222, 41.116, 1.0), white),
            (Self::Orange, ThemeMode::Dark) => (
                oklch(0.705, 0.213, 47.604, 1.0),
                oklch(0.266, 0.079, 36.259, 1.0),
            ),
            (Self::Violet, ThemeMode::Light) => (oklch(0.541, 0.281, 293.009, 1.0), white),
            (Self::Violet, ThemeMode::Dark) => (oklch(0.606, 0.25, 292.717, 1.0), white),
            (Self::Yellow, ThemeMode::Light) => (
                oklch(0.852, 0.199, 91.936, 1.0),
                oklch(0.421, 0.095, 57.708, 1.0),
            ),
            (Self::Yellow, ThemeMode::Dark) => (
                oklch(0.795, 0.184, 86.047, 1.0),
                oklch(0.286, 0.066, 53.813, 1.0),
            ),
        };
        Some((primary, text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeColors, color::contrast};

    #[test]
    fn the_defaults_are_the_neutral_theme() {
        let light = ThemeColors::light();
        assert_eq!(light.background, gray(1.0));
        assert_eq!(light.primary, gray(0.205));
        assert_eq!(light.ring, gray(0.708));
        assert_eq!(light.secondary_foreground, gray(0.205));
        let dark = ThemeColors::dark();
        assert_eq!(dark.card, gray(0.205));
        assert_eq!(dark.primary, gray(0.922));
        assert_eq!(dark.primary_foreground, gray(0.205));
        assert_eq!(dark.border, oklch(1.0, 0.0, 0.0, 0.10));
        assert_eq!(dark.accent_foreground, gray(0.985));
    }

    #[test]
    fn every_pair_reads_in_both_modes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for base in BaseColor::ALL {
                for accent in AccentColor::ALL {
                    let c = ThemeColors::new(mode, base, accent);
                    let pair = format!("{mode:?} {base:?} {accent:?}");
                    assert!(contrast(c.foreground, c.background) > 12.0, "{pair}");
                    assert!(contrast(c.muted_foreground, c.background) > 3.0, "{pair}");
                    assert!(contrast(c.primary_foreground, c.primary) > 3.0, "{pair}");
                    assert_ne!(c.element_hover, c.background, "{pair}");
                    assert_ne!(c.element_selected, c.element_hover, "{pair}");
                }
            }
        }
    }

    #[test]
    fn an_accent_colors_primary_and_ring_only() {
        let base = ThemeColors::new(ThemeMode::Light, BaseColor::Slate, AccentColor::Default);
        let blue = ThemeColors::new(ThemeMode::Light, BaseColor::Slate, AccentColor::Blue);
        assert_ne!(blue.primary, base.primary);
        assert_eq!(blue.ring, blue.primary);
        assert_eq!(blue.background, base.background);
        assert_eq!(blue.muted, base.muted);
        assert_eq!(blue.border, base.border);
        assert_eq!(
            AccentColor::Blue.swatch(BaseColor::Slate, ThemeMode::Light),
            blue.primary
        );
        assert_eq!(
            AccentColor::Default.swatch(BaseColor::Slate, ThemeMode::Light),
            base.primary
        );
    }

    #[test]
    fn bases_differ_and_keep_their_tint_across_modes() {
        let light = BaseColor::ALL.map(|base| base.swatch(ThemeMode::Light));
        for (ix, a) in light.iter().enumerate() {
            for b in &light[ix + 1..] {
                assert_ne!(a, b);
            }
        }
        assert!(BaseColor::Neutral.swatch(ThemeMode::Dark).s < 0.001);
        assert!(BaseColor::Slate.swatch(ThemeMode::Dark).s > 0.05);
    }
}
