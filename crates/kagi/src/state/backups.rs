/*!
 * Backups on a schedule (`kagi_core::BackupBook`): a timer looks each minute for what is due,
 * so it catches up, once, on what fell due while Kagi was closed.
 */

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

use gpui::{App, AppContext as _, Context, Entity, Global};
use kagi_core::{
    BackupBook, BackupRun, BackupSchedule, ConnectionId, ConnectionProfile, Error, Profiles,
    backup_file_name, backup_refusal, backups_to_remove,
};
use ui::{Toast, ToastVariant};

use crate::{
    dev::demo,
    platform::storage,
    state::{connections::tool_runner, session::ToolRunner},
    windows::window_options,
};

/// How long after start the first look is: the app settles first.
const FIRST_LOOK: Duration = Duration::from_secs(30);
const EVERY: Duration = Duration::from_secs(60);

/// The schedules, their runs, and which are running now.
pub struct Backups {
    book: BackupBook,
    store: Store,
    running: HashSet<ConnectionId>,
    profiles: Entity<Profiles>,
}

enum Store {
    File(PathBuf),
    Memory,
    /// The file couldn't be read (why), so it is never overwritten.
    Unreadable(String),
}

struct Current(Entity<Backups>);

impl Global for Current {}

/// Loads the book and starts the timer; returns why the file couldn't be read, if so.
pub fn init(profiles: &Entity<Profiles>, cx: &mut App) -> Option<Error> {
    let (book, store, error) = if demo::enabled() {
        (BackupBook::default(), Store::Memory, None)
    } else {
        match storage::backups_path().and_then(|path| Ok((BackupBook::load(&path)?, path))) {
            Ok((book, path)) => (book, Store::File(path), None),
            Err(error) => (
                BackupBook::default(),
                Store::Unreadable(error.to_string()),
                Some(error),
            ),
        }
    };
    let backups = start(profiles, book, store, cx);
    if !demo::enabled() {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(FIRST_LOOK).await;
            loop {
                backups.update(cx, Backups::run_due);
                cx.background_executor().timer(EVERY).await;
            }
        })
        .detach();
    }
    error
}

fn start(
    profiles: &Entity<Profiles>,
    book: BackupBook,
    store: Store,
    cx: &mut App,
) -> Entity<Backups> {
    let backups = cx.new(|_| Backups {
        book,
        store,
        running: HashSet::new(),
        profiles: profiles.clone(),
    });
    cx.set_global(Current(backups.clone()));
    backups
}

/// The app's backups over `book`, in memory and without the timer.
#[cfg(feature = "snapshot")]
pub fn init_with(profiles: &Entity<Profiles>, book: BackupBook, cx: &mut App) {
    start(profiles, book, Store::Memory, cx);
}

/// The app's backups.
pub fn current(cx: &App) -> Option<Entity<Backups>> {
    cx.try_global::<Current>().map(|current| current.0.clone())
}

impl Backups {
    /// `connection`'s schedule, if it has one.
    pub fn schedule(&self, connection: &ConnectionId) -> Option<&BackupSchedule> {
        self.book.schedule(connection)
    }

    /// `connection`'s runs, newest first.
    pub fn runs(&self, connection: &ConnectionId) -> impl Iterator<Item = &BackupRun> {
        self.book.runs(connection)
    }

    /// Whether `connection`'s backup runs now.
    pub fn is_running(&self, connection: &ConnectionId) -> bool {
        self.running.contains(connection)
    }

    /// Gives `connection` `schedule` (none: no backups) and saves.
    pub fn set_schedule(
        &mut self,
        connection: &ConnectionId,
        schedule: Option<BackupSchedule>,
        cx: &mut Context<Self>,
    ) -> Result<(), Error> {
        self.book.set_schedule(connection, schedule);
        cx.notify();
        self.save()
    }

    fn save(&self) -> Result<(), Error> {
        match &self.store {
            Store::File(path) => self.book.save(path),
            Store::Memory => Ok(()),
            Store::Unreadable(why) => Err(Error::Storage(format!(
                "Backup schedules can't be kept, as their file couldn't be read: {why}"
            ))),
        }
    }

    /// Drops a deleted connection's schedule and log.
    pub fn forget(&mut self, connection: &ConnectionId, cx: &mut Context<Self>) {
        self.book.forget(connection);
        cx.notify();
        // A failure leaves a schedule whose connection is gone: never run.
        self.save().ok();
    }

    /**
     * One whose connection is missing from the profiles (whose file may not have been read) is
     * skipped, its schedule kept.
     */
    fn run_due(&mut self, cx: &mut Context<Self>) {
        let now = jiff::Zoned::now();
        let offset = i64::from(now.offset().seconds());
        let local = now.timestamp().as_second() + offset;
        let due: Vec<ConnectionId> = self
            .book
            .schedules()
            .filter(|(id, schedule)| {
                let last = self.book.last_run(id).map(|run| run.at + offset);
                schedule.every.is_due(last, local)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            self.run_now(&id, cx);
        }
    }

    /// Backs `connection` up now; whether it started (not while one runs, nor without a schedule).
    pub fn run_now(&mut self, connection: &ConnectionId, cx: &mut Context<Self>) -> bool {
        let profiles = self.profiles.read(cx);
        let (Some(profile), Some(schedule)) = (
            profiles.get(connection).cloned(),
            self.book.schedule(connection).cloned(),
        ) else {
            return false;
        };
        if self.running.contains(connection) {
            return false;
        }
        let runner = tool_runner(profile.clone(), profiles.secrets());
        let now = jiff::Zoned::now();
        let file = backup_file_name(&profile, &now.strftime("%Y%m%d-%H%M%S").to_string());
        let at = now.timestamp().as_second();
        self.running.insert(connection.clone());
        cx.notify();
        let work = {
            let file = file.clone();
            cx.background_executor()
                .spawn(async move { back_up(&profile, &runner, &schedule, &file) })
        };
        let connection = connection.clone();
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            this.update(cx, |this, cx| {
                this.running.remove(&connection);
                let (error, leftover) = match outcome {
                    Ok(leftover) => (None, leftover),
                    Err(error) => (Some(error.to_string()), None),
                };
                this.book.record(
                    &connection,
                    BackupRun {
                        at,
                        file,
                        error: error.clone(),
                    },
                );
                let saved = this.save();
                cx.notify();
                let name = this
                    .profiles
                    .read(cx)
                    .get(&connection)
                    .map_or_default(|profile| profile.name.clone());
                if let Some(error) = error {
                    say(&format!("The backup of {name} failed"), error, cx);
                } else if let Some(leftover) = leftover {
                    say(&format!("Older backups of {name} stay"), leftover, cx);
                } else if let Err(error) = saved {
                    say("The backup log couldn't be saved", error.to_string(), cx);
                }
            })
            .ok();
        })
        .detach();
        true
    }
}

/// Returns what couldn't be removed of the backups beyond the newest `schedule.keep`, if any.
fn back_up(
    profile: &ConnectionProfile,
    runner: &ToolRunner,
    schedule: &BackupSchedule,
    file: &str,
) -> Result<Option<String>, Error> {
    if let Some(why) = backup_refusal(profile) {
        return Err(Error::Query(why.into()));
    }
    let folder = Path::new(&schedule.folder);
    std::fs::create_dir_all(folder)
        .map_err(|error| Error::Storage(format!("Couldn't make {}: {error}", folder.display())))?;
    runner(
        &kagi_core::ToolTask::dump(kagi_core::DumpScope::Database),
        &folder.join(file),
        &mut |_| {},
        &AtomicBool::new(false),
    )?;
    // Only this connection's backups go, by their names; others stay.
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => return Ok(Some(format!("Couldn't list {}: {error}", folder.display()))),
    };
    let names: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    let stuck: Vec<String> = backups_to_remove(profile, &names, schedule.keep)
        .into_iter()
        .filter_map(|name| {
            std::fs::remove_file(folder.join(&name))
                .err()
                .map(|error| format!("{name}: {error}"))
        })
        .collect();
    Ok((!stuck.is_empty()).then(|| stuck.join("; ")))
}

fn say(title: &str, error: String, cx: &mut App) {
    window_options::toast_in_front(
        Toast::new(title.to_owned())
            .description(error)
            .variant(ToastVariant::Destructive),
        cx,
    );
}

#[cfg(test)]
mod tests {
    use kagi_core::{BackupEvery, ConnectionId, Engine, MemorySecrets, ProfileDraft};

    use super::*;

    #[test]
    fn a_backup_is_written_and_only_the_newest_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shop.db");
        seeded_file(&file);
        let mut draft = ProfileDraft::new(Engine::Sqlite);
        draft.host = file.to_string_lossy().into_owned();
        draft.name = "shop".into();
        let profile = draft.build(ConnectionId("shop".into())).unwrap();
        let folder = dir.path().join("backups");
        let schedule = BackupSchedule {
            every: BackupEvery::Daily { at: 120 },
            folder: folder.to_string_lossy().into_owned(),
            keep: 1,
        };
        let runner = tool_runner(
            profile.clone(),
            std::sync::Arc::new(MemorySecrets::default()),
        );
        let first = backup_file_name(&profile, "20261102-020000");
        let second = backup_file_name(&profile, "20261103-020000");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("notes.txt"), "mine").unwrap();
        assert_eq!(back_up(&profile, &runner, &schedule, &first).unwrap(), None);
        assert!(folder.join(&first).exists(), "the copy written");
        back_up(&profile, &runner, &schedule, &second).unwrap();
        assert!(folder.join(&second).exists());
        assert!(!folder.join(&first).exists(), "only the newest kept");
        assert!(folder.join("notes.txt").exists(), "other files stay");
    }

    fn seeded_file(path: &Path) {
        std::fs::write(path, b"").unwrap();
        let mut draft = ProfileDraft::new(Engine::Sqlite);
        draft.host = path.to_string_lossy().into_owned();
        let profile = draft.build(ConnectionId("seed".into())).unwrap();
        let mut session = kagi_drivers::driver_for(Engine::Sqlite)
            .unwrap()
            .connect(&profile, None)
            .unwrap();
        session
            .execute(&kagi_core::QueryRequest {
                text: "CREATE TABLE t (id INTEGER PRIMARY KEY)".into(),
                row_limit: None,
            })
            .unwrap();
    }
}
