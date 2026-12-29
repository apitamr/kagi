//! What every window of the app shares.

use gpui::{
    AnyWindowHandle, App, Bounds, Pixels, SharedString, WindowBounds, WindowOptions, px, size,
};

/**
 * The app's identity on the desktop: the bundle identifier on macOS, the
 * window class Wayland and X11 match to `dev.kagi.desktop` (so the
 * dock shows its icon), the `AppUserModelID` on Windows.
 */
pub const APP_ID: &str = "dev.kagi";

/// Height of the title bar.
pub const TITLE_BAR: Pixels = ui::TITLE_BAR_HEIGHT;

/// A split title bar's window buttons: over the sidebar on macOS, over the main pane elsewhere.
pub fn title_bar_controls(over_sidebar: bool) -> ui::WindowControls {
    if cfg!(target_os = "macos") == over_sidebar {
        ui::WindowControls::Auto
    } else {
        ui::WindowControls::None
    }
}

/// A centered window; `min` scales with the UI but never past the opening size.
pub fn centered(
    title: impl Into<SharedString>,
    (width, height): (f32, f32),
    (min_width, min_height): (f32, f32),
    cx: &App,
) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    let scale = ui::theme::ui_scale();
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(
            px((min_width * scale).min(width)),
            px((min_height * scale).min(height)),
        )),
        app_id: Some(APP_ID.into()),
        ..ui::title_bar_window_options_for(title, TITLE_BAR)
    }
}

/// The window to speak in from outside any: the active one, else any open.
pub fn front(cx: &App) -> Option<AnyWindowHandle> {
    cx.active_window().or_else(|| cx.windows().first().copied())
}

/**
 * Opens the links clicked in `viewer`, whose text a model or a server wrote: only the web, never a
 * file or another app.
 */
pub fn open_web_links(viewer: &gpui::Entity<ui::RichTextEditor>, cx: &mut App) {
    cx.subscribe(viewer, |_, event: &ui::RichTextEvent, cx| {
        if let ui::RichTextEvent::LinkClicked(url) = event
            && (url.starts_with("https://") || url.starts_with("http://"))
        {
            cx.open_url(url);
        }
    })
    .detach();
}

/// Shows `toast` in the front window, if one is open.
pub fn toast_in_front(toast: ui::Toast, cx: &mut App) {
    use ui::prelude::*;
    if let Some(window) = front(cx) {
        window
            .update(cx, |_, window, cx| window.push_toast(cx, toast))
            .ok();
    }
}
