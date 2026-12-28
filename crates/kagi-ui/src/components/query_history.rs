/*!
 * `QueryHistory`: past and saved queries, searchable, grouped by day, with
 * favourites. The app keeps the data (and saves it); this lists, filters
 * and reports what the user wants done.
 */

use gpui::{
    AnyElement, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyBinding, Render, SharedString, Subscription, Window, actions, div, prelude::*, px,
};

use self::model::{Bucket, Line, duration_text, lines, position, time_text};
use super::{Button, InputEvent, TextInput, VirtualList, VirtualListScrollHandle};
use crate::styled::RowStateExt;
use crate::{
    icon::{Icon, IconName},
    styled::{FocusRingExt, Sizable},
    theme::{ActiveTheme, Size},
};

mod model;

pub use self::model::{HistoryEntry, HistoryFilter, bucket};

actions!(
    query_history,
    [
        /// Selects the next entry.
        SelectNext,
        /// Selects the previous entry.
        SelectPrev,
        /// Selects the first entry.
        SelectFirst,
        /// Selects the last entry.
        SelectLast,
        /// Opens the selected entry (Enter).
        OpenEntry,
        /// Runs the selected entry (Cmd+Enter).
        RunEntry,
        /// Toggles the selected entry's star (Space).
        ToggleStar,
        /// Removes the selected entry (Delete).
        RemoveEntry
    ]
);

const KEY_CONTEXT: &str = "QueryHistory";
const ROW_HEIGHT: f32 = 46.;

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, ctx),
        KeyBinding::new("up", SelectPrev, ctx),
        KeyBinding::new("home", SelectFirst, ctx),
        KeyBinding::new("end", SelectLast, ctx),
        KeyBinding::new("enter", OpenEntry, ctx),
        KeyBinding::new(secondary!("enter"), RunEntry, ctx),
        KeyBinding::new("space", ToggleStar, ctx),
        KeyBinding::new("delete", RemoveEntry, ctx),
        KeyBinding::new("backspace", RemoveEntry, ctx),
    ]);
}

/// Events a [`QueryHistory`] emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryHistoryEvent {
    /**
     * The user wants the entry's statement in the editor (Enter, double
     * click).
     */
    Open(u64),
    /// The user wants the entry run again (Cmd+Enter).
    Run(u64),
    /// The star was toggled; the entry already shows it.
    Favourite {
        /// The entry.
        id: u64,
        /// Its new state.
        favourite: bool,
    },
    /// The entry was removed from the list.
    Remove(u64),
    /// Everything but the favourites was removed.
    Clear,
}

/**
 * The history list. Stateful: create with `cx.new`, fill it with
 * [`Self::set_entries`] and [`Self::push`], subscribe to
 * [`QueryHistoryEvent`].
 */
pub struct QueryHistory {
    entries: Vec<HistoryEntry>,
    filter: HistoryFilter,
    lines: Vec<Line>,
    /// The selected entry's id, so sorting and filtering never move it.
    cursor: Option<u64>,
    /// "Now" in Unix seconds, for the day headings; refreshed by [`Self::set_now`].
    now: i64,
    utc_offset: i64,
    search: gpui::Entity<TextInput>,
    focus_handle: FocusHandle,
    scroll: VirtualListScrollHandle,
    empty_text: SharedString,
    size: Size,
    focus_ring: bool,
    _search: Subscription,
}

impl QueryHistory {
    /// An empty history; "now" is the system clock.
    #[must_use]
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Search history")
                .prefix_icon(IconName::Search)
                .small()
        });
        let subscription = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change(text) = event {
                this.filter.text = text.to_string();
                this.reflow();
                cx.notify();
            }
        });
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        Self {
            entries: Vec::new(),
            filter: HistoryFilter::default(),
            lines: Vec::new(),
            cursor: None,
            now,
            utc_offset: 0,
            search,
            focus_handle: cx.focus_handle().tab_stop(true),
            scroll: VirtualListScrollHandle::new(),
            empty_text: "No queries yet.".into(),
            size: Size::Small,
            focus_ring: true,
            _search: subscription,
        }
    }

    /**
     * Sizes the header's search and buttons (small by default). At
     * `XSmall` the header is as tall as a `Medium` toolbar, so it lines up
     * with an app's other bars.
     */
    pub fn set_size(&mut self, size: Size, cx: &mut Context<Self>) {
        self.size = size;
        self.search.update(cx, |search, cx| {
            search.set_size(size);
            cx.notify();
        });
        cx.notify();
    }

    /**
     * Outlines the list in the ring color while it has focus (on by
     * default). Off for a list that fills a pane, where the selected row
     * already shows where the keyboard is.
     */
    #[must_use]
    pub fn focus_ring(mut self, show: bool) -> Self {
        self.focus_ring = show;
        self
    }

    /// The zone, in seconds east of UTC, day headings and times use.
    #[must_use]
    pub fn utc_offset(mut self, seconds: i64) -> Self {
        self.utc_offset = seconds;
        self.reflow();
        self
    }

    /// Text shown when nothing is listed.
    #[must_use]
    pub fn empty_text(mut self, text: impl Into<SharedString>) -> Self {
        self.empty_text = text.into();
        self
    }

    /**
     * Sets "now" (Unix seconds) and regroups; call now and then so
     * "Today" stays right in a long-running app.
     */
    pub fn set_now(&mut self, now: i64, cx: &mut Context<Self>) {
        self.now = now;
        self.reflow();
        cx.notify();
    }

    /// The entries, in the order they were given.
    #[must_use]
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// Replaces every entry.
    pub fn set_entries(&mut self, entries: Vec<HistoryEntry>, cx: &mut Context<Self>) {
        self.entries = entries;
        if self
            .cursor
            .is_some_and(|id| position(&self.entries, id).is_none())
        {
            self.cursor = None;
        }
        self.reflow();
        cx.notify();
    }

    /**
     * Adds an entry (a run that just finished). An entry with the same id
     * replaces the old one.
     */
    pub fn push(&mut self, entry: HistoryEntry, cx: &mut Context<Self>) {
        match position(&self.entries, entry.id) {
            Some(at) => self.entries[at] = entry,
            None => self.entries.push(entry),
        }
        self.reflow();
        cx.notify();
    }

    /// The selected entry.
    #[must_use]
    pub fn selected(&self) -> Option<&HistoryEntry> {
        let at = position(&self.entries, self.cursor?)?;
        self.entries.get(at)
    }

    /// Selects an entry and scrolls to it.
    pub fn select(&mut self, id: u64, cx: &mut Context<Self>) {
        if position(&self.entries, id).is_none() {
            return;
        }
        self.cursor = Some(id);
        if let Some(line) = self.line_of(id) {
            self.scroll.scroll_to_item(line);
        }
        cx.notify();
    }

    /// Stars or unstars an entry; reports it when it changed.
    pub fn set_favourite(&mut self, id: u64, favourite: bool, cx: &mut Context<Self>) {
        let Some(at) = position(&self.entries, id) else {
            return;
        };
        if self.entries[at].favourite == favourite {
            return;
        }
        self.entries[at].favourite = favourite;
        // Under the favourites filter an unstarred entry leaves the list.
        self.reflow();
        cx.emit(QueryHistoryEvent::Favourite { id, favourite });
        cx.notify();
    }

    /// Removes an entry; reports it.
    pub fn remove(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(at) = position(&self.entries, id) else {
            return;
        };
        // The next entry down the list takes the selection.
        let next = (self.cursor == Some(id))
            .then(|| self.neighbour(id, 1).or_else(|| self.neighbour(id, -1)));
        self.entries.remove(at);
        if let Some(next) = next {
            self.cursor = next;
        }
        self.reflow();
        cx.emit(QueryHistoryEvent::Remove(id));
        cx.notify();
    }

    /// Removes everything but the favourites; reports it once.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        let before = self.entries.len();
        self.entries.retain(|e| e.favourite);
        if self.entries.len() == before {
            return;
        }
        if self
            .cursor
            .is_some_and(|id| position(&self.entries, id).is_none())
        {
            self.cursor = None;
        }
        self.reflow();
        cx.emit(QueryHistoryEvent::Clear);
        cx.notify();
    }

    fn reflow(&mut self) {
        self.lines = lines(&self.entries, &self.filter, self.now, self.utc_offset);
    }

    fn line_of(&self, id: u64) -> Option<usize> {
        let ix = position(&self.entries, id)?;
        self.lines.iter().position(|l| *l == Line::Entry(ix))
    }

    /// The entry above (`-1`) or below (`1`) the one with `id` in the list.
    fn neighbour(&self, id: u64, delta: isize) -> Option<u64> {
        let line = self.line_of(id)?;
        let mut at = line.checked_add_signed(delta)?;
        loop {
            match self.lines.get(at)? {
                Line::Entry(ix) => return Some(self.entries[*ix].id),
                Line::Heading(..) => at = at.checked_add_signed(delta)?,
            }
        }
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let target = match self.cursor.and_then(|id| self.neighbour(id, delta)) {
            Some(id) => Some(id),
            None if self.cursor.is_none() => self.edge(delta > 0),
            None => return,
        };
        if let Some(id) = target {
            self.select(id, cx);
        }
    }

    /// The first (`true`) or last entry in the list.
    fn edge(&self, first: bool) -> Option<u64> {
        let mut entries = self.lines.iter().filter_map(|l| match l {
            Line::Entry(ix) => Some(self.entries[*ix].id),
            Line::Heading(..) => None,
        });
        if first {
            entries.next()
        } else {
            entries.next_back()
        }
    }

    fn render_line(&self, line: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = cx.theme().colors;
        let base = div().id(("history", line)).w_full().h(px(ROW_HEIGHT));
        Some(match self.lines.get(line)? {
            Line::Heading(bucket, count) => base
                .flex()
                .items_end()
                .px_2()
                .pb_1()
                .text_color(c.muted_foreground)
                .child(format!("{} ({count})", Bucket::label(*bucket)))
                .into_any_element(),
            Line::Entry(ix) => self.entry_line(base, line, &self.entries[*ix], cx),
        })
    }

    fn entry_line(
        &self,
        base: gpui::Stateful<gpui::Div>,
        line: usize,
        entry: &HistoryEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = cx.theme().colors;
        let id = entry.id;
        let selected = self.cursor == Some(id);
        let star = div()
            .id(("history-star", line))
            .debug_selector(move || format!("history-star-{id}"))
            .flex_none()
            .w(px(28.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let favourite =
                    position(&this.entries, id).is_some_and(|at| !this.entries[at].favourite);
                this.set_favourite(id, favourite, cx);
            }))
            .child(
                Icon::new(IconName::Star)
                    .xsmall()
                    .color(if entry.favourite {
                        c.primary
                    } else {
                        c.muted_foreground.opacity(0.5)
                    }),
            );
        let title = entry
            .title
            .clone()
            .unwrap_or_else(|| entry.first_line().to_owned().into());
        let mut meta = vec![time_text(entry.at, self.now, self.utc_offset)];
        meta.extend(entry.duration_ms.map(duration_text));
        meta.extend(entry.rows.map(|rows| match rows {
            1 => "1 row".to_owned(),
            rows => format!("{rows} rows"),
        }));
        meta.extend(entry.tags.iter().map(|t| format!("#{t}")));
        let failed = entry.error.clone();
        base.debug_selector(move || format!("history-row-{id}"))
            .flex()
            .items_center()
            .cursor_pointer()
            .row_state(selected, &c)
            .child(star)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .pr_2()
                    .child(div().truncate().child(title))
                    .child(
                        div()
                            .truncate()
                            .text_color(if failed.is_some() {
                                c.destructive
                            } else {
                                c.muted_foreground
                            })
                            .child(match failed {
                                Some(message) => format!("{} · {message}", meta[0]),
                                None => meta.join(" · "),
                            }),
                    ),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.select(id, cx);
                if event.click_count() == 2 {
                    cx.emit(QueryHistoryEvent::Open(id));
                }
            }))
            .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let favourites = self.filter.favourites;
        let mut star = Button::new("history-favourites")
            .icon(IconName::Star)
            .label("Favourites")
            .with_size(self.size)
            .on_click(cx.listener(|this, _, _, cx| {
                this.filter.favourites = !this.filter.favourites;
                this.reflow();
                cx.notify();
            }));
        star = if favourites {
            star.secondary()
        } else {
            star.ghost()
        };
        let compact = self.size == Size::XSmall;
        div()
            .debug_selector(|| "history-header".to_owned())
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .when(compact, |this| this.h(Size::Medium.control_height()))
            .when(!compact, Styled::py_2)
            .border_b_1()
            .border_color(c.border)
            .child(div().flex_1().child(self.search.clone()))
            .child(
                div()
                    .debug_selector(|| "history-favourites".to_owned())
                    .child(star),
            )
            .child(
                div().debug_selector(|| "history-clear".to_owned()).child(
                    Button::new("history-clear")
                        .label("Clear")
                        .ghost()
                        .with_size(self.size)
                        .tooltip("Remove everything but the favourites")
                        .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                ),
            )
    }
}

impl EventEmitter<QueryHistoryEvent> for QueryHistory {}

impl Focusable for QueryHistory {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for QueryHistory {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        let font_size = theme.metrics.font_size_sm;
        let body = if self.lines.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(c.muted_foreground)
                .child(self.empty_text.clone())
                .into_any_element()
        } else {
            VirtualList::new(
                ("history-rows", cx.entity_id()),
                self.lines.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|line| this.render_line(line, cx))
                        .collect()
                }),
            )
            .track_scroll(&self.scroll)
            .into_any_element()
        };
        div()
            .id(("query-history", cx.entity_id()))
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| {
                if let Some(id) = this.edge(true) {
                    this.select(id, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| {
                if let Some(id) = this.edge(false) {
                    this.select(id, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenEntry, _, cx| {
                if let Some(id) = this.cursor {
                    cx.emit(QueryHistoryEvent::Open(id));
                }
            }))
            .on_action(cx.listener(|this, _: &RunEntry, _, cx| {
                if let Some(id) = this.cursor {
                    cx.emit(QueryHistoryEvent::Run(id));
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleStar, _, cx| {
                if let Some(at) = this.cursor.and_then(|id| position(&this.entries, id)) {
                    let (id, favourite) = (this.entries[at].id, !this.entries[at].favourite);
                    this.set_favourite(id, favourite, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &RemoveEntry, _, cx| {
                if let Some(id) = this.cursor {
                    this.remove(id, cx);
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_1()
            .border_color(gpui::transparent_black())
            .when(self.focus_ring, |this| this.focus_ring(cx))
            .bg(c.background)
            .text_size(font_size)
            .text_color(c.foreground)
            .child(self.render_header(cx))
            .child(body)
    }
}

#[cfg(test)]
mod tests;
