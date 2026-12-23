/*!
 * Label colors: a small set of named hues a user picks to mark things
 * (a production database in red, a tag, a calendar).
 *
 * Unlike the chart colors, whose hues differ between modes, a label keeps
 * its hue in both modes: red stays red. Only lightness and chroma move, so
 * the color reads on either background.
 */

use gpui::Hsla;

use super::{ThemeMode, color::oklch};

/// A named label hue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LabelColor {
    /// Red.
    Red,
    /// Orange.
    Orange,
    /// Yellow.
    Yellow,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Purple.
    Purple,
}

impl LabelColor {
    /// Every label color, in the order pickers list them.
    pub const ALL: [Self; 6] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
    ];

    /// The color's name, for labels and tooltips.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
        }
    }

    const fn hue(self) -> f32 {
        match self {
            Self::Red => 25.0,
            Self::Orange => 55.0,
            Self::Yellow => 90.0,
            Self::Green => 150.0,
            Self::Blue => 250.0,
            Self::Purple => 305.0,
        }
    }
}

/// The label colors of one mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelColors {
    lightness: f32,
    chroma: f32,
}

impl LabelColors {
    /// The label colors of `mode`.
    #[must_use]
    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
        }
    }

    /// Light mode: deep enough to read on white.
    #[must_use]
    pub const fn light() -> Self {
        Self {
            lightness: 0.62,
            chroma: 0.19,
        }
    }

    /// Dark mode: brighter, so they read on near-black.
    #[must_use]
    pub const fn dark() -> Self {
        Self {
            lightness: 0.72,
            chroma: 0.17,
        }
    }

    /// The color of `label` in this mode.
    #[must_use]
    pub fn get(&self, label: LabelColor) -> Hsla {
        oklch(self.lightness, self.chroma, label.hue(), 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_label_differs_and_keeps_its_hue_across_modes() {
        let light = LabelColors::light();
        let dark = LabelColors::dark();
        for (i, a) in LabelColor::ALL.iter().enumerate() {
            for b in &LabelColor::ALL[i + 1..] {
                assert_ne!(light.get(*a), light.get(*b), "{a:?} vs {b:?}");
            }
            let (l, d) = (light.get(*a), dark.get(*a));
            assert!(d.l > l.l, "{a:?} is lighter in dark mode");
            // Close hues in sRGB too; HSL hue wraps at 1.0.
            let gap = (l.h - d.h).abs();
            assert!(gap.min(1.0 - gap) < 0.05, "{a:?} keeps its hue");
        }
    }
}
