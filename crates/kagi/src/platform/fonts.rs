/*!
 * The installed fonts Settings offers, monospace or not. Found once: fonts are measured, which
 * takes a moment.
 */

use gpui::{App, Global, SharedString, font, px};

/// The installed font families by name, once found.
#[derive(Clone)]
pub struct Installed {
    /// Every glyph as wide as the next.
    pub monospace: Vec<SharedString>,
    /// The rest.
    pub proportional: Vec<SharedString>,
}

impl Global for Installed {}

/// The installed font families, monospace or not.
pub fn installed(cx: &mut App) -> Installed {
    if let Some(found) = cx.try_global::<Installed>() {
        return found.clone();
    }
    let text = cx.text_system();
    let size = px(12.);
    let (monospace, proportional): (Vec<SharedString>, Vec<SharedString>) = text
        .all_font_names()
        .into_iter()
        // macOS's hidden system fonts (".SF NS Mono") aren't for picking.
        .filter(|name| !name.starts_with('.'))
        .map(SharedString::from)
        .partition(|name| {
            let id = text.resolve_font(&font(name.clone()));
            match (text.advance(id, size, 'i'), text.advance(id, size, 'W')) {
                (Ok(narrow), Ok(wide)) => (narrow.width - wide.width).abs() < px(0.01),
                _ => false,
            }
        });
    let found = Installed {
        monospace,
        proportional,
    };
    cx.set_global(found.clone());
    found
}
