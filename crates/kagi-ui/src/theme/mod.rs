//! Theme: the single source of truth for every visual decision.

mod chrome_themes;
mod color;
mod colors;
mod labels;
mod metrics;
mod palette;
mod radius;
mod syntax;
mod terminal;
mod terminal_themes;

pub use color::{gray, oklch};
pub use colors::ThemeColors;
pub use labels::{LabelColor, LabelColors};
pub(crate) use metrics::scaled;
pub use metrics::{ControlStyle, Metrics, Size, ui_scale};
pub use palette::{AccentColor, BaseColor};
pub use radius::{Radius, RadiusPreset};
pub use syntax::SyntaxColors;
pub use terminal::{TerminalColors, TerminalTheme};

use gpui::{App, Global, Pixels, SharedString};

/// Light or dark appearance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ThemeMode {
    /// Light appearance.
    #[default]
    Light,
    /// Dark appearance.
    Dark,
}

impl ThemeMode {
    /// Returns `true` for [`ThemeMode::Dark`].
    #[must_use]
    pub fn is_dark(self) -> bool {
        self == Self::Dark
    }
}

/// The active theme, stored as a GPUI global.
#[derive(Debug, Clone)]
pub struct Theme {
    /// Current appearance.
    pub mode: ThemeMode,
    /// The grays [`Self::colors`] are built from.
    pub base: BaseColor,
    /// The accent [`Self::colors`] are built with.
    pub accent: AccentColor,
    /**
     * The terminal theme the colors come from, if one: then
     * [`Self::base`] and [`Self::accent`] wait for [`Self::set_look`].
     */
    pub terminal: Option<&'static TerminalTheme>,
    /**
     * Semantic colors for [`Self::mode`], [`Self::base`] and
     * [`Self::accent`], or [`Self::terminal`].
     */
    pub colors: ThemeColors,
    /// Code editor colors for [`Self::mode`].
    pub syntax: SyntaxColors,
    /// Label colors for [`Self::mode`].
    pub labels: LabelColors,
    /// Size-independent metrics.
    pub metrics: Metrics,
    /// UI font family.
    pub font_family: SharedString,
    /**
     * Font family for data and code, which components that lay text out
     * by columns (editor, grid, console, diagrams) draw in:
     * always a monospace one, whatever [`Self::font_family`] is.
     */
    pub mono_font_family: SharedString,
}

impl Global for Theme {}

/// Family name of the bundled UI font.
pub const FONT_FAMILY: &str = "JetBrains Mono";

/// Family name of the bundled monospace font, the default for data and code.
pub const MONO_FONT_FAMILY: &str = "JetBrains Mono";

/// How much of the accent a picked row takes, so its text stays easy to read.
pub(crate) const PICKED: f32 = 0.28;

impl Theme {
    /// Builds the default theme for `mode`.
    #[must_use]
    pub fn new(mode: ThemeMode) -> Self {
        Self::styled(mode, BaseColor::default(), AccentColor::default())
    }

    fn styled(mode: ThemeMode, base: BaseColor, accent: AccentColor) -> Self {
        Self {
            mode,
            base,
            accent,
            terminal: None,
            colors: ThemeColors::new(mode, base, accent),
            syntax: match mode {
                ThemeMode::Light => SyntaxColors::light(),
                ThemeMode::Dark => SyntaxColors::dark(),
            },
            labels: LabelColors::for_mode(mode),
            metrics: Metrics::default(),
            font_family: FONT_FAMILY.into(),
            mono_font_family: MONO_FONT_FAMILY.into(),
        }
    }

    /// Installs the theme global if it is not installed yet.
    pub(crate) fn init(cx: &mut App) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::new(ThemeMode::default()));
        }
    }

    /**
     * Switches the appearance, keeping the palette (and leaving a
     * terminal theme), and redraws all windows.
     */
    pub fn set_mode(mode: ThemeMode, cx: &mut App) {
        let theme = cx.global::<Self>();
        Self::set_look(mode, theme.base, theme.accent, cx);
    }

    /**
     * Switches the palette, keeping the appearance, and redraws all
     * windows.
     */
    pub fn set_palette(base: BaseColor, accent: AccentColor, cx: &mut App) {
        Self::set_look(cx.global::<Self>().mode, base, accent, cx);
    }

    /**
     * Switches the appearance and the palette at once (colors built and
     * windows redrawn once), keeping the metrics and font. Leaves a
     * terminal theme.
     */
    pub fn set_look(mode: ThemeMode, base: BaseColor, accent: AccentColor, cx: &mut App) {
        let theme = cx.global_mut::<Self>();
        *theme = Self {
            metrics: theme.metrics,
            font_family: theme.font_family.clone(),
            mono_font_family: theme.mono_font_family.clone(),
            ..Self::styled(mode, base, accent)
        };
        cx.refresh_windows();
    }

    /**
     * Shows `terminal`'s colors (and its mode), keeping the metrics, font,
     * base and accent, and redraws all windows.
     */
    pub fn set_terminal(terminal: &'static TerminalTheme, cx: &mut App) {
        let theme = cx.global_mut::<Self>();
        *theme = Self {
            terminal: Some(terminal),
            colors: terminal.theme_colors(),
            syntax: terminal.syntax(),
            metrics: theme.metrics,
            font_family: theme.font_family.clone(),
            mono_font_family: theme.mono_font_family.clone(),
            ..Self::styled(terminal.mode, theme.base, theme.accent)
        };
        cx.refresh_windows();
    }

    /**
     * Draws everything `scale` times the compact design (1.0): controls,
     * paddings, radii and text, in every window (`Root` sets each window's
     * rem size to match). Clamped to 0.75–1.5.
     */
    pub fn set_ui_scale(scale: f32, cx: &mut App) {
        let scale = scale.clamp(0.75, 1.5);
        metrics::set_ui_scale(scale);
        let defaults = Metrics::default();
        let theme = cx.global_mut::<Self>();
        theme.metrics.font_size = defaults.font_size * scale;
        theme.metrics.font_size_sm = defaults.font_size_sm * scale;
        cx.refresh_windows();
    }

    /// Sets the UI's font family and redraws all windows.
    pub fn set_font_family(family: impl Into<SharedString>, cx: &mut App) {
        cx.global_mut::<Self>().font_family = family.into();
        cx.refresh_windows();
    }

    /**
     * Sets the font family for data and code (a monospace one) and redraws
     * all windows.
     */
    pub fn set_mono_font_family(family: impl Into<SharedString>, cx: &mut App) {
        cx.global_mut::<Self>().mono_font_family = family.into();
        cx.refresh_windows();
    }

    /**
     * Sets the base corner radius and redraws all windows. Accepts a
     * [`RadiusPreset`] (`RadiusPreset::Md`) or any pixel value (`px(7.)`);
     * `0` means sharp.
     */
    pub fn set_radius(radius: impl Into<Pixels>, cx: &mut App) {
        cx.global_mut::<Self>().metrics.radius = radius.into();
        cx.refresh_windows();
    }

    /**
     * Draws every button and toggle at `size`, whatever it asks for, or each at its own
     * with `None`, and redraws all windows.
     */
    pub fn set_button_size(size: Option<Size>, cx: &mut App) {
        cx.global_mut::<Self>().metrics.button_size = size;
        cx.refresh_windows();
    }

    /// Shapes every control in `style` and redraws all windows.
    pub fn set_style(style: ControlStyle, cx: &mut App) {
        cx.global_mut::<Self>().metrics.style = style;
        cx.refresh_windows();
    }

    /// How controls are shaped.
    #[must_use]
    pub fn style(&self) -> ControlStyle {
        self.metrics.style
    }

    /**
     * How tall a bar holding controls of `size` is. In the Raised style it leaves room round
     * them; flush, a bar is as tall as its controls.
     */
    #[must_use]
    pub fn bar_height(&self, size: Size) -> Pixels {
        match self.metrics.style {
            ControlStyle::Raised => size.control_height() + gpui::px(8.) * ui_scale(),
            ControlStyle::Console => size.control_height(),
        }
    }

    /// The fill of a menu's highlighted row, and what is written on it.
    #[must_use]
    pub fn selection(&self) -> (gpui::Hsla, gpui::Hsla) {
        let c = &self.colors;
        match self.metrics.style {
            ControlStyle::Raised => (c.primary.opacity(PICKED), c.accent_foreground),
            ControlStyle::Console => (c.element_selected, c.accent_foreground),
        }
    }

    /// Resolves a step of the radius scale against this theme.
    #[must_use]
    pub fn radius(&self, step: Radius) -> Pixels {
        step.resolve(self.metrics.radius * ui_scale())
    }

    /// Replaces the whole theme (e.g. custom brand colors) and redraws.
    pub fn set(theme: Self, cx: &mut App) {
        cx.set_global(theme);
        cx.refresh_windows();
    }
}

/// Access to the active [`Theme`] from any context that derefs to [`App`].
pub trait ActiveTheme {
    /// The active theme.
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, px};

    use super::*;

    #[gpui::test]
    fn the_button_size_outlives_a_change_of_look(cx: &mut TestAppContext) {
        cx.update(|cx| {
            Theme::init(cx);
            assert_eq!(cx.theme().metrics.button_size, None);
            Theme::set_button_size(Some(Size::XSmall), cx);
            Theme::set_mode(ThemeMode::Dark, cx);
            assert_eq!(cx.theme().metrics.button_size, Some(Size::XSmall));
            let terminal = TerminalTheme::find("zed-one-dark").expect("a theme");
            Theme::set_terminal(terminal, cx);
            assert_eq!(cx.theme().metrics.button_size, Some(Size::XSmall));
        });
    }

    #[gpui::test]
    fn the_ui_scale_grows_sizes_text_and_radii_together(cx: &mut TestAppContext) {
        cx.update(|cx| {
            Theme::init(cx);
            Theme::set_radius(px(6.), cx);
            let small = (Size::Small.control_height(), cx.theme().radius(Radius::Md));

            Theme::set_ui_scale(1.5, cx);
            assert_eq!(Size::Small.control_height(), small.0 * 1.5);
            assert_eq!(cx.theme().radius(Radius::Md), small.1 * 1.5);
            assert_eq!(
                cx.theme().metrics.font_size,
                Metrics::default().font_size * 1.5
            );

            // Out of range is clamped, and 1.0 is the design again.
            Theme::set_ui_scale(9.0, cx);
            assert!((ui_scale() - 1.5).abs() < f32::EPSILON);
            Theme::set_ui_scale(1.0, cx);
            assert_eq!(Size::Small.control_height(), small.0);
        });
    }
}
