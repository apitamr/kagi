//! App preferences, saved as `settings.toml` next to the profiles.

use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};

use crate::app::toml_file;
use crate::{
    AssistantSettings, Confirmations, EditorSettings, GridDensity, MapSettings, QuerySettings,
    Result, StartupSettings, UiSize, UpdateSettings,
};

/// Light or dark: the operating system's choice, or one picked in the app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    /// Follow the operating system's light/dark setting.
    System,
    /// Always light.
    Light,
    /// Always dark.
    #[default]
    Dark,
}

impl Appearance {
    /// Every choice, in menu order.
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    /// The choice's name in menus.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Match the system",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    /// A stable name for the choice, as saved in `settings.toml`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// The choice whose [`Self::key`] is `key`, if any.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|appearance| appearance.key() == key)
    }
}

/// How the app's controls look, apart from their colors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesignStyle {
    /// Flat pills, solid selections and striped rows.
    #[default]
    Raised,
    /// Joined controls with their shortcuts, grid lines and file-like tabs.
    Console,
}

impl DesignStyle {
    /// Every style, in menu order.
    pub const ALL: [Self; 2] = [Self::Raised, Self::Console];

    /// The style's name in menus.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Raised => "Raised",
            Self::Console => "Console",
        }
    }

    /// A stable name for the style, as saved in `settings.toml`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Raised => "raised",
            Self::Console => "console",
        }
    }

    /// The style whose [`Self::key`] is `key`, if any.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.key() == key)
    }

    /// The named theme shown in light mode until another is picked.
    #[must_use]
    pub fn light_theme(self) -> &'static str {
        match self {
            Self::Raised => "kagi-light",
            Self::Console => "kagi-console-light",
        }
    }

    /// The named theme shown in dark mode until another is picked.
    #[must_use]
    pub fn dark_theme(self) -> &'static str {
        match self {
            Self::Raised => "kagi-dark",
            Self::Console => "kagi-console-dark",
        }
    }
}

/// The named theme (a terminal theme's id) shown in each mode; `None` is one not picked yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NamedThemes {
    /// In light mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<String>,
    /// In dark mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<String>,
}

impl NamedThemes {
    /// Saved for the base look, so it differs from one not picked yet.
    pub const BASE: &str = "base";

    /// The id of the theme shown in light mode, `style`'s own until one is picked.
    #[must_use]
    pub fn light_id(&self, style: DesignStyle) -> &str {
        self.light.as_deref().unwrap_or(style.light_theme())
    }

    /// The id of the theme shown in dark mode, `style`'s own until one is picked.
    #[must_use]
    pub fn dark_id(&self, style: DesignStyle) -> &str {
        self.dark.as_deref().unwrap_or(style.dark_theme())
    }

    /// What to save for picking `id` (`None` is the base look): the default as not picked.
    #[must_use]
    pub fn saved(id: Option<&str>, default: &str) -> Option<String> {
        match id {
            None => Some(Self::BASE.to_owned()),
            Some(id) if id == default => None,
            Some(id) => Some(id.to_owned()),
        }
    }
}

/// How the diagram draws its relations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagramLines {
    /// Smooth curves.
    Curved,
    /// Straight lines.
    Straight,
    /// Right angles.
    #[default]
    Step,
    /// Right angles with rounded corners.
    SmoothStep,
}

impl DiagramLines {
    /// Every style, in menu order.
    pub const ALL: [Self; 4] = [Self::Curved, Self::Straight, Self::Step, Self::SmoothStep];

    /// The style's name in menus.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Curved => "Curved",
            Self::Straight => "Straight",
            Self::Step => "Step",
            Self::SmoothStep => "Smooth step",
        }
    }

    /// A stable name for the style, as saved in `settings.toml`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Curved => "curved",
            Self::Straight => "straight",
            Self::Step => "step",
            Self::SmoothStep => "smooth_step",
        }
    }

    /// The style whose [`Self::key`] is `key`, if any.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|lines| lines.key() == key)
    }
}

/// How the schema diagram looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiagramSettings {
    /// The relations' line style.
    pub lines: DiagramLines,
    /// Shows a minimap of the whole diagram.
    pub minimap: bool,
    /// Animates the relations, flowing toward the referenced table.
    pub flow: bool,
}

impl Default for DiagramSettings {
    fn default() -> Self {
        Self {
            lines: DiagramLines::default(),
            minimap: false,
            flow: true,
        }
    }
}

/// User preferences; every field has a default, so a file from an older or newer build loads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Vim key bindings in the SQL editor.
    pub vim_mode: bool,
    /// How controls look.
    pub style: DesignStyle,
    /// Light or dark.
    pub appearance: Appearance,
    /// The named themes, by mode.
    pub themes: NamedThemes,
    /// Shows Omarchy's theme in place of `appearance` and `themes`, where Omarchy is installed.
    pub follow_omarchy: bool,
    /// Shortcuts changed from the defaults, by command id; an empty one takes the shortcut away.
    pub keymap: BTreeMap<String, String>,
    /// The schema diagram's look.
    pub diagram: DiagramSettings,
    /// How big the UI draws.
    pub ui_size: UiSize,
    /// The text size in pixels while `ui_size` is Custom; kept when a preset is picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_text_size: Option<u16>,
    /// The UI's font family; `None` is the bundled one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_font: Option<String>,
    /// The SQL editor's look and behaviour.
    pub editor: EditorSettings,
    /// The grids' row height.
    pub grid_density: GridDensity,
    /// How much a query or a table page reads.
    pub query: QuerySettings,
    /// What a result's map draws under its shapes.
    pub map: MapSettings,
    /// Which warnings ask before going on.
    pub confirm: Confirmations,
    /// Whether the app looks for updates, and says what they changed.
    pub updates: UpdateSettings,
    /// How the app starts.
    pub startup: StartupSettings,
    /// The AI service the assistant asks.
    pub assistant: AssistantSettings,
}

impl Settings {
    /// Shows `appearance`; a look picked by hand stops following Omarchy.
    pub fn pick_appearance(&mut self, appearance: Appearance) {
        self.appearance = appearance;
        self.follow_omarchy = false;
    }

    /// How big the UI draws, as a multiple of the design.
    #[must_use]
    pub fn ui_scale(&self) -> f32 {
        crate::custom_scale(self.ui_size, self.ui_text_size)
    }
}

impl Settings {
    /**
     * Reads `path`; the defaults if it does not exist.
     *
     * # Errors
     * [`crate::Error::Storage`] if it exists but cannot be read or parsed.
     */
    pub fn load(path: &Path) -> Result<Self> {
        Ok(toml_file::read(path)?.unwrap_or_default())
    }

    /**
     * Writes the settings to `path`.
     *
     * # Errors
     * [`crate::Error::Storage`] if the file cannot be written.
     */
    pub fn save(&self, path: &Path) -> Result<()> {
        toml_file::write(path, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_styles_own_theme_shows_until_one_or_the_base_look_is_picked() {
        let themes = NamedThemes::default();
        for style in DesignStyle::ALL {
            assert_eq!(
                (themes.light_id(style), themes.dark_id(style)),
                (style.light_theme(), style.dark_theme())
            );
            assert_eq!(DesignStyle::from_key(style.key()), Some(style));
        }
        let style = DesignStyle::Raised;
        let picked = NamedThemes {
            light: NamedThemes::saved(None, style.light_theme()),
            dark: NamedThemes::saved(Some("dracula"), style.dark_theme()),
        };
        assert_eq!(
            (picked.light_id(style), picked.dark_id(style)),
            ("base", "dracula")
        );
        assert_eq!(
            NamedThemes::saved(Some("kagi-dark"), style.dark_theme()),
            None,
            "the default is saved as not picked"
        );
    }

    #[test]
    fn missing_file_is_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            Settings::load(&dir.path().join("none.toml")),
            Ok(Settings::default())
        );
    }

    #[test]
    fn round_trips_and_tolerates_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s/settings.toml");
        let settings = Settings {
            vim_mode: true,
            style: DesignStyle::Console,
            appearance: Appearance::Light,
            themes: NamedThemes {
                light: None,
                dark: Some("tokyo-night-storm".into()),
            },
            follow_omarchy: true,
            keymap: [
                ("new-query".to_owned(), "cmd-shift-n".to_owned()),
                ("history".to_owned(), String::new()),
            ]
            .into(),
            diagram: DiagramSettings {
                lines: DiagramLines::SmoothStep,
                minimap: true,
                flow: false,
            },
            ui_size: UiSize::Custom,
            ui_text_size: Some(14),
            ui_font: Some("Menlo".into()),
            editor: EditorSettings {
                font_size: 14,
                soft_wrap: true,
                ..EditorSettings::default()
            },
            grid_density: GridDensity::Regular,
            query: QuerySettings {
                row_limit: 500,
                page_size: 200,
                script_errors: crate::ScriptErrors::Continue,
                table_sql: false,
                table_sql_lines: Some(5),
            },
            map: MapSettings { street_map: true },
            confirm: Confirmations {
                delete_connection: false,
                ..Confirmations::default()
            },
            updates: UpdateSettings {
                check: false,
                whats_new: false,
            },
            startup: StartupSettings {
                open_last_session: false,
            },
            assistant: AssistantSettings {
                url: "http://localhost:11434/v1".into(),
                model: "qwen3".into(),
            },
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), Ok(settings));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("appearance = \"light\""), "{text}");
        assert!(text.contains("lines = \"smooth_step\""), "{text}");
        assert!(text.contains("dark = \"tokyo-night-storm\""), "{text}");
        assert!(!text.contains("light ="), "{text}");
        assert!(text.contains("new-query = \"cmd-shift-n\""), "{text}");
        assert!(text.contains("ui_size = \"custom\""), "{text}");
        assert!(text.contains("ui_text_size = 14"), "{text}");
        assert!(text.contains("street_map = true"), "{text}");
        assert!(text.contains("grid_density = \"regular\""), "{text}");
        assert!(
            text.contains("[updates]\ncheck = false\nwhats_new = false"),
            "{text}"
        );

        std::fs::write(&path, "vim_mode = true\nfrom_the_future = 3\n").unwrap();
        assert_eq!(
            Settings::load(&path),
            Ok(Settings {
                vim_mode: true,
                appearance: Appearance::Dark,
                themes: NamedThemes::default(),
                keymap: BTreeMap::new(),
                diagram: DiagramSettings::default(),
                ..Settings::default()
            })
        );
        assert!(Settings::default().updates.check, "updates are looked for");
        std::fs::write(&path, "").unwrap();
        assert_eq!(Settings::load(&path), Ok(Settings::default()));
    }

    #[test]
    fn keys_are_the_saved_names_and_lead_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        for appearance in Appearance::ALL {
            assert_eq!(Appearance::from_key(appearance.key()), Some(appearance));
            let settings = Settings {
                appearance,
                ..Settings::default()
            };
            settings.save(&path).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let line = format!("appearance = \"{}\"", appearance.key());
            assert!(text.contains(&line), "{text}");
        }
        for lines in DiagramLines::ALL {
            assert_eq!(DiagramLines::from_key(lines.key()), Some(lines));
            let settings = Settings {
                diagram: DiagramSettings {
                    lines,
                    ..DiagramSettings::default()
                },
                ..Settings::default()
            };
            settings.save(&path).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let line = format!("lines = \"{}\"", lines.key());
            assert!(text.contains(&line), "{text}");
        }
        assert_eq!(Appearance::from_key("Light"), None);
        assert_eq!(DiagramLines::from_key(""), None);
    }

    #[test]
    fn a_corrupt_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "vim_mode = maybe").unwrap();
        assert!(Settings::load(&path).is_err());
    }

    #[test]
    fn picking_an_appearance_stops_following_omarchy() {
        let mut settings = Settings {
            follow_omarchy: true,
            ..Settings::default()
        };
        settings.pick_appearance(Appearance::Dark);
        assert_eq!(
            (settings.appearance, settings.follow_omarchy),
            (Appearance::Dark, false)
        );
    }
}
