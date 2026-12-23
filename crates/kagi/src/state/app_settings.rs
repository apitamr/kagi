//! The app's preferences as a GPUI global, changed through [`change`] or [`update`].

use std::{collections::BTreeMap, path::PathBuf};

use gpui::{App, Global, Window};
use kagi_core::{
    Appearance, DiagramSettings, EditorSettings, Error, GridDensity, MapSettings, QuerySettings,
    Result, Settings, UiSize,
};
use ui::{Toast, ToastVariant, WindowExt as _};

use crate::theme;
use crate::{dev::demo, platform::storage};

/// The loaded settings and where to save them.
pub struct AppSettings {
    settings: Settings,
    /**
     * `None` when changes must not be written: demo mode, or a settings
     * file that could not be read (so it is never overwritten).
     */
    path: Option<PathBuf>,
}

impl Global for AppSettings {}

/// Loads the settings into the global; returns why they could not be read, if so.
pub fn init(cx: &mut App) -> Option<Error> {
    let (settings, path, error) = if demo::enabled() {
        (Settings::default(), None, None)
    } else {
        match storage::settings_path().and_then(|path| Ok((Settings::load(&path)?, path))) {
            Ok((settings, path)) => (settings, Some(path), None),
            Err(error) => (Settings::default(), None, Some(error)),
        }
    };
    cx.set_global(AppSettings { settings, path });
    error
}

/// Installs `settings` without a file, so nothing is read or written.
#[cfg(any(test, feature = "snapshot"))]
pub fn init_in_memory(settings: Settings, cx: &mut App) {
    cx.set_global(AppSettings {
        settings,
        path: None,
    });
}

/// All the settings, for comparing a part of them with the defaults.
pub fn current(cx: &App) -> &Settings {
    &cx.global::<AppSettings>().settings
}

/// Which warnings ask before going on.
pub fn confirm(cx: &App) -> kagi_core::Confirmations {
    cx.global::<AppSettings>().settings.confirm
}

/// Whether the SQL editor uses Vim key bindings.
pub fn vim_mode(cx: &App) -> bool {
    cx.global::<AppSettings>().settings.vim_mode
}

/// Light, dark, or the operating system's choice.
pub fn appearance(cx: &App) -> Appearance {
    cx.global::<AppSettings>().settings.appearance
}

/// How big the UI draws.
pub fn ui_size(cx: &App) -> UiSize {
    cx.global::<AppSettings>().settings.ui_size
}

/// The UI's font family; `None` is the bundled font.
pub fn ui_font(cx: &App) -> Option<String> {
    cx.global::<AppSettings>().settings.ui_font.clone()
}

/// The SQL editor's look and behaviour.
pub fn editor(cx: &App) -> EditorSettings {
    cx.global::<AppSettings>().settings.editor.clone()
}

/// The grids' row height.
pub fn grid_density(cx: &App) -> GridDensity {
    cx.global::<AppSettings>().settings.grid_density
}

/// How much a query or a table page reads.
pub fn query(cx: &App) -> QuerySettings {
    cx.global::<AppSettings>().settings.query
}

/// The keyboard shortcuts changed from the defaults, by command id.
pub fn keymap(cx: &App) -> BTreeMap<String, String> {
    cx.global::<AppSettings>().settings.keymap.clone()
}

/// What a result's map draws under its shapes.
pub fn map(cx: &App) -> MapSettings {
    cx.global::<AppSettings>().settings.map
}

/// How the schema diagram looks.
pub fn diagram(cx: &App) -> DiagramSettings {
    cx.global::<AppSettings>().settings.diagram
}

/**
 * Changes the settings with `change`; if anything changed, the theme follows and they are
 * saved. A failed save still applies for this session.
 */
pub fn update(change: impl FnOnce(&mut Settings), cx: &mut App) -> Result<()> {
    let mut settings = cx.global::<AppSettings>().settings.clone();
    change(&mut settings);
    if settings == cx.global::<AppSettings>().settings {
        return Ok(());
    }
    cx.global_mut::<AppSettings>().settings = settings;
    theme::refresh(cx.window_appearance(), cx);
    save(cx)
}

/// [`update`] from a control: a failed save is told in a toast.
pub fn change(change: impl FnOnce(&mut Settings), window: &mut Window, cx: &mut App) {
    if let Err(error) = update(change, cx) {
        window.push_toast(
            cx,
            Toast::new("Could not save the setting")
                .description(format!("{error}. It applies until you quit."))
                .variant(ToastVariant::Warning),
        );
    }
}

fn save(cx: &App) -> Result<()> {
    let app = cx.global::<AppSettings>();
    match &app.path {
        Some(path) => app.settings.save(path),
        None => Ok(()),
    }
}
