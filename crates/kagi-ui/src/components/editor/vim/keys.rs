//! Keys as the Vim engine sees them, and Vim's `<C-d>`/`<Esc>` notation.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    /// Ctrl plus a (lowercase) char.
    Ctrl(char),
    Esc,
    Enter,
    Backspace,
    Tab,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

/**
 * What the engine is fed: a key, or text typed in insert mode (which
 * comes through the platform's text input, IME included).
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Key(Key),
    Text(String),
}

impl Key {
    /**
     * Parses Vim notation: plain chars plus `<Esc>`, `<CR>`, `<BS>`,
     * `<Tab>`, `<Del>`, `<Left>`..., `<lt>` and `<C-x>`.
     */
    pub fn parse(notation: &str) -> Vec<Key> {
        let mut keys = Vec::new();
        let mut rest = notation;
        while let Some(c) = rest.chars().next() {
            if c == '<'
                && let Some(end) = rest.find('>')
                && let Some(key) = Self::named(&rest[1..end])
            {
                keys.push(key);
                rest = &rest[end + 1..];
                continue;
            }
            keys.push(Key::Char(c));
            rest = &rest[c.len_utf8()..];
        }
        keys
    }

    fn named(name: &str) -> Option<Key> {
        if let Some(c) = name.strip_prefix("C-").or_else(|| name.strip_prefix("c-")) {
            let mut chars = c.chars();
            return match (chars.next(), chars.next()) {
                (Some('['), None) => Some(Key::Esc),
                (Some(c), None) => Some(Key::Ctrl(c.to_ascii_lowercase())),
                _ => None,
            };
        }
        Some(match name.to_ascii_lowercase().as_str() {
            "esc" => Key::Esc,
            "cr" | "enter" | "return" => Key::Enter,
            "bs" => Key::Backspace,
            "tab" => Key::Tab,
            "del" => Key::Delete,
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "space" => Key::Char(' '),
            "lt" => Key::Char('<'),
            _ => return None,
        })
    }

    /**
     * Converts a GPUI key name and typed char. `None` for keys Vim
     * doesn't handle (so they can reach other bindings).
     * Without a typed char (synthetic events), a single-char key name
     * stands for itself, uppercased with shift.
     */
    pub fn from_gpui(
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        alt: bool,
        shift: bool,
    ) -> Option<Key> {
        if ctrl && !alt {
            let mut chars = key.chars();
            return match (chars.next(), chars.next()) {
                (Some('['), None) => Some(Key::Esc),
                (Some(c), None) => Some(Key::Ctrl(c.to_ascii_lowercase())),
                _ => None,
            };
        }
        Some(match key {
            "escape" => Key::Esc,
            "enter" => Key::Enter,
            "backspace" => Key::Backspace,
            "tab" => Key::Tab,
            "delete" => Key::Delete,
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "space" => Key::Char(' '),
            _ => {
                let fallback = (key.chars().count() == 1).then(|| {
                    if shift {
                        key.to_uppercase()
                    } else {
                        key.to_owned()
                    }
                });
                let typed = key_char.map(str::to_owned).or(fallback)?;
                let mut chars = typed.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) => Key::Char(c),
                    _ => return None,
                }
            }
        })
    }
}

impl Key {
    /// Vim notation that [`Key::parse`] reads back (how macros are stored).
    pub fn notation(self) -> String {
        match self {
            Key::Char('<') => "<lt>".into(),
            Key::Char(c) => c.to_string(),
            Key::Ctrl(c) => format!("<C-{c}>"),
            Key::Esc => "<Esc>".into(),
            Key::Enter => "<CR>".into(),
            Key::Backspace => "<BS>".into(),
            Key::Tab => "<Tab>".into(),
            Key::Delete => "<Del>".into(),
            Key::Left => "<Left>".into(),
            Key::Right => "<Right>".into(),
            Key::Up => "<Up>".into(),
            Key::Down => "<Down>".into(),
            Key::Home => "<Home>".into(),
            Key::End => "<End>".into(),
            Key::PageUp => "<PageUp>".into(),
            Key::PageDown => "<PageDown>".into(),
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Char(' ') => write!(f, "␣"),
            Key::Char(c) => write!(f, "{c}"),
            Key::Ctrl(c) => write!(f, "^{}", c.to_ascii_uppercase()),
            Key::Esc => write!(f, "<Esc>"),
            Key::Enter => write!(f, "<CR>"),
            Key::Backspace => write!(f, "<BS>"),
            Key::Tab => write!(f, "<Tab>"),
            Key::Delete => write!(f, "<Del>"),
            Key::Left => write!(f, "<Left>"),
            Key::Right => write!(f, "<Right>"),
            Key::Up => write!(f, "<Up>"),
            Key::Down => write!(f, "<Down>"),
            Key::Home => write!(f, "<Home>"),
            Key::End => write!(f, "<End>"),
            Key::PageUp => write!(f, "<PageUp>"),
            Key::PageDown => write!(f, "<PageDown>"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_notation() {
        assert_eq!(
            Key::parse("d2w<Esc><C-d><lt>x"),
            vec![
                Key::Char('d'),
                Key::Char('2'),
                Key::Char('w'),
                Key::Esc,
                Key::Ctrl('d'),
                Key::Char('<'),
                Key::Char('x'),
            ]
        );
        assert_eq!(Key::parse("<"), vec![Key::Char('<')]);
    }

    #[test]
    fn converts_gpui_keys() {
        assert_eq!(
            Key::from_gpui("v", Some("v"), false, false, false),
            Some(Key::Char('v'))
        );
        assert_eq!(
            Key::from_gpui("v", None, false, false, true),
            Some(Key::Char('V'))
        );
        assert_eq!(
            Key::from_gpui("d", None, true, false, false),
            Some(Key::Ctrl('d'))
        );
        assert_eq!(Key::from_gpui("f1", None, false, false, false), None);
    }
}
