//! The log behind the console: rows, a size limit and the level and text filters. No GPUI.

use std::{collections::VecDeque, ops::Range};

use gpui::SharedString;

/// How serious a log line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogLevel {
    /// Detail for debugging.
    Debug,
    /// Plain information.
    Info,
    /// Something finished well.
    Success,
    /// Something is off but work went on.
    Warn,
    /// Something failed.
    Error,
}

impl LogLevel {
    /// Every level, least serious first.
    pub const ALL: [Self; 5] = [
        Self::Debug,
        Self::Info,
        Self::Success,
        Self::Warn,
        Self::Error,
    ];

    /// The name shown in the level column.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Success => "OK",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// A set of levels, for the filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Levels(u8);

impl Levels {
    /// Every level.
    pub const ALL: Self = Self(0b1_1111);

    /// No level.
    pub const NONE: Self = Self(0);

    /// The levels in `levels`.
    #[must_use]
    pub fn of(levels: impl IntoIterator<Item = LogLevel>) -> Self {
        Self(levels.into_iter().fold(0, |bits, level| bits | level.bit()))
    }

    /// `level` and everything more serious.
    #[must_use]
    pub fn at_least(level: LogLevel) -> Self {
        Self::of(LogLevel::ALL.into_iter().filter(|l| *l >= level))
    }

    /// Whether `level` is in the set.
    #[must_use]
    pub fn contains(self, level: LogLevel) -> bool {
        self.0 & level.bit() != 0
    }

    /// The set with `level` added or removed.
    #[must_use]
    pub fn with(self, level: LogLevel, on: bool) -> Self {
        if on {
            Self(self.0 | level.bit())
        } else {
            Self(self.0 & !level.bit())
        }
    }
}

impl PartialOrd for LogLevel {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for LogLevel {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (*self as u8).cmp(&(*other as u8))
    }
}

/// A clickable part of a line's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLink {
    /// The bytes of the line's text that act as the link.
    pub range: Range<usize>,
    /// What the app gets back when it is clicked.
    pub target: SharedString,
}

/**
 * One entry for the console. Text with line breaks becomes several rows
 * that stay together under the filters.
 */
#[derive(Debug, Clone, PartialEq)]
pub struct LogLine {
    /// When it happened, in milliseconds since the Unix epoch (UTC).
    pub time: Option<i64>,
    /// How serious it is.
    pub level: LogLevel,
    /// The message.
    pub text: SharedString,
    /// Clickable parts of the text.
    pub links: Vec<LogLink>,
}

impl LogLine {
    /// A line with no time and no links.
    #[must_use]
    pub fn new(level: LogLevel, text: impl Into<SharedString>) -> Self {
        Self {
            time: None,
            level,
            text: text.into(),
            links: Vec::new(),
        }
    }

    /// Sets when it happened, in milliseconds since the Unix epoch (UTC).
    #[must_use]
    pub fn time(mut self, unix_ms: i64) -> Self {
        self.time = Some(unix_ms);
        self
    }

    /**
     * Makes the bytes `range` of the text a link to `target`. A range
     * outside the text or off a character boundary is ignored.
     */
    #[must_use]
    pub fn link(mut self, range: Range<usize>, target: impl Into<SharedString>) -> Self {
        let valid = range.start < range.end
            && self.text.get(range.clone()).is_some()
            && self
                .links
                .iter()
                .all(|l| l.range.end <= range.start || range.end <= l.range.start);
        if valid {
            self.links.push(LogLink {
                range,
                target: target.into(),
            });
        }
        self
    }

    /// Makes every occurrence of `needle` in the text a link to `target`.
    #[must_use]
    pub fn link_all(mut self, needle: &str, target: &str) -> Self {
        if needle.is_empty() {
            return self;
        }
        let found: Vec<Range<usize>> = self
            .text
            .match_indices(needle)
            .map(|(at, found)| at..at + found.len())
            .collect();
        for range in found {
            self = self.link(range, target.to_owned());
        }
        self
    }
}

/// One displayed line of the log.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Counts up for the whole life of the log; rows are found by it.
    pub seq: u64,
    /// The entry the row came from, shared by all of its rows.
    pub entry: u64,
    /// Whether this is the entry's first row, the only one with time and level.
    pub first: bool,
    /// The entry's time.
    pub time: Option<i64>,
    /// The entry's level.
    pub level: LogLevel,
    /// This row's part of the text.
    pub text: SharedString,
    /// Links inside `text`, sorted, as ranges into it.
    pub links: Vec<LogLink>,
}

/// How a [`Log::push`] changed the visible rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pushed {
    /// Visible rows added at the end.
    pub added: usize,
    /// Visible rows that fell off the front to stay within the capacity.
    pub removed: usize,
}

/// The rows of a log, oldest first, bounded, with a filter.
#[derive(Debug)]
pub struct Log {
    rows: VecDeque<Row>,
    /// Sequence numbers of the rows that pass the filter.
    visible: VecDeque<u64>,
    next_seq: u64,
    next_entry: u64,
    capacity: usize,
    levels: Levels,
    query: String,
}

impl Log {
    /// An empty log keeping at most `capacity` rows.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            rows: VecDeque::new(),
            visible: VecDeque::new(),
            next_seq: 0,
            next_entry: 0,
            capacity,
            levels: Levels::ALL,
            query: String::new(),
        }
    }

    /// Rows held, filtered or not.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether no rows are held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Rows that pass the filter.
    #[must_use]
    pub fn visible_len(&self) -> usize {
        self.visible.len()
    }

    /// The `index`th row that passes the filter, oldest first.
    #[must_use]
    pub fn visible(&self, index: usize) -> Option<&Row> {
        let seq = *self.visible.get(index)?;
        self.row(seq)
    }

    /// The entry the `index`th visible row belongs to.
    #[must_use]
    pub fn entry_at(&self, index: usize) -> Option<u64> {
        self.visible(index).map(|row| row.entry)
    }

    /// The entry of the last visible row.
    #[must_use]
    pub fn newest_entry(&self) -> Option<u64> {
        self.visible_len()
            .checked_sub(1)
            .and_then(|ix| self.entry_at(ix))
    }

    /**
     * The first visible row whose entry is `entry` or later (the count of
     * visible rows if there is none). Entries only grow along the rows, so
     * this is a binary search.
     */
    #[must_use]
    pub fn first_visible_from(&self, entry: u64) -> usize {
        let (mut low, mut high) = (0, self.visible_len());
        while low < high {
            let middle = low + (high - low) / 2;
            if self.entry_at(middle).is_some_and(|e| e < entry) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// The visible entry after (`forward`) or before `entry`, if any.
    #[must_use]
    pub fn neighbor_entry(&self, entry: u64, forward: bool) -> Option<u64> {
        if forward {
            self.entry_at(self.first_visible_from(entry.saturating_add(1)))
        } else {
            self.entry_at(self.first_visible_from(entry).checked_sub(1)?)
        }
    }

    /// The visible rows of the entries from `low` to `high` (inclusive), oldest first.
    pub fn rows_of(&self, low: u64, high: u64) -> impl Iterator<Item = &Row> {
        (self.first_visible_from(low)..self.visible_len())
            .filter_map(|ix| self.visible(ix))
            .take_while(move |row| row.entry <= high)
    }

    /// The text of every visible row, one per line.
    #[must_use]
    pub fn visible_text(&self) -> String {
        let mut out = String::new();
        for seq in &self.visible {
            if let Some(row) = self.row(*seq) {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&row.text);
            }
        }
        out
    }

    /// The levels shown.
    #[must_use]
    pub fn levels(&self) -> Levels {
        self.levels
    }

    /// The text rows must contain.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    fn row(&self, seq: u64) -> Option<&Row> {
        let first = self.rows.front()?.seq;
        self.rows
            .get(usize::try_from(seq.checked_sub(first)?).ok()?)
    }

    /// Adds an entry.
    pub fn push(&mut self, line: LogLine) -> Pushed {
        let entry = self.next_entry;
        self.next_entry += 1;
        let first_new = self.rows.len();
        for (ix, (text, links)) in split(&line.text, &line.links).into_iter().enumerate() {
            self.rows.push_back(Row {
                seq: self.next_seq,
                entry,
                first: ix == 0,
                time: line.time,
                level: line.level,
                text,
                links,
            });
            self.next_seq += 1;
        }
        let mut added = 0;
        if self.levels.contains(line.level) && self.entry_matches(first_new..self.rows.len()) {
            self.visible
                .extend(self.rows.range(first_new..).map(|row| row.seq));
            added = self.rows.len() - first_new;
        }
        Pushed {
            added,
            removed: self.trim(),
        }
    }

    /**
     * Changes the capacity, dropping the oldest rows over it. Returns how
     * many visible rows that removed.
     */
    pub fn set_capacity(&mut self, capacity: usize) -> usize {
        self.capacity = capacity;
        self.trim()
    }

    /// Removes every row.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.visible.clear();
    }

    /// Shows only rows of `levels`.
    pub fn set_levels(&mut self, levels: Levels) {
        if self.levels != levels {
            self.levels = levels;
            self.refilter();
        }
    }

    /// Shows only entries with a row containing `query`, ignoring case.
    pub fn set_query(&mut self, query: &str) {
        if self.query != query {
            query.clone_into(&mut self.query);
            self.refilter();
        }
    }

    /// Drops rows over the capacity; returns how many of them were visible.
    fn trim(&mut self) -> usize {
        let over = self.rows.len().saturating_sub(self.capacity);
        self.rows.drain(..over);
        let first = self.rows.front().map_or(self.next_seq, |row| row.seq);
        let mut removed = 0;
        while self.visible.front().is_some_and(|seq| *seq < first) {
            self.visible.pop_front();
            removed += 1;
        }
        removed
    }

    /// Whether the rows at `range`, all of one entry, hold the query.
    fn entry_matches(&self, range: Range<usize>) -> bool {
        if self.query.is_empty() {
            return true;
        }
        let needle = self.query.to_lowercase();
        self.rows
            .range(range)
            .any(|row| row.text.to_lowercase().contains(&needle))
    }

    fn refilter(&mut self) {
        self.visible.clear();
        let mut start = 0;
        while start < self.rows.len() {
            let entry = self.rows[start].entry;
            let end = self
                .rows
                .range(start..)
                .position(|row| row.entry != entry)
                .map_or(self.rows.len(), |len| start + len);
            if self.levels.contains(self.rows[start].level) && self.entry_matches(start..end) {
                self.visible
                    .extend(self.rows.range(start..end).map(|row| row.seq));
            }
            start = end;
        }
    }
}

/// Splits `text` at line breaks into rows, each with its links cut and moved to the row's offsets.
fn split(text: &SharedString, links: &[LogLink]) -> Vec<(SharedString, Vec<LogLink>)> {
    let mut rows = Vec::new();
    let mut start = 0;
    for piece in text.split('\n') {
        let end = start + piece.len();
        let mut mine: Vec<LogLink> = links
            .iter()
            .filter_map(|link| {
                let from = link.range.start.max(start);
                let to = link.range.end.min(end);
                (from < to).then(|| LogLink {
                    range: from - start..to - start,
                    target: link.target.clone(),
                })
            })
            .collect();
        mine.sort_by_key(|link| link.range.start);
        rows.push((
            SharedString::from(piece.trim_end_matches('\r').to_owned()),
            mine,
        ));
        start = end + 1;
    }
    rows
}

/// A stretch of a row's text and the link it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// Bytes of the row's text.
    pub range: Range<usize>,
    /// Index into the row's links, or `None` for plain text.
    pub link: Option<usize>,
}

/**
 * Cuts `text` into plain and linked stretches covering all of it.
 * `links` must be sorted and not overlap, which [`LogLine::link`] keeps.
 */
#[must_use]
pub fn segments(text: &str, links: &[LogLink]) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut at = 0;
    for (ix, link) in links.iter().enumerate() {
        let range = link.range.start.max(at)..link.range.end.min(text.len());
        if range.start >= range.end
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
        {
            continue;
        }
        if at < range.start {
            out.push(Segment {
                range: at..range.start,
                link: None,
            });
        }
        at = range.end;
        out.push(Segment {
            range,
            link: Some(ix),
        });
    }
    if at < text.len() {
        out.push(Segment {
            range: at..text.len(),
            link: None,
        });
    }
    out
}

/**
 * The time of day of `unix_ms` as `HH:MM:SS`, in the zone `utc_offset`
 * seconds east of UTC.
 */
pub(super) fn format_clock(unix_ms: i64, utc_offset: i64) -> String {
    let secs = unix_ms
        .div_euclid(1000)
        .saturating_add(utc_offset)
        .rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}
