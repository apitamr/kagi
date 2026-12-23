/*!
 * Omarchy's current theme (Arch with Hyprland): `~/.config/omarchy/current/theme` links to the
 * theme's folder; its switcher swaps the link, so reading it again follows the switch.
 */

use std::path::{Path, PathBuf};

/// The theme Omarchy shows now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmarchyTheme {
    /// Its name as an id: lowercase, words apart by `-` (`tokyo-night`).
    pub name: String,
    /// Whether it is a light theme.
    pub light: bool,
    /// Its terminal background as `0xRRGGBB`, when its Alacritty colors say.
    pub background: Option<u32>,
}

/// A theme the app can show, as [`match_theme`] compares them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeCandidate<'a> {
    /// Its id (`tokyo-night-storm`).
    pub id: &'a str,
    /// Whether it is light.
    pub light: bool,
    /// Its background as `0xRRGGBB`.
    pub background: u32,
}

/// Omarchy's folder under `home`; it exists only where Omarchy is.
#[must_use]
pub fn omarchy_dir(home: &Path) -> PathBuf {
    home.join(".config").join("omarchy")
}

/// Omarchy's current theme under `home`, if Omarchy is there and has one.
#[must_use]
pub fn current_theme(home: &Path) -> Option<OmarchyTheme> {
    let link = omarchy_dir(home).join("current").join("theme");
    /*
     * The link's target names the theme; a copied folder keeps its own
     * name in a `theme.name` file beside it in newer versions.
     */
    let named = std::fs::read_to_string(omarchy_dir(home).join("current").join("theme.name"))
        .ok()
        .filter(|name| !name.trim().is_empty());
    let target = std::fs::canonicalize(&link).ok()?;
    let name = named.or_else(|| Some(target.file_name()?.to_string_lossy().into_owned()))?;
    Some(OmarchyTheme {
        name: as_id(&name),
        light: target.join("light.mode").exists(),
        background: std::fs::read_to_string(target.join("alacritty.toml"))
            .ok()
            .and_then(|text| alacritty_background(&text)),
    })
}

/**
 * The candidate standing for `theme`: the one with its id, else the first of its family, else
 * the nearest background. Only themes of the same lightness count.
 */
#[must_use]
pub fn match_theme<'a>(theme: &OmarchyTheme, candidates: &[ThemeCandidate<'a>]) -> Option<&'a str> {
    let same_mode = || candidates.iter().filter(|c| c.light == theme.light);
    if let Some(exact) = same_mode().find(|c| c.id == theme.name) {
        return Some(exact.id);
    }
    let family = format!("{}-", theme.name);
    if let Some(member) = same_mode().find(|c| c.id.starts_with(&family)) {
        return Some(member.id);
    }
    let background = theme.background?;
    same_mode()
        .min_by_key(|c| distance(c.background, background))
        .map(|c| c.id)
}

/// `name` as an id: `Tokyo Night` is `tokyo-night`.
fn as_id(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == '_')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// `[colors.primary] background` of an Alacritty config: `"#1a1b26"` or `"0x1a1b26"`.
fn alacritty_background(text: &str) -> Option<u32> {
    let config: toml::Table = toml::from_str(text).ok()?;
    let color = config
        .get("colors")?
        .get("primary")?
        .get("background")?
        .as_str()?
        .trim();
    let hex = color
        .strip_prefix('#')
        .or_else(|| color.strip_prefix("0x"))?;
    (hex.len() == 6).then(|| u32::from_str_radix(hex, 16).ok())?
}

fn distance(a: u32, b: u32) -> u32 {
    (0..3)
        .map(|channel| {
            let (a, b) = ((a >> (channel * 8)) & 0xff, (b >> (channel * 8)) & 0xff);
            a.abs_diff(b).pow(2)
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEMES: [ThemeCandidate<'static>; 5] = [
        ThemeCandidate {
            id: "tokyo-night",
            light: false,
            background: 0x1a_1b26,
        },
        ThemeCandidate {
            id: "catppuccin-latte",
            light: true,
            background: 0xef_f1f5,
        },
        ThemeCandidate {
            id: "catppuccin-mocha",
            light: false,
            background: 0x1e_1e2e,
        },
        ThemeCandidate {
            id: "gruvbox-dark",
            light: false,
            background: 0x28_2828,
        },
        ThemeCandidate {
            id: "nord",
            light: false,
            background: 0x2e_3440,
        },
    ];

    fn theme(name: &str, light: bool, background: Option<u32>) -> OmarchyTheme {
        OmarchyTheme {
            name: name.into(),
            light,
            background,
        }
    }

    #[test]
    fn a_theme_matches_by_id_then_family_then_background() {
        assert_eq!(
            match_theme(&theme("tokyo-night", false, None), &THEMES),
            Some("tokyo-night")
        );
        assert_eq!(
            match_theme(&theme("catppuccin", false, None), &THEMES),
            Some("catppuccin-mocha")
        );
        assert_eq!(
            match_theme(&theme("catppuccin", true, None), &THEMES),
            Some("catppuccin-latte")
        );
        assert_eq!(
            match_theme(&theme("matte-black", false, Some(0x12_1212)), &THEMES),
            Some("tokyo-night")
        );
        assert_eq!(
            match_theme(&theme("osaka-jade", false, None), &THEMES),
            None
        );
        assert_eq!(
            match_theme(&theme("nord", true, Some(0x2e_3440)), &THEMES),
            Some("catppuccin-latte"),
            "a light theme never gets a dark one"
        );
    }

    #[test]
    fn the_current_theme_is_read_from_its_link() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(current_theme(home.path()), None, "no Omarchy");
        let themes = omarchy_dir(home.path()).join("themes");
        let folder = themes.join("Rose Pine");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("alacritty.toml"),
            "[colors.primary]\nbackground = \"#FAF4ED\"\nforeground = \"#575279\"\n",
        )
        .unwrap();
        std::fs::write(folder.join("light.mode"), "").unwrap();
        let current = omarchy_dir(home.path()).join("current");
        std::fs::create_dir_all(&current).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&folder, current.join("theme")).unwrap();
        #[cfg(not(unix))]
        std::fs::create_dir_all(current.join("theme")).unwrap();
        let read = current_theme(home.path()).unwrap();
        assert_eq!(read.light, cfg!(unix));
        assert_eq!(read.background, cfg!(unix).then_some(0xfa_f4ed));
        if cfg!(unix) {
            assert_eq!(read.name, "rose-pine");
        }
        std::fs::write(current.join("theme.name"), "Kanagawa\n").unwrap();
        assert_eq!(current_theme(home.path()).unwrap().name, "kanagawa");
    }

    #[test]
    fn alacritty_colors_take_either_spelling() {
        assert_eq!(
            alacritty_background("[colors.primary]\nbackground = '0x1a1b26'"),
            Some(0x1a_1b26)
        );
        assert_eq!(
            alacritty_background("[colors.primary]\nbackground = '#fff'"),
            None
        );
        assert_eq!(alacritty_background("not toml ["), None);
    }
}
