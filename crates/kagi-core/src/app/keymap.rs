/*!
 * Keyboard shortcuts: the user's changes to the defaults, and how a shortcut reads on screen.
 * Written as GPUI writes them (`cmd-shift-e`, a chord's keystrokes apart by spaces); defaults
 * name the platform's command key `secondary`, which [`canonical`] resolves.
 */

use std::collections::BTreeMap;

/// The keyboard conventions shortcuts follow: which key `secondary` is and how one is spelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyboard {
    /// Cmd for commands, shortcuts as symbols (`⇧⌘E`).
    Mac,
    /// Ctrl for commands, shortcuts in words (`Ctrl+Shift+E`), the logo key called Super.
    Linux,
    /// As Linux, the logo key called Win.
    Windows,
}

impl Keyboard {
    /// The platform this build runs on.
    pub const CURRENT: Self = if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(target_os = "windows") {
        Self::Windows
    } else {
        Self::Linux
    };

    fn secondary(self) -> &'static str {
        match self {
            Self::Mac => "cmd",
            Self::Linux | Self::Windows => "ctrl",
        }
    }

    /// The modifiers a shortcut may hold, as a sentence names them.
    #[must_use]
    pub fn modifier_names(self) -> &'static str {
        match self {
            Self::Mac => "\u{2318}, \u{2303} or \u{2325}",
            Self::Linux => "Ctrl, Alt or Super",
            Self::Windows => "Ctrl, Alt or Win",
        }
    }
}

/// The shortcut command `id` has: the user's (`""` for none) if changed, else `default`.
#[must_use]
pub fn effective<'a>(
    id: &str,
    default: &'a str,
    overrides: &'a BTreeMap<String, String>,
) -> Option<&'a str> {
    let keys = overrides.get(id).map_or(default, String::as_str);
    (!keys.is_empty()).then_some(keys)
}

/// [`canonical_on`] this platform's keyboard.
#[must_use]
pub fn canonical(keys: &str) -> String {
    canonical_on(keys, Keyboard::CURRENT)
}

/// `keys` spelled one way: modifiers once in GPUI's order, `secondary` and the logo key resolved.
#[must_use]
pub fn canonical_on(keys: &str, keyboard: Keyboard) -> String {
    keys.split_whitespace()
        .map(|keystroke| {
            let (modifiers, key) = split(keystroke);
            let held: Vec<&str> = modifiers
                .split('-')
                .map(|modifier| match modifier {
                    "secondary" => keyboard.secondary(),
                    "super" | "win" => "cmd",
                    other => other,
                })
                .collect();
            let mut out = String::new();
            for name in ["fn", "ctrl", "alt", "cmd", "shift"] {
                if held.contains(&name) {
                    out.push_str(name);
                    out.push('-');
                }
            }
            out.push_str(key);
            out
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A keystroke's modifiers and its key (which may itself be `-`).
fn split(keystroke: &str) -> (&str, &str) {
    match keystroke.strip_suffix("--") {
        Some(rest) => (rest, "-"),
        None => keystroke.rsplit_once('-').unwrap_or(("", keystroke)),
    }
}

/// The command other than `id` that already has `keys`, among `commands` (id and default each).
#[must_use]
pub fn taken_by<'a>(
    id: &str,
    keys: &str,
    commands: &[(&'a str, &str)],
    overrides: &BTreeMap<String, String>,
) -> Option<&'a str> {
    commands
        .iter()
        .find(|(other, default)| {
            *other != id
                && effective(other, default, overrides).map(canonical) == Some(canonical(keys))
        })
        .map(|(other, _)| *other)
}

/// Whether `keys` stay out of typing's way: each holds Cmd, Ctrl or Alt, or is a function key.
#[must_use]
pub fn usable(keys: &str) -> bool {
    every_keystroke(keys, |modifiers, key| held(modifiers) || function(key))
}

/// As [`usable`], for a text field whose own keys are shortcuts: keys that type nothing pass too.
#[must_use]
pub fn usable_in_field(keys: &str) -> bool {
    every_keystroke(keys, |modifiers, key| {
        held(modifiers) || function(key) || TYPE_NOTHING.contains(&key)
    })
}

/// Backspace and Delete stay out: Settings clears a shortcut with them.
const TYPE_NOTHING: [&str; 11] = [
    "enter", "tab", "escape", "up", "down", "left", "right", "home", "end", "pageup", "pagedown",
];

fn every_keystroke(keys: &str, ok: impl Fn(&str, &str) -> bool) -> bool {
    let keys = canonical(keys);
    let mut keystrokes = keys.split_whitespace().peekable();
    keystrokes.peek().is_some()
        && keystrokes.all(|keystroke| {
            let (modifiers, key) = split(keystroke);
            ok(modifiers, key)
        })
}

fn held(modifiers: &str) -> bool {
    modifiers
        .split('-')
        .any(|m| matches!(m, "cmd" | "ctrl" | "alt"))
}

fn function(key: &str) -> bool {
    key.strip_prefix('f')
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// How a shortcut reads on this platform (see [`label_on`]).
#[must_use]
pub fn label(keys: &str) -> String {
    label_on(keys, Keyboard::CURRENT)
}

/**
 * How a shortcut reads on `keyboard`: `⇧⌘E` on a Mac, `Ctrl+Shift+E` elsewhere. Not GPUI's
 * `Keystroke` display, which is fixed at compile time, so another platform's can't be tested.
 */
#[must_use]
pub fn label_on(keys: &str, keyboard: Keyboard) -> String {
    canonical_on(keys, keyboard)
        .split_whitespace()
        .map(|keystroke| keystroke_label(keystroke, keyboard))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Modifiers in the platform's order: the Mac's ⌃⌥⇧⌘, elsewhere Ctrl+Shift+Alt+Super.
fn keystroke_label(keystroke: &str, keyboard: Keyboard) -> String {
    let (modifiers, key) = split(keystroke);
    let has = |name: &str| modifiers.split('-').any(|m| m == name);
    let logo = if keyboard == Keyboard::Windows {
        "Win"
    } else {
        "Super"
    };
    let names: [(&str, &str); 4] = match keyboard {
        Keyboard::Mac => [
            ("ctrl", "\u{2303}"),
            ("alt", "\u{2325}"),
            ("shift", "\u{21e7}"),
            ("cmd", "\u{2318}"),
        ],
        Keyboard::Linux | Keyboard::Windows => [
            ("ctrl", "Ctrl"),
            ("shift", "Shift"),
            ("alt", "Alt"),
            ("cmd", logo),
        ],
    };
    let mut parts: Vec<String> = names
        .iter()
        .filter(|(name, _)| has(name))
        .map(|(_, shown)| (*shown).to_owned())
        .collect();
    parts.push(key_label(key, keyboard));
    parts.join(if keyboard == Keyboard::Mac { "" } else { "+" })
}

fn key_label(key: &str, keyboard: Keyboard) -> String {
    let mac = keyboard == Keyboard::Mac;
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
    use super::*;

    fn overrides(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(id, keys)| ((*id).to_owned(), (*keys).to_owned()))
            .collect()
    }

    #[test]
    fn a_change_wins_over_the_default_and_empty_is_none() {
        let changed = overrides(&[("new-query", "cmd-shift-n"), ("history", "")]);
        assert_eq!(
            effective("new-query", "cmd-t", &changed),
            Some("cmd-shift-n")
        );
        assert_eq!(effective("history", "cmd-y", &changed), None);
        assert_eq!(effective("filter", "cmd-f", &changed), Some("cmd-f"));
        assert_eq!(effective("never", "", &changed), None);
    }

    #[test]
    fn a_shortcut_in_use_names_its_command() {
        let commands = [("new-query", "cmd-t"), ("history", "cmd-y")];
        let none = BTreeMap::new();
        assert_eq!(
            taken_by("history", "cmd-t", &commands, &none),
            Some("new-query")
        );
        assert_eq!(
            taken_by("new-query", "cmd-t", &commands, &none),
            None,
            "its own"
        );
        assert_eq!(taken_by("history", "cmd-u", &commands, &none), None);
        assert_eq!(
            taken_by(
                "history",
                "shift-cmd-d",
                &[("diagram", "cmd-shift-d")],
                &none
            ),
            Some("diagram"),
            "in any modifier order"
        );
        let moved = overrides(&[("new-query", "cmd-shift-t")]);
        assert_eq!(taken_by("history", "cmd-t", &commands, &moved), None);
    }

    #[test]
    fn modifiers_come_in_one_order() {
        assert_eq!(canonical("shift-cmd-e"), "cmd-shift-e");
        assert_eq!(canonical("cmd-alt-ctrl-x cmd-0"), "ctrl-alt-cmd-x cmd-0");
        assert_eq!(canonical("cmd--"), "cmd--");
        assert_eq!(canonical("f5"), "f5");
    }

    #[test]
    fn a_shortcut_needs_a_modifier_or_a_function_key() {
        for keys in [
            "cmd-t",
            "ctrl-alt-x",
            "alt-1",
            "f5",
            "f12",
            "cmd-k cmd-0",
            "cmd--",
        ] {
            assert!(usable(keys), "{keys}");
        }
        for keys in ["t", "shift-t", "enter", "", "f", "cmd-k t", "space"] {
            assert!(!usable(keys), "{keys}");
        }
    }

    #[test]
    fn a_fields_shortcut_may_be_a_key_that_types_nothing() {
        for keys in [
            "enter",
            "shift-enter",
            "tab",
            "escape",
            "shift-up",
            "cmd-enter",
            "f5",
        ] {
            assert!(usable_in_field(keys), "{keys}");
        }
        for keys in ["t", "shift-t", "space", "backspace", "", "enter t"] {
            assert!(!usable_in_field(keys), "{keys}");
        }
        assert!(
            !usable("shift-enter"),
            "outside a field it still needs a modifier"
        );
    }

    #[test]
    fn shortcuts_read_like_a_macs_menus() {
        let label = |keys| label_on(keys, Keyboard::Mac);
        assert_eq!(label("cmd-shift-e"), "\u{21e7}\u{2318}E");
        assert_eq!(label("shift-cmd-e"), "\u{21e7}\u{2318}E", "the Mac's order");
        assert_eq!(label("secondary-shift-e"), "\u{21e7}\u{2318}E");
        assert_eq!(label("f5"), "F5");
        assert_eq!(label("cmd-."), "\u{2318}.");
        assert_eq!(label("cmd--"), "\u{2318}-");
        assert_eq!(label("cmd-backspace"), "\u{2318}\u{232b}");
        assert_eq!(label("ctrl-alt-enter"), "\u{2303}\u{2325}\u{21b5}");
        assert_eq!(label("cmd-k cmd-0"), "\u{2318}K \u{2318}0");
        assert_eq!(label(""), "");
    }

    #[test]
    fn shortcuts_read_in_words_elsewhere() {
        let linux = |keys| label_on(keys, Keyboard::Linux);
        assert_eq!(linux("secondary-shift-e"), "Ctrl+Shift+E");
        assert_eq!(linux("alt-shift-ctrl-x"), "Ctrl+Shift+Alt+X");
        assert_eq!(linux("secondary-enter"), "Ctrl+Enter");
        assert_eq!(linux("secondary-backspace"), "Ctrl+Backspace");
        assert_eq!(linux("secondary--"), "Ctrl+-");
        assert_eq!(linux("cmd-l"), "Super+L");
        assert_eq!(linux("secondary-k secondary-0"), "Ctrl+K Ctrl+0");
        assert_eq!(linux("f5"), "F5");
        assert_eq!(label_on("cmd-l", Keyboard::Windows), "Win+L");
        assert_eq!(linux("ctrl-super-x"), "Ctrl+Super+X", "as GPUI records it");
        assert_eq!(label_on("secondary-.", Keyboard::Windows), "Ctrl+.");
    }

    #[test]
    fn secondary_is_cmd_on_a_mac_and_ctrl_elsewhere() {
        assert_eq!(
            canonical_on("secondary-shift-e", Keyboard::Mac),
            "cmd-shift-e"
        );
        assert_eq!(
            canonical_on("shift-secondary-e", Keyboard::Linux),
            "ctrl-shift-e"
        );
        assert_eq!(
            canonical_on("secondary-k secondary-0", Keyboard::Windows),
            "ctrl-k ctrl-0"
        );
        assert_eq!(
            canonical_on("secondary-ctrl-tab", Keyboard::Linux),
            "ctrl-tab"
        );
        assert_eq!(canonical_on("secondary--", Keyboard::Linux), "ctrl--");
        assert_eq!(canonical_on("f5", Keyboard::Mac), "f5");
        assert_eq!(canonical_on("", Keyboard::Mac), "");
        assert_eq!(canonical_on("super-ctrl-x", Keyboard::Linux), "ctrl-cmd-x");
        assert_eq!(canonical_on("win-l", Keyboard::Windows), "cmd-l");
        assert!(usable("secondary-t"));
        assert!(usable("super-t"));
    }
}
