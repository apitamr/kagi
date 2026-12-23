/*!
 * Parses pending normal/visual-mode keys into a command.
 *
 * Grammar: `["x][count]` then an action, a motion, or an operator with
 * `[count]` and a motion, a text object or its own key again (`dd`).
 * The whole pending sequence is re-parsed after every key, so the parser
 * only has to say whether it's complete, incomplete or invalid.
 */

use std::ops::Range;

use super::keys::Key;
use crate::components::editor::syntax::NodeKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordStart {
        big: bool,
    },
    WordEnd {
        big: bool,
    },
    WordBack {
        big: bool,
    },
    WordEndBack {
        big: bool,
    },
    LineStart,
    FirstNonBlank,
    LineEnd,
    LastNonBlank,
    /// `G`: the count's line, or the last one.
    LastLine,
    /// `gg`: the count's line, or the first one.
    FirstLine,
    Find(Find),
    RepeatFind {
        reverse: bool,
    },
    MatchPair,
    ParagraphForward,
    ParagraphBack,
    ScreenTop,
    ScreenMiddle,
    ScreenBottom,
    NextLine,
    PrevLine,
    /// `_`: `count - 1` lines down, first non-blank.
    CurrentLine,
    Column,
    SearchNext {
        reverse: bool,
    },
    SearchWord {
        forward: bool,
    },
    /// `gj`/`gk`: display lines (soft wrap), not buffer rows.
    DisplayDown,
    DisplayUp,
    /// `]d`/`[d`: the next or previous diagnostic.
    Diagnostic {
        forward: bool,
    },
    /// `'a` (linewise, first non-blank) or `` `a `` (exact).
    Mark {
        mark: char,
        exact: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Find {
    pub ch: char,
    pub forward: bool,
    /// `t`/`T`: stop one short of the char.
    pub till: bool,
}

impl Motion {
    /// Whether the motion adds to the jumplist (`Ctrl-O` returns from it).
    pub fn is_jump(self) -> bool {
        matches!(
            self,
            Self::LastLine
                | Self::FirstLine
                | Self::MatchPair
                | Self::ParagraphForward
                | Self::ParagraphBack
                | Self::ScreenTop
                | Self::ScreenMiddle
                | Self::ScreenBottom
                | Self::SearchNext { .. }
                | Self::SearchWord { .. }
                | Self::Mark { .. }
                | Self::Diagnostic { .. }
        )
    }

    pub fn linewise(self) -> bool {
        if let Self::Mark { exact, .. } = self {
            return !exact;
        }
        matches!(
            self,
            Self::Up
                | Self::Down
                | Self::LastLine
                | Self::FirstLine
                | Self::ScreenTop
                | Self::ScreenMiddle
                | Self::ScreenBottom
                | Self::NextLine
                | Self::PrevLine
                | Self::CurrentLine
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    Word {
        big: bool,
    },
    Paragraph,
    /// A bracket pair, by its opening char.
    Pair(char),
    Quote(char),
    Node(NodeKind),
    /// `it`/`at`: an HTML/XML tag pair.
    Tag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Object {
    pub kind: ObjectKind,
    pub around: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
    Lowercase,
    Uppercase,
    ToggleCase,
    Comment,
    /// `=`: re-indents lines.
    Reindent,
    /// `gq` (`keep_cursor: false`) and `gw`: rewraps lines at the text width.
    Format {
        keep_cursor: bool,
    },
    /// `ys{motion}{char}`; `<`/`t` wrap in the tag of [`Command::tag`].
    Surround(char),
    /// `zf{motion}`: creates a closed fold over the lines.
    Fold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Motion(Motion, Option<usize>),
    Object(Object, Option<usize>),
    /// The operator's own key again: whole lines.
    Lines,
    /// `d/pattern<CR>`: up to a search match, typed on the command line.
    Search {
        forward: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertAt {
    Before,
    After,
    LineStart,
    LineEnd,
    LineBelow,
    LineAbove,
    /// `gi`: where insert mode was last left.
    LastInsert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollCmd {
    HalfDown,
    HalfUp,
    PageDown,
    PageUp,
    LineDown,
    LineUp,
    CursorTop,
    CursorCenter,
    CursorBottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldCmd {
    Close,
    Open,
    Toggle,
    OpenAll,
    CloseAll,
    Delete,
    DeleteAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualKind {
    Char,
    Line,
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmdlineKind {
    Ex,
    SearchForward,
    SearchBack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Move(Motion),
    Operate(Operator, Target),
    Insert(InsertAt),
    DeleteChar {
        back: bool,
    },
    Substitute,
    SubstituteLine,
    ChangeToEnd,
    DeleteToEnd,
    YankToEnd,
    Put {
        before: bool,
    },
    Join {
        spaces: bool,
    },
    ReplaceChar(char),
    ReplaceMode,
    Undo,
    Redo,
    Repeat,
    ToggleCaseChar,
    Visual(VisualKind),
    Reselect,
    Cmdline(CmdlineKind),
    Scroll(ScrollCmd),
    Increment {
        negative: bool,
    },
    DeleteSurround(char),
    ChangeSurround(char, char),
    WriteQuit,
    QuitForce,
    SetMark(char),
    JumpBack,
    JumpForward,
    /// `q{register}`: start recording a macro.
    Record(char),
    /// `@{register}`, `@@` (`'@'`) and `@:` (`':'`).
    PlayMacro(char),
    /// `&` repeats the last `:s` on this line; `g&` on every line.
    RepeatSubstitute {
        all: bool,
    },
    /// `z` fold commands.
    Fold(FoldCmd),
    /// `K`: hover information from the language server.
    Hover,
    /// `gd`: go to definition.
    Definition,
    /// `grn`: rename the symbol.
    Rename,
    /// `gra`: code actions.
    CodeActions,
    /// `gl`/`gL`: another cursor on the next/previous match of the word.
    AddCursor {
        forward: bool,
    },
    // Visual mode only.
    SwapEnds {
        horizontal: bool,
    },
    SelectObject(Object),
    VisualOperate(Operator),
    VisualLines(Operator),
    VisualReplace(char),
    VisualInsert {
        append: bool,
    },
    VisualSurround(char),
}

impl Action {
    /// Whether the action changes the text (and so is what `.` repeats).
    pub fn is_change(self) -> bool {
        match self {
            Self::Operate(op, _) | Self::VisualOperate(op) | Self::VisualLines(op) => {
                op != Operator::Yank
            }
            Self::Insert(_)
            | Self::DeleteChar { .. }
            | Self::Substitute
            | Self::SubstituteLine
            | Self::ChangeToEnd
            | Self::DeleteToEnd
            | Self::Put { .. }
            | Self::Join { .. }
            | Self::ReplaceChar(_)
            | Self::ReplaceMode
            | Self::ToggleCaseChar
            | Self::Increment { .. }
            | Self::DeleteSurround(_)
            | Self::ChangeSurround(..)
            | Self::VisualReplace(_)
            | Self::VisualInsert { .. }
            | Self::VisualSurround(_)
            | Self::RepeatSubstitute { .. } => true,
            _ => false,
        }
    }

    /**
     * Whether it runs at every cursor. The rest (history, the command
     * line, macros, jumps, scrolling, folds, language-server requests)
     * run once, for the primary cursor.
     */
    pub fn per_cursor(self) -> bool {
        !matches!(
            self,
            Self::Undo
                | Self::Redo
                | Self::Repeat
                | Self::Reselect
                | Self::Cmdline(_)
                | Self::Scroll(_)
                | Self::WriteQuit
                | Self::QuitForce
                | Self::SetMark(_)
                | Self::JumpBack
                | Self::JumpForward
                | Self::Record(_)
                | Self::PlayMacro(_)
                | Self::RepeatSubstitute { .. }
                | Self::Fold(_)
                | Self::Hover
                | Self::Definition
                | Self::Rename
                | Self::CodeActions
                | Self::AddCursor { .. }
                | Self::Visual(VisualKind::Block)
                | Self::VisualInsert { .. }
                | Self::Operate(_, Target::Search { .. })
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub register: Option<char>,
    pub count: Option<usize>,
    /**
     * Where the count's keys are in the parsed sequence (dropped when a
     * repeat supplies its own count).
     */
    pub count_keys: Range<usize>,
    pub action: Action,
    /// Tag text typed for a tag surround (`ysiw<em>`), without the `<>`.
    pub tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    Incomplete,
    Invalid,
    Done(Command),
}

struct Keys<'a> {
    input: &'a [Key],
    ix: usize,
    tag: Option<String>,
}

type Step<T> = Result<T, Parsed>;

impl Keys<'_> {
    fn next(&mut self) -> Step<Key> {
        let key = self.input.get(self.ix).copied().ok_or(Parsed::Incomplete)?;
        self.ix += 1;
        Ok(key)
    }

    fn peek(&self) -> Option<Key> {
        self.input.get(self.ix).copied()
    }

    /// A char argument (`f{char}`, `r{char}`); Enter counts as `\n`.
    fn char(&mut self) -> Step<char> {
        match self.next()? {
            Key::Char(c) => Ok(c),
            Key::Enter => Ok('\n'),
            Key::Tab => Ok('\t'),
            _ => Err(Parsed::Invalid),
        }
    }

    /// A surround char; `<` or `t` go on to take a tag's text up to `>`.
    fn surround_char(&mut self) -> Step<char> {
        let c = self.char()?;
        if c == '<' || c == 't' {
            let mut tag = String::new();
            loop {
                match self.next()? {
                    Key::Char('>') | Key::Enter => break,
                    Key::Char(c) => tag.push(c),
                    Key::Backspace => {
                        tag.pop();
                    }
                    _ => return Err(Parsed::Invalid),
                }
            }
            if tag.trim().is_empty() {
                return Err(Parsed::Invalid);
            }
            self.tag = Some(tag.trim().to_owned());
        }
        Ok(c)
    }

    fn count(&mut self) -> Option<usize> {
        let mut count: Option<usize> = None;
        while let Some(Key::Char(c @ '0'..='9')) = self.peek() {
            if c == '0' && count.is_none() {
                break;
            }
            let digit = c as usize - '0' as usize;
            count = Some(count.unwrap_or(0).saturating_mul(10).saturating_add(digit));
            self.ix += 1;
        }
        count
    }
}

fn is_register(c: char) -> bool {
    c.is_ascii_alphanumeric() || "\"-_+*.:/".contains(c)
}

pub fn parse(keys: &[Key], visual: bool) -> Parsed {
    let mut p = Keys {
        input: keys,
        ix: 0,
        tag: None,
    };
    match parse_command(&mut p, visual) {
        Ok(command) if p.ix == keys.len() => Parsed::Done(command),
        Ok(_) => Parsed::Invalid,
        Err(parsed) => parsed,
    }
}

fn parse_command(p: &mut Keys, visual: bool) -> Step<Command> {
    let register = if p.peek() == Some(Key::Char('"')) {
        p.ix += 1;
        let c = p.char()?;
        if !is_register(c) {
            return Err(Parsed::Invalid);
        }
        Some(c)
    } else {
        None
    };
    let count_start = p.ix;
    let count = p.count();
    let count_keys = count_start..p.ix;
    let key = p.next()?;
    let action = if visual {
        visual_action(p, key)?
    } else {
        normal_action(p, key)?
    };
    Ok(Command {
        register,
        count,
        count_keys,
        action,
        tag: p.tag.take(),
    })
}

fn operator_for(p: &mut Keys, key: Key) -> Step<Option<Operator>> {
    Ok(Some(match key {
        Key::Char('d') => Operator::Delete,
        Key::Char('c') => Operator::Change,
        Key::Char('y') => Operator::Yank,
        Key::Char('>') => Operator::Indent,
        Key::Char('<') => Operator::Outdent,
        Key::Char('g') => match p.peek() {
            Some(Key::Char('~')) => {
                p.ix += 1;
                Operator::ToggleCase
            }
            Some(Key::Char('u')) => {
                p.ix += 1;
                Operator::Lowercase
            }
            Some(Key::Char('U')) => {
                p.ix += 1;
                Operator::Uppercase
            }
            Some(Key::Char('c')) => {
                p.ix += 1;
                Operator::Comment
            }
            Some(Key::Char('q')) => {
                p.ix += 1;
                Operator::Format { keep_cursor: false }
            }
            Some(Key::Char('w')) => {
                p.ix += 1;
                Operator::Format { keep_cursor: true }
            }
            None => return Err(Parsed::Incomplete),
            _ => return Ok(None),
        },
        Key::Char('=') => Operator::Reindent,
        _ => return Ok(None),
    }))
}

fn normal_action(p: &mut Keys, key: Key) -> Step<Action> {
    let start = p.ix;
    if let Some(op) = operator_for(p, key)? {
        return operator(p, op);
    }
    p.ix = start;
    Ok(match key {
        Key::Char('i') => Action::Insert(InsertAt::Before),
        Key::Char('a') => Action::Insert(InsertAt::After),
        Key::Char('I') => Action::Insert(InsertAt::LineStart),
        Key::Char('A') => Action::Insert(InsertAt::LineEnd),
        Key::Char('o') => Action::Insert(InsertAt::LineBelow),
        Key::Char('O') => Action::Insert(InsertAt::LineAbove),
        Key::Char('x') | Key::Delete => Action::DeleteChar { back: false },
        Key::Char('X') => Action::DeleteChar { back: true },
        Key::Char('s') => Action::Substitute,
        Key::Char('S') => Action::SubstituteLine,
        Key::Char('C') => Action::ChangeToEnd,
        Key::Char('D') => Action::DeleteToEnd,
        Key::Char('Y') => Action::YankToEnd,
        Key::Char('p') => Action::Put { before: false },
        Key::Char('P') => Action::Put { before: true },
        Key::Char('J') => Action::Join { spaces: true },
        Key::Char('r') => Action::ReplaceChar(p.char()?),
        Key::Char('R') => Action::ReplaceMode,
        Key::Char('u') => Action::Undo,
        Key::Ctrl('r') => Action::Redo,
        Key::Char('.') => Action::Repeat,
        Key::Char('~') => Action::ToggleCaseChar,
        Key::Char('v') => Action::Visual(VisualKind::Char),
        Key::Char('V') => Action::Visual(VisualKind::Line),
        Key::Ctrl('v' | 'q') => Action::Visual(VisualKind::Block),
        Key::Char(':') => Action::Cmdline(CmdlineKind::Ex),
        Key::Char('/') => Action::Cmdline(CmdlineKind::SearchForward),
        Key::Char('?') => Action::Cmdline(CmdlineKind::SearchBack),
        Key::Char('m') => Action::SetMark(p.char()?),
        Key::Ctrl('o') => Action::JumpBack,
        Key::Ctrl('i') | Key::Tab => Action::JumpForward,
        Key::Char('q') => {
            let register = p.char()?;
            if !(register.is_ascii_alphanumeric() || register == '"') {
                return Err(Parsed::Invalid);
            }
            Action::Record(register)
        }
        Key::Char('@') => Action::PlayMacro(p.char()?),
        Key::Char('&') => Action::RepeatSubstitute { all: false },
        Key::Ctrl('a') => Action::Increment { negative: false },
        Key::Ctrl('x') => Action::Increment { negative: true },
        Key::Char('g') => {
            let action = match p.peek() {
                None => return Err(Parsed::Incomplete),
                Some(Key::Char('v')) => Action::Reselect,
                Some(Key::Char('i')) => Action::Insert(InsertAt::LastInsert),
                Some(Key::Char('J')) => Action::Join { spaces: false },
                Some(Key::Char('&')) => Action::RepeatSubstitute { all: true },
                Some(Key::Char('d')) => Action::Definition,
                Some(Key::Char('l')) => Action::AddCursor { forward: true },
                Some(Key::Char('L')) => Action::AddCursor { forward: false },
                // Neovim's language-server keys.
                Some(Key::Char('r')) => {
                    p.ix += 1;
                    return Ok(match p.next()? {
                        Key::Char('n') => Action::Rename,
                        Key::Char('a') => Action::CodeActions,
                        _ => return Err(Parsed::Invalid),
                    });
                }
                _ => return Ok(Action::Move(motion(p, key)?)),
            };
            p.ix += 1;
            action
        }
        Key::Char('z') => match p.next()? {
            Key::Char('z' | '.') => Action::Scroll(ScrollCmd::CursorCenter),
            Key::Char('t') | Key::Enter => Action::Scroll(ScrollCmd::CursorTop),
            Key::Char('b' | '-') => Action::Scroll(ScrollCmd::CursorBottom),
            Key::Char('c') => Action::Fold(FoldCmd::Close),
            Key::Char('o') => Action::Fold(FoldCmd::Open),
            Key::Char('a') => Action::Fold(FoldCmd::Toggle),
            Key::Char('R') => Action::Fold(FoldCmd::OpenAll),
            Key::Char('M') => Action::Fold(FoldCmd::CloseAll),
            Key::Char('d') => Action::Fold(FoldCmd::Delete),
            Key::Char('E') => Action::Fold(FoldCmd::DeleteAll),
            Key::Char('f') => return operator(p, Operator::Fold),
            _ => return Err(Parsed::Invalid),
        },
        Key::Char('K') => Action::Hover,
        Key::Char('Z') => match p.next()? {
            Key::Char('Z') => Action::WriteQuit,
            Key::Char('Q') => Action::QuitForce,
            _ => return Err(Parsed::Invalid),
        },
        _ => {
            if let Some(scroll) = scroll_key(key) {
                Action::Scroll(scroll)
            } else {
                Action::Move(motion(p, key)?)
            }
        }
    })
}

fn scroll_key(key: Key) -> Option<ScrollCmd> {
    Some(match key {
        Key::Ctrl('d') => ScrollCmd::HalfDown,
        Key::Ctrl('u') => ScrollCmd::HalfUp,
        Key::Ctrl('f') | Key::PageDown => ScrollCmd::PageDown,
        Key::Ctrl('b') | Key::PageUp => ScrollCmd::PageUp,
        Key::Ctrl('e') => ScrollCmd::LineDown,
        Key::Ctrl('y') => ScrollCmd::LineUp,
        _ => return None,
    })
}

/// After an operator: `ds`/`cs`/`ys`, a count, then a target.
fn operator(p: &mut Keys, op: Operator) -> Step<Action> {
    if matches!(op, Operator::Delete | Operator::Change | Operator::Yank)
        && p.peek() == Some(Key::Char('s'))
    {
        p.ix += 1;
        match op {
            Operator::Delete => return Ok(Action::DeleteSurround(p.char()?)),
            Operator::Change => {
                let from = p.char()?;
                return Ok(Action::ChangeSurround(from, p.surround_char()?));
            }
            _ => {
                // `ys{target}{char}`; `yss` surrounds the line.
                let target = target(p, Operator::Surround(' '))?;
                return Ok(Action::Operate(
                    Operator::Surround(p.surround_char()?),
                    target,
                ));
            }
        }
    }
    Ok(Action::Operate(op, target(p, op)?))
}

fn target(p: &mut Keys, op: Operator) -> Step<Target> {
    let count = p.count();
    let key = p.next()?;
    let line_key = match op {
        Operator::Delete => 'd',
        Operator::Change | Operator::Comment => 'c',
        Operator::Yank => 'y',
        Operator::Indent => '>',
        Operator::Outdent => '<',
        Operator::ToggleCase => '~',
        Operator::Lowercase => 'u',
        Operator::Uppercase => 'U',
        Operator::Reindent => '=',
        Operator::Format { keep_cursor: false } => 'q',
        Operator::Format { keep_cursor: true } => 'w',
        Operator::Surround(_) => 's',
        Operator::Fold => 'F',
    };
    if key == Key::Char(line_key) {
        return Ok(match count {
            Some(count) => Target::Motion(Motion::CurrentLine, Some(count)),
            None => Target::Lines,
        });
    }
    // `gUgU`, `gugu`, `g~g~`, `gcgc`, `gqgq`, `gwgw`.
    if matches!(
        op,
        Operator::ToggleCase
            | Operator::Lowercase
            | Operator::Uppercase
            | Operator::Comment
            | Operator::Format { .. }
    ) && key == Key::Char('g')
        && p.peek() == Some(Key::Char(line_key))
    {
        p.ix += 1;
        return Ok(Target::Lines);
    }
    if let Key::Char(c @ ('i' | 'a')) = key {
        return Ok(Target::Object(object(p, c == 'a')?, count));
    }
    if let Key::Char(c @ ('/' | '?')) = key {
        return Ok(Target::Search { forward: c == '/' });
    }
    Ok(Target::Motion(motion(p, key)?, count))
}

fn object(p: &mut Keys, around: bool) -> Step<Object> {
    let kind = match p.char()? {
        'w' => ObjectKind::Word { big: false },
        'W' => ObjectKind::Word { big: true },
        'p' => ObjectKind::Paragraph,
        '(' | ')' | 'b' => ObjectKind::Pair('('),
        '{' | '}' | 'B' => ObjectKind::Pair('{'),
        '[' | ']' => ObjectKind::Pair('['),
        '<' | '>' => ObjectKind::Pair('<'),
        c @ ('"' | '\'' | '`') => ObjectKind::Quote(c),
        'f' => ObjectKind::Node(NodeKind::Function),
        'c' => ObjectKind::Node(NodeKind::Class),
        't' => ObjectKind::Tag,
        _ => return Err(Parsed::Invalid),
    };
    Ok(Object { kind, around })
}

fn motion(p: &mut Keys, key: Key) -> Step<Motion> {
    Ok(match key {
        Key::Char('h') | Key::Left | Key::Backspace | Key::Ctrl('h') => Motion::Left,
        Key::Char('l' | ' ') | Key::Right => Motion::Right,
        Key::Char('k') | Key::Up | Key::Ctrl('p') => Motion::Up,
        Key::Char('j') | Key::Down | Key::Ctrl('n' | 'j') => Motion::Down,
        Key::Char('w') => Motion::WordStart { big: false },
        Key::Char('W') => Motion::WordStart { big: true },
        Key::Char('e') => Motion::WordEnd { big: false },
        Key::Char('E') => Motion::WordEnd { big: true },
        Key::Char('b') => Motion::WordBack { big: false },
        Key::Char('B') => Motion::WordBack { big: true },
        Key::Char('0') | Key::Home => Motion::LineStart,
        Key::Char('^') => Motion::FirstNonBlank,
        Key::Char('$') | Key::End => Motion::LineEnd,
        Key::Char('G') => Motion::LastLine,
        Key::Char(c @ ('f' | 'F' | 't' | 'T')) => Motion::Find(Find {
            ch: p.char()?,
            forward: c.is_ascii_lowercase(),
            till: c.eq_ignore_ascii_case(&'t'),
        }),
        Key::Char(';') => Motion::RepeatFind { reverse: false },
        Key::Char(',') => Motion::RepeatFind { reverse: true },
        Key::Char('%') => Motion::MatchPair,
        Key::Char('}') => Motion::ParagraphForward,
        Key::Char('{') => Motion::ParagraphBack,
        Key::Char('H') => Motion::ScreenTop,
        Key::Char('M') => Motion::ScreenMiddle,
        Key::Char('L') => Motion::ScreenBottom,
        Key::Char('+') | Key::Enter | Key::Ctrl('m') => Motion::NextLine,
        Key::Char('-') => Motion::PrevLine,
        Key::Char('_') => Motion::CurrentLine,
        Key::Char('|') => Motion::Column,
        Key::Char('n') => Motion::SearchNext { reverse: false },
        Key::Char('N') => Motion::SearchNext { reverse: true },
        Key::Char('*') => Motion::SearchWord { forward: true },
        Key::Char('#') => Motion::SearchWord { forward: false },
        Key::Char(c @ (']' | '[')) => match p.next()? {
            Key::Char('d') => Motion::Diagnostic { forward: c == ']' },
            _ => return Err(Parsed::Invalid),
        },
        Key::Char(c @ ('\'' | '`')) => Motion::Mark {
            mark: p.char()?,
            exact: c == '`',
        },
        Key::Char('g') => match p.next()? {
            Key::Char('g') => Motion::FirstLine,
            Key::Char('e') => Motion::WordEndBack { big: false },
            Key::Char('E') => Motion::WordEndBack { big: true },
            Key::Char('_') => Motion::LastNonBlank,
            Key::Char('j') | Key::Down => Motion::DisplayDown,
            Key::Char('k') | Key::Up => Motion::DisplayUp,
            Key::Char('0') => Motion::LineStart,
            Key::Char('$') => Motion::LineEnd,
            _ => return Err(Parsed::Invalid),
        },
        _ => return Err(Parsed::Invalid),
    })
}

fn visual_action(p: &mut Keys, key: Key) -> Step<Action> {
    let op = |op| Ok(Action::VisualOperate(op));
    match key {
        Key::Char('d' | 'x') | Key::Delete => return op(Operator::Delete),
        Key::Char('c' | 's') => return op(Operator::Change),
        Key::Char('y') => return op(Operator::Yank),
        Key::Char('>') => return op(Operator::Indent),
        Key::Char('<') => return op(Operator::Outdent),
        Key::Char('~') => return op(Operator::ToggleCase),
        Key::Char('u') => return op(Operator::Lowercase),
        Key::Char('U') => return op(Operator::Uppercase),
        Key::Char('=') => return op(Operator::Reindent),
        Key::Char('z') => {
            return match p.next()? {
                Key::Char('f') => op(Operator::Fold),
                _ => Err(Parsed::Invalid),
            };
        }
        Key::Ctrl('o') => return Ok(Action::JumpBack),
        Key::Char('D' | 'X') => return Ok(Action::VisualLines(Operator::Delete)),
        Key::Char('Y') => return Ok(Action::VisualLines(Operator::Yank)),
        Key::Char('C' | 'S' | 'R') => {
            // vim-surround's `S{char}` takes precedence over "change lines".
            if key == Key::Char('S') {
                return Ok(Action::VisualSurround(p.surround_char()?));
            }
            return Ok(Action::VisualLines(Operator::Change));
        }
        Key::Char('r') => return Ok(Action::VisualReplace(p.char()?)),
        Key::Char('o') => return Ok(Action::SwapEnds { horizontal: false }),
        Key::Char('O') => return Ok(Action::SwapEnds { horizontal: true }),
        Key::Char('I') => return Ok(Action::VisualInsert { append: false }),
        Key::Char('A') => return Ok(Action::VisualInsert { append: true }),
        Key::Char('p') => return Ok(Action::Put { before: false }),
        Key::Char('P') => return Ok(Action::Put { before: true }),
        Key::Char('J') => return Ok(Action::Join { spaces: true }),
        Key::Char('v') => return Ok(Action::Visual(VisualKind::Char)),
        Key::Char('V') => return Ok(Action::Visual(VisualKind::Line)),
        Key::Ctrl('v' | 'q') => return Ok(Action::Visual(VisualKind::Block)),
        Key::Char(':') => return Ok(Action::Cmdline(CmdlineKind::Ex)),
        Key::Char('/') => return Ok(Action::Cmdline(CmdlineKind::SearchForward)),
        Key::Char('?') => return Ok(Action::Cmdline(CmdlineKind::SearchBack)),
        Key::Char(c @ ('i' | 'a')) => return Ok(Action::SelectObject(object(p, c == 'a')?)),
        Key::Char('g') => match p.peek() {
            None => return Err(Parsed::Incomplete),
            Some(Key::Char('c')) => {
                p.ix += 1;
                return op(Operator::Comment);
            }
            Some(Key::Char('v')) => {
                p.ix += 1;
                return Ok(Action::Reselect);
            }
            Some(Key::Char('J')) => {
                p.ix += 1;
                return Ok(Action::Join { spaces: false });
            }
            Some(Key::Char('~')) => {
                p.ix += 1;
                return op(Operator::ToggleCase);
            }
            Some(Key::Char('q')) => {
                p.ix += 1;
                return op(Operator::Format { keep_cursor: false });
            }
            Some(Key::Char('w')) => {
                p.ix += 1;
                return op(Operator::Format { keep_cursor: true });
            }
            _ => {}
        },
        _ => {}
    }
    if let Some(scroll) = scroll_key(key) {
        return Ok(Action::Scroll(scroll));
    }
    Ok(Action::Move(motion(p, key)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(keys: &str) -> Parsed {
        parse(&Key::parse(keys), false)
    }

    fn action(keys: &str) -> Action {
        match cmd(keys) {
            Parsed::Done(command) => command.action,
            other => panic!("{keys}: {other:?}"),
        }
    }

    #[test]
    fn operators_and_targets() {
        assert_eq!(
            action("dd"),
            Action::Operate(Operator::Delete, Target::Lines)
        );
        assert_eq!(
            action("d3w"),
            Action::Operate(
                Operator::Delete,
                Target::Motion(Motion::WordStart { big: false }, Some(3))
            )
        );
        assert_eq!(
            action("ci\""),
            Action::Operate(
                Operator::Change,
                Target::Object(
                    Object {
                        kind: ObjectKind::Quote('"'),
                        around: false
                    },
                    None
                )
            )
        );
        assert_eq!(
            action("gUU"),
            Action::Operate(Operator::Uppercase, Target::Lines)
        );
        assert_eq!(
            action("gcc"),
            Action::Operate(Operator::Comment, Target::Lines)
        );
        assert_eq!(cmd("d"), Parsed::Incomplete);
        assert_eq!(cmd("dq"), Parsed::Invalid);
    }

    #[test]
    fn surround_commands() {
        assert_eq!(
            action("ysiw)"),
            Action::Operate(
                Operator::Surround(')'),
                Target::Object(
                    Object {
                        kind: ObjectKind::Word { big: false },
                        around: false
                    },
                    None
                )
            )
        );
        assert_eq!(
            action("yss\""),
            Action::Operate(Operator::Surround('"'), Target::Lines)
        );
        assert_eq!(action("ds("), Action::DeleteSurround('('));
        assert_eq!(action("cs'\""), Action::ChangeSurround('\'', '"'));
        assert_eq!(cmd("cs'"), Parsed::Incomplete);
        match cmd("ysiw<em class=\"x\">") {
            Parsed::Done(command) => {
                assert_eq!(command.tag.as_deref(), Some("em class=\"x\""));
                assert!(matches!(
                    command.action,
                    Action::Operate(Operator::Surround('<'), _)
                ));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(cmd("ysiwtdi"), Parsed::Incomplete);
    }

    #[test]
    fn counts_and_registers() {
        match cmd("\"a3p") {
            Parsed::Done(command) => {
                assert_eq!(command.register, Some('a'));
                assert_eq!(command.count, Some(3));
                assert_eq!(command.count_keys, 2..3);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(action("0"), Action::Move(Motion::LineStart));
        assert_eq!(action("gg"), Action::Move(Motion::FirstLine));
        assert_eq!(
            action("ge"),
            Action::Move(Motion::WordEndBack { big: false })
        );
        assert_eq!(
            action("'a"),
            Action::Move(Motion::Mark {
                mark: 'a',
                exact: false
            })
        );
        assert_eq!(action("qa"), Action::Record('a'));
        assert_eq!(action("@@"), Action::PlayMacro('@'));
        assert_eq!(
            action("d/"),
            Action::Operate(Operator::Delete, Target::Search { forward: true })
        );
        assert_eq!(
            action("gqq"),
            Action::Operate(Operator::Format { keep_cursor: false }, Target::Lines)
        );
        assert_eq!(
            action("=="),
            Action::Operate(Operator::Reindent, Target::Lines)
        );
    }
}
