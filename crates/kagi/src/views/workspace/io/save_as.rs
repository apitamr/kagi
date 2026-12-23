//! Saving a picture the app drew (the diagram, a map) to a file the user picks.

use std::path::PathBuf;

use gpui::{App, Window};
use ui::prelude::*;

/// How much larger than its size a picture is drawn, so it stays sharp on a high-density screen.
pub const PICTURE_SCALE: f32 = 2.;

/// Where a save or download panel opens: Downloads, else the home folder.
pub fn save_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Asks where to save `bytes` (named `name` at first), then writes them; `what` names it in a failure's toast.
pub fn save_as(name: &str, bytes: Vec<u8>, what: &'static str, window: &mut Window, cx: &mut App) {
    let chosen = cx.prompt_for_new_path(&save_dir(), Some(name));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let target = path.clone();
            let written = cx
                .background_executor()
                .spawn(async move { std::fs::write(&target, bytes) })
                .await;
            cx.update(|window, cx| {
                let file = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                let toast = match written {
                    Ok(()) => Toast::new(format!("Saved \u{201c}{file}\u{201d}"))
                        .variant(ToastVariant::Success),
                    Err(error) => Toast::new(format!("Could not save {what}"))
                        .description(error.to_string())
                        .variant(ToastVariant::Destructive),
                };
                window.push_toast(cx, toast);
            })
            .ok();
        })
        .detach();
}
