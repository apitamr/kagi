/*!
 * A sharp, boxy component library for [GPUI](https://www.gpui.rs).
 *
 * Visual language: shadcn/ui's *Lyra* style — monospace type, compact
 * controls, 1px borders and **no rounded corners anywhere**.
 *
 * ```ignore
 * gpui_platform::application().with_assets(ui::Assets).run(|cx| {
 *     ui::init(cx);
 *     // open windows...
 * });
 * ```
 */

mod assets;
pub mod components;
pub mod edit;
mod icon;
mod overlay;
mod root;
mod styled;
pub mod theme;
mod window_frame;

pub use assets::{Assets, ChainedAssets};
pub use components::*;
pub use icon::{Icon, IconName};
pub use overlay::{PopupAlign, PopupTrigger};
pub use root::{MAX_TOASTS, Root, WindowExt};
pub use styled::{
    DISABLED_OPACITY, Disableable, FocusRingExt, RowStateExt, ScrollContainExt, Selectable,
    Sizable, StyledExt,
};

use gpui::App;

/**
 * Initializes the library: theme global, fonts and component keybindings.
 *
 * Call once, before opening any window.
 */
pub fn init(cx: &mut App) {
    theme::Theme::init(cx);
    if let Err(err) = assets::load_fonts(cx) {
        eprintln!("ui: failed to load bundled fonts: {err:#}");
    }
    components::init(cx);
    overlay::init(cx);
    root::init(cx);
}

/// Everything needed to build UIs with this library.
pub mod prelude {
    pub use gpui::prelude::*;

    pub use crate::components::*;
    pub use crate::icon::{Icon, IconName};
    pub use crate::overlay::{PopupAlign, PopupTrigger};
    pub use crate::root::{Root, WindowExt};
    pub use crate::styled::{
        Disableable, FocusRingExt, RowStateExt, ScrollContainExt, Selectable, Sizable, StyledExt,
    };
    pub use crate::theme::{
        AccentColor, ActiveTheme, BaseColor, ControlStyle, Radius, RadiusPreset, Size,
        TerminalTheme, Theme, ThemeMode,
    };
}
