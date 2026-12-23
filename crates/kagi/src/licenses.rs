//! The licences Settings shows, built into the app so every copy has them.

use gpui::{App, Window};
use ui::{Toast, ToastVariant, WindowExt as _};

const KAGI: &str = include_str!("../../../packaging/LICENSE.txt");
const THIRD_PARTY: &str = include_str!("../../../packaging/THIRD-PARTY-LICENSES.txt");

fn text() -> String {
    format!("{KAGI}\n\n{THIRD_PARTY}")
}

/// Opens the licences in the system's text viewer.
pub fn open(window: &mut Window, cx: &mut App) {
    let path = std::env::temp_dir().join("Kagi licenses.txt");
    let written = cx.background_executor().spawn({
        let path = path.clone();
        async move { std::fs::write(&path, text()) }
    });
    window
        .spawn(cx, async move |cx| {
            let result = written.await;
            cx.update(|window, cx| match result {
                Ok(()) => cx.open_with_system(&path),
                Err(error) => {
                    window.push_toast(
                        cx,
                        Toast::new("Could not show the licenses")
                            .description(error.to_string())
                            .variant(ToastVariant::Destructive),
                    );
                }
            })
            .ok();
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_name_what_kagi_is_built_with() {
        let text = text();
        assert!(text.starts_with("Kagi is licensed under either of the MIT licence or the Apache"));
        for name in [
            "gpui",
            "JetBrains Mono",
            "SIL Open Font License",
            "Catppuccin",
            "rusqlite",
        ] {
            assert!(text.contains(name), "{name}");
        }
    }
}
