//! Kbd: a keyboard key or shortcut.

use gpui::{
    App, FontWeight, IntoElement, KeybindingKeystroke, Modifiers, SharedString, Window, div,
    prelude::*, px,
};

use crate::styled::StyledExt;
use crate::theme::{ActiveTheme, Radius};

/// A keyboard key cap, e.g. `⌘K`.
#[derive(IntoElement)]
pub struct Kbd {
    keys: SharedString,
}

impl Kbd {
    /// Creates a key cap.
    #[must_use]
    pub fn new(keys: impl Into<SharedString>) -> Self {
        Self { keys: keys.into() }
    }
}

impl RenderOnce for Kbd {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = &cx.theme().colors;
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(20.))
            .min_w(px(20.))
            .px_1()
            .bg(c.muted)
            .radius(Radius::Sm, cx)
            .text_color(c.muted_foreground)
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .child(self.keys)
    }
}

/**
 * A button's shortcut beside its label, in the Console style only: Raised keeps it to the tooltip.
 * Plain text, as a key cap would be a second button in the button.
 */
pub(crate) fn button_keys(keys: Option<SharedString>, cx: &App) -> Option<impl IntoElement> {
    let theme = cx.theme();
    let keys = keys.filter(|keys| !keys.is_empty() && !theme.style().is_raised())?;
    Some(
        div()
            .flex_none()
            .text_size(theme.metrics.font_size_sm)
            .font_weight(FontWeight::NORMAL)
            .opacity(0.7)
            .child(keys),
    )
}

/**
 * How bound keys read on this platform: `⇧⌘E` and `⌘↵` on a Mac,
 * `Ctrl+Shift+E` and `Ctrl+Enter` elsewhere; a chord's keystrokes are
 * separated by spaces. (GPUI's own display keeps `enter` and `ctrl-`.)
 */
#[must_use]
pub fn keys_label(keystrokes: &[KeybindingKeystroke]) -> String {
    keystrokes
        .iter()
        .map(|k| keystroke_label(*k.modifiers(), k.key(), cfg!(target_os = "macos")))
        .collect::<Vec<_>>()
        .join(" ")
}

fn keystroke_label(modifiers: Modifiers, key: &str, mac: bool) -> String {
    let logo = if cfg!(target_os = "windows") {
        "Win"
    } else {
        "Super"
    };
    let held = if mac {
        [
            (modifiers.control, "\u{2303}"),
            (modifiers.alt, "\u{2325}"),
            (modifiers.shift, "\u{21e7}"),
            (modifiers.platform, "\u{2318}"),
        ]
    } else {
        [
            (modifiers.control, "Ctrl"),
            (modifiers.shift, "Shift"),
            (modifiers.alt, "Alt"),
            (modifiers.platform, logo),
        ]
    };
    let mut parts: Vec<String> = held
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| (*name).to_owned())
        .collect();
    parts.push(key_label(key, mac));
    parts.join(if mac { "" } else { "+" })
}

fn key_label(key: &str, mac: bool) -> String {
    let named = match key {
        "enter" if mac => "\u{21b5}",
        "enter" => "Enter",
        "escape" => "Esc",
        "backspace" if mac => "\u{232b}",
        "backspace" => "Backspace",
        "delete" if mac => "\u{2326}",
        "delete" => "Del",
        "tab" if mac => "\u{21e5}",
        "tab" => "Tab",
        "space" => "Space",
        "up" => "\u{2191}",
        "down" => "\u{2193}",
        "left" => "\u{2190}",
        "right" => "\u{2192}",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PgUp",
        "pagedown" => "PgDn",
        _ => return key.to_uppercase(),
    };
    named.to_owned()
}

#[cfg(test)]
mod tests {
    use gpui::Keystroke;

    use super::*;

    fn label(keys: &'static str, mac: bool) -> String {
        let keystroke = Keystroke::parse(keys).expect("parses");
        keystroke_label(keystroke.modifiers, &keystroke.key, mac)
    }

    #[test]
    fn keys_read_as_each_platform_writes_them() {
        assert_eq!(label("cmd-enter", true), "\u{2318}\u{21b5}");
        assert_eq!(label("shift-enter", true), "\u{21e7}\u{21b5}");
        assert_eq!(label("cmd-shift-e", true), "\u{21e7}\u{2318}E");
        assert_eq!(label("ctrl-enter", false), "Ctrl+Enter");
        assert_eq!(label("ctrl-shift-e", false), "Ctrl+Shift+E");
        assert_eq!(label("enter", false), "Enter");
        assert_eq!(label("escape", true), "Esc");
        assert_eq!(label("f5", false), "F5");
    }
}
