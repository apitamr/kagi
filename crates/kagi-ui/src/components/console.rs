/*!
 * Console: an append-only log with levels, a filter, clickable parts of
 * lines and a command line with history.
 */

mod complete;
mod history;
mod log;
mod select;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    IntoElement, KeyBinding, MouseButton, MouseDownEvent, Pixels, Render, ScrollHandle,
    SharedString, Subscription, TextRun, Window, actions, div, prelude::*, px,
};

pub use self::log::{Levels, LogLevel, LogLine, LogLink};
use self::{
    complete::Completion,
    history::CommandHistory,
    log::{Log, Pushed, Row, format_clock, segments},
};
use super::{
    Button, InputGroup, TextInput, Toggle, ToggleGroup, ToggleItem, VariableList,
    VariableListState,
    input::{self, InputEvent},
    scroll_area::horizontal_scrollbar,
};
use crate::styled::RowStateExt;
use crate::{icon::IconName, styled::Sizable, theme::ActiveTheme};

actions!(
    console,
    [
        /// Clears the command line, or lets Escape through when it is empty.
        ClearInput,
        /// Completes the command line (Tab), or lets Tab through when there is nothing.
        Complete,
        /// Completes backwards (Shift-Tab).
        CompleteBack,
        /// Copies the selected log lines.
        CopyLines,
        /// Selects every log line.
        SelectAllLines,
        /// Moves the line selection up.
        LineUp,
        /// Moves the line selection down.
        LineDown,
        /// Extends the line selection up.
        ExtendLineUp,
        /// Extends the line selection down.
        ExtendLineDown,
        /// Clears the line selection.
        ClearLines,
        /// Removes every line from the log.
        ClearLog
    ]
);

const KEY_CONTEXT: &str = "Console";
const LOG_CONTEXT: &str = "ConsoleLog";

/// Gives the texts the command line could complete to.
type Completer = Rc<dyn Fn(&str) -> Vec<String>>;
const ROW_HEIGHT: f32 = 20.;
const DEFAULT_CAPACITY: usize = 10_000;
const HISTORY_CAPACITY: usize = 500;
/// Width of the time column and of the level column, in characters.
const TIME_CHARS: usize = 8;
const LEVEL_CHARS: usize = 5;

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    let log = Some(LOG_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("escape", ClearInput, ctx),
        KeyBinding::new("tab", Complete, ctx),
        KeyBinding::new("shift-tab", CompleteBack, ctx),
        KeyBinding::new(secondary!("c"), CopyLines, log),
        KeyBinding::new(secondary!("a"), SelectAllLines, log),
        KeyBinding::new("up", LineUp, log),
        KeyBinding::new("down", LineDown, log),
        KeyBinding::new("shift-up", ExtendLineUp, log),
        KeyBinding::new("shift-down", ExtendLineDown, log),
        KeyBinding::new("escape", ClearLines, log),
        KeyBinding::new("ctrl-l", ClearLog, ctx),
    ]);
}

/// What a [`Console`] reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleEvent {
    /**
     * A command was entered. It is already in the history and the input is
     * empty again; the console does not echo it, so the app decides what
     * to log.
     */
    Submit(SharedString),
    /// A link in a line was clicked; carries the link's target.
    Link(SharedString),
}

/**
 * A log view with a command line, for query output, messages, timings and
 * errors. Stateful: create with `cx.new`, add lines with [`Self::push`]
 * and subscribe to [`ConsoleEvent`].
 *
 * - Lines have a [`LogLevel`], an optional time and links: parts of the
 *   text that report back their target when clicked (a table name, a line
 *   number). Text with line breaks stays together as one entry.
 * - It follows the newest line until the user scrolls up, and follows
 *   again once they scroll back to the bottom.
 * - The toolbar filters by level and by text; the command line keeps a
 *   history walked with Up and Down, and Escape clears it. Ctrl+L clears
 *   the log.
 * - Only visible rows render, and the oldest rows are dropped past
 *   [`Self::capacity`].
 *
 * ```ignore
 * let console = cx.new(|cx| Console::new(window, cx).prompt("sql>"));
 * cx.subscribe(&console, |this, console, event: &ConsoleEvent, cx| {
 *     if let ConsoleEvent::Submit(sql) = event {
 *         console.update(cx, |c, cx| c.push(LogLine::new(LogLevel::Info, sql.clone()), cx));
 *     }
 * })
 * .detach();
 * ```
 */
pub struct Console {
    log: Log,
    list: VariableListState,
    input: Entity<TextInput>,
    search: Entity<TextInput>,
    history: CommandHistory,
    completer: Option<Completer>,
    completion: Completion,
    /// The selected entries, from the one pressed first to the one pressed or moved to last.
    lines: Option<(u64, u64)>,
    log_focus: FocusHandle,
    prompt: SharedString,
    empty_text: SharedString,
    utc_offset: i64,
    toolbar: bool,
    command_line: bool,
    columns: bool,
    /**
     * The longest line held, which sets how far the log scrolls sideways,
     * and its length in characters.
     */
    widest: SharedString,
    widest_chars: usize,
    sideways: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ConsoleEvent> for Console {}

impl Focusable for Console {
    /// The command line's, so focusing the console lets the user type.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Console {
    /// Creates an empty console with a toolbar and a command line.
    #[must_use]
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).placeholder("Command"));
        let search = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Filter")
                .prefix_icon(IconName::Search)
                .small()
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &input,
                window,
                |this, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Submit(text) => {
                        let text = text.clone();
                        input.update(cx, |input, cx| input.set_text("", cx));
                        this.submit(&text, cx);
                    }
                    InputEvent::Change(_) => this.history.stop(),
                    _ => {}
                },
            ),
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change(query) = event {
                    this.log.set_query(query);
                    this.resync(cx);
                }
            }),
        ];
        let list = VariableListState::bottom_aligned(0);
        list.follow_tail();
        Self {
            log: Log::new(DEFAULT_CAPACITY),
            list,
            input,
            search,
            history: CommandHistory::new(HISTORY_CAPACITY),
            completer: None,
            completion: Completion::default(),
            lines: None,
            log_focus: cx.focus_handle().tab_stop(true),
            prompt: "›".into(),
            empty_text: "No output".into(),
            utc_offset: 0,
            toolbar: true,
            command_line: true,
            columns: true,
            widest: SharedString::default(),
            widest_chars: 0,
            sideways: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Sets the initial lines (builder form of [`Self::extend`]).
    #[must_use]
    pub fn lines(mut self, lines: impl IntoIterator<Item = LogLine>) -> Self {
        for line in lines {
            self.log.push(line);
        }
        self.list.reset(self.log.visible_len());
        self.list.follow_tail();
        self
    }

    /**
     * How many rows to keep (default 10,000). A line with line breaks
     * takes a row for each.
     */
    #[must_use]
    pub fn capacity(mut self, capacity: usize) -> Self {
        let removed = self.log.set_capacity(capacity);
        let count = self.list.item_count().saturating_sub(removed);
        self.list.reset(count);
        self
    }

    /**
     * Lets Tab complete the command line: `candidates` gets the text typed
     * so far and returns the full texts it could become (say, `sel` →
     * `select`). Tab extends the text to what all of them share, then steps
     * through them; Shift-Tab steps back. With no completer, or no
     * candidates, Tab moves focus on as usual.
     */
    #[must_use]
    pub fn completer(mut self, candidates: impl Fn(&str) -> Vec<String> + 'static) -> Self {
        self.completer = Some(Rc::new(candidates));
        self
    }

    /// The text before the command line (default `›`).
    #[must_use]
    pub fn prompt(mut self, prompt: impl Into<SharedString>) -> Self {
        self.prompt = prompt.into();
        self
    }

    /// Sets the command line's placeholder.
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.input
            .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
    }

    /// What shows while no line passes the filter (default "No output").
    #[must_use]
    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    /**
     * Changes what shows while no line passes the filter, as when a run
     * ends without a line.
     */
    pub fn set_empty_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.empty_text = text.into();
        cx.notify();
    }

    /// The time zone of the time column, as seconds east of UTC (default 0).
    #[must_use]
    pub fn utc_offset(mut self, seconds: i64) -> Self {
        self.utc_offset = seconds;
        self
    }

    /// Shows or hides the toolbar with the filters (default shown).
    #[must_use]
    pub fn toolbar(mut self, show: bool) -> Self {
        self.toolbar = show;
        self
    }

    /**
     * Shows or hides the command line (default shown), for a log that only
     * displays output.
     */
    #[must_use]
    pub fn command_line(mut self, show: bool) -> Self {
        self.command_line = show;
        self
    }

    /**
     * Shows or hides the time and level columns (default shown), for a
     * program's output: lines with no time, all of one level.
     */
    #[must_use]
    pub fn columns(mut self, show: bool) -> Self {
        self.columns = show;
        self
    }

    /// Rows held, filtered or not.
    #[must_use]
    pub fn len(&self) -> usize {
        self.log.len()
    }

    /// Whether the log is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.log.is_empty()
    }

    /// The levels shown.
    #[must_use]
    pub fn levels(&self) -> Levels {
        self.log.levels()
    }

    /// The text lines must contain to show.
    #[must_use]
    pub fn query(&self) -> &str {
        self.log.query()
    }

    /// The commands entered so far, oldest first.
    #[must_use]
    pub fn history(&self) -> &[String] {
        self.history.entries()
    }

    /// Whether the view follows the newest line.
    #[must_use]
    pub fn is_following(&self) -> bool {
        self.list.is_following_tail()
    }

    /// Adds a line at the end.
    pub fn push(&mut self, line: LogLine, cx: &mut Context<Self>) {
        self.note_width(&line.text);
        let pushed = self.log.push(line);
        self.apply(pushed, cx);
    }

    /**
     * Adds lines at the end, as one change to the list and one redraw,
     * however many there are.
     */
    pub fn extend(&mut self, lines: impl IntoIterator<Item = LogLine>, cx: &mut Context<Self>) {
        let mut all = Pushed::default();
        for line in lines {
            self.note_width(&line.text);
            let pushed = self.log.push(line);
            all.added += pushed.added;
            all.removed += pushed.removed;
        }
        self.apply(all, cx);
    }

    /// Removes every line (the history stays).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.log.clear();
        self.widest = SharedString::default();
        self.widest_chars = 0;
        self.sideways.set_offset(gpui::Point::default());
        self.lines = None;
        self.resync(cx);
    }

    /// Shows only the lines of `levels`.
    pub fn set_levels(&mut self, levels: Levels, cx: &mut Context<Self>) {
        self.log.set_levels(levels);
        self.resync(cx);
    }

    /**
     * Shows only lines containing `query`, ignoring case, and fills the
     * toolbar's filter box with it.
     */
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.set_text(query.to_owned(), cx));
        self.log.set_query(query);
        self.resync(cx);
    }

    /// Follows the newest line (`true`) or stays where it is (`false`).
    pub fn set_follow(&mut self, follow: bool, cx: &mut Context<Self>) {
        if follow {
            self.list.follow_tail();
        } else {
            self.list.pause_tail();
        }
        cx.notify();
    }

    /// Puts `text` in the command line, as if typed.
    pub fn set_command(&mut self, text: &str, cx: &mut Context<Self>) {
        self.history.stop();
        self.input
            .update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    }

    /// Keeps the longest of `text`'s lines if it is longer than any yet.
    fn note_width(&mut self, text: &str) {
        for line in text.lines() {
            let chars = line.chars().count();
            if chars > self.widest_chars {
                self.widest_chars = chars;
                self.widest = line.to_owned().into();
            }
        }
    }

    /// The longest line's text with the columns and padding before it, at least the log's own width.
    fn rows_width(&self, window: &Window, cx: &App) -> Pixels {
        let theme = cx.theme();
        let shaped = |text: SharedString| {
            if text.is_empty() {
                return Pixels::ZERO;
            }
            let run = TextRun {
                len: text.len(),
                font: window.text_style().font(),
                color: theme.colors.foreground,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(text, theme.metrics.font_size_sm, &[run], None)
                .width()
        };
        /*
         * A row's px_2 each side, and gap_2 after each column: half a rem
         * each, so they follow the UI's scale.
         */
        let half_rem = window.rem_size() * 0.5;
        let mut width = shaped(self.widest.clone()) + half_rem * 2.;
        if self.columns {
            let columns: SharedString = "0".repeat(TIME_CHARS + LEVEL_CHARS).into();
            width += shaped(columns) + half_rem * 2.;
        }
        width
    }

    fn apply(&mut self, pushed: Pushed, cx: &mut Context<Self>) {
        if pushed.added == 0 && pushed.removed == 0 {
            return;
        }
        let len = self.list.item_count();
        if pushed.added > 0 {
            self.list.splice(len..len, pushed.added);
        }
        if pushed.removed > 0 {
            // Rows added and dropped in one batch never reached the list.
            let removed = pushed.removed.min(self.list.item_count());
            self.list.splice(0..removed, 0);
        }
        cx.notify();
    }

    /**
     * Rebuilds the list after the visible rows changed other than by
     * pushing, keeping the follow setting.
     */
    fn resync(&mut self, cx: &mut Context<Self>) {
        let following = self.list.is_following_tail();
        self.list.reset(self.log.visible_len());
        if following {
            self.list.follow_tail();
        }
        cx.notify();
    }

    fn submit(&mut self, text: &str, cx: &mut Context<Self>) {
        let command = text.trim();
        if command.is_empty() {
            return;
        }
        self.history.record(command);
        self.completion.reset();
        self.list.follow_tail();
        cx.emit(ConsoleEvent::Submit(command.to_owned().into()));
        cx.notify();
    }

    /**
     * Shows an older (`true`) or newer command; lets the key through when
     * there is none.
     */
    fn recall(&mut self, older: bool, cx: &mut Context<Self>) {
        let current = self.input.read(cx).text().clone();
        let found = if older {
            self.history.previous(&current)
        } else {
            self.history.next()
        }
        .map(str::to_owned);
        match found {
            Some(command) => self
                .input
                .update(cx, |input, cx| input.set_text(command, cx)),
            None => cx.propagate(),
        }
    }

    /// Puts the next completion in the command line, or lets the key through when there is none.
    fn complete(&mut self, forward: bool, window: &Window, cx: &mut Context<Self>) {
        /*
         * Tab completes only from the command line; elsewhere in the console
         * it moves focus on as usual.
         */
        let Some(completer) = self
            .completer
            .clone()
            .filter(|_| self.input.focus_handle(cx).contains_focused(window, cx))
        else {
            cx.propagate();
            return;
        };
        let text = self.input.read(cx).text().clone();
        match self
            .completion
            .tab(&text, forward, |typed| completer(typed))
        {
            Some(next) => {
                self.history.stop();
                self.input.update(cx, |input, cx| input.set_text(next, cx));
            }
            None => cx.propagate(),
        }
    }

    fn clear_input(&mut self, cx: &mut Context<Self>) {
        if self.input.read(cx).text().is_empty() {
            cx.propagate();
            return;
        }
        self.history.stop();
        self.input.update(cx, |input, cx| input.set_text("", cx));
    }

    fn level_color(level: LogLevel, cx: &App) -> Hsla {
        let theme = cx.theme();
        match level {
            LogLevel::Debug => theme.colors.muted_foreground,
            LogLevel::Info => theme.syntax.info,
            LogLevel::Success => theme.colors.chart_2,
            LogLevel::Warn => theme.syntax.warning,
            LogLevel::Error => theme.colors.destructive,
        }
    }

    /**
     * The time and level columns of a row as text: blank on continuation
     * rows, padded so the text lines up.
     */
    fn row_columns(&self, row: &Row) -> (String, String) {
        let blank = |chars: usize| " ".repeat(chars);
        let time = row
            .time
            .filter(|_| row.first)
            .map_or_else(|| blank(TIME_CHARS), |ms| format_clock(ms, self.utc_offset));
        let level = if row.first {
            format!("{:<LEVEL_CHARS$}", row.level.label())
        } else {
            blank(LEVEL_CHARS)
        };
        (time, level)
    }

    fn render_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.log.visible(ix) else {
            return div().h(px(ROW_HEIGHT)).into_any_element();
        };
        let c = cx.theme().colors;
        let (time, level) = self.row_columns(row);
        let text_color = if row.level == LogLevel::Debug {
            c.muted_foreground
        } else {
            c.foreground
        };
        let parts = segments(&row.text, &row.links)
            .into_iter()
            .enumerate()
            .map(|(n, part)| {
                let text: SharedString = row.text[part.range].to_owned().into();
                let Some(link) = part.link.and_then(|ix| row.links.get(ix)) else {
                    return div().flex_none().child(text).into_any_element();
                };
                let target = link.target.clone();
                div()
                    .id(("link", n))
                    .debug_selector(move || format!("console-link-{ix}-{n}"))
                    .flex_none()
                    .cursor_pointer()
                    .text_color(c.primary)
                    .underline()
                    .hover(move |s| s.text_color(c.foreground))
                    /*
                     * A link click opens the link; it doesn't select the row or
                     * take focus from the command line.
                     */
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ConsoleEvent::Link(target.clone()));
                    }))
                    .child(text)
                    .into_any_element()
            });
        let entry = row.entry;
        let selected = self.row_selected(row);
        div()
            .id(ix)
            .debug_selector(move || format!("console-row-{ix}"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.press_row(entry, event.modifiers.shift, window, cx);
                }),
            )
            .row_state(selected, &c)
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .h(px(ROW_HEIGHT))
            .px_2()
            .whitespace_nowrap()
            .when(self.columns, |line| {
                line.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(c.muted_foreground)
                        .child(time),
                )
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(Self::level_color(row.level, cx))
                        .child(level),
                )
            })
            .child(
                div()
                    .debug_selector(move || format!("console-text-{ix}"))
                    .flex()
                    .flex_none()
                    .text_color(text_color)
                    .children(parts),
            )
            .into_any_element()
    }

    /**
     * The rows: up and down the list scrolls; sideways the box around
     * it, as wide as the longest line, so a long line is read whole.
     */
    fn render_rows(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.rows_width(window, cx);
        let sideways = div()
            .id("console-sideways")
            .debug_selector(|| "console-sideways".into())
            .size_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.sideways)
            .child(
                div()
                    .h_full()
                    .min_w_full()
                    .w(width)
                    .flex()
                    .flex_col()
                    .child(
                        VariableList::new(
                            &self.list,
                            cx.processor(|this, ix, _, cx| this.render_row(ix, cx)),
                        )
                        .flex_1(),
                    ),
            );
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(sideways)
            .child(horizontal_scrollbar(
                ("console-scrollbar", cx.entity_id()),
                &self.sideways,
                window,
                cx,
            ))
            .into_any_element()
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let this = cx.entity();
        let levels = self.log.levels();
        let shown = LogLevel::ALL
            .into_iter()
            .filter(|level| levels.contains(*level))
            .map(LogLevel::label);
        let items = LogLevel::ALL
            .into_iter()
            .map(|level| ToggleItem::new(level.label()).label(level.label()));
        let on_levels = {
            let this = this.clone();
            move |values: &[SharedString], _: &mut Window, cx: &mut App| {
                let chosen = Levels::of(
                    LogLevel::ALL
                        .into_iter()
                        .filter(|level| values.iter().any(|v| v.as_ref() == level.label())),
                );
                this.update(cx, |this, cx| this.set_levels(chosen, cx));
            }
        };
        let follow = {
            let this = this.clone();
            move |on: &bool, _: &mut Window, cx: &mut App| {
                let on = *on;
                this.update(cx, |this, cx| this.set_follow(on, cx));
            }
        };
        let copy = {
            let this = this.clone();
            move |_: &_, _: &mut Window, cx: &mut App| {
                let text = this.read(cx).log.visible_text();
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        };
        let clear = move |_: &_, _: &mut Window, cx: &mut App| {
            this.update(cx, Console::clear);
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .p_1()
            .border_b_1()
            .border_color(c.border)
            .child(
                ToggleGroup::new(("console-levels", cx.entity_id()))
                    .small()
                    .outline()
                    .items(items)
                    .values(shown)
                    .on_values_change(on_levels),
            )
            .child(div().flex_1().child(self.search.clone()))
            .child(
                Toggle::new("console-follow")
                    .small()
                    .icon(IconName::ArrowDown)
                    .tooltip("Follow new output")
                    .pressed(self.list.is_following_tail())
                    .on_change(follow),
            )
            .child(
                Button::new("console-copy")
                    .small()
                    .ghost()
                    .icon(IconName::Copy)
                    .tooltip("Copy shown output")
                    .on_click(copy),
            )
            .child(
                Button::new("console-clear")
                    .small()
                    .ghost()
                    .icon(IconName::Trash)
                    .tooltip("Clear output")
                    .on_click(clear),
            )
    }
}

impl Render for Console {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = (self.log.visible_len() > 0).then(|| self.render_rows(window, cx));
        let theme = cx.theme();
        let c = theme.colors;
        let body = if let Some(rows) = rows {
            div()
                .id("console-log")
                .key_context(LOG_CONTEXT)
                .track_focus(&self.log_focus)
                .on_action(cx.listener(|this, _: &CopyLines, _, cx| this.copy_lines(cx)))
                .on_action(cx.listener(|this, _: &SelectAllLines, _, cx| this.select_all_lines(cx)))
                .on_action(
                    cx.listener(|this, _: &LineUp, _, cx| this.step_selection(false, false, cx)),
                )
                .on_action(
                    cx.listener(|this, _: &LineDown, _, cx| this.step_selection(true, false, cx)),
                )
                .on_action(cx.listener(|this, _: &ExtendLineUp, _, cx| {
                    this.step_selection(false, true, cx);
                }))
                .on_action(cx.listener(|this, _: &ExtendLineDown, _, cx| {
                    this.step_selection(true, true, cx);
                }))
                .on_action(cx.listener(|this, _: &ClearLines, _, cx| {
                    if this.lines.is_none() {
                        cx.propagate();
                    }
                    this.clear_selection(cx);
                }))
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(rows)
                .into_any_element()
        } else {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(c.muted_foreground)
                .child(self.empty_text.clone())
                .into_any_element()
        };
        div()
            .id(("console", cx.entity_id()))
            .font_family(cx.theme().mono_font_family.clone())
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &input::Up, _, cx| this.recall(true, cx)))
            .on_action(cx.listener(|this, _: &input::Down, _, cx| this.recall(false, cx)))
            .on_action(cx.listener(|this, _: &ClearInput, _, cx| this.clear_input(cx)))
            .on_action(
                cx.listener(|this, _: &Complete, window, cx| this.complete(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CompleteBack, window, cx| this.complete(false, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ClearLog, _, cx| this.clear(cx)))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(c.background)
            .text_size(theme.metrics.font_size_sm)
            .text_color(c.foreground)
            .when(self.toolbar, |this| this.child(self.render_toolbar(cx)))
            .child(body)
            .when(self.command_line, |this| {
                this.child(
                    div()
                        .flex_none()
                        .p_1()
                        .border_t_1()
                        .border_color(c.border)
                        .child(
                            InputGroup::new(&self.input).prefix(
                                div()
                                    .text_color(c.muted_foreground)
                                    .child(self.prompt.clone()),
                            ),
                        ),
                )
            })
    }
}
