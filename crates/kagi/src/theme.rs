//! The single place that decides how kagi looks; components read the theme.

use gpui::{App, SharedString, Subscription, Window, WindowAppearance};
use kagi_core::{Appearance, DesignStyle, NamedThemes, Settings, ThemeCandidate};
use ui::{prelude::*, theme::ThemeColors};

use crate::state::app_settings;

/// A style's base corner radius: `Md` for controls; containers and cards step up from it.
fn radius(style: DesignStyle) -> RadiusPreset {
    match style {
        DesignStyle::Raised => RadiusPreset::Lg,
        DesignStyle::Console => RadiusPreset::Sm,
    }
}

/// Every button's and toggle's size, the library's own included.
pub const BUTTON_SIZE: Size = Size::XSmall;

/// The system's own font; GPUI resolves the name on every platform.
pub const SYSTEM_FONT: &str = ".SystemUIFont";

/// Installs the app look. Call after `ui::init` and `app_settings::init`, before opening a window.
pub fn apply(cx: &mut App) {
    Theme::set_button_size(Some(BUTTON_SIZE), cx);
    refresh(cx.window_appearance(), cx);
}

/// Shows the size, font, mode and colors the settings ask for, given the OS appearance `os`.
pub fn refresh(os: WindowAppearance, cx: &mut App) {
    apply_style(cx);
    apply_size_and_font(cx);
    if let Some(look) = omarchy_look(cx) {
        let theme = cx.theme();
        match look {
            Ok(named) if theme.terminal != Some(named) => Theme::set_terminal(named, cx),
            // A theme of Omarchy's own with no near match: its mode.
            Err(mode) if theme.terminal.is_some() || theme.mode != mode => {
                Theme::set_mode(mode, cx);
            }
            Ok(_) | Err(_) => {}
        }
        return;
    }
    let mode = mode_for(app_settings::appearance(cx), os);
    if let Some(named) = named_theme(app_settings::current(cx), mode) {
        if cx.theme().terminal != Some(named) {
            Theme::set_terminal(named, cx);
        }
        return;
    }
    let theme = cx.theme();
    if theme.terminal.is_some() || theme.mode != mode {
        Theme::set_mode(mode, cx);
    }
}

/// A style as the components know it.
pub fn control_style(style: DesignStyle) -> ControlStyle {
    match style {
        DesignStyle::Raised => ControlStyle::Raised,
        DesignStyle::Console => ControlStyle::Console,
    }
}

fn apply_style(cx: &mut App) {
    let style = app_settings::current(cx).style;
    let controls = control_style(style);
    let radius: gpui::Pixels = radius(style).into();
    let metrics = cx.theme().metrics;
    if metrics.style != controls || metrics.radius != radius {
        Theme::set_style(controls, cx);
        Theme::set_radius(radius, cx);
    }
}

fn apply_size_and_font(cx: &mut App) {
    let scale = app_settings::current(cx).ui_scale();
    if (ui::theme::ui_scale() - scale).abs() > f32::EPSILON {
        Theme::set_ui_scale(scale, cx);
    }
    let family: SharedString =
        app_settings::ui_font(cx).map_or(ui::theme::FONT_FAMILY.into(), Into::into);
    if cx.theme().font_family != family {
        Theme::set_font_family(family, cx);
    }
}

/// `Err` is Omarchy's mode, where no named theme is near its own.
fn omarchy_look(cx: &App) -> Option<Result<&'static TerminalTheme, ThemeMode>> {
    if !app_settings::current(cx).follow_omarchy {
        return None;
    }
    let theme = cx.try_global::<OmarchyNow>()?.0.as_ref()?;
    let candidates: Vec<ThemeCandidate<'static>> = TerminalTheme::all()
        .iter()
        .map(|t| ThemeCandidate {
            id: t.id,
            light: t.mode == ThemeMode::Light,
            background: t.colors.background,
        })
        .collect();
    let mode = if theme.light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Some(
        kagi_core::match_theme(theme, &candidates)
            .and_then(TerminalTheme::find)
            .ok_or(mode),
    )
}

struct OmarchyNow(Option<kagi_core::OmarchyTheme>);

impl gpui::Global for OmarchyNow {}

/// Follows Omarchy's theme switcher while the settings follow it; nothing where it isn't installed.
pub fn watch_omarchy(cx: &mut App) {
    let Some(home) = dirs::home_dir().filter(|home| kagi_core::omarchy_dir(home).is_dir()) else {
        return;
    };
    cx.spawn(async move |cx| {
        loop {
            let home = home.clone();
            let now = cx
                .background_executor()
                .spawn(async move { kagi_core::current_theme(&home) })
                .await;
            cx.update(|cx| {
                if cx.try_global::<OmarchyNow>().map(|shown| &shown.0) != Some(&now) {
                    cx.set_global(OmarchyNow(now));
                    refresh(cx.window_appearance(), cx);
                }
            });
            cx.background_executor().timer(OMARCHY_EVERY).await;
        }
    })
    .detach();
}

const OMARCHY_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// The named theme shown in `mode`, if this build knows it and it is of that mode.
pub fn named_theme(settings: &Settings, mode: ThemeMode) -> Option<&'static TerminalTheme> {
    let (themes, style) = (&settings.themes, settings.style);
    let id = match mode {
        ThemeMode::Light => themes.light_id(style),
        ThemeMode::Dark => themes.dark_id(style),
    };
    TerminalTheme::find(id).filter(|theme| theme.mode == mode)
}

/// The colors `mode` shows in, by the theme picked for it.
pub fn mode_colors(mode: ThemeMode, cx: &App) -> ThemeColors {
    match (named_theme(app_settings::current(cx), mode), mode) {
        (Some(theme), _) => theme.theme_colors(),
        (None, ThemeMode::Light) => ThemeColors::light(),
        (None, ThemeMode::Dark) => ThemeColors::dark(),
    }
}

/// Picks the named theme for `mode`; `None` is the Default look.
pub fn set_named_theme(settings: &mut Settings, mode: ThemeMode, id: Option<&str>) {
    let (themes, style) = (&mut settings.themes, settings.style);
    match mode {
        ThemeMode::Light => themes.light = NamedThemes::saved(id, style.light_theme()),
        ThemeMode::Dark => themes.dark = NamedThemes::saved(id, style.dark_theme()),
    }
}

/// Keeps the theme in step with the OS appearance while `window` is open.
pub fn follow_system(window: &Window) -> Subscription {
    window.observe_window_appearance(|window, cx| refresh(window.appearance(), cx))
}

fn mode_for(appearance: Appearance, os: WindowAppearance) -> ThemeMode {
    match (appearance, os) {
        (Appearance::Light, _) => ThemeMode::Light,
        (Appearance::Dark, _) => ThemeMode::Dark,
        (Appearance::System, WindowAppearance::Dark | WindowAppearance::VibrantDark) => {
            ThemeMode::Dark
        }
        (Appearance::System, WindowAppearance::Light | WindowAppearance::VibrantLight) => {
            ThemeMode::Light
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_theme_shows_only_in_its_mode() {
        let with = |themes| Settings {
            themes,
            ..Settings::default()
        };
        let themes = with(NamedThemes {
            light: Some("solarized-light".into()),
            dark: Some("solarized-light".into()),
        });
        let named = |mode| named_theme(&themes, mode).map(|theme| theme.id);
        assert_eq!(named(ThemeMode::Light), Some("solarized-light"));
        assert_eq!(named(ThemeMode::Dark), None);
        let unknown = with(NamedThemes {
            light: Some("from-a-newer-build".into()),
            dark: None,
        });
        assert_eq!(named_theme(&unknown, ThemeMode::Light), None);
        assert_eq!(
            named_theme(&unknown, ThemeMode::Dark).map(|theme| theme.id),
            Some("kagi-dark")
        );
    }

    #[test]
    fn the_system_appearance_is_followed_unless_one_is_chosen() {
        let system = |os| mode_for(Appearance::System, os);
        assert_eq!(system(WindowAppearance::Dark), ThemeMode::Dark);
        assert_eq!(system(WindowAppearance::VibrantDark), ThemeMode::Dark);
        assert_eq!(system(WindowAppearance::Light), ThemeMode::Light);
        assert_eq!(system(WindowAppearance::VibrantLight), ThemeMode::Light);
        assert_eq!(
            mode_for(Appearance::Light, WindowAppearance::Dark),
            ThemeMode::Light
        );
        assert_eq!(
            mode_for(Appearance::Dark, WindowAppearance::Light),
            ThemeMode::Dark
        );
    }
}
