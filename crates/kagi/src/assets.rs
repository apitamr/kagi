//! The app's own embedded assets, layered over `ui::Assets` (see `main`).

use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, SharedString};
use kagi_core::{ConnectionProfile, DatabaseType, GENERIC_LOGO};
use rust_embed::RustEmbed;
use ui::prelude::*;

/// The app icon (shown in Settings › About) and the engine logos.
#[derive(RustEmbed)]
#[folder = "../../brand"]
#[include = "icon/*.svg"]
#[include = "engines/*.svg"]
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

/// The asset path of a database type's logo.
pub fn database_type_icon(database: &DatabaseType, cx: &App) -> SharedString {
    logo(database.logo, cx)
}

/// The asset path of a connection's logo.
pub fn profile_icon(profile: &ConnectionProfile, cx: &App) -> SharedString {
    type_icon(profile.database_type(), cx)
}

/// The logo of `database`, or the generic one without a type.
pub fn type_icon(database: Option<&DatabaseType>, cx: &App) -> SharedString {
    logo(database.map_or(GENERIC_LOGO, |t| t.logo), cx)
}

/// The asset path of the app icon.
pub fn app_icon(cx: &App) -> SharedString {
    format!("icon/kagi{}.svg", dark_suffix(cx)).into()
}

fn logo(name: &str, cx: &App) -> SharedString {
    format!("engines/{name}{}.svg", dark_suffix(cx)).into()
}

fn dark_suffix(cx: &App) -> &'static str {
    if cx.theme().mode.is_dark() {
        "-dark"
    } else {
        ""
    }
}
