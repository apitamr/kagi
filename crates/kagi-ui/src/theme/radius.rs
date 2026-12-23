/*!
 * Corner radius scale.
 *
 * One base radius lives in [`super::Metrics::radius`]; components pick a
 * step on this scale instead of hard-coding corners. The default base is
 * `0`, so everything stays sharp until an app opts in.
 */

use gpui::{Pixels, px};

/**
 * A step on the radius scale, relative to the theme's base radius.
 *
 * Proportions follow shadcn/ui (base 10px gives sm 6, md 8, lg 10, xl 14),
 * but scale multiplicatively so small bases keep a visible difference.
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Radius {
    /// Small parts: checkboxes, key caps, menu items.
    Sm,
    /// Controls: buttons, inputs, badges, tooltips, popups.
    Md,
    /// Containers: dialogs, alerts, tab lists, tables.
    Lg,
    /// Large surfaces: cards.
    Xl,
    /**
     * Pills and circles (switch, radio), but only when rounding
     * is enabled at all; with a base of `0` they stay square too.
     */
    Full,
}

impl Radius {
    /// Resolves this step against the theme's `base` radius.
    #[must_use]
    pub fn resolve(self, base: Pixels) -> Pixels {
        if base <= Pixels::ZERO {
            return Pixels::ZERO;
        }
        match self {
            Self::Sm => base * 0.6,
            Self::Md => base * 0.8,
            Self::Lg => base,
            Self::Xl => base * 1.4,
            Self::Full => px(9999.),
        }
    }
}

/**
 * Named base radii, following Tailwind's `rounded-*` sizes.
 *
 * A preset sets the theme's *base* radius; components still derive their
 * own corners from it through [`Radius`].
 */
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum RadiusPreset {
    /// 0px: sharp corners (the Lyra default).
    #[default]
    None,
    /// 2px.
    Xs,
    /// 4px.
    Sm,
    /// 6px.
    Md,
    /// 8px.
    Lg,
    /// 12px.
    Xl,
    /// 16px.
    Xxl,
    /// 24px.
    Xxxl,
}

impl RadiusPreset {
    /// All presets, smallest first.
    pub const ALL: [Self; 8] = [
        Self::None,
        Self::Xs,
        Self::Sm,
        Self::Md,
        Self::Lg,
        Self::Xl,
        Self::Xxl,
        Self::Xxxl,
    ];

    /// The base radius this preset stands for.
    #[must_use]
    pub fn px(self) -> Pixels {
        px(match self {
            Self::None => 0.,
            Self::Xs => 2.,
            Self::Sm => 4.,
            Self::Md => 6.,
            Self::Lg => 8.,
            Self::Xl => 12.,
            Self::Xxl => 16.,
            Self::Xxxl => 24.,
        })
    }

    /// Short name, as used by Tailwind (`none`, `xs`, ..., `2xl`, `3xl`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Xs => "xs",
            Self::Sm => "sm",
            Self::Md => "md",
            Self::Lg => "lg",
            Self::Xl => "xl",
            Self::Xxl => "2xl",
            Self::Xxxl => "3xl",
        }
    }

    /// Parses a name produced by [`Self::name`].
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.name() == name)
    }

    /// The preset whose value is exactly `radius`, if any.
    #[must_use]
    pub fn from_px(radius: Pixels) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.px() == radius)
    }
}

impl From<RadiusPreset> for Pixels {
    fn from(preset: RadiusPreset) -> Self {
        preset.px()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_roundtrip_by_name_and_value() {
        for preset in RadiusPreset::ALL {
            assert_eq!(RadiusPreset::from_name(preset.name()), Some(preset));
            assert_eq!(RadiusPreset::from_px(preset.px()), Some(preset));
        }
        assert_eq!(RadiusPreset::from_name("huge"), None);
        assert_eq!(RadiusPreset::from_px(px(7.)), None);
    }

    #[test]
    fn zero_base_keeps_everything_square() {
        for step in [Radius::Sm, Radius::Md, Radius::Lg, Radius::Xl, Radius::Full] {
            assert_eq!(step.resolve(px(0.)), px(0.));
        }
    }

    #[test]
    fn matches_shadcn_proportions_at_10px() {
        assert_eq!(Radius::Sm.resolve(px(10.)), px(6.));
        assert_eq!(Radius::Md.resolve(px(10.)), px(8.));
        assert_eq!(Radius::Lg.resolve(px(10.)), px(10.));
        assert_eq!(Radius::Xl.resolve(px(10.)), px(14.));
    }
}
