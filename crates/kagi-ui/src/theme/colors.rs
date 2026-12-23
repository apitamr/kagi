/*!
 * Semantic color tokens.
 *
 * Slot names mirror shadcn/ui's CSS variables so designs translate 1:1.
 * Components must only ever reference these slots, never raw colors.
 */

use gpui::Hsla;

use super::{
    AccentColor, BaseColor, ThemeMode,
    color::{gray, mix, oklch},
};

/// How much of the text color a see-through control takes on hover.
pub(super) const GHOST_HOVER: f32 = 0.08;

/// The full set of semantic colors for one theme mode.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)] // Each field is a shadcn/ui token of the same name.
pub struct ThemeColors {
    pub background: Hsla,
    pub foreground: Hsla,
    pub card: Hsla,
    pub card_foreground: Hsla,
    pub popover: Hsla,
    pub popover_foreground: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub secondary: Hsla,
    pub secondary_foreground: Hsla,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub accent: Hsla,
    pub accent_foreground: Hsla,
    pub destructive: Hsla,
    pub destructive_foreground: Hsla,
    /// Borders of containers (cards, separators, tables).
    pub border: Hsla,
    /// Borders of form controls.
    pub input: Hsla,
    /// Focus ring.
    pub ring: Hsla,
    /// Title and status bars: the window's outermost surfaces.
    pub chrome: Hsla,
    /// Panels around the content: sidebars and tab strips.
    pub panel: Hsla,
    /// Background of a hovered row, tab or quiet control.
    pub element_hover: Hsla,
    /**
     * Hover on a see-through control: an overlay, so it lifts on any surface,
     * where [`Self::element_hover`] can sit darker than a bar.
     */
    pub ghost_hover: Hsla,
    /// Background of a pressed row, tab or quiet control, or a drop target.
    pub element_active: Hsla,
    /// Background of a selected row, tab or quiet control.
    pub element_selected: Hsla,
    /// Quiet dividers inside a pane, where [`Self::border`] would be loud.
    pub border_variant: Hsla,
    /// Backdrop behind modal layers.
    pub overlay: Hsla,
    /// Chart series colors, in order (see [`Self::chart`]).
    pub chart_1: Hsla,
    pub chart_2: Hsla,
    pub chart_3: Hsla,
    pub chart_4: Hsla,
    pub chart_5: Hsla,
}

impl ThemeColors {
    /// The colors of `base` with `accent` in `mode`.
    #[must_use]
    pub fn new(mode: ThemeMode, base: BaseColor, accent: AccentColor) -> Self {
        let t = base.tones(mode);
        let a = accent.colors(&t, mode);
        let (destructive, overlay, chart) = match mode {
            ThemeMode::Light => (
                oklch(0.577, 0.245, 27.325, 1.0),
                oklch(0.0, 0.0, 0.0, 0.5),
                [
                    oklch(0.646, 0.222, 41.116, 1.0),
                    oklch(0.6, 0.118, 184.704, 1.0),
                    oklch(0.398, 0.07, 227.392, 1.0),
                    oklch(0.828, 0.189, 84.429, 1.0),
                    oklch(0.769, 0.188, 70.08, 1.0),
                ],
            ),
            ThemeMode::Dark => (
                oklch(0.704, 0.191, 22.216, 1.0),
                oklch(0.0, 0.0, 0.0, 0.6),
                [
                    oklch(0.488, 0.243, 264.376, 1.0),
                    oklch(0.696, 0.17, 162.48, 1.0),
                    oklch(0.769, 0.188, 70.08, 1.0),
                    oklch(0.627, 0.265, 303.9, 1.0),
                    oklch(0.645, 0.246, 16.439, 1.0),
                ],
            ),
        };
        Self {
            background: t.background,
            foreground: t.foreground,
            card: t.surface,
            card_foreground: t.foreground,
            popover: t.surface,
            popover_foreground: t.foreground,
            primary: a.primary,
            primary_foreground: a.primary_foreground,
            secondary: t.subtle,
            secondary_foreground: t.subtle_foreground,
            muted: t.subtle,
            muted_foreground: t.muted_foreground,
            accent: t.subtle,
            accent_foreground: t.subtle_foreground,
            destructive,
            destructive_foreground: gray(0.985),
            border: t.border,
            input: t.input,
            ring: a.ring,
            chrome: t.subtle,
            panel: mix(t.background, t.subtle, 0.5),
            element_hover: mix(t.background, t.subtle, 0.7),
            ghost_hover: t.foreground.opacity(GHOST_HOVER),
            element_active: t.subtle,
            element_selected: t.subtle,
            border_variant: t.border.opacity(0.6),
            overlay,
            chart_1: chart[0],
            chart_2: chart[1],
            chart_3: chart[2],
            chart_4: chart[3],
            chart_5: chart[4],
        }
    }

    /// shadcn/ui "neutral" base color, light mode.
    #[must_use]
    pub fn light() -> Self {
        Self::new(ThemeMode::Light, BaseColor::Neutral, AccentColor::Default)
    }

    /// shadcn/ui "neutral" base color, dark mode.
    #[must_use]
    pub fn dark() -> Self {
        Self::new(ThemeMode::Dark, BaseColor::Neutral, AccentColor::Default)
    }

    /**
     * The color of the `index`th chart series (from 0), cycling through
     * `chart_1` to `chart_5`.
     */
    #[must_use]
    pub fn chart(&self, index: usize) -> Hsla {
        [
            self.chart_1,
            self.chart_2,
            self.chart_3,
            self.chart_4,
            self.chart_5,
        ][index % 5]
    }
}
