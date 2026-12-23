/*!
 * Backups on a schedule: a connection's dump run while the app runs, into a folder that keeps the newest few.
 *
 * Times are local seconds (Unix seconds plus the local offset), so the rules need no clock or time zone.
 */

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{ConnectionId, ConnectionProfile, DumpJob, Engine, Error, Result, dump_file_name};

const FORMAT_VERSION: u32 = 1;
/// The runs kept in the log, per connection.
pub const BACKUP_RUNS_KEPT: usize = 20;
/// The most copies a schedule keeps.
pub const MAX_BACKUPS_KEPT: u32 = 365;
const DAY: i64 = 24 * 60 * 60;
const WEEK: i64 = 7 * DAY;

/// How often a backup runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum BackupEvery {
    /// Every `hours` hours (1–168) after the last run.
    Hours {
        /// Hours between runs.
        hours: u32,
    },
    /// Each day at `at` minutes past midnight.
    Daily {
        /// Minutes past midnight, local time.
        at: u16,
    },
    /// Each week on `day` (0 Monday … 6 Sunday) at `at`.
    Weekly {
        /// The weekday, 0 for Monday.
        day: u8,
        /// Minutes past midnight, local time.
        at: u16,
    },
}

impl BackupEvery {
    /// Whether a backup last run at `last` (local seconds; `None` never ran, so due at once) is due at `now`.
    #[must_use]
    pub fn is_due(self, last: Option<i64>, now: i64) -> bool {
        let Some(last) = last else {
            return true;
        };
        match self {
            Self::Hours { hours } => now - last >= i64::from(hours.clamp(1, 168)) * 3600,
            Self::Daily { at } => last < latest_slot(DAY, minutes(at), now),
            // Day 0 of the Unix epoch was a Thursday: Monday is 4 days on.
            Self::Weekly { day, at } => {
                last < latest_slot(WEEK, (i64::from(day.min(6)) + 4) * DAY + minutes(at), now)
            }
        }
    }

    /// "Every 6 hours", "Daily at 02:30", "Weekly on Monday at 02:30".
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Hours { hours } => match hours.clamp(1, 168) {
                1 => "Every hour".into(),
                hours => format!("Every {hours} hours"),
            },
            Self::Daily { at } => format!("Daily at {}", clock(at)),
            Self::Weekly { day, at } => {
                format!("Weekly on {} at {}", weekday_name(day), clock(at))
            }
        }
    }
}

/// The latest time at or before `now` that is `offset` into a `period`.
fn latest_slot(period: i64, offset: i64, now: i64) -> i64 {
    let slot = now.div_euclid(period) * period + offset.rem_euclid(period);
    if slot > now { slot - period } else { slot }
}

fn minutes(at: u16) -> i64 {
    i64::from(at.min(24 * 60 - 1)) * 60
}

#[must_use]
fn clock(at: u16) -> String {
    let at = at.min(24 * 60 - 1);
    format!("{:02}:{:02}", at / 60, at % 60)
}

#[must_use]
fn parse_clock(text: &str) -> Option<u16> {
    let (hours, mins) = text.trim().split_once(':')?;
    let (hours, mins): (u16, u16) = (hours.parse().ok()?, mins.parse().ok()?);
    (hours < 24 && mins < 60 && text.trim().len() <= 5).then_some(hours * 60 + mins)
}

/// The weekdays' names, Monday first.
pub const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

fn weekday_name(day: u8) -> &'static str {
    WEEKDAYS.get(usize::from(day)).copied().unwrap_or("Monday")
}

/// A connection's backups: how often, into which folder, how many kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSchedule {
    /// How often.
    pub every: BackupEvery,
    /// The folder the files go in.
    pub folder: String,
    /// How many of the newest are kept; older ones are removed.
    pub keep: u32,
}

/// How often, as the backups dialog picks it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BackupKind {
    /// No backups.
    #[default]
    Off,
    /// Every few hours.
    Hours,
    /// Each day.
    Daily,
    /// Each week.
    Weekly,
}

impl BackupKind {
    /// Every kind, in the order the dialog offers them.
    pub const ALL: [Self; 4] = [Self::Off, Self::Hours, Self::Daily, Self::Weekly];

    /// Its name in the dialog.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Hours => "Every few hours",
            Self::Daily => "Daily",
            Self::Weekly => "Weekly",
        }
    }
}

/// A schedule as the backups dialog holds it, typed text and all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupDraft {
    /// How often.
    pub kind: BackupKind,
    /// The hours between runs, as typed.
    pub hours: String,
    /// The time of day, `02:30`.
    pub time: String,
    /// The weekday, 0 for Monday.
    pub day: u8,
    /// The folder.
    pub folder: String,
    /// How many to keep, as typed.
    pub keep: String,
}

impl BackupDraft {
    /// The draft of `schedule`, or of a new one: daily at 02:00, 7 kept.
    #[must_use]
    pub fn of(schedule: Option<&BackupSchedule>) -> Self {
        let mut draft = Self {
            kind: BackupKind::Off,
            hours: "6".into(),
            time: "02:00".into(),
            day: 0,
            folder: String::new(),
            keep: "7".into(),
        };
        let Some(schedule) = schedule else {
            return draft;
        };
        draft.folder.clone_from(&schedule.folder);
        draft.keep = schedule.keep.to_string();
        match schedule.every {
            BackupEvery::Hours { hours } => {
                draft.kind = BackupKind::Hours;
                draft.hours = hours.to_string();
            }
            BackupEvery::Daily { at } => {
                draft.kind = BackupKind::Daily;
                draft.time = clock(at);
            }
            BackupEvery::Weekly { day, at } => {
                draft.kind = BackupKind::Weekly;
                draft.day = day.min(6);
                draft.time = clock(at);
            }
        }
        draft
    }

    /**
     * The schedule, none when Off.
     *
     * # Errors
     * What is wrong with a field, to say under the form.
     */
    pub fn build(&self) -> Result<Option<BackupSchedule>, &'static str> {
        let every = match self.kind {
            BackupKind::Off => return Ok(None),
            BackupKind::Hours => BackupEvery::Hours {
                hours: self
                    .hours
                    .trim()
                    .parse()
                    .ok()
                    .filter(|hours| (1..=168).contains(hours))
                    .ok_or("Back up every 1 to 168 hours")?,
            },
            BackupKind::Daily => BackupEvery::Daily {
                at: parse_clock(&self.time).ok_or("Write the time as 02:30")?,
            },
            BackupKind::Weekly => BackupEvery::Weekly {
                day: self.day.min(6),
                at: parse_clock(&self.time).ok_or("Write the time as 02:30")?,
            },
        };
        let folder = self.folder.trim();
        if folder.is_empty() {
            return Err("Choose the folder the backups go in");
        }
        if !Path::new(folder).is_absolute() {
            return Err("Give the folder's full path");
        }
        let keep = self
            .keep
            .trim()
            .parse()
            .ok()
            .filter(|keep| (1..=MAX_BACKUPS_KEPT).contains(keep))
            .ok_or("Keep 1 to 365 backups")?;
        Ok(Some(BackupSchedule {
            every,
            folder: folder.to_owned(),
            keep,
        }))
    }
}

/// One backup's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupRun {
    /// When it started, in Unix seconds.
    pub at: i64,
    /// The file (or DuckDB's folder) written, by name.
    pub file: String,
    /// Why it failed; none when it was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Why `profile` can't be backed up on a schedule, if it can't.
#[must_use]
pub fn backup_refusal(profile: &ConnectionProfile) -> Option<&'static str> {
    if profile.engine == Engine::Duckdb {
        return Some("DuckDB files are dumped from their open tab: use Dump the database");
    }
    (!crate::offers(profile, DumpJob::Dump))
        .then_some("This kind of database isn't dumped by Kagi, so it can't be backed up here")
}

/// The name of `profile`'s backup taken at `stamp` (`20261103-021500`), tagged by connection so two of one database name keep apart.
#[must_use]
pub fn backup_file_name(profile: &ConnectionProfile, stamp: &str) -> String {
    dump_file_name(profile, &format!("{}{stamp}", marker(&profile.id)))
}

/// `backup-1a2b3c4d-`, whatever the connection's name was when the backup was taken.
fn marker(connection: &ConnectionId) -> String {
    let tag: String = connection
        .0
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(8)
        .collect();
    format!("backup-{}-", if tag.is_empty() { "x" } else { &tag })
}

/// `profile`'s backups among `names` beyond the newest `keep`, found by its tag, so a rename leaves none behind.
#[must_use]
pub fn backups_to_remove(profile: &ConnectionProfile, names: &[String], keep: u32) -> Vec<String> {
    let template = backup_file_name(profile, "\0");
    let Some((_, extension)) = template.split_once('\0') else {
        return Vec::new();
    };
    let marker = marker(&profile.id);
    let stamp_of = |name: &str| {
        let rest = name.strip_suffix(extension)?;
        let at = rest.len().checked_sub(STAMP_LENGTH)?;
        let (head, stamp) = (rest.get(..at)?, rest.get(at..)?);
        (head.ends_with(&marker) && is_stamp(stamp)).then(|| stamp.to_owned())
    };
    let mut ours: Vec<(String, &String)> = names
        .iter()
        .filter_map(|name| Some((stamp_of(name)?, name)))
        .collect();
    // Stamps sort as times do: newest first.
    ours.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    ours.into_iter()
        .skip(usize::try_from(keep.max(1)).unwrap_or(usize::MAX))
        .map(|(_, name)| name.clone())
        .collect()
}

const STAMP_LENGTH: usize = 15;

/// `20261103-021500`.
fn is_stamp(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == STAMP_LENGTH
        && bytes.iter().enumerate().all(|(at, byte)| {
            if at == 8 {
                *byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

/// Every connection's schedule and the log of their runs, as `backups.toml` holds them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupBook {
    #[serde(default)]
    schedule: Vec<ScheduleEntry>,
    #[serde(default)]
    run: Vec<RunEntry>,
}

#[derive(Deserialize)]
struct BookFile {
    version: u32,
    #[serde(flatten)]
    book: BackupBook,
}

#[derive(Serialize)]
struct SavedBook<'a> {
    version: u32,
    #[serde(flatten)]
    book: &'a BackupBook,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ScheduleEntry {
    connection: ConnectionId,
    #[serde(flatten)]
    schedule: BackupSchedule,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RunEntry {
    connection: ConnectionId,
    #[serde(flatten)]
    run: BackupRun,
}

impl BackupBook {
    /**
     * The book in `path`; empty where there is none yet.
     *
     * # Errors
     * [`Error::Storage`] for a file that can't be read, or one a newer version wrote.
     */
    pub fn load(path: &Path) -> Result<Self> {
        let Some(file) = crate::app::toml_file::read::<BookFile>(path)? else {
            return Ok(Self::default());
        };
        if file.version > FORMAT_VERSION {
            return Err(Error::Storage(format!(
                "{} was written by a newer Kagi (format {})",
                path.display(),
                file.version
            )));
        }
        Ok(file.book)
    }

    /**
     * Writes the book to `path`.
     *
     * # Errors
     * [`Error::Storage`] if it can't be written.
     */
    pub fn save(&self, path: &Path) -> Result<()> {
        crate::app::toml_file::write(
            path,
            &SavedBook {
                version: FORMAT_VERSION,
                book: self,
            },
        )
    }

    /// `connection`'s schedule, if it has one.
    #[must_use]
    pub fn schedule(&self, connection: &ConnectionId) -> Option<&BackupSchedule> {
        self.schedule
            .iter()
            .find(|entry| entry.connection == *connection)
            .map(|entry| &entry.schedule)
    }

    /// Every schedule, by connection.
    pub fn schedules(&self) -> impl Iterator<Item = (&ConnectionId, &BackupSchedule)> {
        self.schedule
            .iter()
            .map(|entry| (&entry.connection, &entry.schedule))
    }

    /// Gives `connection` `schedule`, or none; its log stays until [`Self::forget`].
    pub fn set_schedule(&mut self, connection: &ConnectionId, schedule: Option<BackupSchedule>) {
        self.schedule
            .retain(|entry| entry.connection != *connection);
        if let Some(mut schedule) = schedule {
            schedule.keep = schedule.keep.clamp(1, MAX_BACKUPS_KEPT);
            self.schedule.push(ScheduleEntry {
                connection: connection.clone(),
                schedule,
            });
        }
    }

    /// Notes `run` of `connection`'s, keeping its last [`BACKUP_RUNS_KEPT`].
    pub fn record(&mut self, connection: &ConnectionId, run: BackupRun) {
        self.run.push(RunEntry {
            connection: connection.clone(),
            run,
        });
        let theirs = self.runs(connection).count();
        let mut excess = theirs.saturating_sub(BACKUP_RUNS_KEPT);
        // The oldest come first.
        self.run.retain(|entry| {
            let drop = excess > 0 && entry.connection == *connection;
            excess -= usize::from(drop);
            !drop
        });
    }

    /// `connection`'s runs, newest first.
    pub fn runs(&self, connection: &ConnectionId) -> impl Iterator<Item = &BackupRun> {
        self.run
            .iter()
            .rev()
            .filter(move |entry| entry.connection == *connection)
            .map(|entry| &entry.run)
    }

    /// `connection`'s last run, if any.
    #[must_use]
    pub fn last_run(&self, connection: &ConnectionId) -> Option<&BackupRun> {
        self.runs(connection).next()
    }

    /// Drops a deleted connection's schedule and log.
    pub fn forget(&mut self, connection: &ConnectionId) {
        self.schedule
            .retain(|entry| entry.connection != *connection);
        self.run.retain(|entry| entry.connection != *connection);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = if cfg!(windows) {
        r"C:\backups"
    } else {
        "/backups"
    };

    fn monday(hh: i64, mm: i64) -> i64 {
        // 2026-11-02 is day 20_759 of the Unix epoch.
        20_759 * DAY + hh * 3600 + mm * 60
    }

    #[test]
    fn a_daily_backup_is_due_once_its_time_passed() {
        let daily = BackupEvery::Daily { at: 2 * 60 };
        assert!(daily.is_due(None, monday(1, 0)), "never ran: at once");
        let yesterday = monday(2, 0) - DAY;
        assert!(!daily.is_due(Some(yesterday), monday(1, 0)));
        assert!(daily.is_due(Some(yesterday), monday(2, 0)));
        assert!(
            !daily.is_due(Some(monday(2, 1)), monday(23, 0)),
            "ran today"
        );
        assert!(daily.is_due(Some(yesterday), monday(9, 0)));
    }

    #[test]
    fn weekly_and_hourly_backups() {
        let weekly = BackupEvery::Weekly { day: 0, at: 3 * 60 };
        let last_week = monday(3, 0) - WEEK;
        assert!(!weekly.is_due(Some(last_week), monday(2, 59)));
        assert!(weekly.is_due(Some(last_week), monday(3, 0)));
        let friday = BackupEvery::Weekly { day: 4, at: 0 };
        assert!(
            friday.is_due(Some(monday(0, 0) - 3 * DAY - 1), monday(0, 0)),
            "last Friday's midnight came after it"
        );
        let hours = BackupEvery::Hours { hours: 6 };
        assert!(!hours.is_due(Some(monday(0, 0)), monday(5, 59)));
        assert!(hours.is_due(Some(monday(0, 0)), monday(6, 0)));
        assert_eq!(hours.label(), "Every 6 hours");
        assert_eq!(weekly.label(), "Weekly on Monday at 03:00");
    }

    #[test]
    fn clock_times_read_and_write() {
        assert_eq!(parse_clock("2:30"), Some(150));
        assert_eq!(parse_clock(" 23:59 "), Some(1439));
        assert_eq!(parse_clock("24:00"), None);
        assert_eq!(parse_clock("noon"), None);
        assert_eq!(clock(150), "02:30");
    }

    fn profile(engine: Engine) -> ConnectionProfile {
        let mut profile = crate::connections::draft::ProfileDraft::new(engine);
        profile.host = if engine.is_file_based() {
            "/tmp/a.db".into()
        } else {
            "db".into()
        };
        profile.port = "5432".into();
        profile.username = "u".into();
        profile.database = "shop".into();
        profile.build(ConnectionId("c".into())).unwrap()
    }

    #[test]
    fn old_backups_go_others_files_stay() {
        let profile = profile(Engine::Postgres);
        assert_eq!(
            backup_file_name(&profile, "20261103-021500"),
            "shop-backup-c-20261103-021500.dump"
        );
        let names: Vec<String> = [
            "shop-backup-c-20261101-020000.dump",
            "shop-backup-c-20261103-020000.dump",
            "old-name-backup-c-20261102-020000.dump",
            "shop-20261101.dump",
            "shop-backup-c-notes.dump",
            "shop-backup-d-20261001-020000.dump",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            backups_to_remove(&profile, &names, 2),
            ["shop-backup-c-20261101-020000.dump"]
        );
        assert_eq!(backups_to_remove(&profile, &names, 5), Vec::<String>::new());
    }

    #[test]
    fn the_dialogs_draft_reads_back_its_schedule() {
        let schedule = BackupSchedule {
            every: BackupEvery::Weekly { day: 2, at: 90 },
            folder: FOLDER.into(),
            keep: 4,
        };
        let draft = BackupDraft::of(Some(&schedule));
        assert_eq!(
            (draft.kind, draft.time.as_str()),
            (BackupKind::Weekly, "01:30")
        );
        assert_eq!(draft.build(), Ok(Some(schedule)));
        let mut off = BackupDraft::of(None);
        assert_eq!(off.build(), Ok(None));
        off.kind = BackupKind::Daily;
        assert!(off.build().unwrap_err().contains("folder"));
        off.folder = "backups".into();
        assert!(off.build().unwrap_err().contains("full path"));
        off.folder = FOLDER.into();
        off.time = "25:00".into();
        assert!(off.build().unwrap_err().contains("time"));
        off.time = "2:00".into();
        off.keep = "0".into();
        assert!(off.build().unwrap_err().contains("Keep"));
        off.kind = BackupKind::Hours;
        off.keep = "3".into();
        off.hours = "200".into();
        assert!(off.build().unwrap_err().contains("hours"));
    }

    #[test]
    fn what_can_be_backed_up() {
        assert_eq!(backup_refusal(&profile(Engine::Postgres)), None);
        assert!(backup_refusal(&profile(Engine::Duckdb)).is_some());
        assert_eq!(backup_refusal(&profile(Engine::Sqlite)), None);
        assert!(backup_refusal(&profile(Engine::Redis)).is_some());
    }

    #[test]
    fn the_book_keeps_schedules_and_recent_runs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("backups.toml");
        let (a, b) = (ConnectionId("a".into()), ConnectionId("b".into()));
        let mut book = BackupBook::default();
        book.set_schedule(
            &a,
            Some(BackupSchedule {
                every: BackupEvery::Daily { at: 120 },
                folder: "/backups".into(),
                keep: 0,
            }),
        );
        for at in 0..BACKUP_RUNS_KEPT + 3 {
            let at = i64::try_from(at).unwrap();
            book.record(
                &a,
                BackupRun {
                    at,
                    file: format!("a{at}"),
                    error: None,
                },
            );
        }
        book.record(
            &b,
            BackupRun {
                at: 7,
                file: "b".into(),
                error: Some("pg_dump wasn't found".into()),
            },
        );
        assert_eq!(book.schedule(&a).map(|s| s.keep), Some(1), "at least one");
        assert_eq!(book.runs(&a).count(), BACKUP_RUNS_KEPT);
        assert_eq!(book.last_run(&a).map(|run| run.file.as_str()), Some("a22"));
        book.save(&path).unwrap();
        let back = BackupBook::load(&path).unwrap();
        assert_eq!(back, book);
        let mut gone = back;
        gone.forget(&a);
        assert!(gone.schedule(&a).is_none() && gone.last_run(&a).is_none());
        assert_eq!(gone.runs(&b).count(), 1);
        assert_eq!(
            BackupBook::load(&dir.path().join("none.toml")).unwrap(),
            BackupBook::default()
        );
    }
}
