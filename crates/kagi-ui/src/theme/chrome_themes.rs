/*!
 * Themes that author their surfaces instead of deriving them.
 *
 * A terminal theme has one background to mix every surface from, which
 * leaves bars, panels and hovers a shade apart. These set each level
 * themselves, in the colors of Zed's One themes, which it publishes under
 * the MIT License (© 2014 GitHub Inc.), or in the app's own (`kagi-…`). Text on them is still checked by
 * `terminal.rs`'s tests; the ring stays derived, as a cell cursor must show.
 */

// Colors as the themes write them, `0xRRGGBB`.
#![allow(clippy::unreadable_literal)]

use super::{
    ThemeColors, ThemeMode,
    color::hex,
    terminal::{TerminalColors, TerminalTheme},
};

/// A theme and the surfaces it authors, as `0xRRGGBB`.
pub(super) struct ChromeTheme {
    /// Its colors for everything still derived: text, code, the primary.
    pub theme: TerminalTheme,
    muted_foreground: u32,
    chrome: u32,
    panel: u32,
    element: u32,
    hover: u32,
    /// Pressed and selected alike.
    active: u32,
    border: u32,
    /// A control's own border.
    input: u32,
    border_variant: u32,
    /// Menus, dialogs and cards.
    popover: u32,
}

impl ChromeTheme {
    /// `derived` with this theme's surfaces in place.
    pub(super) fn over(&self, derived: &ThemeColors) -> ThemeColors {
        let (panel, hover, active) = (hex(self.panel), hex(self.hover), hex(self.active));
        ThemeColors {
            muted_foreground: hex(self.muted_foreground),
            card: hex(self.popover),
            popover: hex(self.popover),
            secondary: hex(self.element),
            muted: hover,
            accent: active,
            border: hex(self.border),
            input: hex(self.input),
            chrome: hex(self.chrome),
            panel,
            element_hover: hover,
            element_active: active,
            element_selected: active,
            border_variant: hex(self.border_variant),
            ..*derived
        }
    }
}

/// The theme with `id`, if it authors its surfaces.
pub(super) fn authored(id: &str) -> Option<&'static ChromeTheme> {
    THEMES.iter().find(|authored| authored.theme.id == id)
}

/// The authored themes.
#[rustfmt::skip]
pub(super) const THEMES: &[ChromeTheme] = &[
    ChromeTheme {
        theme: TerminalTheme {
            id: "kagi-light",
            name: "Kagi Light",
            mode: ThemeMode::Light,
            colors: TerminalColors {
                background: 0xffffff,
                foreground: 0x1b1c20,
                selection: 0x1f5fd0,
                ansi: [0x1b1c20, 0xb3261e, 0x1a7a42, 0x8a5a00, 0x1f5fd0, 0x8a2da8, 0x0b7285, 0xc9cbd2, 0x5b5d66, 0xb3261e, 0x1a7a42, 0x8a5a00, 0x1f5fd0, 0x8a2da8, 0x0b7285, 0xffffff],
            },
        },
        muted_foreground: 0x5b5d66,
        chrome: 0xf4f4f6,
        panel: 0xf4f4f6,
        element: 0xecedf0,
        hover: 0xe9eaee,
        active: 0xd6e4fb,
        border: 0xdcdde2,
        input: 0xcdced5,
        border_variant: 0xe6e7eb,
        popover: 0xffffff,
    },
    ChromeTheme {
        theme: TerminalTheme {
            id: "kagi-dark",
            name: "Kagi Dark",
            mode: ThemeMode::Dark,
            colors: TerminalColors {
                background: 0x1c1d21,
                foreground: 0xe9eaee,
                selection: 0x4c8df6,
                ansi: [0x1c1d21, 0xff8a80, 0x6fcf97, 0xe9b872, 0x4c8df6, 0xd59bf0, 0x6fd0dc, 0xc9ccd6, 0x8b8f9b, 0xff8a80, 0x6fcf97, 0xe9b872, 0x7fb0ff, 0xd59bf0, 0x6fd0dc, 0xffffff],
            },
        },
        muted_foreground: 0xa6a9b3,
        chrome: 0x25262b,
        panel: 0x25262b,
        element: 0x2f3037,
        hover: 0x313239,
        active: 0x2b3f63,
        border: 0x383a42,
        input: 0x4a4c56,
        border_variant: 0x2e3037,
        popover: 0x2a2b31,
    },
    ChromeTheme {
        theme: TerminalTheme {
            id: "kagi-console-light",
            name: "Kagi Console Light",
            mode: ThemeMode::Light,
            colors: TerminalColors {
                background: 0xffffff,
                foreground: 0x1a1d22,
                selection: 0x0f62b8,
                ansi: [0x1b1c20, 0xb3261e, 0x1a7a42, 0x8a5a00, 0x0f62b8, 0x8a2da8, 0x0b7285, 0xc9cbd2, 0x5b5d66, 0xb3261e, 0x1a7a42, 0x8a5a00, 0x0f62b8, 0x8a2da8, 0x0b7285, 0xffffff],
            },
        },
        muted_foreground: 0x535b67,
        chrome: 0xf2f4f7,
        panel: 0xf2f4f7,
        element: 0xe9edf2,
        hover: 0xe7ebf0,
        active: 0xcfe2f8,
        border: 0xd3d8df,
        input: 0xb4bcc7,
        border_variant: 0xe2e6eb,
        popover: 0xffffff,
    },
    ChromeTheme {
        theme: TerminalTheme {
            id: "kagi-console-dark",
            name: "Kagi Console Dark",
            mode: ThemeMode::Dark,
            colors: TerminalColors {
                background: 0x15171b,
                foreground: 0xe8eaee,
                selection: 0x6cb6ff,
                ansi: [0x15171b, 0xff8f85, 0x58c98a, 0xe9b872, 0x6cb6ff, 0xcf9bf5, 0x6fd0dc, 0xc9ced8, 0x8a92a0, 0xff8f85, 0x58c98a, 0xe9b872, 0x8cc7ff, 0xcf9bf5, 0x6fd0dc, 0xffffff],
            },
        },
        muted_foreground: 0xa0a7b3,
        chrome: 0x1b1e23,
        panel: 0x1b1e23,
        element: 0x23272e,
        hover: 0x24282f,
        active: 0x24405c,
        border: 0x30353d,
        input: 0x454c57,
        border_variant: 0x262a31,
        popover: 0x1b1e23,
    },
    ChromeTheme {
        theme: TerminalTheme {
            id: "zed-one-dark",
            name: "Zed One Dark",
            mode: ThemeMode::Dark,
            colors: TerminalColors {
                background: 0x282c33,
                foreground: 0xdce0e5,
                selection: 0x74ade8,
                ansi: [0x282c34, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf, 0x636d83, 0xea858b, 0xaad581, 0xffd885, 0x85c1ff, 0xd398eb, 0x6ed5de, 0xfafafa],
            },
        },
        muted_foreground: 0xa9afbc,
        chrome: 0x3b414d,
        panel: 0x2f343e,
        element: 0x2e343e,
        hover: 0x363c46,
        active: 0x454a56,
        border: 0x464b57,
        input: 0x464b57,
        border_variant: 0x363c46,
        popover: 0x2f343e,
    },
    ChromeTheme {
        theme: TerminalTheme {
            id: "zed-one-light",
            name: "Zed One Light",
            mode: ThemeMode::Light,
            colors: TerminalColors {
                background: 0xfafafa,
                foreground: 0x242529,
                selection: 0x5c78e2,
                ansi: [0x000000, 0xde3e35, 0x3f953a, 0xd2b67c, 0x2f5af3, 0x950095, 0x0997b3, 0xbbbbbb, 0x000000, 0xde3e35, 0x3f953a, 0xd2b67c, 0x2f5af3, 0xa00095, 0x0bbcd6, 0xffffff],
            },
        },
        muted_foreground: 0x58585a,
        chrome: 0xdcdcdd,
        panel: 0xebebec,
        element: 0xebebec,
        hover: 0xdfdfe0,
        active: 0xcacaca,
        border: 0xc9c9ca,
        input: 0xc9c9ca,
        border_variant: 0xdfdfe0,
        popover: 0xebebec,
    },
];
