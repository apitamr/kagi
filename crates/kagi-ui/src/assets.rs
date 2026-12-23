//! Embedded assets: the UI font and icon SVGs.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, SharedString};
use rust_embed::RustEmbed;

/// Asset source for this library's icons.
///
/// Pass it to your application so [`crate::Icon`] can resolve its SVGs:
///
/// ```ignore
/// gpui_platform::application().with_assets(ui::Assets).run(|cx| { ui::init(cx); /* ... */ });
/// ```
#[derive(RustEmbed)]
#[folder = "assets"]
#[include = "icons/*.svg"]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::get(path).map(|file| file.data))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Self::iter()
            .filter(|p| p.starts_with(path))
            .map(SharedString::from)
            .collect())
    }
}

impl Assets {
    /// Layers your app's assets (see [`crate::Icon::custom`]) over the library's.
    /// Yours are looked up first, so the same path replaces a bundled icon.
    ///
    /// ```ignore
    /// gpui_platform::application().with_assets(ui::Assets::chain(MyAssets)).run(|cx| { /* ... */ });
    /// ```
    #[must_use]
    pub fn chain<A: AssetSource>(app_assets: A) -> ChainedAssets<A> {
        ChainedAssets(app_assets)
    }
}

/// Your app's assets layered over the library's; see [`Assets::chain`].
pub struct ChainedAssets<A>(A);

impl<A: AssetSource> AssetSource for ChainedAssets<A> {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match self.0.load(path)? {
            Some(data) => Ok(Some(data)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = self.0.list(path)?;
        for bundled in Assets.list(path)? {
            if !paths.contains(&bundled) {
                paths.push(bundled);
            }
        }
        Ok(paths)
    }
}

/// The bundled `JetBrains` Mono faces.
pub(crate) const FONTS: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
];

/// Registers the bundled `JetBrains` Mono faces with GPUI's text system.
pub(crate) fn load_fonts(cx: &App) -> Result<()> {
    cx.text_system()
        .add_fonts(FONTS.iter().map(|font| Cow::Borrowed(*font)).collect())
}
