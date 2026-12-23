/*!
 * Key mappings (`:nnoremap` and family) and the leader key.
 *
 * Typed keys go through a small typeahead buffer before the engine sees
 * them. While the buffer is a strict prefix of a mapping's keys it waits
 * for more (the view calls [`Vim::map_timeout`] after `timeoutlen`); a
 * full match replaces its keys with the mapping's, which are remapped
 * unless the mapping is a `noremap` one. Mappings apply in normal and
 * visual mode when no command is pending (a count may be), and in insert
 * and replace mode.
 *
 * `<leader>` is expanded when a mapping is defined, as in Vim; changing
 * the leader re-expands the mappings defined from notation.
 */

use std::fmt::Write as _;

use super::{Host, Input, Key, Vim, VimEvent, VimMode};
use crate::components::editor::doc::Doc;

/**
 * How deep mappings may expand into other mappings (Vim's `maxmapdepth`
 * is 1000; a smaller limit fails faster on a loop).
 */
const MAX_DEPTH: usize = 100;

/// The modes a Vim key mapping applies in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VimMapMode {
    /// Normal mode (`:nmap`).
    Normal,
    /// Visual modes (`:xmap`, `:vmap`).
    Visual,
    /// Insert and replace mode (`:imap`).
    Insert,
}

impl VimMapMode {
    fn letter(self) -> char {
        match self {
            Self::Normal => 'n',
            Self::Visual => 'x',
            Self::Insert => 'i',
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MapRhs {
    /// Keys, in Vim notation, fed as if typed; remapped when `remap`.
    Keys { notation: String, remap: bool },
    /// An app action, reported with [`VimEvent::MappedAction`].
    Action(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Mapping {
    mode: VimMapMode,
    /// As written, so a new leader can re-expand it.
    notation: String,
    lhs: Vec<Key>,
    rhs: MapRhs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mappings {
    leader: Key,
    list: Vec<Mapping>,
}

impl Default for Mappings {
    /// Space as the leader; `<leader>cf` formats the document.
    fn default() -> Self {
        let mut maps = Self {
            leader: Key::Char(' '),
            list: Vec::new(),
        };
        for mode in [VimMapMode::Normal, VimMapMode::Visual] {
            maps.map(
                mode,
                "<leader>cf",
                MapRhs::Keys {
                    notation: ":Format<CR>".into(),
                    remap: false,
                },
            );
        }
        maps
    }
}

impl Mappings {
    /// Changes the leader, re-expanding every mapping's keys.
    pub fn set_leader(&mut self, leader: Key) {
        self.leader = leader;
        for mapping in &mut self.list {
            mapping.lhs = parse(&mapping.notation, leader);
        }
    }

    /// Parses Vim notation, with `<leader>` as the current leader.
    pub fn parse(&self, notation: &str) -> Vec<Key> {
        parse(notation, self.leader)
    }

    /// Adds or replaces the mapping of `lhs` in `mode`; empty keys are ignored.
    pub fn map(&mut self, mode: VimMapMode, lhs: &str, rhs: MapRhs) {
        let keys = self.parse(lhs);
        if keys.is_empty() {
            return;
        }
        self.list
            .retain(|mapping| mapping.mode != mode || mapping.lhs != keys);
        self.list.push(Mapping {
            mode,
            notation: lhs.to_owned(),
            lhs: keys,
            rhs,
        });
    }

    /// Removes the mapping of `lhs` in `mode`; whether there was one.
    pub fn unmap(&mut self, mode: VimMapMode, lhs: &str) -> bool {
        let keys = self.parse(lhs);
        let before = self.list.len();
        self.list
            .retain(|mapping| mapping.mode != mode || mapping.lhs != keys);
        self.list.len() != before
    }

    pub fn clear(&mut self, mode: VimMapMode) {
        self.list.retain(|mapping| mapping.mode != mode);
    }

    /**
     * The mappings in `modes` whose keys start with `prefix`, one per
     * line as `:map` lists them.
     */
    fn listing(&self, modes: &[VimMapMode], prefix: &[Key]) -> String {
        let mut out = String::new();
        for mapping in &self.list {
            if !modes.contains(&mapping.mode) || !mapping.lhs.starts_with(prefix) {
                continue;
            }
            let lhs: String = mapping.lhs.iter().map(|&key| display(key)).collect();
            let rhs = match &mapping.rhs {
                MapRhs::Keys { notation, remap } => {
                    format!("{}{notation}", if *remap { "" } else { "* " })
                }
                MapRhs::Action(name) => format!("action {name}"),
            };
            if !out.is_empty() {
                out.push_str("  ");
            }
            let _ = write!(out, "{} {lhs} {rhs}", mapping.mode.letter());
        }
        out
    }

    fn in_mode(&self, mode: VimMapMode) -> impl Iterator<Item = &Mapping> {
        self.list.iter().filter(move |mapping| mapping.mode == mode)
    }
}

/// Vim notation with `<leader>` (any case) and `<Bar>` expanded.
fn parse(notation: &str, leader: Key) -> Vec<Key> {
    let mut expanded = String::with_capacity(notation.len());
    let mut rest = notation;
    while let Some(start) = rest.find('<') {
        expanded.push_str(&rest[..start]);
        let tail = &rest[start..];
        let name = tail
            .get(1..)
            .and_then(|t| t.split_once('>'))
            .map(|(n, _)| n);
        match name.map(str::to_ascii_lowercase).as_deref() {
            Some("leader") => {
                expanded.push_str(&leader.notation());
                rest = &tail["<leader>".len()..];
            }
            Some("bar") => {
                expanded.push('|');
                rest = &tail["<bar>".len()..];
            }
            _ => {
                expanded.push('<');
                rest = &tail[1..];
            }
        }
    }
    expanded.push_str(rest);
    Key::parse(&expanded)
}

/// A key as `:map` lists it (`<Space>` rather than a blank).
fn display(key: Key) -> String {
    match key {
        Key::Char(' ') => "<Space>".into(),
        key => key.notation(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Map,
    Noremap,
    Unmap,
    Clear,
}

/**
 * A buffered input and whether mappings may still apply to it (keys a
 * `noremap` mapping produced may not).
 */
#[derive(Debug, Clone)]
pub(crate) struct Typeahead {
    pub(super) input: Input,
    remap: bool,
}

/**
 * The key an input stands for when matching mappings: typed text counts
 * when it's a single char.
 */
fn input_key(input: &Input) -> Option<Key> {
    match input {
        Input::Key(key) => Some(*key),
        Input::Text(text) => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Some(Key::Char(c)),
                _ => None,
            }
        }
    }
}

impl Vim {
    pub fn mappings(&self) -> &Mappings {
        &self.maps
    }

    pub fn mappings_mut(&mut self) -> &mut Mappings {
        &mut self.maps
    }

    /**
     * Whether typed keys wait for more to decide on a mapping; the view
     * calls [`Self::map_timeout`] after a while.
     */
    pub fn map_waiting(&self) -> bool {
        !self.typeahead.is_empty()
    }

    /// `timeoutlen` ran out: the keys waiting run as mapped so far.
    pub fn map_timeout(&mut self, doc: &mut Doc, host: &mut dyn Host) {
        self.resolve(doc, host, true);
    }

    pub(super) fn map_feed(&mut self, input: Input, doc: &mut Doc, host: &mut dyn Host) {
        if self.typeahead.is_empty() {
            self.map_depth = 0;
        }
        self.typeahead.push(Typeahead { input, remap: true });
        self.resolve(doc, host, false);
    }

    /**
     * Feeds a batch of keys (a macro, `:normal`) through the mappings,
     * apart from anything already waiting; nothing waits afterwards.
     */
    pub(super) fn feed_keys(&mut self, keys: &[Key], doc: &mut Doc, host: &mut dyn Host) {
        let outer = std::mem::take(&mut self.typeahead);
        let depth = std::mem::replace(&mut self.map_depth, 0);
        self.typeahead = keys
            .iter()
            .map(|&key| Typeahead {
                input: Input::Key(key),
                remap: true,
            })
            .collect();
        self.resolve(doc, host, true);
        self.typeahead = outer;
        self.map_depth = depth;
    }

    /**
     * The mappings that apply now, if any: none while a command, the
     * command line or a register name is pending.
     */
    fn map_mode(&self) -> Option<VimMapMode> {
        if self.cmdline.is_some() || self.pending_op.is_some() || self.insert_register {
            return None;
        }
        match self.mode {
            VimMode::Insert | VimMode::Replace => Some(VimMapMode::Insert),
            mode => {
                let counting = self
                    .pending
                    .iter()
                    .all(|key| matches!(key, Key::Char('0'..='9')));
                counting.then(|| {
                    if mode.visual().is_some() {
                        VimMapMode::Visual
                    } else {
                        VimMapMode::Normal
                    }
                })
            }
        }
    }

    /**
     * Runs what the typeahead holds as far as it can; with `last`, no
     * more keys are coming, so nothing waits.
     */
    fn resolve(&mut self, doc: &mut Doc, host: &mut dyn Host, last: bool) {
        while !self.typeahead.is_empty() {
            let mode = self.map_mode();
            let keys: Vec<Key> = self
                .typeahead
                .iter()
                .map_while(|t| t.remap.then(|| input_key(&t.input)).flatten())
                .collect();
            if let (Some(mode), false) = (mode, keys.is_empty()) {
                let longer = self
                    .maps
                    .in_mode(mode)
                    .any(|m| m.lhs.len() > keys.len() && m.lhs.starts_with(&keys));
                if longer && !last && keys.len() == self.typeahead.len() {
                    return;
                }
                let matched = self
                    .maps
                    .in_mode(mode)
                    .filter(|m| keys.starts_with(&m.lhs))
                    .max_by_key(|m| m.lhs.len())
                    .cloned();
                if let Some(mapping) = matched {
                    self.typeahead.drain(..mapping.lhs.len());
                    self.expand(&mapping, host);
                    continue;
                }
            }
            let first = self.typeahead.remove(0);
            self.dispatch(first.input, doc, host);
        }
    }

    /// Puts a mapping's keys in front of the typeahead, or reports its action.
    fn expand(&mut self, mapping: &Mapping, host: &mut dyn Host) {
        match &mapping.rhs {
            MapRhs::Action(name) => host.event(VimEvent::MappedAction(name.clone())),
            MapRhs::Keys { notation, remap } => {
                self.map_depth += 1;
                if self.map_depth > MAX_DEPTH {
                    self.typeahead.clear();
                    self.set_message("E223: Recursive mapping", true);
                    return;
                }
                let keys = self.maps.parse(notation);
                /*
                 * A recursive mapping's keys starting with its own aren't
                 * remapped there (`:nmap x xp` doesn't loop).
                 */
                let own = if *remap && keys.starts_with(&mapping.lhs) {
                    mapping.lhs.len()
                } else {
                    0
                };
                let front = keys.into_iter().enumerate().map(|(ix, key)| Typeahead {
                    input: Input::Key(key),
                    remap: *remap && ix >= own,
                });
                self.typeahead.splice(0..0, front);
            }
        }
    }

    /**
     * `:map` and family: `name` is the command (`nnoremap`, `iunmap`,
     * `mapclear`, ...), `args` what follows it; `bang` for `:map!`.
     * Returns `false` when `name` isn't a mapping command.
     */
    pub(super) fn map_command(&mut self, name: &str, args: &str, bang: bool) -> bool {
        use VimMapMode::{Insert, Normal, Visual};
        const COMMANDS: &[(&[&str], &[VimMapMode], Kind)] = &[
            (&["map"], &[Normal, Visual], Kind::Map),
            (&["nm", "nmap"], &[Normal], Kind::Map),
            (&["vm", "vmap", "xm", "xmap"], &[Visual], Kind::Map),
            (&["im", "imap"], &[Insert], Kind::Map),
            (&["no", "noremap"], &[Normal, Visual], Kind::Noremap),
            (&["nn", "nnoremap"], &[Normal], Kind::Noremap),
            (
                &["vn", "vnoremap", "xn", "xnoremap"],
                &[Visual],
                Kind::Noremap,
            ),
            (&["ino", "inoremap"], &[Insert], Kind::Noremap),
            (&["unm", "unmap"], &[Normal, Visual], Kind::Unmap),
            (&["nun", "nunmap"], &[Normal], Kind::Unmap),
            (&["vu", "vunmap", "xu", "xunmap"], &[Visual], Kind::Unmap),
            (&["iu", "iunmap"], &[Insert], Kind::Unmap),
            (&["mapc", "mapclear"], &[Normal, Visual], Kind::Clear),
            (&["nmapc", "nmapclear"], &[Normal], Kind::Clear),
            (
                &["vmapc", "vmapclear", "xmapc", "xmapclear"],
                &[Visual],
                Kind::Clear,
            ),
            (&["imapc", "imapclear"], &[Insert], Kind::Clear),
        ];
        let Some(&(_, modes, kind)) = COMMANDS.iter().find(|(names, ..)| names.contains(&name))
        else {
            return false;
        };
        // `:map!` and family are for insert (and command-line) mode.
        let modes = if bang && modes == [Normal, Visual] {
            &[Insert][..]
        } else {
            modes
        };
        // Modifiers that don't change anything here.
        let mut args = args.trim_start();
        loop {
            let lower = args.to_ascii_lowercase();
            let Some(modifier) = ["<silent>", "<buffer>", "<nowait>", "<unique>", "<special>"]
                .into_iter()
                .find(|m| lower.starts_with(m))
            else {
                break;
            };
            args = args[modifier.len()..].trim_start();
        }
        if args.to_ascii_lowercase().starts_with("<expr>") {
            self.set_message("E5555: <expr> mappings aren't supported", true);
            return true;
        }
        let (lhs, rhs) = args
            .split_once(char::is_whitespace)
            .map_or((args, ""), |(lhs, rhs)| (lhs, rhs.trim_start()));
        match kind {
            Kind::Clear => {
                for &mode in modes {
                    self.maps.clear(mode);
                }
            }
            Kind::Unmap => {
                let mut found = false;
                for &mode in modes {
                    found |= self.maps.unmap(mode, lhs);
                }
                if !found {
                    self.set_message(format!("E31: No such mapping: {lhs}"), true);
                }
            }
            _ if rhs.is_empty() => {
                let prefix = self.maps.parse(lhs);
                let listing = self.maps.listing(modes, &prefix);
                if listing.is_empty() {
                    self.set_message("No mapping found", false);
                } else {
                    self.set_message(listing, false);
                }
            }
            _ => {
                for &mode in modes {
                    self.maps.map(
                        mode,
                        lhs,
                        MapRhs::Keys {
                            notation: rhs.to_owned(),
                            remap: kind == Kind::Map,
                        },
                    );
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leader_expands_and_follows_a_new_leader() {
        let mut maps = Mappings::default();
        assert_eq!(maps.parse("<leader>x<Bar>"), Key::parse(" x|"));
        maps.set_leader(Key::Char(','));
        assert_eq!(maps.parse("<Leader>x"), Key::parse(",x"));
        let formats = maps
            .in_mode(VimMapMode::Normal)
            .any(|m| m.lhs == Key::parse(",cf"));
        assert!(formats, "the default mapping re-expanded");
    }

    #[test]
    fn a_mapping_replaces_the_same_keys() {
        let mut maps = Mappings::default();
        maps.clear(VimMapMode::Normal);
        let rhs = |n: &str| MapRhs::Keys {
            notation: n.into(),
            remap: false,
        };
        maps.map(VimMapMode::Normal, "gx", rhs("a"));
        maps.map(VimMapMode::Normal, "gx", rhs("b"));
        assert_eq!(maps.in_mode(VimMapMode::Normal).count(), 1);
        assert_eq!(maps.listing(&[VimMapMode::Normal], &[]), "n gx * b");
        assert!(maps.unmap(VimMapMode::Normal, "gx"));
        assert!(!maps.unmap(VimMapMode::Normal, "gx"));
    }
}
