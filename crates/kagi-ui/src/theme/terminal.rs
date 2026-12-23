/*!
 * Terminal themes (Dracula, Nord, Solarized...) as whole app themes.
 *
 * A terminal theme is a background, a foreground, a selection color and
 * the 16 ANSI colors. The semantic slots are derived from them: surfaces
 * and borders by mixing the background toward the foreground, the primary
 * from ANSI blue, code colors from the ANSI hues. Every derived text color
 * is moved toward the foreground until it reads on the background; the
 * primary, a filled control, is ANSI blue deepened until light text reads
 * on it, as buttons are drawn, its ring the bright blue. A few themes
 * author their surfaces instead (`chrome_themes.rs`).
 */

use std::sync::LazyLock;

use gpui::Hsla;

use super::{
    SyntaxColors, ThemeColors, ThemeMode, chrome_themes,
    color::{contrast, hex, mix, oklch},
    colors::GHOST_HOVER,
    terminal_themes::THEMES,
};

/// Contrast for body text (WCAG AA).
const TEXT_CONTRAST: f32 = 4.5;
/// Contrast for large or secondary marks: code tokens, a primary button.
const MARK_CONTRAST: f32 = 3.0;

/// The colors a terminal theme defines, as `0xRRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalColors {
    /// Background.
    pub background: u32,
    /// Text.
    pub foreground: u32,
    /// Background of selected text.
    pub selection: u32,
    /**
     * Black, red, green, yellow, blue, magenta, cyan, white, then their
     * bright versions.
     */
    pub ansi: [u32; 16],
}

/// A named theme: terminalcolors.com's, or one of `chrome_themes.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalTheme {
    /// Stable id: family and variant, e.g. `tokyo-night-storm`.
    pub id: &'static str,
    /// Name in pickers, e.g. "Tokyo Night Storm".
    pub name: &'static str,
    /// Light or dark, from its background.
    pub mode: ThemeMode,
    /// Its colors.
    pub colors: TerminalColors,
}

const RED: usize = 1;
const GREEN: usize = 2;
const YELLOW: usize = 3;
const BLUE: usize = 4;
const MAGENTA: usize = 5;
const CYAN: usize = 6;
const BRIGHT_BLACK: usize = 8;
const BRIGHT_BLUE: usize = 12;
const BRIGHT_MAGENTA: usize = 13;
const BRIGHT_CYAN: usize = 14;

/// The authored themes, then the generated table.
static ALL: LazyLock<Vec<TerminalTheme>> = LazyLock::new(|| {
    chrome_themes::THEMES
        .iter()
        .map(|authored| authored.theme)
        .chain(THEMES.iter().copied())
        .collect()
});

impl TerminalTheme {
    /// Every theme: the authored ones, then by family and variant.
    #[must_use]
    pub fn all() -> &'static [Self] {
        &ALL
    }

    /// The theme whose [`Self::id`] is `id`, if any.
    #[must_use]
    pub fn find(id: &str) -> Option<&'static Self> {
        Self::all().iter().find(|theme| theme.id == id)
    }

    /// The semantic colors the theme gives the app.
    #[must_use]
    pub fn theme_colors(&self) -> ThemeColors {
        let p = Palette::of(self);
        let (bg, fg) = (p.background, p.foreground);
        let primary = p.fill(BLUE);
        /*
         * Destructive is drawn as text (a destructive button's label, an
         * error), so it stays a mark.
         */
        let destructive = p.mark(RED);
        // Raised surfaces, then hovered and secondary ones.
        let (surface, subtle) = (mix(bg, fg, 0.05), mix(bg, fg, 0.10));
        let derived = ThemeColors {
            background: bg,
            foreground: fg,
            card: surface,
            card_foreground: fg,
            popover: surface,
            popover_foreground: fg,
            primary,
            primary_foreground: p.text_on_fill(primary),
            secondary: subtle,
            secondary_foreground: fg,
            muted: subtle,
            muted_foreground: p.readable(mix(fg, bg, 0.35), p.muted_contrast()),
            accent: subtle,
            accent_foreground: fg,
            destructive,
            destructive_foreground: p.text_on(destructive),
            border: mix(bg, fg, 0.15),
            input: mix(bg, fg, 0.20),
            ring: p.mark(BLUE),
            chrome: subtle,
            panel: surface,
            element_hover: mix(bg, fg, 0.07),
            ghost_hover: fg.opacity(GHOST_HOVER),
            element_active: mix(bg, fg, 0.14),
            element_selected: mix(bg, fg, 0.12),
            border_variant: mix(bg, fg, 0.09),
            overlay: oklch(0.0, 0.0, 0.0, 0.5),
            chart_1: p.mark(BLUE),
            chart_2: p.mark(GREEN),
            chart_3: p.mark(YELLOW),
            chart_4: p.mark(MAGENTA),
            chart_5: p.mark(CYAN),
        };
        chrome_themes::authored(self.id).map_or(derived, |theme| theme.over(&derived))
    }

    /// The code colors the theme gives the editor.
    #[must_use]
    pub fn syntax(&self) -> SyntaxColors {
        let p = Palette::of(self);
        let comment = p.mark(BRIGHT_BLACK);
        SyntaxColors {
            comment,
            keyword: p.mark(MAGENTA),
            string: p.mark(GREEN),
            escape: p.mark(CYAN),
            number: p.mark(YELLOW),
            constant: p.mark(YELLOW),
            function: p.mark(BLUE),
            type_name: p.mark(CYAN),
            property: p.mark(BRIGHT_CYAN),
            operator: p.readable(mix(p.foreground, p.background, 0.15), MARK_CONTRAST),
            punctuation: p.readable(mix(p.foreground, p.background, 0.30), MARK_CONTRAST),
            attribute: p.mark(BRIGHT_MAGENTA),
            tag: p.mark(RED),
            search_match: Hsla {
                a: 0.4,
                ..p.ansi[YELLOW]
            },
            yank: Hsla {
                a: 0.8,
                ..p.selection
            },
            error: p.mark(RED),
            warning: p.mark(YELLOW),
            info: p.mark(BRIGHT_BLUE),
            hint: comment,
        }
    }

    /// A color that stands for the theme in a swatch: its background.
    #[must_use]
    pub fn swatch(&self) -> Hsla {
        hex(self.colors.background)
    }
}

struct Palette {
    background: Hsla,
    foreground: Hsla,
    selection: Hsla,
    ansi: [Hsla; 16],
}

impl Palette {
    fn of(theme: &TerminalTheme) -> Self {
        let c = theme.colors;
        Self {
            background: hex(c.background),
            foreground: hex(c.foreground),
            selection: hex(c.selection),
            ansi: c.ansi.map(hex),
        }
    }

    /**
     * What secondary text needs: body-text contrast, but never more than
     * most of the theme's own text has (Solarized's is low), so it stays
     * quieter than the text; never below a mark's.
     */
    fn muted_contrast(&self) -> f32 {
        (contrast(self.foreground, self.background) * 0.8).clamp(MARK_CONTRAST, TEXT_CONTRAST)
    }

    /// ANSI color `slot`, readable as a mark on the background.
    fn mark(&self, slot: usize) -> Hsla {
        self.readable(self.ansi[slot], MARK_CONTRAST)
    }

    /**
     * ANSI color `slot` as a filled control: deepened toward black until
     * white text reads on it (a light theme's blue often already does),
     * else as a mark, the text then chosen by [`Self::text_on`].
     */
    fn fill(&self, slot: usize) -> Hsla {
        let (white, black) = (hex(0xff_ff_ff), hex(0x00_00_00));
        let color = self.ansi[slot];
        (0..=12)
            .map(|step| mix(color, black, step as f32 / 20.))
            .find(|c| contrast(white, *c) >= TEXT_CONTRAST)
            .unwrap_or_else(|| self.mark(slot))
    }

    /**
     * `color`, moved toward the foreground until it has `min` contrast
     * with the background; past it toward black or white when even the
     * foreground falls short (Solarized's text is low-contrast).
     */
    fn readable(&self, color: Hsla, min: f32) -> Hsla {
        let extreme = self.extreme();
        [self.foreground, extreme]
            .into_iter()
            .flat_map(|target| (0..=10).map(move |step| mix(color, target, step as f32 / 10.)))
            .find(|c| contrast(*c, self.background) >= min)
            .unwrap_or(extreme)
    }

    /// Black on a light background, white on a dark one.
    fn extreme(&self) -> Hsla {
        extreme_on(self.background)
    }

    /**
     * The text on a filled control: light, as buttons are drawn — the
     * theme's foreground when it reads, else white, which [`Self::fill`]
     * makes read — or, on a fill that stayed light, what reads at all.
     */
    fn text_on_fill(&self, fill: Hsla) -> Hsla {
        [self.foreground, hex(0xff_ff_ff)]
            .into_iter()
            .filter(|text| contrast(*text, hex(0x00_00_00)) > contrast(*text, hex(0xff_ff_ff)))
            .find(|text| contrast(*text, fill) >= TEXT_CONTRAST)
            .unwrap_or_else(|| self.text_on(fill))
    }

    /**
     * The text that reads best on `fill`: the theme's background or
     * foreground, else black or white (one of which always reads).
     */
    fn text_on(&self, fill: Hsla) -> Hsla {
        [self.background, self.foreground]
            .into_iter()
            .find(|text| contrast(*text, fill) >= TEXT_CONTRAST)
            .unwrap_or_else(|| extreme_on(fill))
    }
}

/// Black or white, whichever contrasts more with `fill`.
fn extreme_on(fill: Hsla) -> Hsla {
    let (black, white) = (hex(0x00_00_00), hex(0xff_ff_ff));
    if contrast(black, fill) > contrast(white, fill) {
        black
    } else {
        white
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ids_are_unique_and_found() {
        let all = TerminalTheme::all();
        assert!(all.len() > 100, "{}", all.len());
        let ids: HashSet<_> = all.iter().map(|theme| theme.id).collect();
        assert_eq!(ids.len(), all.len());
        let night = TerminalTheme::find("tokyo-night-storm").expect("a theme");
        assert_eq!(night.name, "Tokyo Night Storm");
        assert_eq!(night.mode, ThemeMode::Dark);
        assert_eq!(
            TerminalTheme::find("solarized-light").map(|t| t.mode),
            Some(ThemeMode::Light)
        );
        assert_eq!(TerminalTheme::find("no-such-theme"), None);
    }

    #[test]
    fn every_theme_reads() {
        for theme in TerminalTheme::all() {
            let c = theme.theme_colors();
            let s = theme.syntax();
            let name = theme.name;
            let muted = contrast(c.muted_foreground, c.background);
            assert!(muted >= MARK_CONTRAST - 0.01, "{name}");
            let text = contrast(c.foreground, c.background).max(MARK_CONTRAST);
            assert!(muted <= text + 0.01, "{name}");
            for (fill, text) in [
                (c.primary, c.primary_foreground),
                (c.destructive, c.destructive_foreground),
            ] {
                assert!(contrast(text, fill) >= TEXT_CONTRAST - 0.01, "{name}");
            }
            // Destructive is drawn as text on the background.
            assert!(
                contrast(c.destructive, c.background) >= MARK_CONTRAST - 0.01,
                "{name}"
            );
            /*
             * A focus ring shows on the background; a filled button carries
             * light text, as buttons are drawn.
             */
            assert!(
                contrast(c.ring, c.background) >= MARK_CONTRAST - 0.01,
                "{name}"
            );
            let light =
                |color: Hsla| contrast(color, hex(0x00_00_00)) > contrast(color, hex(0xff_ff_ff));
            assert!(light(c.primary_foreground), "{name}");
            for (token, color) in [
                ("keyword", s.keyword),
                ("comment", s.comment),
                ("string", s.string),
            ] {
                assert!(
                    contrast(color, c.background) >= MARK_CONTRAST - 0.01,
                    "{name} {token}"
                );
            }
        }
    }

    #[test]
    fn states_step_away_from_the_background() {
        for theme in TerminalTheme::all() {
            let c = theme.theme_colors();
            let name = theme.name;
            let lift = |color: Hsla| contrast(color, c.background);
            assert!(lift(c.element_hover) > 1.0, "{name}");
            assert!(lift(c.element_active) > lift(c.element_hover), "{name}");
            assert!(lift(c.element_selected) > lift(c.element_hover), "{name}");
            assert!(lift(c.border) > lift(c.border_variant), "{name}");
            assert!(c.ghost_hover.a > 0.0 && c.ghost_hover.a < 1.0, "{name}");
            assert_ne!(c.chrome, c.background, "{name}");
            assert_ne!(c.panel, c.background, "{name}");
        }
    }

    #[test]
    fn the_mode_follows_the_background() {
        for theme in TerminalTheme::all() {
            let bg = hex(theme.colors.background);
            let dark = contrast(bg, hex(0x00_00_00)) < contrast(bg, hex(0xff_ff_ff));
            assert_eq!(theme.mode.is_dark(), dark, "{}", theme.name);
        }
    }
}
