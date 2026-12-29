//! Preferences: size, fonts, the editor, grids and row limits, each kept in range by an accessor.

use serde::{Deserialize, Serialize};

/// How big the whole UI draws: controls, paddings, radii and text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiSize {
    /// Smaller: the most on screen (11px text).
    Compact,
    /// Easy on the eyes: 13px text, as macOS sets its own.
    #[default]
    Default,
    /// Larger, for big screens or tired eyes (15px text).
    Comfortable,
    /// The text size the user typed, in pixels (`Settings::ui_text_size`).
    Custom,
}

impl UiSize {
    /// Every size, the presets smallest first, then Custom.
    pub const ALL: [Self; 4] = [
        Self::Compact,
        Self::Default,
        Self::Comfortable,
        Self::Custom,
    ];

    /// Its text size in pixels; Custom says Default's, where it starts.
    #[must_use]
    pub fn text_size(self) -> u16 {
        match self {
            Self::Compact => 11,
            Self::Default | Self::Custom => 13,
            Self::Comfortable => 15,
        }
    }

    /// A stable name, as saved.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Default => "default",
            Self::Comfortable => "comfortable",
            Self::Custom => "custom",
        }
    }

    /// The size whose [`Self::key`] is `key`, if any.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|size| size.key() == key)
    }

    /// Its name in Settings.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Default => "Default",
            Self::Comfortable => "Comfortable",
            Self::Custom => "Custom",
        }
    }
}

/// The design's text size in pixels: what a UI scale of 1.0 draws.
pub const DESIGN_TEXT_SIZE: u16 = 12;
/// Smallest and largest custom text size, in pixels.
pub const UI_TEXT_SIZES: std::ops::RangeInclusive<u16> = 9..=18;

/// How big `size` draws, as a multiple of the design; Custom's `text_size` kept in [`UI_TEXT_SIZES`].
#[must_use]
pub fn custom_scale(size: UiSize, text_size: Option<u16>) -> f32 {
    let px = match size {
        UiSize::Custom => text_size
            .unwrap_or(UiSize::Default.text_size())
            .clamp(*UI_TEXT_SIZES.start(), *UI_TEXT_SIZES.end()),
        preset => preset.text_size(),
    };
    f32::from(px) / f32::from(DESIGN_TEXT_SIZE)
}

/// How tall the rows of result and table grids are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GridDensity {
    /// Low rows: the most data on screen.
    Compact,
    /// Taller rows.
    #[default]
    Regular,
}

impl GridDensity {
    /// Both densities, densest first.
    pub const ALL: [Self; 2] = [Self::Compact, Self::Regular];

    /// A stable name, as saved.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Regular => "regular",
        }
    }

    /// The density whose [`Self::key`] is `key`, if any.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|density| density.key() == key)
    }

    /// Its name in Settings.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Regular => "Regular",
        }
    }
}

/// Smallest and largest editor font size, in points.
pub const EDITOR_FONT_SIZES: std::ops::RangeInclusive<u16> = 8..=32;
/// Smallest and largest line spacing, in percent of the font size.
pub const LINE_SPACINGS: std::ops::RangeInclusive<u16> = 100..=250;
/// The tab sizes offered.
pub const TAB_SIZES: [u8; 3] = [2, 4, 8];
/// Smallest and largest number of rows a query or a page reads.
pub const ROW_LIMITS: std::ops::RangeInclusive<usize> = 10..=100_000;

/// The SQL editor's look and behaviour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorSettings {
    /// Its font family; `None` is the UI's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Its font size, in points (see [`Self::font_size`]).
    pub font_size: u16,
    /// Line height in percent of the font size (see [`Self::line_spacing`]).
    pub line_spacing: u16,
    /// Columns a tab takes (see [`Self::tab_size`]).
    pub tab_size: u8,
    /// Long lines wrap instead of scrolling sideways.
    pub soft_wrap: bool,
    /// Line numbers in the gutter.
    pub line_numbers: bool,
    /// SQL checked as it is typed (see `crate::check_sql`).
    pub check_sql: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            font: None,
            font_size: 12,
            line_spacing: 150,
            tab_size: 4,
            soft_wrap: false,
            line_numbers: true,
            check_sql: true,
        }
    }
}

impl EditorSettings {
    /// The font size, kept in [`EDITOR_FONT_SIZES`].
    #[must_use]
    pub fn font_size(&self) -> u16 {
        self.font_size
            .clamp(*EDITOR_FONT_SIZES.start(), *EDITOR_FONT_SIZES.end())
    }

    /// The line height as a multiple of the font size, kept in [`LINE_SPACINGS`].
    #[must_use]
    pub fn line_spacing(&self) -> f32 {
        f32::from(
            self.line_spacing
                .clamp(*LINE_SPACINGS.start(), *LINE_SPACINGS.end()),
        ) / 100.0
    }

    /// The tab size: one of [`TAB_SIZES`], the nearest to what was saved.
    #[must_use]
    pub fn tab_size(&self) -> usize {
        let saved = self.tab_size;
        let nearest = TAB_SIZES
            .into_iter()
            .min_by_key(|size| size.abs_diff(saved))
            .unwrap_or(4);
        usize::from(nearest)
    }
}

/// What a script does when one of its statements fails.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptErrors {
    /// The statements after it don't run.
    #[default]
    Stop,
    /// The statements after it run anyway.
    Continue,
}

impl ScriptErrors {
    /// Both choices, the safer first.
    pub const ALL: [Self; 2] = [Self::Stop, Self::Continue];

    /// A stable name, as saved.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Continue => "continue",
        }
    }

    /// The choice whose [`Self::key`] is `key`, if any.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == key)
    }

    /// Its name in Settings.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Stop => "Stop",
            Self::Continue => "Go on",
        }
    }
}

/// How a result's map draws under its shapes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapSettings {
    /// Draws OpenStreetMap's streets under the shapes, its tiles fetched from the internet.
    pub street_map: bool,
}

/// How much a query or a table page reads, and how a script runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuerySettings {
    /// Rows a query tab shows at most (see [`Self::row_limit`]).
    pub row_limit: usize,
    /// Rows in a table tab's page (see [`Self::page_size`]).
    pub page_size: usize,
    /// What a script does when a statement fails.
    pub script_errors: ScriptErrors,
    /// Whether a table tab shows its page's SQL over the rows, to edit and run.
    pub table_sql: bool,
    /// How many lines tall that SQL is, once dragged (see [`Self::table_sql_lines`]); `None` fits its text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_sql_lines: Option<u8>,
}

impl Default for QuerySettings {
    fn default() -> Self {
        Self {
            row_limit: 1000,
            page_size: 1000,
            script_errors: ScriptErrors::default(),
            table_sql: true,
            table_sql_lines: None,
        }
    }
}

/// The heights a table's SQL can be dragged to, in lines.
pub const TABLE_SQL_LINES: std::ops::RangeInclusive<u8> = 1..=20;

impl QuerySettings {
    /// How many lines tall a table's SQL is, kept in range; `None` fits its text.
    #[must_use]
    pub fn table_sql_lines(&self) -> Option<u8> {
        self.table_sql_lines
            .map(|lines| lines.clamp(*TABLE_SQL_LINES.start(), *TABLE_SQL_LINES.end()))
    }

    /// A query's row limit, kept in [`ROW_LIMITS`].
    #[must_use]
    pub fn row_limit(&self) -> usize {
        self.row_limit.clamp(*ROW_LIMITS.start(), *ROW_LIMITS.end())
    }

    /// A table page's size, kept in [`ROW_LIMITS`].
    #[must_use]
    pub fn page_size(&self) -> usize {
        self.page_size.clamp(*ROW_LIMITS.start(), *ROW_LIMITS.end())
    }
}

/// Which warnings ask before going on; off, the action just happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)] // Independent switches, one per warning.
pub struct Confirmations {
    /// Before deleting a saved connection.
    pub delete_connection: bool,
    /// Before discarding table changes not yet applied, or a transaction not committed.
    pub discard_edits: bool,
    /// Before a connection form with something not saved is closed.
    pub discard_form: bool,
    /// Before closing query tabs whose files have unsaved changes.
    pub close_unsaved: bool,
    /// Before quitting (Cmd+Q).
    pub quit: bool,
    /// Before closing the workspace window, which closes its connections.
    pub close_window: bool,
    /// Before Cmd+W disconnects the front connection while others stay open.
    pub close_connection: bool,
    /// Before dropping an object or emptying a table, with the statement shown.
    pub drop_objects: bool,
    /// Before an `UPDATE` or `DELETE` with no `WHERE` runs.
    pub unbounded_writes: bool,
    /// Before a grid's edits are saved, where the safe mode doesn't ask already.
    pub save_edits: bool,
    /// Before a folder's download goes past `BIG_DOWNLOAD`.
    pub big_downloads: bool,
}

impl Default for Confirmations {
    fn default() -> Self {
        Self {
            delete_connection: true,
            discard_edits: true,
            discard_form: true,
            close_unsaved: true,
            quit: true,
            close_window: true,
            close_connection: true,
            drop_objects: true,
            unbounded_writes: true,
            save_edits: true,
            big_downloads: true,
        }
    }
}

/// What the app says about its updates by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Checks at start and every few hours, and says when one is out.
    pub check: bool,
    /// Says what changed at the first start of a new version.
    pub whats_new: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check: true,
            whats_new: true,
        }
    }
}

/// How the app starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartupSettings {
    /// Reconnects the connections open at the last quit, with their tabs; off by default.
    pub open_last_session: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_scale_up_and_keys_lead_back() {
        assert_eq!(UiSize::default(), UiSize::Default);
        assert!(UiSize::Compact.text_size() < UiSize::Default.text_size());
        assert!(UiSize::Default.text_size() < UiSize::Comfortable.text_size());
        for size in UiSize::ALL {
            assert_eq!(UiSize::from_key(size.key()), Some(size));
        }
        for density in GridDensity::ALL {
            assert_eq!(GridDensity::from_key(density.key()), Some(density));
        }
        for choice in ScriptErrors::ALL {
            assert_eq!(ScriptErrors::from_key(choice.key()), Some(choice));
        }
        let saved: QuerySettings = toml::from_str("row_limit = 50").unwrap();
        assert_eq!(saved.script_errors, ScriptErrors::Stop);
        assert_eq!(saved.row_limit, 50);
        assert_eq!(UiSize::from_key("huge"), None);
    }

    #[test]
    fn a_custom_scale_is_typed_and_kept_in_range() {
        let px = |size, text| (custom_scale(size, text) * 12.0 * 10.0).round() / 10.0;
        assert_eq!(px(UiSize::Comfortable, Some(17)), 15.0, "presets ignore it");
        assert_eq!(px(UiSize::Custom, Some(14)), 14.0);
        assert_eq!(px(UiSize::Custom, None), 13.0, "none is Default's");
        assert_eq!(px(UiSize::Custom, Some(2)), 9.0);
        assert_eq!(px(UiSize::Custom, Some(900)), 18.0);
        let starts = UiSize::ALL.map(UiSize::text_size);
        assert_eq!(starts, [11, 13, 15, 13]);
    }

    #[test]
    fn every_warning_asks_until_turned_off() {
        let asks = Confirmations::default();
        assert!(
            asks.delete_connection
                && asks.discard_edits
                && asks.discard_form
                && asks.close_unsaved
                && asks.quit
                && asks.drop_objects
                && asks.big_downloads
        );
        let partial: Confirmations = toml::from_str("discard_edits = false").unwrap();
        assert!(!partial.discard_edits && partial.delete_connection && partial.close_unsaved);
    }

    #[test]
    fn hand_edited_values_stay_in_range() {
        let wild = EditorSettings {
            font_size: 300,
            line_spacing: 20,
            tab_size: 3,
            ..EditorSettings::default()
        };
        assert_eq!(wild.font_size(), 32);
        assert!((wild.line_spacing() - 1.0).abs() < f32::EPSILON);
        // 3 is as near 2 as 4; the first wins.
        assert_eq!(wild.tab_size(), 2);
        let defaults = EditorSettings::default();
        assert_eq!((defaults.font_size(), defaults.tab_size()), (12, 4));
        assert!((defaults.line_spacing() - 1.5).abs() < f32::EPSILON);

        let queries = QuerySettings {
            row_limit: 0,
            page_size: usize::MAX,
            ..QuerySettings::default()
        };
        assert_eq!((queries.row_limit(), queries.page_size()), (10, 100_000));
        assert_eq!(QuerySettings::default().row_limit(), 1000);
    }
}
