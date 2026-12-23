/*!
 * Vim emulation for the editor, free of GPUI.
 *
 * [`Vim::feed`] takes one key (or text typed in insert mode) and edits a
 * [`Doc`]. The host (the editor view) supplies the clipboard, the visible
 * rows and scrolling, and receives `:w`/`:q` as [`VimEvent`]s.
 *
 * Covered: normal, insert, replace, visual, visual-line and visual-block
 * modes; counts; operators `d c y > < g~ gu gU gc` with motions and text
 * objects (`iw aw iW aW ip ap i( a( i{ i[ i<`, the quote objects and
 * `if af ic ac`);
 * registers (`"a`-`"z`, `"A` appends, `"0`-`"9`, `"-`, `"_`, `"+`);
 * `.` repeat; `u`/`Ctrl-R` undo; `/ ? n N * #` search; `:s`, `:{n}`, `:d`,
 * `:y`, `:>`, `:sort`, `:noh`, `:set`, `:w`, `:q`; and vim-surround
 * (`ys{motion}{char}`, `yss`, `cs{old}{new}`, `ds{char}`, visual `S`).
 */

mod ex;
mod format;
mod keys;
mod maps;
mod marks;
mod motion;
mod object;
mod parse;
mod registers;
mod search;

use std::{
    collections::HashMap,
    ops::{Range, RangeInclusive},
};

use regex::Regex;

pub(crate) use format::reindent;
pub(crate) use keys::{Input, Key};
pub use maps::VimMapMode;
pub(crate) use maps::{MapRhs, Mappings};
use parse::{Action, Command, Find, InsertAt, Motion, Object, Operator, Parsed, ScrollCmd, Target};
pub(crate) use parse::{CmdlineKind, VisualKind};
use registers::{Register, RegisterKind, Registers};
pub(crate) use search::matches_in;

use super::{
    doc::{AnchorId, Doc, Selection},
    text::{closing, is_word_char, toggle_case},
};

/// The editor's Vim mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimMode {
    /// Normal mode.
    Normal,
    /// Insert mode.
    Insert,
    /// Replace mode (`R`).
    Replace,
    /// Characterwise visual mode (`v`).
    Visual,
    /// Linewise visual mode (`V`).
    VisualLine,
    /// Blockwise visual mode (`Ctrl-V`).
    VisualBlock,
}

impl VimMode {
    /// The label shown in the status bar.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Replace => "REPLACE",
            Self::Visual => "VISUAL",
            Self::VisualLine => "V-LINE",
            Self::VisualBlock => "V-BLOCK",
        }
    }

    fn visual(self) -> Option<VisualKind> {
        match self {
            Self::Visual => Some(VisualKind::Char),
            Self::VisualLine => Some(VisualKind::Line),
            Self::VisualBlock => Some(VisualKind::Block),
            _ => None,
        }
    }

    fn from_visual(kind: VisualKind) -> Self {
        match kind {
            VisualKind::Char => Self::Visual,
            VisualKind::Line => Self::VisualLine,
            VisualKind::Block => Self::VisualBlock,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scroll {
    /// Scroll the view by rows (positive: down), cursor unchanged.
    Rows(isize),
    /// Scroll so the cursor's row sits at the top, center or bottom.
    Cursor(Align),
}

/// Something the host must do for Vim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VimEvent {
    Write,
    Quit {
        force: bool,
    },
    LineNumbers(bool),
    RelativeLineNumbers(bool),
    SoftWrap(bool),
    /// `gd`.
    Definition,
    /// `K`.
    Hover,
    /// `grn`.
    Rename,
    /// `gra`.
    CodeActions,
    /// `:Format`, with its range's first and last rows.
    Format(Option<(usize, usize)>),
    /// A mapping to an app action ran.
    MappedAction(String),
}

/// What Vim needs from the editor view.
pub(crate) trait Host {
    fn clipboard_read(&mut self) -> Option<String>;
    fn clipboard_write(&mut self, text: String);
    /// The first visible row and how many rows fit.
    fn viewport(&self) -> (usize, usize);
    fn scroll(&mut self, scroll: Scroll);
    fn event(&mut self, event: VimEvent);
    /// `gj`/`gk`: the offset `delta` display lines away (soft wrap).
    fn display_move(&mut self, doc: &Doc, from: usize, delta: isize) -> Option<usize>;
    /// `]d`/`[d`: the next or previous diagnostic's start.
    fn diagnostic(&self, from: usize, forward: bool) -> Option<usize>;
    /**
     * Whether lines soft-wrap (then `j`/`k` without a count move by
     * display line, like `gj`/`gk`).
     */
    fn wraps(&self) -> bool {
        false
    }
}

/// How the cursor is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorShape {
    Block,
    Bar,
    Underline,
}

/// The selection to paint in visual mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VisualShape {
    Range(Range<usize>),
    /**
     * Rows and display columns (end exclusive, `usize::MAX` for "to the
     * line end").
     */
    Block {
        rows: RangeInclusive<usize>,
        cols: Range<usize>,
    },
}

/// An operator waiting for its `d/pattern<CR>` target.
#[derive(Debug, Clone, Copy)]
struct PendingOp {
    op: Operator,
    register: Option<char>,
    count: usize,
    from: usize,
}

/// Macro replays nested deeper than this stop (`qa@aq` loops).
const MACRO_DEPTH_LIMIT: usize = 100;

struct Cmdline {
    kind: CmdlineKind,
    text: String,
    history_ix: Option<usize>,
}

/**
 * A visual selection's size, so `.` can redo a visual change on the
 * same amount of text from the cursor.
 */
#[derive(Debug, Clone, Copy)]
struct VisualExtent {
    kind: VisualKind,
    rows: usize,
    cols: usize,
}

#[derive(Debug, Clone)]
struct Recording {
    inputs: Vec<Input>,
    count_keys: Range<usize>,
    visual: Option<VisualExtent>,
}

#[derive(Debug, Clone)]
struct BlockInsert {
    rows: RangeInclusive<usize>,
    /// Display column to insert at, `usize::MAX` for each line's end.
    col: usize,
    /// Pad short lines with spaces up to `col` (`A`), or skip them (`I`).
    pad: bool,
}

#[derive(Debug, Clone)]
struct InsertSession {
    count: usize,
    /**
     * Where the typed text starts (an anchor, so other cursors' typing
     * shifts it).
     */
    start: AnchorId,
    /// `o`/`O`: a count repeats whole lines.
    new_line: bool,
    block: Option<BlockInsert>,
}

/**
 * What a secondary cursor keeps between keys; the primary's lives in
 * `Vim` (`insert`, `replaced`) and `Doc` (`goal_col`).
 */
#[derive(Debug, Default)]
struct CursorState {
    insert: Option<InsertSession>,
    replaced: Vec<Option<char>>,
    goal_col: Option<usize>,
    yank: Option<Register>,
}

#[allow(clippy::struct_excessive_bools)] // Independent flags, not a state machine.
pub(crate) struct Vim {
    mode: VimMode,
    pending: Vec<Key>,
    registers: Registers,
    last_find: Option<Find>,
    search_pattern: Option<String>,
    search_forward: bool,
    hlsearch: bool,
    compiled: Option<(String, Regex)>,
    cmdline: Option<Cmdline>,
    cmd_history: Vec<String>,
    /**
     * The last visual selection's kind and whether the cursor was at its
     * start (its ends are the `<` and `>` marks).
     */
    last_visual: Option<(VisualKind, bool)>,
    marks: HashMap<char, AnchorId>,
    jumps: Vec<AnchorId>,
    /// Position in `jumps`; `jumps.len()` when not stepping through it.
    jump_ix: usize,
    macro_recording: Option<(char, Vec<Input>)>,
    last_macro: Option<char>,
    macro_depth: usize,
    /// Insert mode left by `Ctrl-O` for one normal-mode command.
    one_shot: Option<InsertSession>,
    pending_op: Option<PendingOp>,
    /// Tag text of the command running (`ysiw<em>`).
    surround_tag: Option<String>,
    /// Ranges yanked by the last command, for the view's flash.
    yanked: Vec<Range<usize>>,
    /// Pattern, replacement and flags of the last `:s`.
    last_substitute: Option<(String, String, String)>,
    /// `$` was pressed in visual-block mode: the block runs to each line's end.
    block_to_eol: bool,
    recording: Option<Recording>,
    last_change: Option<Recording>,
    replaying: bool,
    insert: Option<InsertSession>,
    /// `Ctrl-R` was pressed in insert mode; the next key names a register.
    insert_register: bool,
    /// Chars overwritten in replace mode, for backspace.
    replaced: Vec<Option<char>>,
    message: Option<(String, bool)>,
    /// Per secondary cursor, in `doc.others` order.
    others_state: Vec<CursorState>,
    /// The primary cursor's own yank while there are several.
    primary_yank: Option<Register>,
    /// Inside [`Vim::each_cursor`]: nested calls run once.
    in_cursor_loop: bool,
    maps: Mappings,
    typeahead: Vec<maps::Typeahead>,
    /// How many mappings expanded into each other for the current keys.
    map_depth: usize,
}

impl Default for Vim {
    fn default() -> Self {
        Self {
            mode: VimMode::Normal,
            pending: Vec::new(),
            registers: Registers::default(),
            last_find: None,
            search_pattern: None,
            search_forward: true,
            hlsearch: false,
            compiled: None,
            cmdline: None,
            cmd_history: Vec::new(),
            last_visual: None,
            marks: HashMap::new(),
            jumps: Vec::new(),
            jump_ix: 0,
            macro_recording: None,
            last_macro: None,
            macro_depth: 0,
            one_shot: None,
            pending_op: None,
            surround_tag: None,
            yanked: Vec::new(),
            last_substitute: None,
            block_to_eol: false,
            recording: None,
            last_change: None,
            replaying: false,
            insert: None,
            insert_register: false,
            replaced: Vec::new(),
            message: None,
            others_state: Vec::new(),
            primary_yank: None,
            in_cursor_loop: false,
            maps: Mappings::default(),
            typeahead: Vec::new(),
            map_depth: 0,
        }
    }
}

/**
 * Opening and closing text for `ys`/`cs`/`S` with `c`: an opening
 * bracket adds inner spaces, a closing one (or `b`/`B`/`r`/`a`) doesn't;
 * `<`/`t` wrap in `tag` (`em class="x"` gives `<em class="x">`/`</em>`).
 */
fn surround_pair(c: char, tag: Option<&str>) -> Option<(String, String)> {
    if let ('<' | 't', Some(tag)) = (c, tag) {
        let name = tag.split_whitespace().next()?;
        return Some((format!("<{tag}>"), format!("</{name}>")));
    }
    Some(match c {
        '(' | '{' | '[' => {
            let close = closing(c)?;
            (format!("{c} "), format!(" {close}"))
        }
        ')' | 'b' => ("(".into(), ")".into()),
        '}' | 'B' => ("{".into(), "}".into()),
        ']' | 'r' => ("[".into(), "]".into()),
        '<' | '>' | 'a' => ("<".into(), ">".into()),
        c if c.is_ascii_punctuation() => (c.to_string(), c.to_string()),
        _ => return None,
    })
}

/**
 * The text object `ds`/`cs` look for, and whether the pair's inner
 * blanks are trimmed (an opening bracket was named).
 */
fn surround_object(c: char) -> Option<(parse::ObjectKind, bool)> {
    use parse::ObjectKind::{Pair, Quote};
    Some(match c {
        '(' | '{' | '[' | '<' => (Pair(c), true),
        ')' | 'b' => (Pair('('), false),
        '}' | 'B' => (Pair('{'), false),
        ']' | 'r' => (Pair('['), false),
        '>' | 'a' => (Pair('<'), false),
        '"' | '\'' | '`' => (Quote(c), false),
        't' => (parse::ObjectKind::Tag, false),
        _ => return None,
    })
}

impl Vim {
    pub fn mode(&self) -> VimMode {
        self.mode
    }

    /// The status bar's mode label: `(INSERT)` during `Ctrl-O`.
    pub fn mode_label(&self) -> &'static str {
        if self.one_shot.is_some() {
            "(INSERT)"
        } else {
            self.mode.label()
        }
    }

    /**
     * Makes the unnamed register the system clipboard (yanks, deletes
     * and changes are copied; `p` pastes what's there).
     */
    pub fn set_clipboard(&mut self, enabled: bool) {
        self.registers.clipboard = enabled;
    }

    /// Takes the ranges the last command yanked (for a brief highlight).
    pub fn take_yanked(&mut self) -> Vec<Range<usize>> {
        std::mem::take(&mut self.yanked)
    }

    /// The register a macro is being recorded into.
    pub fn recording_macro(&self) -> Option<char> {
        self.macro_recording.as_ref().map(|(register, _)| *register)
    }

    pub fn is_inserting(&self) -> bool {
        matches!(self.mode, VimMode::Insert | VimMode::Replace) && self.cmdline.is_none()
    }

    /// Keys typed so far of an unfinished command.
    pub fn pending_keys(&self) -> String {
        let waiting = self.typeahead.iter().map(|t| match &t.input {
            Input::Key(key) => key.to_string(),
            Input::Text(text) => text.clone(),
        });
        self.pending
            .iter()
            .map(ToString::to_string)
            .chain(waiting)
            .collect()
    }

    /// The command line being typed: its prompt (`:`, `/`, `?`) and text.
    pub fn cmdline(&self) -> Option<(char, &str)> {
        self.cmdline.as_ref().map(|cmdline| {
            let prompt = match cmdline.kind {
                CmdlineKind::Ex => ':',
                CmdlineKind::SearchForward => '/',
                CmdlineKind::SearchBack => '?',
            };
            (prompt, cmdline.text.as_str())
        })
    }

    /// The last message, and whether it's an error.
    pub fn message(&self) -> Option<(&str, bool)> {
        self.message
            .as_ref()
            .map(|(text, error)| (text.as_str(), *error))
    }

    pub fn cursor_shape(&self) -> CursorShape {
        match self.mode {
            VimMode::Insert => CursorShape::Bar,
            VimMode::Replace => CursorShape::Underline,
            _ if !self.pending.is_empty() => CursorShape::Underline,
            _ => CursorShape::Block,
        }
    }

    /**
     * Matches to highlight: the pattern being typed after `/`, or the
     * last search while `hlsearch` is on.
     */
    pub fn highlight_regex(&mut self) -> Option<Regex> {
        if let Some(cmdline) = &self.cmdline
            && cmdline.kind != CmdlineKind::Ex
        {
            return (!cmdline.text.is_empty())
                .then(|| search::compile(&cmdline.text))
                .flatten();
        }
        if self.hlsearch { self.regex() } else { None }
    }

    fn regex(&mut self) -> Option<Regex> {
        let pattern = self.search_pattern.as_ref()?;
        if let Some((compiled_for, regex)) = &self.compiled
            && compiled_for == pattern
        {
            return Some(regex.clone());
        }
        let regex = search::compile(pattern)?;
        self.compiled = Some((pattern.clone(), regex.clone()));
        Some(regex)
    }

    /// The visual selection, for painting.
    pub fn visual_shape(&self, doc: &Doc) -> Option<VisualShape> {
        let kind = self.mode.visual()?;
        Some(match kind {
            VisualKind::Block => {
                let (rows, cols) = self.block(doc);
                VisualShape::Block { rows, cols }
            }
            _ => VisualShape::Range(self.visual_range(doc).0),
        })
    }

    /// Every cursor's charwise or linewise visual selection, for painting.
    pub fn visual_ranges(&self, doc: &Doc) -> Vec<Range<usize>> {
        std::iter::once(doc.sel)
            .chain(doc.others.iter().copied())
            .map(|sel| self.visual_range_of(doc, sel).0)
            .collect()
    }

    /// A mouse click: leaves visual mode and puts the cursor at `offset`.
    pub fn click(&mut self, doc: &mut Doc, offset: usize) {
        self.pending.clear();
        if self.mode.visual().is_some() {
            self.exit_visual(doc);
        }
        doc.set_cursor(offset);
        if self.mode == VimMode::Normal {
            self.clamp_normal(doc);
        }
    }

    /**
     * A mouse selection (drag, double-click): visual mode from `anchor`
     * to `head`, both included.
     */
    pub fn select(&mut self, doc: &mut Doc, anchor: usize, head: usize) {
        self.pending.clear();
        if self.is_inserting() {
            self.exit_insert(doc);
        }
        if self.mode.visual().is_none() {
            self.mode = VimMode::Visual;
            self.block_to_eol = false;
        }
        doc.sel = Selection {
            anchor: doc.clamp(anchor),
            head: doc.clamp(head),
        };
    }

    fn set_message(&mut self, text: impl Into<String>, error: bool) {
        self.message = Some((text.into(), error));
    }

    /// Feeds one typed input, through the mappings.
    pub fn feed(&mut self, input: Input, doc: &mut Doc, host: &mut dyn Host) {
        // Macros record what was typed; replaying remaps it.
        if self.macro_depth == 0
            && let Some((_, inputs)) = &mut self.macro_recording
        {
            inputs.push(input.clone());
        }
        self.map_feed(input, doc, host);
    }

    /**
     * Runs one input, after the mappings. `.` records these, so a repeat
     * doesn't map again.
     */
    fn dispatch(&mut self, input: Input, doc: &mut Doc, host: &mut dyn Host) {
        if !self.replaying
            && let Some(recording) = &mut self.recording
        {
            recording.inputs.push(input.clone());
        }
        match input {
            Input::Text(text) => {
                if let Some(cmdline) = &mut self.cmdline {
                    cmdline.text.push_str(&text);
                    return;
                }
                match self.mode {
                    VimMode::Insert => {
                        if self.insert_register {
                            if let Some(c) = text.chars().next() {
                                self.insert_key(Key::Char(c), doc, host);
                            }
                        } else {
                            self.each_cursor(doc, |_, doc| doc.type_text(&text));
                        }
                    }
                    VimMode::Replace => {
                        self.each_cursor(doc, |vim, doc| vim.replace_text(&text, doc));
                    }
                    _ => {
                        for c in text.chars() {
                            self.key(Key::Char(c), doc, host);
                        }
                    }
                }
            }
            Input::Key(key) => self.key(key, doc, host),
        }
    }

    fn key(&mut self, key: Key, doc: &mut Doc, host: &mut dyn Host) {
        if self.cmdline.is_some() {
            self.cmdline_key(key, doc, host);
            return;
        }
        match self.mode {
            VimMode::Insert => self.insert_key(key, doc, host),
            VimMode::Replace => self.replace_key(key, doc),
            _ => self.normal_key(key, doc, host),
        }
    }

    // ---- Normal and visual mode ----

    fn normal_key(&mut self, key: Key, doc: &mut Doc, host: &mut dyn Host) {
        if self.pending.is_empty() {
            self.message = None;
        }
        if key == Key::Char('q')
            && self.pending.is_empty()
            && let Some((register, mut inputs)) = self.macro_recording.take()
        {
            inputs.pop();
            self.store_macro(register, &inputs, host);
            return;
        }
        if key == Key::Esc {
            if self.pending.is_empty() && self.mode.visual().is_some() {
                self.each_cursor(doc, Self::exit_visual);
            } else if self.pending.is_empty() {
                /*
                 * Like the common `<Esc>:noh` mapping: Esc clears search
                 * highlights (`n` shows them again). It also drops the
                 * extra cursors, as in Zed.
                 */
                self.hlsearch = false;
                self.drop_other_cursors(doc);
            }
            self.pending.clear();
            return;
        }
        self.pending.push(key);
        match parse::parse(&self.pending, self.mode.visual().is_some()) {
            Parsed::Incomplete => {}
            Parsed::Invalid => self.pending.clear(),
            Parsed::Done(command) => {
                let keys = std::mem::take(&mut self.pending);
                self.execute(command, keys, doc, host);
            }
        }
    }

    fn execute(&mut self, command: Command, keys: Vec<Key>, doc: &mut Doc, host: &mut dyn Host) {
        // During `Ctrl-O` the insert's own `.` recording stays open.
        if command.action.is_change() && !self.replaying && self.one_shot.is_none() {
            self.recording = Some(Recording {
                inputs: keys.into_iter().map(Input::Key).collect(),
                count_keys: command.count_keys.clone(),
                visual: self.visual_extent(doc),
            });
        }
        // Vertical moves keep the goal column; `$` sets it to the line end.
        let keeps_goal = matches!(
            command.action,
            Action::Move(
                Motion::Up
                    | Motion::Down
                    | Motion::DisplayUp
                    | Motion::DisplayDown
                    | Motion::LineEnd
            ) | Action::Scroll(
                ScrollCmd::HalfDown | ScrollCmd::HalfUp | ScrollCmd::PageDown | ScrollCmd::PageUp
            )
        );
        self.surround_tag.clone_from(&command.tag);
        doc.begin();
        if command.action == Action::Visual(VisualKind::Block) {
            self.drop_other_cursors(doc);
        }
        if command.action.per_cursor() {
            self.each_cursor(doc, |vim, doc| {
                vim.run(command.clone(), doc, host);
                if !keeps_goal {
                    doc.goal_col = None;
                }
                // The primary's is kept in `finish_command`.
                if vim.mode == VimMode::Normal && vim.pending_op.is_none() && vim.one_shot.is_none()
                {
                    vim.clamp_normal(doc);
                }
            });
        } else {
            self.run(command, doc, host);
            if !keeps_goal {
                doc.goal_col = None;
            }
        }
        self.finish_command(doc);
    }

    // ---- Multiple cursors ----

    /**
     * Runs `f` at every cursor, the primary last, as one undo step. Each
     * run sees its cursor as `doc.sel`, with its own insert session,
     * replace history and goal column, and starts in the mode the command
     * started in. Cursors that meet are merged afterwards.
     */
    fn each_cursor(&mut self, doc: &mut Doc, mut f: impl FnMut(&mut Self, &mut Doc)) {
        if self.in_cursor_loop {
            f(self, doc);
            return;
        }
        if self.others_state.len() != doc.others.len() {
            // Cursors were added or removed outside Vim.
            self.drop_others_state(doc);
            self.others_state
                .resize_with(doc.others.len(), CursorState::default);
        }
        if doc.others.is_empty() {
            f(self, doc);
            return;
        }
        self.in_cursor_loop = true;
        doc.begin();
        let mode = self.mode;
        let mut states = std::mem::take(&mut self.others_state);
        states.push(CursorState {
            insert: self.insert.take(),
            replaced: std::mem::take(&mut self.replaced),
            goal_col: doc.goal_col,
            yank: self.primary_yank.take(),
        });
        // Every cursor stays in `others` while running, so edits shift them.
        doc.others.push(doc.sel);
        for (ix, state) in states.iter_mut().enumerate() {
            self.mode = mode;
            doc.sel = doc.others[ix];
            self.insert = state.insert.take();
            self.replaced = std::mem::take(&mut state.replaced);
            doc.goal_col = state.goal_col;
            self.registers.per_cursor = true;
            self.registers.local = state.yank.take();
            f(self, doc);
            *state = CursorState {
                insert: self.insert.take(),
                replaced: std::mem::take(&mut self.replaced),
                goal_col: doc.goal_col,
                yank: self.registers.local.take(),
            };
            self.registers.per_cursor = false;
            doc.others[ix] = doc.sel;
        }
        let primary = states.pop().unwrap_or_default();
        doc.sel = doc.others.pop().unwrap_or(doc.sel);
        self.insert = primary.insert;
        self.replaced = primary.replaced;
        doc.goal_col = primary.goal_col;
        self.primary_yank = primary.yank;
        self.merge_cursors(doc, states);
        doc.end();
        self.in_cursor_loop = false;
    }

    fn merge_cursors(&mut self, doc: &mut Doc, states: Vec<CursorState>) {
        let primary = doc.sel.range();
        let overlaps = |a: &Range<usize>, b: &Range<usize>| {
            a.start == b.start || (a.start < b.end && b.start < a.end)
        };
        let mut cursors: Vec<(Selection, CursorState)> = std::mem::take(&mut doc.others)
            .into_iter()
            .zip(states)
            .collect();
        cursors.sort_by_key(|(sel, _)| sel.range().start);
        let mut kept: Vec<(Selection, CursorState)> = Vec::with_capacity(cursors.len());
        for (sel, state) in cursors {
            let range = sel.range();
            let collides = overlaps(&range, &primary)
                || kept
                    .last()
                    .is_some_and(|(prev, _)| overlaps(&prev.range(), &range));
            if collides {
                if let Some(session) = state.insert {
                    doc.drop_anchor(session.start);
                }
            } else {
                kept.push((sel, state));
            }
        }
        let (others, states) = kept.into_iter().unzip();
        doc.others = others;
        self.others_state = states;
    }

    fn drop_others_state(&mut self, doc: &mut Doc) {
        self.primary_yank = None;
        for state in self.others_state.drain(..) {
            if let Some(session) = state.insert {
                doc.drop_anchor(session.start);
            }
        }
    }

    fn drop_other_cursors(&mut self, doc: &mut Doc) {
        self.drop_others_state(doc);
        doc.others.clear();
    }

    /**
     * `gl`/`gL`: another cursor on the next (previous) whole-word match
     * of the word under the cursor, skipping matches that have one; the
     * new cursor becomes the primary.
     */
    fn add_cursor(&mut self, doc: &mut Doc, forward: bool) {
        let word = doc.word_at(doc.head());
        let needle = doc.text()[word.clone()].to_owned();
        if !needle.chars().any(super::text::is_word_char) {
            return;
        }
        let Ok(regex) = Regex::new(&format!(r"\b{}\b", regex::escape(&needle))) else {
            return;
        };
        let taken: Vec<usize> = std::iter::once(doc.sel)
            .chain(doc.others.iter().copied())
            .map(|sel| doc.word_at(sel.head).start)
            .collect();
        let starts: Vec<usize> = regex
            .find_iter(doc.text())
            .map(|m| m.start())
            .filter(|start| !taken.contains(start))
            .collect();
        let next = if forward {
            starts
                .iter()
                .find(|&&start| start > word.start)
                .or(starts.first())
        } else {
            starts
                .iter()
                .rev()
                .find(|&&start| start < word.start)
                .or(starts.last())
        };
        let Some(&next) = next else {
            self.set_message("No more matches", false);
            return;
        };
        self.drop_others_state(doc);
        doc.others.push(doc.sel);
        doc.set_cursor(next);
        doc.merge_cursors();
    }

    /// `z` fold commands. Closing a fold moves the cursor to its first line.
    fn fold_command(&mut self, doc: &mut Doc, cmd: parse::FoldCmd) {
        use parse::FoldCmd;
        let row = doc.buffer.row(doc.head());
        match cmd {
            FoldCmd::Close | FoldCmd::Open | FoldCmd::Toggle => {
                let closed = match cmd {
                    FoldCmd::Close => Some(true),
                    FoldCmd::Open => Some(false),
                    _ => None,
                };
                if doc.set_fold_at(row, closed).is_none() {
                    self.set_message("E490: No fold found", true);
                }
            }
            FoldCmd::OpenAll => doc.set_all_folds(false),
            FoldCmd::CloseAll => doc.set_all_folds(true),
            FoldCmd::Delete => doc.delete_fold_at(row),
            FoldCmd::DeleteAll => doc.clear_folds(),
        }
        if let Some((start, _)) = doc.hidden_by(row) {
            doc.set_cursor(doc.buffer.first_non_blank(start));
        }
    }

    /**
     * Ends a command's undo step and `.` recording, unless it's still
     * going (insert mode, or an operator waiting for `/pattern`), and
     * returns to insert mode after a `Ctrl-O` command.
     */
    fn finish_command(&mut self, doc: &mut Doc) {
        if self.is_inserting() || self.pending_op.is_some() || self.cmdline.is_some() {
            return;
        }
        doc.end();
        if let Some(session) = self.one_shot.take() {
            if self.mode == VimMode::Normal {
                self.mode = VimMode::Insert;
                self.insert = Some(session);
                doc.set_cursor(doc.clamp(doc.head()));
                return;
            }
            // The command left normal mode (visual): the insert is over.
            doc.end();
            self.finish_recording(doc);
        } else {
            self.finish_recording(doc);
        }
        if self.mode == VimMode::Normal {
            self.clamp_normal(doc);
        } else if self.mode.visual().is_some() {
            doc.sel.head = doc.clamp(doc.sel.head);
        }
    }

    fn finish_recording(&mut self, doc: &mut Doc) {
        if let Some(recording) = self.recording.take() {
            self.last_change = Some(recording);
            let head = doc.head();
            self.set_mark(doc, '.', head);
        }
    }

    fn store_macro(&mut self, register: char, inputs: &[Input], host: &mut dyn Host) {
        let text: String = inputs
            .iter()
            .map(|input| match input {
                Input::Key(key) => key.notation(),
                Input::Text(text) => text.replace('<', "<lt>"),
            })
            .collect();
        let register = if register == '"' {
            None
        } else {
            Some(register)
        };
        self.registers.store(
            register,
            Register {
                text,
                kind: RegisterKind::Char,
            },
            false,
            host,
        );
    }

    fn play_macro(&mut self, doc: &mut Doc, host: &mut dyn Host, register: char, n: usize) {
        if register == ':' {
            if let Some(line) = self.cmd_history.last().cloned() {
                for _ in 0..n {
                    self.run_ex(&line, doc, host);
                }
            }
            return;
        }
        let register = if register == '@' {
            let Some(last) = self.last_macro else {
                self.set_message("E748: No previously used register", true);
                return;
            };
            last
        } else {
            register
        };
        let Some(text) = self.registers.get(Some(register), host).map(|r| r.text) else {
            return;
        };
        if self.macro_depth >= MACRO_DEPTH_LIMIT {
            return;
        }
        self.last_macro = Some(register);
        let keys = Key::parse(&text);
        self.macro_depth += 1;
        for _ in 0..n {
            self.feed_keys(&keys, doc, host);
        }
        self.macro_depth -= 1;
    }

    /// Keeps the normal-mode cursor on a char (not past the line end).
    fn clamp_normal(&self, doc: &mut Doc) {
        let head = doc.clamp(doc.sel.head);
        let row = doc.buffer.row(head);
        let end = doc.buffer.line_end(row);
        let head = if head >= end && end > doc.buffer.line_start(row) {
            doc.buffer.prev_grapheme(end)
        } else {
            head
        };
        doc.set_cursor(head);
    }

    #[allow(clippy::too_many_lines)] // One arm per action.
    fn run(&mut self, command: Command, doc: &mut Doc, host: &mut dyn Host) {
        let count = command.count;
        let n = count.unwrap_or(1);
        let register = command.register;
        match command.action {
            Action::Move(motion) => {
                /*
                 * With soft wrap, a plain `j`/`k` follows the screen lines
                 * (`5j` and `dj` still count buffer lines).
                 */
                let motion = match motion {
                    Motion::Down if count.is_none() && host.wraps() => Motion::DisplayDown,
                    Motion::Up if count.is_none() && host.wraps() => Motion::DisplayUp,
                    other => other,
                };
                let head = doc.head();
                if let Some(to) = self.motion(doc, host, motion, count, head) {
                    if motion.is_jump() && to != head {
                        self.push_jump(doc, head);
                    }
                    if self.mode.visual().is_some() {
                        doc.select_to(to);
                        if self.mode == VimMode::VisualBlock {
                            self.block_to_eol = motion == Motion::LineEnd;
                        }
                    } else {
                        doc.set_cursor(to);
                    }
                    if motion == Motion::LineEnd {
                        doc.goal_col = Some(usize::MAX);
                    }
                }
            }
            Action::Operate(op, target) => self.operate(doc, host, op, target, count, register),
            Action::Insert(at) => self.insert_at(doc, at, n),
            Action::DeleteChar { back } => {
                let head = doc.head();
                let row = doc.buffer.row(head);
                let range = if back {
                    let start = doc.buffer.line_start(row);
                    let mut from = head;
                    for _ in 0..n {
                        if from > start {
                            from = doc.buffer.prev_grapheme(from);
                        }
                    }
                    from..head
                } else {
                    head..self.chars_forward(doc, head, n)
                };
                if !range.is_empty() {
                    self.apply(doc, host, Operator::Delete, range, false, register, head);
                }
            }
            Action::Substitute => {
                let head = doc.head();
                let end = self.chars_forward(doc, head, n);
                self.apply(
                    doc,
                    host,
                    Operator::Change,
                    head..end,
                    false,
                    register,
                    head,
                );
            }
            Action::SubstituteLine => {
                self.operate(doc, host, Operator::Change, Target::Lines, count, register);
            }
            Action::ChangeToEnd | Action::DeleteToEnd | Action::YankToEnd => {
                let op = match command.action {
                    Action::ChangeToEnd => Operator::Change,
                    Action::DeleteToEnd => Operator::Delete,
                    _ => Operator::Yank,
                };
                self.operate(
                    doc,
                    host,
                    op,
                    Target::Motion(Motion::LineEnd, None),
                    count,
                    register,
                );
            }
            Action::Put { before } => {
                if self.mode.visual().is_some() {
                    self.visual_put(doc, host, register, before);
                } else {
                    self.put(doc, host, register, before, n);
                }
            }
            Action::Join { spaces } => {
                let head = doc.head();
                let (first, last) = if self.mode.visual().is_some() {
                    let rows = self.selected_rows(doc);
                    self.exit_visual(doc);
                    (*rows.start(), (*rows.end()).max(rows.start() + 1))
                } else {
                    let row = doc.buffer.row(head);
                    (row, row + n.max(2) - 1)
                };
                self.join(doc, first, last, spaces);
            }
            Action::ReplaceChar(c) => self.replace_char(doc, c, n),
            Action::ReplaceMode => {
                self.start_insert(doc, 1, false, None);
                self.mode = VimMode::Replace;
                self.replaced.clear();
            }
            Action::Undo => {
                let mut at = None;
                for _ in 0..n {
                    let Some(offset) = doc.undo() else {
                        if at.is_none() {
                            self.set_message("Already at oldest change", false);
                        }
                        break;
                    };
                    at = Some(offset);
                }
                if let Some(at) = at {
                    doc.set_cursor(doc.clamp(at));
                }
            }
            Action::Redo => {
                let mut at = None;
                for _ in 0..n {
                    let Some(offset) = doc.redo() else {
                        if at.is_none() {
                            self.set_message("Already at newest change", false);
                        }
                        break;
                    };
                    at = Some(offset);
                }
                if let Some(at) = at {
                    doc.set_cursor(doc.clamp(at));
                }
            }
            Action::Repeat => self.repeat(doc, host, count),
            Action::ToggleCaseChar => {
                let head = doc.head();
                let end = self.chars_forward(doc, head, n);
                if end > head {
                    let text = toggle_case(doc.buffer.slice(head..end));
                    doc.edit(head..end, &text);
                    doc.set_cursor(head + text.len());
                }
            }
            Action::Visual(kind) => self.visual(doc, kind),
            Action::Reselect => {
                if let (Some((kind, reversed)), Some(start), Some(end)) = (
                    self.last_visual,
                    self.mark_offset(doc, '<'),
                    self.mark_offset(doc, '>'),
                ) {
                    self.mode = VimMode::from_visual(kind);
                    doc.sel = if reversed {
                        Selection {
                            anchor: end,
                            head: start,
                        }
                    } else {
                        Selection {
                            anchor: start,
                            head: end,
                        }
                    };
                }
            }
            Action::Cmdline(kind) => {
                let text = if self.mode.visual().is_some() && kind == CmdlineKind::Ex {
                    self.exit_visual(doc);
                    "'<,'>".to_owned()
                } else {
                    String::new()
                };
                self.cmdline = Some(Cmdline {
                    kind,
                    text,
                    history_ix: None,
                });
            }
            Action::Scroll(scroll) => self.scroll(doc, host, scroll, count),
            Action::Increment { negative } => self.increment(doc, n, negative),
            Action::DeleteSurround(c) => self.change_surround(doc, c, None),
            Action::ChangeSurround(from, to) => self.change_surround(doc, from, Some(to)),
            Action::WriteQuit => {
                host.event(VimEvent::Write);
                host.event(VimEvent::Quit { force: false });
            }
            Action::QuitForce => host.event(VimEvent::Quit { force: true }),
            Action::SetMark(mark) => {
                let head = doc.head();
                if !self.set_mark(doc, mark, head) {
                    self.set_message(
                        "E191: Argument must be a letter or forward/backward quote",
                        true,
                    );
                }
            }
            Action::JumpBack | Action::JumpForward => {
                let to = if command.action == Action::JumpBack {
                    self.jump_back(doc, n)
                } else {
                    self.jump_forward(doc, n)
                };
                if let Some(to) = to {
                    if self.mode.visual().is_some() {
                        doc.select_to(to);
                    } else {
                        doc.set_cursor(to);
                    }
                }
            }
            Action::Record(register) => self.macro_recording = Some((register, Vec::new())),
            Action::PlayMacro(register) => self.play_macro(doc, host, register, n),
            Action::Fold(cmd) => self.fold_command(doc, cmd),
            Action::Hover => host.event(VimEvent::Hover),
            Action::Definition => host.event(VimEvent::Definition),
            Action::Rename => host.event(VimEvent::Rename),
            Action::AddCursor { forward } => self.add_cursor(doc, forward),
            Action::CodeActions => host.event(VimEvent::CodeActions),
            Action::RepeatSubstitute { all } => {
                let rows = if all {
                    0..=doc.buffer.last_row()
                } else {
                    let row = doc.buffer.row(doc.head());
                    row..=row
                };
                // `&` drops the flags, `g&` keeps them.
                self.repeat_substitute(doc, rows, all);
            }
            Action::SwapEnds { horizontal } => {
                if horizontal && self.mode == VimMode::VisualBlock {
                    let b = &doc.buffer;
                    let tab = doc.tab_size;
                    let (a_row, h_row) = (b.row(doc.sel.anchor), b.row(doc.sel.head));
                    let (a_col, h_col) = (
                        b.display_col(doc.sel.anchor, tab),
                        b.display_col(doc.sel.head, tab),
                    );
                    doc.sel = Selection {
                        anchor: b.offset_at_display_col(a_row, h_col, tab),
                        head: b.offset_at_display_col(h_row, a_col, tab),
                    };
                } else {
                    doc.sel = Selection {
                        anchor: doc.sel.head,
                        head: doc.sel.anchor,
                    };
                }
            }
            Action::SelectObject(object) => self.select_object(doc, object, n),
            Action::VisualOperate(op) => self.visual_operate(doc, host, op, register, false),
            Action::VisualLines(op) => self.visual_operate(doc, host, op, register, true),
            Action::VisualReplace(c) => {
                let ranges = self.visual_pieces(doc);
                self.exit_visual(doc);
                let start = ranges.first().map_or(doc.head(), |r| r.start);
                for range in ranges.into_iter().rev() {
                    let text: String = doc
                        .buffer
                        .slice(range.clone())
                        .chars()
                        .map(|ch| if ch == '\n' { ch } else { c })
                        .collect();
                    doc.edit(range, &text);
                }
                doc.set_cursor(start);
            }
            Action::VisualInsert { append } => self.visual_insert(doc, append),
            Action::VisualSurround(c) => {
                let (range, linewise) = self.visual_range(doc);
                self.exit_visual(doc);
                if linewise {
                    self.surround_lines(doc, range, c);
                } else {
                    let head = range.start;
                    self.apply(doc, host, Operator::Surround(c), range, false, None, head);
                }
            }
        }
    }

    /// The offset `n` chars forward within the line.
    fn chars_forward(&self, doc: &Doc, from: usize, n: usize) -> usize {
        let end = doc.buffer.line_end(doc.buffer.row(from));
        let mut to = from;
        for _ in 0..n {
            if to < end {
                to = doc.buffer.next_grapheme(to);
            }
        }
        to
    }

    // ---- Motions ----

    #[allow(clippy::too_many_lines)] // One arm per motion.
    fn motion(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        motion: Motion,
        count: Option<usize>,
        from: usize,
    ) -> Option<usize> {
        let n = count.unwrap_or(1);
        let b = &doc.buffer;
        let row = b.row(from);
        let last = b.last_row();
        let line = |row: usize| b.first_non_blank(row.min(last));
        Some(match motion {
            Motion::Left => {
                let start = b.line_start(row);
                let mut to = from;
                for _ in 0..n {
                    if to > start {
                        to = b.prev_grapheme(to);
                    }
                }
                to
            }
            Motion::Right => self.chars_forward(doc, from, n),
            Motion::DisplayUp | Motion::DisplayDown => {
                let delta = n.cast_signed();
                let delta = if motion == Motion::DisplayUp {
                    -delta
                } else {
                    delta
                };
                host.display_move(doc, from, delta)?
            }
            Motion::Diagnostic { forward } => {
                let mut at = from;
                for _ in 0..n {
                    at = host.diagnostic(at, forward)?;
                }
                at
            }
            Motion::Up | Motion::Down => {
                // Closed folds count as one row.
                let delta = n.cast_signed();
                let target =
                    doc.step_row(row, if motion == Motion::Up { -delta } else { delta })?;
                let tab = doc.tab_size;
                let goal = *doc
                    .goal_col
                    .get_or_insert_with(|| doc.buffer.display_col(from, tab));
                doc.buffer.offset_at_display_col(target, goal, tab)
            }
            Motion::WordStart { big } => (0..n).fold(from, |at, _| motion::word_start(b, at, big)),
            Motion::WordEnd { big } => (0..n).fold(from, |at, _| motion::word_end(b, at, big)),
            Motion::WordBack { big } => (0..n).fold(from, |at, _| motion::word_back(b, at, big)),
            Motion::WordEndBack { big } => {
                (0..n).fold(from, |at, _| motion::word_end_back(b, at, big))
            }
            Motion::LineStart => b.line_start(row),
            Motion::FirstNonBlank => b.first_non_blank(row),
            Motion::LineEnd => b.line_end((row + n - 1).min(last)),
            Motion::LastNonBlank => {
                let target = (row + n - 1).min(last);
                let start = b.line_start(target);
                let trimmed = b.line(target).trim_end();
                if trimmed.is_empty() {
                    start
                } else {
                    b.prev_char(start + trimmed.len())
                }
            }
            Motion::LastLine => line(count.map_or(last, |c| c.saturating_sub(1))),
            Motion::FirstLine => line(count.map_or(0, |c| c.saturating_sub(1))),
            Motion::Find(find) => {
                self.last_find = Some(find);
                motion::find(b, from, find, n, false)?
            }
            Motion::RepeatFind { reverse } => {
                let mut find = self.last_find?;
                find.forward ^= reverse;
                motion::find(b, from, find, n, true)?
            }
            Motion::MatchPair => match count {
                // `{count}%`: that percentage of the file.
                Some(percent) => line(
                    (percent.min(100) * (last + 1))
                        .div_ceil(100)
                        .saturating_sub(1),
                ),
                None => motion::match_pair(b, from)?,
            },
            Motion::ParagraphForward => motion::paragraph_forward(b, from, n),
            Motion::ParagraphBack => motion::paragraph_back(b, from, n),
            Motion::ScreenTop | Motion::ScreenMiddle | Motion::ScreenBottom => {
                let (top, rows) = host.viewport();
                let bottom = (top + rows.max(1) - 1).min(last);
                line(match motion {
                    Motion::ScreenTop => (top + n - 1).min(bottom),
                    Motion::ScreenBottom => bottom.saturating_sub(n - 1).max(top),
                    _ => top + (bottom - top) / 2,
                })
            }
            Motion::NextLine => line((row + n <= last).then_some(row + n)?),
            Motion::PrevLine => line(row.checked_sub(n)?),
            Motion::CurrentLine => line(row + n - 1),
            Motion::Column => b.offset_at_display_col(row, n - 1, doc.tab_size),
            Motion::SearchNext { reverse } => self.search_next(doc, from, reverse, n)?,
            Motion::SearchWord { forward } => {
                let range = doc.word_at(from);
                let word = doc.buffer.slice(range.clone());
                if !word.chars().any(is_word_char) {
                    self.set_message("E348: No string under cursor", true);
                    return None;
                }
                // Case-sensitive, like Vim's `*` with smartcase.
                self.search_pattern = Some(format!(r"\<{}\>\C", regex::escape(word)));
                self.search_forward = forward;
                self.hlsearch = true;
                // Search from the word's start so `#` skips the word itself.
                self.search_next(doc, range.start, false, n)?
            }
            Motion::Mark { mark, exact } => {
                let Some(at) = self.mark_offset(doc, mark) else {
                    self.set_message("E20: Mark not set", true);
                    return None;
                };
                if exact {
                    at
                } else {
                    doc.buffer.first_non_blank(doc.buffer.row(at))
                }
            }
        })
    }

    fn search_next(&mut self, doc: &Doc, from: usize, reverse: bool, n: usize) -> Option<usize> {
        let Some(regex) = self.regex() else {
            self.set_message("E35: No previous regular expression", true);
            return None;
        };
        let forward = self.search_forward != reverse;
        let mut at = from;
        let mut wrapped = false;
        for _ in 0..n {
            let Some((found, wrap)) = search::find(doc.text(), &regex, at, forward) else {
                let pattern = self.search_pattern.clone().unwrap_or_default();
                self.set_message(format!("E486: Pattern not found: {pattern}"), true);
                return None;
            };
            wrapped |= wrap;
            at = found.start;
        }
        self.hlsearch = true;
        if wrapped {
            let text = if forward {
                "search hit BOTTOM, continuing at TOP"
            } else {
                "search hit TOP, continuing at BOTTOM"
            };
            self.set_message(text, false);
        }
        Some(at)
    }

    // ---- Operators ----

    fn operate(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        op: Operator,
        target: Target,
        count: Option<usize>,
        register: Option<char>,
    ) {
        let from = doc.head();
        let n = count.unwrap_or(1);
        let b = &doc.buffer;
        // `2d3w`: the counts multiply.
        let total = |count2: Option<usize>| match (count, count2) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(1) * b.unwrap_or(1)),
        };
        let (range, linewise) = match target {
            Target::Lines => {
                let row = b.row(from);
                let last = (row + n - 1).min(b.last_row());
                (b.line_start(row)..b.next_line_start(last), true)
            }
            Target::Object(object, count2) => {
                let n = total(count2).unwrap_or(1);
                let Some(found) = object::select(doc, from, object, n) else {
                    return;
                };
                (found.range, found.linewise)
            }
            Target::Motion(motion, count2) => {
                let Some(range) = self.motion_range(doc, host, op, motion, total(count2), from)
                else {
                    return;
                };
                range
            }
            Target::Search { forward } => {
                // Finished when the pattern is entered (`submit_pending_search`).
                self.pending_op = Some(PendingOp {
                    op,
                    register,
                    count: n,
                    from,
                });
                self.cmdline = Some(Cmdline {
                    kind: if forward {
                        CmdlineKind::SearchForward
                    } else {
                        CmdlineKind::SearchBack
                    },
                    text: String::new(),
                    history_ix: None,
                });
                return;
            }
        };
        self.apply(doc, host, op, range, linewise, register, from);
    }

    /// The range an operator covers over a motion, and whether it's linewise.
    fn motion_range(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        op: Operator,
        motion: Motion,
        count: Option<usize>,
        from: usize,
    ) -> Option<(Range<usize>, bool)> {
        let b = &doc.buffer;
        // `cw` on a word changes to its end, like `ce`, and not the blanks after.
        if op == Operator::Change
            && let Motion::WordStart { big } = motion
            && b.char_at(from).is_some_and(|c| !c.is_whitespace())
        {
            let mut end = from;
            for i in 0..count.unwrap_or(1) {
                let next = b.next_char(end);
                let at_word_end = next >= b.line_end(b.row(end))
                    || super::text::class(b.char_at(next)?, big)
                        != super::text::class(b.char_at(end)?, big);
                if !(i == 0 && at_word_end) {
                    end = motion::word_end(b, end, big);
                }
            }
            return Some((from..b.next_char(end), false));
        }
        let to = self.motion(doc, host, motion, count, from)?;
        let b = &doc.buffer;
        if motion.linewise() {
            let (first, last) = (b.row(from.min(to)), b.row(from.max(to)));
            return Some((b.line_start(first)..b.next_line_start(last), true));
        }
        let (start, mut end) = (from.min(to), from.max(to));
        let inclusive = match motion {
            Motion::WordEnd { .. }
            | Motion::WordEndBack { .. }
            | Motion::LastNonBlank
            | Motion::MatchPair => true,
            Motion::Find(find) => find.forward,
            Motion::RepeatFind { reverse } => self.last_find.is_some_and(|f| f.forward != reverse),
            _ => false,
        };
        if inclusive {
            end = b.next_char(end);
        }
        // `dw` on a line's last word stops at the line end, not the next line.
        if matches!(motion, Motion::WordStart { .. }) && b.row(end) > b.row(start) {
            let end_row = b.row(end);
            if b.slice(b.line_start(end_row)..end).trim().is_empty() {
                end = b.line_end(end_row - 1).max(start);
            }
        }
        Some((start..end, false))
    }

    fn rows_of(doc: &Doc, range: &Range<usize>) -> RangeInclusive<usize> {
        let first = doc.buffer.row(range.start);
        let last = if range.end > range.start {
            doc.buffer.row(range.end - 1)
        } else {
            first
        };
        first..=last
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // One arm per operator.
    fn apply(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        op: Operator,
        range: Range<usize>,
        linewise: bool,
        register: Option<char>,
        cursor: usize,
    ) {
        let range = if linewise {
            doc.expand_to_folds(range)
        } else {
            range
        };
        let rows = Self::rows_of(doc, &range);
        let register_text = || {
            let mut text = doc.buffer.slice(range.clone()).to_owned();
            if linewise && !text.ends_with('\n') {
                text.push('\n');
            }
            Register {
                text,
                kind: if linewise {
                    RegisterKind::Line
                } else {
                    RegisterKind::Char
                },
            }
        };
        match op {
            Operator::Yank => {
                let reg = register_text();
                self.registers.store(register, reg, false, host);
                self.yanked.push(range.clone());
                let lines = rows.end() - rows.start() + 1;
                if linewise && lines > 2 {
                    self.set_message(format!("{lines} lines yanked"), false);
                }
                let first = *rows.start();
                let at = if !linewise {
                    range.start
                } else if doc.buffer.row(cursor) == first {
                    cursor
                } else {
                    doc.buffer.first_non_blank(first)
                };
                doc.set_cursor(at);
            }
            Operator::Delete => {
                let reg = register_text();
                self.registers.store(register, reg, true, host);
                let mut delete = range.clone();
                // Deleting the last lines takes the newline before them.
                if linewise
                    && delete.end == doc.buffer.len()
                    && delete.start > 0
                    && !doc.buffer.slice(delete.clone()).ends_with('\n')
                {
                    delete.start -= 1;
                }
                doc.edit(delete.clone(), "");
                let at = if linewise {
                    let row = doc.buffer.row(delete.start.min(doc.buffer.len()));
                    let row = if delete.start < range.start {
                        row + 1
                    } else {
                        row
                    };
                    doc.buffer.first_non_blank(row.min(doc.buffer.last_row()))
                } else {
                    delete.start
                };
                doc.set_cursor(at);
            }
            Operator::Change => {
                let reg = register_text();
                self.registers.store(register, reg, true, host);
                if linewise {
                    let indent = doc.buffer.indent(*rows.start()).to_owned();
                    let mut end = range.end;
                    if doc.buffer.char_before(end) == Some('\n') {
                        end -= 1;
                    }
                    doc.edit(range.start..end, &indent);
                    doc.set_cursor(range.start + indent.len());
                } else {
                    doc.edit(range.clone(), "");
                    doc.set_cursor(range.start);
                }
                self.start_insert(doc, 1, false, None);
            }
            Operator::Indent | Operator::Outdent => {
                doc.indent_rows(rows.clone(), op == Operator::Outdent);
                doc.set_cursor(doc.buffer.first_non_blank(*rows.start()));
            }
            Operator::Lowercase | Operator::Uppercase | Operator::ToggleCase => {
                let text = doc.buffer.slice(range.clone());
                let changed = match op {
                    Operator::Lowercase => text.to_lowercase(),
                    Operator::Uppercase => text.to_uppercase(),
                    _ => toggle_case(text),
                };
                doc.edit(range.clone(), &changed);
                doc.set_cursor(if linewise { cursor } else { range.start });
            }
            Operator::Comment => {
                doc.toggle_comment(rows);
                doc.set_cursor(doc.clamp(cursor));
            }
            Operator::Reindent => {
                let first = *rows.start();
                format::reindent(doc, rows);
                doc.set_cursor(doc.buffer.first_non_blank(first));
            }
            Operator::Format { keep_cursor } => {
                let last = format::rewrap(doc, rows);
                let at = if keep_cursor {
                    doc.clamp(cursor)
                } else {
                    doc.buffer.first_non_blank(last.min(doc.buffer.last_row()))
                };
                doc.set_cursor(at);
            }
            Operator::Fold => {
                doc.add_fold(*rows.start(), *rows.end(), true);
                doc.set_cursor(doc.buffer.first_non_blank(*rows.start()));
            }
            Operator::Surround(c) => {
                let Some((open, close)) = surround_pair(c, self.surround_tag.as_deref()) else {
                    return;
                };
                let range = if linewise {
                    // `yss`: the line's text, without indentation or trailing blanks.
                    let start = doc.buffer.first_non_blank(*rows.start());
                    let end_row = *rows.end();
                    let line_end = doc.buffer.line_end(end_row);
                    let trimmed = doc.buffer.slice(start..line_end).trim_end().len();
                    start..start + trimmed
                } else {
                    range
                };
                doc.edit(range.end..range.end, &close);
                doc.edit(range.start..range.start, &open);
                doc.set_cursor(range.start);
            }
        }
    }

    // ---- Insert and replace mode ----

    fn insert_at(&mut self, doc: &mut Doc, at: InsertAt, count: usize) {
        let head = doc.head();
        let b = &doc.buffer;
        let row = b.row(head);
        let mut new_line = false;
        let offset = match at {
            InsertAt::Before => head,
            InsertAt::After => {
                if head < b.line_end(row) {
                    b.next_grapheme(head)
                } else {
                    head
                }
            }
            InsertAt::LineStart => b.first_non_blank(row),
            InsertAt::LineEnd => b.line_end(row),
            InsertAt::LastInsert => self.mark_offset(doc, '^').unwrap_or(head),
            InsertAt::LineBelow => {
                new_line = true;
                doc.set_cursor(doc.buffer.line_end(row));
                doc.newline();
                doc.head()
            }
            InsertAt::LineAbove => {
                new_line = true;
                let start = b.line_start(row);
                let indent = b.indent(row).to_owned();
                doc.edit(start..start, &format!("{indent}\n"));
                start + indent.len()
            }
        };
        doc.set_cursor(offset);
        self.start_insert(doc, count, new_line, None);
    }

    fn start_insert(
        &mut self,
        doc: &mut Doc,
        count: usize,
        new_line: bool,
        block: Option<BlockInsert>,
    ) {
        self.mode = VimMode::Insert;
        if let Some(old) = self.insert.take() {
            doc.drop_anchor(old.start);
        }
        self.insert = Some(InsertSession {
            count,
            start: doc.anchor(doc.head()),
            new_line,
            block,
        });
    }

    fn insert_key(&mut self, key: Key, doc: &mut Doc, host: &mut dyn Host) {
        if std::mem::take(&mut self.insert_register) {
            if let Key::Char(c) = key
                && let Some(register) = self.registers.get(Some(c), host)
            {
                self.each_cursor(doc, |_, doc| {
                    let range = doc.sel.range();
                    doc.edit(range.clone(), &register.text);
                    doc.set_cursor(range.start + register.text.len());
                });
            }
            return;
        }
        match key {
            Key::Esc | Key::Ctrl('c') => self.exit_insert(doc),
            Key::Ctrl('r') => self.insert_register = true,
            // One normal-mode command, then back to insert mode.
            Key::Ctrl('o') => {
                self.one_shot = self.insert.take();
                self.mode = VimMode::Normal;
            }
            _ => self.each_cursor(doc, |_, doc| Self::insert_edit(key, doc)),
        }
    }

    fn insert_edit(key: Key, doc: &mut Doc) {
        let head = doc.head();
        let row = doc.buffer.row(head);
        match key {
            Key::Backspace | Key::Ctrl('h') => doc.backspace(),
            Key::Delete => doc.delete(),
            Key::Enter | Key::Ctrl('j' | 'm') => doc.newline(),
            Key::Tab | Key::Ctrl('i') => doc.tab(),
            Key::Ctrl('w') => doc.delete_word_back(),
            Key::Ctrl('u') => {
                let first = doc.buffer.first_non_blank(row);
                let start = if head > first {
                    first
                } else {
                    doc.buffer.line_start(row)
                };
                doc.edit(start..head, "");
                doc.set_cursor(start);
            }
            Key::Ctrl('t' | 'd') => {
                doc.indent_rows(row..=row, key == Key::Ctrl('d'));
            }
            Key::Left => doc.set_cursor(doc.left(head).max(doc.buffer.line_start(row))),
            Key::Right => doc.set_cursor(doc.right(head).min(doc.buffer.line_end(row))),
            Key::Up | Key::Down => {
                let to = doc.vertical(head, if key == Key::Up { -1 } else { 1 });
                doc.set_cursor(to);
            }
            Key::Home => doc.set_cursor(doc.buffer.line_start(row)),
            Key::End => doc.set_cursor(doc.buffer.line_end(row)),
            Key::Char(c) => doc.type_text(&c.to_string()),
            _ => {}
        }
        if !matches!(key, Key::Up | Key::Down) {
            doc.goal_col = None;
        }
    }

    /**
     * Leaves insert or replace mode at every cursor, ending the undo
     * step and `.` recording.
     */
    fn exit_insert(&mut self, doc: &mut Doc) {
        self.each_cursor(doc, Self::exit_insert_at);
        self.mode = VimMode::Normal;
        doc.end();
        self.finish_recording(doc);
    }

    /**
     * Insert mode's end at one cursor: count and block repeats, the `.`
     * register and `^` mark, and the cursor back onto the last char.
     */
    fn exit_insert_at(&mut self, doc: &mut Doc) {
        if let Some(session) = self.insert.take() {
            let head = doc.head();
            let start = doc.anchor_offset(session.start).unwrap_or(head);
            doc.drop_anchor(session.start);
            let typed = if head >= start {
                doc.buffer.slice(start..head).to_owned()
            } else {
                String::new()
            };
            if session.count > 1 && !typed.is_empty() {
                let text = if session.new_line {
                    let row = doc.buffer.row(start);
                    let indent = doc
                        .buffer
                        .slice(doc.buffer.line_start(row)..start)
                        .to_owned();
                    format!("\n{indent}{typed}")
                } else {
                    typed.clone()
                };
                let repeated = text.repeat(session.count - 1);
                doc.edit(head..head, &repeated);
                doc.set_cursor(head + repeated.len());
            }
            if let Some(block) = &session.block
                && !typed.is_empty()
                && !typed.contains('\n')
            {
                let head = doc.head();
                for row in (*block.rows.start() + 1..=*block.rows.end()).rev() {
                    self.insert_in_row(doc, row, block, &typed);
                }
                doc.set_cursor(head);
            }
            self.registers.set_special('.', typed);
        }
        let head = doc.head();
        self.set_mark(doc, '^', head);
        let start = doc.buffer.line_start(doc.buffer.row(head));
        if head > start {
            doc.set_cursor(doc.buffer.prev_grapheme(head));
        }
    }

    /// Inserts `text` at the block's column in `row` (visual-block `I`/`A`).
    fn insert_in_row(&self, doc: &mut Doc, row: usize, block: &BlockInsert, text: &str) {
        let tab = doc.tab_size;
        let line_end = doc.buffer.line_end(row);
        if block.col == usize::MAX {
            doc.edit(line_end..line_end, text);
            return;
        }
        let width = doc.buffer.display_col(line_end, tab);
        if width < block.col {
            if block.pad {
                let pad = " ".repeat(block.col - width);
                doc.edit(line_end..line_end, &format!("{pad}{text}"));
            }
            return;
        }
        let at = doc.buffer.offset_at_display_col(row, block.col, tab);
        doc.edit(at..at, text);
    }

    fn replace_text(&mut self, text: &str, doc: &mut Doc) {
        for c in text.chars() {
            let head = doc.head();
            let end = doc.buffer.line_end(doc.buffer.row(head));
            if head < end {
                let old = doc.buffer.char_at(head);
                let next = doc.buffer.next_char(head);
                doc.edit(head..next, &c.to_string());
                self.replaced.push(old);
            } else {
                doc.edit(head..head, &c.to_string());
                self.replaced.push(None);
            }
            doc.set_cursor(head + c.len_utf8());
        }
    }

    fn replace_key(&mut self, key: Key, doc: &mut Doc) {
        if matches!(key, Key::Esc | Key::Ctrl('c')) {
            self.exit_insert(doc);
        } else {
            self.each_cursor(doc, |vim, doc| vim.replace_key_at(key, doc));
        }
    }

    fn replace_key_at(&mut self, key: Key, doc: &mut Doc) {
        let head = doc.head();
        match key {
            Key::Backspace | Key::Ctrl('h') => {
                if head == 0 {
                    return;
                }
                let prev = doc.buffer.prev_char(head);
                match self.replaced.pop() {
                    Some(Some(old)) => doc.edit(prev..head, &old.to_string()),
                    Some(None) => doc.edit(prev..head, ""),
                    None => {}
                }
                doc.set_cursor(prev);
            }
            Key::Enter => doc.newline(),
            Key::Char(c) => self.replace_text(&c.to_string(), doc),
            Key::Left => doc.set_cursor(doc.left(head)),
            Key::Right => doc.set_cursor(doc.right(head)),
            _ => {}
        }
    }

    // ---- Put, join, replace, increment ----

    fn put(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        register: Option<char>,
        before: bool,
        n: usize,
    ) {
        let Some(reg) = self.registers.get(register, host) else {
            let name = register.unwrap_or('"');
            self.set_message(format!("E353: Nothing in register {name}"), true);
            return;
        };
        let head = doc.head();
        let row = doc.buffer.row(head);
        match reg.kind {
            RegisterKind::Line => {
                let text = reg.text.repeat(n);
                if before {
                    let at = doc.buffer.line_start(row);
                    doc.edit(at..at, &text);
                    doc.set_cursor(doc.buffer.first_non_blank(row));
                } else if row == doc.buffer.last_row() {
                    let at = doc.buffer.len();
                    let text = format!("\n{}", text.strip_suffix('\n').unwrap_or(&text));
                    doc.edit(at..at, &text);
                    doc.set_cursor(doc.buffer.first_non_blank(row + 1));
                } else {
                    let at = doc.buffer.next_line_start(row);
                    doc.edit(at..at, &text);
                    doc.set_cursor(doc.buffer.first_non_blank(row + 1));
                }
            }
            RegisterKind::Char => {
                let at = if !before && head < doc.buffer.line_end(row) {
                    doc.buffer.next_grapheme(head)
                } else {
                    head
                };
                let text = reg.text.repeat(n);
                doc.edit(at..at, &text);
                let end = at + text.len();
                doc.set_cursor(if text.contains('\n') {
                    at
                } else {
                    doc.buffer.prev_char(end).max(at)
                });
            }
            RegisterKind::Block => {
                let tab = doc.tab_size;
                let mut col = doc.buffer.display_col(head, tab);
                if !before && head < doc.buffer.line_end(row) {
                    col += 1;
                }
                let lines: Vec<&str> = reg.text.split('\n').collect();
                let width = lines
                    .iter()
                    .map(|l| super::buffer::display_width(l, tab))
                    .max()
                    .unwrap_or(0);
                for (i, line) in lines.iter().enumerate() {
                    let target = row + i;
                    if target > doc.buffer.last_row() {
                        let end = doc.buffer.len();
                        doc.edit(end..end, "\n");
                    }
                    let block = BlockInsert {
                        rows: target..=target,
                        col,
                        pad: true,
                    };
                    let mut piece = line.repeat(n);
                    // Keep later columns aligned when a piece is short.
                    let line_end = doc.buffer.line_end(target);
                    if doc.buffer.display_col(line_end, tab) > col {
                        let short = width - super::buffer::display_width(line, tab);
                        piece.push_str(&" ".repeat(short * n));
                    }
                    self.insert_in_row(doc, target, &block, &piece);
                }
                doc.set_cursor(doc.buffer.offset_at_display_col(row, col, tab));
            }
        }
    }

    fn visual_put(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        register: Option<char>,
        before: bool,
    ) {
        let Some(reg) = self.registers.get(register, host) else {
            self.exit_visual(doc);
            return;
        };
        let (range, linewise) = self.visual_range(doc);
        self.exit_visual(doc);
        let replaced = doc.buffer.slice(range.clone()).to_owned();
        let text = match (reg.kind, linewise) {
            (RegisterKind::Line, false) => format!("\n{}", reg.text),
            (RegisterKind::Line, true) => reg.text.clone(),
            (_, true) => format!("{}\n", reg.text),
            _ => reg.text.clone(),
        };
        doc.edit(range.clone(), &text);
        /*
         * Charwise text leaves the cursor on its last char, lines on the
         * first line's first non-blank.
         */
        let at = if reg.kind == RegisterKind::Char && !text.contains('\n') {
            doc.buffer
                .prev_char(range.start + text.len())
                .max(range.start)
        } else {
            doc.buffer.first_non_blank(
                doc.buffer
                    .row(range.start + usize::from(text.starts_with('\n'))),
            )
        };
        doc.set_cursor(at);
        // `p` puts what it replaced in the unnamed register; `P` doesn't.
        if !before {
            let kind = if linewise {
                RegisterKind::Line
            } else {
                RegisterKind::Char
            };
            self.registers.store(
                None,
                Register {
                    text: replaced,
                    kind,
                },
                true,
                host,
            );
        }
    }

    fn join(&mut self, doc: &mut Doc, first: usize, last: usize, spaces: bool) {
        let last = last.min(doc.buffer.last_row());
        let mut at = doc.head();
        for _ in first..last {
            let end = doc.buffer.line_end(first);
            let next_row = first + 1;
            let next_start = doc.buffer.line_start(next_row);
            let next_text_start = if spaces {
                doc.buffer.first_non_blank(next_row)
            } else {
                next_start
            };
            let current = doc.buffer.line(first);
            let next = doc
                .buffer
                .slice(next_text_start..doc.buffer.line_end(next_row));
            let separator = if !spaces
                || current.is_empty()
                || current.ends_with([' ', '\t'])
                || next.is_empty()
                || next.starts_with(')')
            {
                ""
            } else {
                " "
            };
            doc.edit(end..next_text_start, separator);
            at = end;
        }
        doc.set_cursor(at);
    }

    fn replace_char(&mut self, doc: &mut Doc, c: char, n: usize) {
        let head = doc.head();
        let end = self.chars_forward(doc, head, n);
        let replaced = doc.buffer.slice(head..end).chars().count();
        if replaced < n || end == head {
            return;
        }
        if c == '\n' {
            doc.edit(head..end, "\n");
            doc.set_cursor(head + 1);
        } else {
            let text = c.to_string().repeat(n);
            doc.edit(head..end, &text);
            doc.set_cursor(head + text.len() - c.len_utf8());
        }
    }

    /// `Ctrl-A`/`Ctrl-X`: adds to the number at or after the cursor.
    fn increment(&mut self, doc: &mut Doc, n: usize, negative: bool) {
        let head = doc.head();
        let row = doc.buffer.row(head);
        let (start, end) = (doc.buffer.line_start(row), doc.buffer.line_end(row));
        let line = doc.buffer.slice(start..end);
        let col = head - start;
        let bytes = line.as_bytes();
        // The number the cursor is in, or the first one after it.
        let mut digit = (col..bytes.len()).find(|&ix| bytes[ix].is_ascii_digit());
        if col < bytes.len() && bytes[col].is_ascii_digit() {
            digit = Some(col);
        }
        let Some(mut num_start) = digit else {
            return;
        };
        while num_start > 0 && bytes[num_start - 1].is_ascii_digit() {
            num_start -= 1;
        }
        let mut num_end = num_start;
        while num_end < bytes.len() && bytes[num_end].is_ascii_digit() {
            num_end += 1;
        }
        if num_start > 0 && bytes[num_start - 1] == b'-' {
            num_start -= 1;
        }
        let Ok(value) = line[num_start..num_end].parse::<i64>() else {
            return;
        };
        let delta = i64::try_from(n).unwrap_or(i64::MAX);
        let value = if negative {
            value.saturating_sub(delta)
        } else {
            value.saturating_add(delta)
        };
        let text = value.to_string();
        doc.edit(start + num_start..start + num_end, &text);
        doc.set_cursor(start + num_start + text.len() - 1);
    }

    // ---- Surround ----

    /// `ds{c}` (`to == None`) and `cs{c}{to}`.
    fn change_surround(&mut self, doc: &mut Doc, c: char, to: Option<char>) {
        let Some((kind, trim)) = surround_object(c) else {
            return;
        };
        let head = doc.head();
        // The whole surrounded text and what's between the delimiters.
        let (outer, inner) = match kind {
            parse::ObjectKind::Tag => {
                let Some(pair) = object::tag_pair(&doc.buffer, head, 1) else {
                    return;
                };
                pair
            }
            parse::ObjectKind::Quote(_) => {
                let object = Object {
                    kind,
                    around: false,
                };
                let Some(inner) = object::select(doc, head, object, 1) else {
                    return;
                };
                let inner = inner.range;
                (inner.start - 1..inner.end + 1, inner)
            }
            _ => {
                let around = Object { kind, around: true };
                let Some(outer) = object::select(doc, head, around, 1) else {
                    return;
                };
                let outer = outer.range;
                let open_len = doc.buffer.char_at(outer.start).map_or(1, char::len_utf8);
                let close_len = doc.buffer.char_before(outer.end).map_or(1, char::len_utf8);
                (outer.clone(), outer.start + open_len..outer.end - close_len)
            }
        };
        let content = doc.buffer.slice(inner);
        let content = if trim {
            content.trim_matches([' ', '\t'])
        } else {
            content
        }
        .to_owned();
        let (open, close) = match to {
            None => (String::new(), String::new()),
            Some(to) => {
                let Some(pair) = surround_pair(to, self.surround_tag.as_deref()) else {
                    return;
                };
                pair
            }
        };
        doc.edit(outer.clone(), &format!("{open}{content}{close}"));
        doc.set_cursor(outer.start);
    }

    /// Visual-line `S{c}`: the pair on lines of their own around the lines.
    fn surround_lines(&mut self, doc: &mut Doc, range: Range<usize>, c: char) {
        let Some((open, close)) = surround_pair(c, self.surround_tag.as_deref()) else {
            return;
        };
        let rows = Self::rows_of(doc, &range);
        let indent = doc.buffer.indent(*rows.start()).to_owned();
        let (open, close) = (open.trim(), close.trim());
        let end = doc.buffer.line_end(*rows.end());
        doc.edit(end..end, &format!("\n{indent}{close}"));
        doc.indent_rows(rows.clone(), false);
        let start = doc.buffer.line_start(*rows.start());
        doc.edit(start..start, &format!("{indent}{open}\n"));
        doc.set_cursor(start + indent.len());
    }

    // ---- Visual mode ----

    fn visual(&mut self, doc: &mut Doc, kind: VisualKind) {
        match self.mode.visual() {
            Some(current) if current == kind => self.exit_visual(doc),
            Some(_) => self.mode = VimMode::from_visual(kind),
            None => {
                self.mode = VimMode::from_visual(kind);
                self.block_to_eol = false;
                doc.sel.anchor = doc.sel.head;
            }
        }
    }

    fn exit_visual(&mut self, doc: &mut Doc) {
        if let Some(kind) = self.mode.visual() {
            let range = doc.sel.range();
            self.last_visual = Some((kind, doc.sel.head < doc.sel.anchor));
            self.set_mark(doc, '<', range.start);
            self.set_mark(doc, '>', range.end);
        }
        self.mode = VimMode::Normal;
        doc.set_cursor(doc.head());
        self.clamp_normal(doc);
    }

    /**
     * Charwise or linewise selection as a range (inclusive of the char
     * under the cursor), and whether it's linewise.
     */
    fn visual_range(&self, doc: &Doc) -> (Range<usize>, bool) {
        self.visual_range_of(doc, doc.sel)
    }

    fn visual_range_of(&self, doc: &Doc, sel: Selection) -> (Range<usize>, bool) {
        let range = sel.range();
        let b = &doc.buffer;
        if self.mode == VimMode::VisualLine {
            let (first, last) = (b.row(range.start), b.row(range.end));
            (b.line_start(first)..b.next_line_start(last), true)
        } else {
            (range.start..b.next_char(range.end).min(b.len()), false)
        }
    }

    /// The block's rows and display columns.
    fn block(&self, doc: &Doc) -> (RangeInclusive<usize>, Range<usize>) {
        let b = &doc.buffer;
        let tab = doc.tab_size;
        let (a, h) = (doc.sel.anchor, doc.sel.head);
        let (ar, hr) = (b.row(a), b.row(h));
        let (ac, hc) = (b.display_col(a, tab), b.display_col(h, tab));
        let right = if self.block_to_eol {
            usize::MAX
        } else {
            // The char under the rightmost end is included.
            let (col, offset) = if ac >= hc { (ac, a) } else { (hc, h) };
            let width = b
                .char_at(offset)
                .filter(|&c| c != '\n')
                .map_or(1, |c| if c == '\t' { tab - col % tab } else { 1 });
            col + width
        };
        (ar.min(hr)..=ar.max(hr), ac.min(hc)..right)
    }

    fn selected_rows(&self, doc: &Doc) -> RangeInclusive<usize> {
        let range = doc.sel.range();
        doc.buffer.row(range.start)..=doc.buffer.row(range.end)
    }

    /// The selected text as pieces: one per row for a block.
    fn visual_pieces(&self, doc: &Doc) -> Vec<Range<usize>> {
        if self.mode != VimMode::VisualBlock {
            return vec![self.visual_range(doc).0];
        }
        let (rows, cols) = self.block(doc);
        let tab = doc.tab_size;
        rows.map(|row| {
            let start = doc.buffer.offset_at_display_col(row, cols.start, tab);
            let end = if cols.end == usize::MAX {
                doc.buffer.line_end(row)
            } else {
                doc.buffer.offset_at_display_col(row, cols.end, tab)
            };
            start..end.max(start)
        })
        .collect()
    }

    fn visual_extent(&self, doc: &Doc) -> Option<VisualExtent> {
        let kind = self.mode.visual()?;
        let rows = self.selected_rows(doc);
        let row_count = rows.end() - rows.start() + 1;
        let cols = match kind {
            VisualKind::Line => 0,
            VisualKind::Block => {
                let (_, cols) = self.block(doc);
                cols.end.saturating_sub(cols.start)
            }
            VisualKind::Char => {
                let range = self.visual_range(doc).0;
                if row_count == 1 {
                    doc.buffer.slice(range).chars().count()
                } else {
                    doc.buffer.display_col(doc.sel.range().end, doc.tab_size) + 1
                }
            }
        };
        Some(VisualExtent {
            kind,
            rows: row_count,
            cols,
        })
    }

    fn select_object(&mut self, doc: &mut Doc, object: Object, n: usize) {
        let Some(found) = object::select(doc, doc.head(), object, n) else {
            return;
        };
        if found.range.is_empty() {
            return;
        }
        if found.linewise && self.mode == VimMode::Visual {
            self.mode = VimMode::VisualLine;
        }
        let mut end = doc.buffer.prev_char(found.range.end);
        if found.linewise && doc.buffer.char_at(end) == Some('\n') && end > found.range.start {
            end = doc.buffer.prev_char(end);
        }
        doc.sel = Selection {
            anchor: found.range.start,
            head: end,
        };
    }

    fn visual_operate(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        op: Operator,
        register: Option<char>,
        force_lines: bool,
    ) {
        if self.mode == VimMode::VisualBlock && !force_lines {
            self.block_operate(doc, host, op, register);
            return;
        }
        let (range, linewise) = if force_lines {
            let rows = self.selected_rows(doc);
            (
                doc.buffer.line_start(*rows.start())..doc.buffer.next_line_start(*rows.end()),
                true,
            )
        } else {
            self.visual_range(doc)
        };
        self.exit_visual(doc);
        let cursor = if op == Operator::Yank || !linewise {
            range.start
        } else {
            doc.head()
        };
        self.apply(doc, host, op, range, linewise, register, cursor);
    }

    fn block_operate(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        op: Operator,
        register: Option<char>,
    ) {
        let (rows, cols) = self.block(doc);
        let pieces = self.visual_pieces(doc);
        self.exit_visual(doc);
        let top_left = pieces.first().map_or(doc.head(), |r| r.start);
        match op {
            Operator::Delete | Operator::Change | Operator::Yank => {
                let text = pieces
                    .iter()
                    .map(|r| doc.buffer.slice(r.clone()))
                    .collect::<Vec<_>>()
                    .join("\n");
                let reg = Register {
                    text,
                    kind: RegisterKind::Block,
                };
                self.registers
                    .store(register, reg, op != Operator::Yank, host);
                if op == Operator::Yank {
                    self.yanked.extend(pieces.iter().cloned());
                } else {
                    for piece in pieces.iter().rev() {
                        doc.edit(piece.clone(), "");
                    }
                }
                doc.set_cursor(top_left);
                if op == Operator::Change {
                    let block = BlockInsert {
                        rows,
                        col: cols.start,
                        pad: false,
                    };
                    self.start_insert(doc, 1, false, Some(block));
                }
            }
            Operator::Indent | Operator::Outdent => {
                doc.indent_rows(rows, op == Operator::Outdent);
                doc.set_cursor(top_left);
            }
            Operator::Comment => {
                doc.toggle_comment(rows);
                doc.set_cursor(top_left);
            }
            Operator::Reindent => {
                format::reindent(doc, rows);
                doc.set_cursor(top_left);
            }
            Operator::Format { .. } => {
                format::rewrap(doc, rows);
                doc.set_cursor(doc.clamp(top_left));
            }
            Operator::Fold => {
                doc.add_fold(*rows.start(), *rows.end(), true);
                doc.set_cursor(top_left);
            }
            Operator::Lowercase | Operator::Uppercase | Operator::ToggleCase => {
                for piece in pieces.iter().rev() {
                    let text = doc.buffer.slice(piece.clone());
                    let changed = match op {
                        Operator::Lowercase => text.to_lowercase(),
                        Operator::Uppercase => text.to_uppercase(),
                        _ => toggle_case(text),
                    };
                    doc.edit(piece.clone(), &changed);
                }
                doc.set_cursor(top_left);
            }
            Operator::Surround(_) => {}
        }
    }

    fn visual_insert(&mut self, doc: &mut Doc, append: bool) {
        if self.mode == VimMode::VisualBlock {
            let (rows, cols) = self.block(doc);
            let tab = doc.tab_size;
            let first = *rows.start();
            self.exit_visual(doc);
            let col = if append { cols.end } else { cols.start };
            let block = BlockInsert {
                rows,
                col,
                pad: append,
            };
            let at = if col == usize::MAX {
                doc.buffer.line_end(first)
            } else {
                // Pad the first row too when appending past its end.
                let line_end = doc.buffer.line_end(first);
                let width = doc.buffer.display_col(line_end, tab);
                if append && width < col {
                    doc.edit(line_end..line_end, &" ".repeat(col - width));
                }
                doc.buffer.offset_at_display_col(first, col, tab)
            };
            doc.set_cursor(at);
            self.start_insert(doc, 1, false, Some(block));
            return;
        }
        let (range, _) = self.visual_range(doc);
        self.exit_visual(doc);
        doc.set_cursor(if append { range.end } else { range.start });
        self.start_insert(doc, 1, false, None);
    }

    // ---- Repeat and scrolling ----

    fn repeat(&mut self, doc: &mut Doc, host: &mut dyn Host, count: Option<usize>) {
        let Some(change) = self.last_change.clone() else {
            return;
        };
        let mut inputs = change.inputs;
        if let Some(count) = count {
            inputs.drain(change.count_keys.clone());
            let digits: Vec<Input> = count
                .to_string()
                .chars()
                .map(|c| Input::Key(Key::Char(c)))
                .collect();
            let at = change.count_keys.start;
            inputs.splice(at..at, digits);
        }
        if let Some(extent) = change.visual {
            let head = doc.head();
            let tab = doc.tab_size;
            let b = &doc.buffer;
            let row = b.row(head);
            let last_row = (row + extent.rows - 1).min(b.last_row());
            let end = match extent.kind {
                VisualKind::Line => b.line_start(last_row),
                VisualKind::Char if extent.rows == 1 => {
                    (1..extent.cols).fold(head, |at, _| b.next_char(at).min(b.line_end(row)))
                }
                VisualKind::Char => {
                    b.offset_at_display_col(last_row, extent.cols.saturating_sub(1), tab)
                }
                VisualKind::Block => {
                    let col = b.display_col(head, tab) + extent.cols.saturating_sub(1);
                    b.offset_at_display_col(last_row, col, tab)
                }
            };
            self.mode = VimMode::from_visual(extent.kind);
            doc.sel = Selection {
                anchor: head,
                head: end,
            };
        }
        self.replaying = true;
        for input in inputs {
            self.dispatch(input, doc, host);
        }
        self.replaying = false;
        // A replayed insert that was left open (no recorded Esc) ends here.
        if self.is_inserting() {
            self.exit_insert(doc);
        }
    }

    fn scroll(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        scroll: ScrollCmd,
        count: Option<usize>,
    ) {
        let (_, rows) = host.viewport();
        let head = doc.head();
        let row = doc.buffer.row(head);
        let last = doc.buffer.last_row();
        let move_rows = |doc: &mut Doc, delta: isize| {
            let target = row.saturating_add_signed(delta).min(last);
            let tab = doc.tab_size;
            let goal = *doc
                .goal_col
                .get_or_insert_with(|| doc.buffer.display_col(head, tab));
            let to = doc.buffer.offset_at_display_col(target, goal, tab);
            if self.mode.visual().is_some() {
                doc.select_to(to);
            } else {
                doc.set_cursor(to);
            }
        };
        match scroll {
            ScrollCmd::HalfDown | ScrollCmd::HalfUp | ScrollCmd::PageDown | ScrollCmd::PageUp => {
                let half = count.unwrap_or((rows / 2).max(1));
                let amount = match scroll {
                    ScrollCmd::HalfDown | ScrollCmd::HalfUp => half,
                    _ => rows.saturating_sub(2).max(1) * count.unwrap_or(1),
                };
                let delta = isize::try_from(amount).unwrap_or(isize::MAX);
                let delta = if matches!(scroll, ScrollCmd::HalfUp | ScrollCmd::PageUp) {
                    -delta
                } else {
                    delta
                };
                host.scroll(Scroll::Rows(delta));
                move_rows(doc, delta);
            }
            ScrollCmd::LineDown | ScrollCmd::LineUp => {
                let n = isize::try_from(count.unwrap_or(1)).unwrap_or(1);
                host.scroll(Scroll::Rows(if scroll == ScrollCmd::LineUp {
                    -n
                } else {
                    n
                }));
                // Keep the cursor on screen.
                let (top, rows) = host.viewport();
                let bottom = top + rows.max(1) - 1;
                if row < top {
                    move_rows(doc, isize::try_from(top - row).unwrap_or(0));
                } else if row > bottom {
                    move_rows(doc, -isize::try_from(row - bottom).unwrap_or(0));
                }
            }
            ScrollCmd::CursorTop => host.scroll(Scroll::Cursor(Align::Top)),
            ScrollCmd::CursorCenter => host.scroll(Scroll::Cursor(Align::Center)),
            ScrollCmd::CursorBottom => host.scroll(Scroll::Cursor(Align::Bottom)),
        }
    }

    // ---- Command line ----

    fn cmdline_key(&mut self, key: Key, doc: &mut Doc, host: &mut dyn Host) {
        let Some(cmdline) = &mut self.cmdline else {
            return;
        };
        match key {
            Key::Esc | Key::Ctrl('c') => self.cancel_cmdline(doc),
            Key::Enter | Key::Ctrl('m' | 'j') => {
                let Some(cmdline) = self.cmdline.take() else {
                    return;
                };
                if !cmdline.text.is_empty() {
                    self.cmd_history.retain(|entry| entry != &cmdline.text);
                    self.cmd_history.push(cmdline.text.clone());
                }
                match cmdline.kind {
                    CmdlineKind::Ex => {
                        self.registers.set_special(':', cmdline.text.clone());
                        self.run_ex(&cmdline.text, doc, host);
                    }
                    CmdlineKind::SearchForward | CmdlineKind::SearchBack => {
                        let forward = cmdline.kind == CmdlineKind::SearchForward;
                        match self.pending_op.take() {
                            Some(op) => {
                                self.submit_pending_search(doc, host, &cmdline.text, forward, op);
                            }
                            None => self.submit_search(doc, &cmdline.text, forward),
                        }
                    }
                }
                self.finish_command(doc);
            }
            Key::Backspace | Key::Ctrl('h') => {
                if cmdline.text.pop().is_none() {
                    self.cancel_cmdline(doc);
                }
            }
            Key::Ctrl('u') => cmdline.text.clear(),
            Key::Ctrl('w') => {
                let trimmed = cmdline.text.trim_end().len();
                let keep = cmdline.text[..trimmed]
                    .rfind(|c: char| !is_word_char(c))
                    .map_or(0, |ix| ix + 1);
                cmdline.text.truncate(if keep == trimmed {
                    trimmed.saturating_sub(1)
                } else {
                    keep
                });
            }
            Key::Up | Key::Down => {
                if self.cmd_history.is_empty() {
                    return;
                }
                let len = self.cmd_history.len();
                let ix = match (cmdline.history_ix, key) {
                    (None, Key::Up) => Some(len - 1),
                    (Some(ix), Key::Up) => Some(ix.saturating_sub(1)),
                    (Some(ix), _) if ix + 1 < len => Some(ix + 1),
                    _ => None,
                };
                cmdline.history_ix = ix;
                cmdline.text = ix.map_or_default(|ix| self.cmd_history[ix].clone());
            }
            Key::Char(c) => cmdline.text.push(c),
            Key::Tab => cmdline.text.push('\t'),
            _ => {}
        }
    }

    /**
     * Leaves the command line without running it (an operator waiting
     * for `/pattern` is dropped).
     */
    fn cancel_cmdline(&mut self, doc: &mut Doc) {
        self.cmdline = None;
        if self.pending_op.take().is_some() {
            self.recording = None;
        }
        self.finish_command(doc);
    }

    /// Makes `text` (or, when empty, the last pattern) the search pattern.
    fn set_search(&mut self, text: &str, forward: bool) -> bool {
        if !text.is_empty() {
            if search::compile(text).is_none() {
                self.set_message(format!("E383: Invalid search string: {text}"), true);
                return false;
            }
            self.search_pattern = Some(text.to_owned());
            self.registers.set_special('/', text.to_owned());
        }
        self.search_forward = forward;
        true
    }

    /// `d/pattern<CR>`: the operator over the text up to the match.
    fn submit_pending_search(
        &mut self,
        doc: &mut Doc,
        host: &mut dyn Host,
        text: &str,
        forward: bool,
        pending: PendingOp,
    ) {
        if !self.set_search(text, forward) {
            return;
        }
        let Some(to) = self.search_next(doc, pending.from, false, pending.count) else {
            return;
        };
        let range = pending.from.min(to)..pending.from.max(to);
        let cursor = pending.from;
        self.apply(
            doc,
            host,
            pending.op,
            range,
            false,
            pending.register,
            cursor,
        );
    }

    fn submit_search(&mut self, doc: &mut Doc, text: &str, forward: bool) {
        if !self.set_search(text, forward) {
            return;
        }
        let head = doc.head();
        if let Some(to) = self.search_next(doc, head, false, 1) {
            self.push_jump(doc, head);
            if self.mode.visual().is_some() {
                doc.select_to(to);
            } else {
                doc.set_cursor(to);
            }
        }
    }
}

#[cfg(test)]
mod tests;
