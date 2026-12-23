/*!
 * The rules behind [`QueryHistory`](super::QueryHistory): searching,
 * grouping by day and the text shown for a run. No GPUI.
 */

use gpui::SharedString;

/// One run (or saved query) in the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    /// Identifies the entry; unique in a history.
    pub id: u64,
    /// The statement.
    pub sql: SharedString,
    /// A name given to a saved query.
    pub title: Option<SharedString>,
    /// When it ran, in Unix seconds.
    pub at: i64,
    /// How long it took.
    pub duration_ms: Option<u64>,
    /// How many rows it returned or changed.
    pub rows: Option<u64>,
    /// The error, if it failed.
    pub error: Option<SharedString>,
    /// Kept: survives clearing.
    pub favourite: bool,
    /// Free labels.
    pub tags: Vec<SharedString>,
}

impl HistoryEntry {
    /// An entry that ran at `at` (Unix seconds).
    #[must_use]
    pub fn new(id: u64, sql: impl Into<SharedString>, at: i64) -> Self {
        Self {
            id,
            sql: sql.into(),
            title: None,
            at,
            duration_ms: None,
            rows: None,
            error: None,
            favourite: false,
            tags: Vec::new(),
        }
    }

    /// Names the query.
    #[must_use]
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// How long it took.
    #[must_use]
    pub fn duration_ms(mut self, ms: u64) -> Self {
        self.duration_ms = Some(ms);
        self
    }

    /// How many rows it returned.
    #[must_use]
    pub fn rows(mut self, rows: u64) -> Self {
        self.rows = Some(rows);
        self
    }

    /// Marks it as failed.
    #[must_use]
    pub fn error(mut self, error: impl Into<SharedString>) -> Self {
        self.error = Some(error.into());
        self
    }

    /// Marks it as kept.
    #[must_use]
    pub fn favourite(mut self, favourite: bool) -> Self {
        self.favourite = favourite;
        self
    }

    /// Adds a label.
    #[must_use]
    pub fn tag(mut self, tag: impl Into<SharedString>) -> Self {
        self.tags.push(tag.into());
        self
    }

    /// The first line with text in the statement, trimmed: what a row shows.
    #[must_use]
    pub fn first_line(&self) -> &str {
        self.sql
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("")
    }
}

/// What narrows the history.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    /**
     * Words that must all appear (any case) in the statement, title or a
     * tag.
     */
    pub text: String,
    /// Only favourites.
    pub favourites: bool,
}

impl HistoryFilter {
    /// Whether `entry` passes.
    #[must_use]
    pub fn matches(&self, entry: &HistoryEntry) -> bool {
        if self.favourites && !entry.favourite {
            return false;
        }
        self.text.split_whitespace().all(|word| {
            contains_ci(&entry.sql, word)
                || entry.title.as_ref().is_some_and(|t| contains_ci(t, word))
                || entry.tags.iter().any(|t| contains_ci(t, word))
        })
    }
}

/// Case-insensitive (ASCII) substring test without allocating.
fn contains_ci(haystack: &str, needle: &str) -> bool {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    n.is_empty() || h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// How long ago, as a heading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    /// Today.
    Today,
    /// Yesterday.
    Yesterday,
    /// The days before, up to a week.
    LastWeek,
    /// Earlier.
    Older,
}

impl Bucket {
    /// The heading text.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::LastWeek => "Last 7 days",
            Self::Older => "Older",
        }
    }
}

/**
 * The bucket of a time, with "today" being the day of `now` in the zone
 * `utc_offset` seconds east of UTC. A time in the future is today.
 */
#[must_use]
pub fn bucket(at: i64, now: i64, utc_offset: i64) -> Bucket {
    let day = |secs: i64| secs.saturating_add(utc_offset).div_euclid(86_400);
    match day(now).saturating_sub(day(at)) {
        ..=0 => Bucket::Today,
        1 => Bucket::Yesterday,
        2..=6 => Bucket::LastWeek,
        _ => Bucket::Older,
    }
}

/// A line of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// A heading with how many entries follow it.
    Heading(Bucket, usize),
    /// The entry at this index.
    Entry(usize),
}

/**
 * The visible lines: entries passing `filter`, newest first (equal times
 * by id, newest id first), under a heading for each bucket that has some.
 */
#[must_use]
pub fn lines(
    entries: &[HistoryEntry],
    filter: &HistoryFilter,
    now: i64,
    utc_offset: i64,
) -> Vec<Line> {
    let mut shown: Vec<usize> = (0..entries.len())
        .filter(|ix| filter.matches(&entries[*ix]))
        .collect();
    shown.sort_by(|a, b| {
        let (a, b) = (&entries[*a], &entries[*b]);
        b.at.cmp(&a.at).then(b.id.cmp(&a.id))
    });
    let mut out = Vec::with_capacity(shown.len() + 4);
    let mut current: Option<(Bucket, usize)> = None;
    for ix in shown {
        let b = bucket(entries[ix].at, now, utc_offset);
        if current.map(|(c, _)| c) != Some(b) {
            current = Some((b, out.len()));
            out.push(Line::Heading(b, 0));
        }
        if let Some((_, at)) = current
            && let Line::Heading(_, count) = &mut out[at]
        {
            *count += 1;
        }
        out.push(Line::Entry(ix));
    }
    out
}

/// A duration as `12 ms`, `1.2 s` or `2 m 03 s`.
#[must_use]
pub fn duration_text(ms: u64) -> String {
    match ms {
        0..=999 => format!("{ms} ms"),
        1000..=59_999 => format!("{:.1} s", ms as f64 / 1000.),
        _ => format!("{} m {:02} s", ms / 60_000, ms / 1000 % 60),
    }
}

/**
 * When a run happened: the time today, `yesterday HH:MM`, otherwise the
 * date and time.
 */
#[must_use]
pub fn time_text(at: i64, now: i64, utc_offset: i64) -> String {
    let local = at.saturating_add(utc_offset);
    let of_day = local.rem_euclid(86_400);
    let clock = format!("{:02}:{:02}", of_day / 3600, of_day % 3600 / 60);
    match bucket(at, now, utc_offset) {
        Bucket::Today => clock,
        Bucket::Yesterday => format!("yesterday {clock}"),
        // Past the years jiff can write, the clock alone.
        _ => jiff::Timestamp::from_second(local).map_or_else(
            |_| clock.clone(),
            |time| format!("{} {clock}", time.strftime("%Y-%m-%d")),
        ),
    }
}

/// The index of the entry with `id`.
#[must_use]
pub fn position(entries: &[HistoryEntry], id: u64) -> Option<usize> {
    entries.iter().position(|e| e.id == id)
}

#[cfg(test)]
mod tests;
