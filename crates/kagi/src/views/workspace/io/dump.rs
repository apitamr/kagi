/*!
 * Dumping the database to a file and restoring it from one, through its engine's
 * tools (`kagi_core::tool_run`), shown in a dialog. Closing the dialog stops it.
 */

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use futures::StreamExt as _;
use gpui::{
    App, Context, Entity, IntoElement, PathPromptOptions, Render, SharedString, Task, Window, div,
    prelude::*, px,
};
use kagi_core::{
    ConnectionProfile, DumpJob, DumpScope, Engine, Error, RestoreFormat, SafeMode, ToolReport,
    ToolRun, ToolTask, dump_file_name, is_downloadable, offers, tool_run,
};
use ui::prelude::*;

use crate::views::workspace::{
    Workspace,
    ddl::{Question, Warning, confirm_choice},
};
use crate::{
    platform::mongo_tools::Step,
    state::session::{LiveSession, READ_ONLY, ToolRunner},
};

const REPLACE: &str = "Replace collections";
const WIDTH: f32 = 640.;
const OUTPUT_HEIGHT: f32 = 260.;
const BATCH: usize = 1000;

impl Workspace {
    /// Asks where to dump the database, then dumps it there.
    pub(in crate::views::workspace) fn start_dump(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(runner) = self.tool_runner(DumpJob::Dump, window, cx) else {
            return;
        };
        let today = jiff::Zoned::now().strftime("%Y-%m-%d").to_string();
        let name = dump_file_name(&self.profile, &today);
        let dir = super::save_as::save_dir();
        let chosen = cx.prompt_for_new_path(&dir, Some(&name));
        let label = self.profile.name.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            cx.update(|window, cx| {
                show(
                    ToolTask::dump(DumpScope::Database),
                    path,
                    runner,
                    &label,
                    window,
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    /// Asks where to dump the MongoDB `collection`, then dumps it there alone.
    pub(crate) fn start_collection_dump(
        &mut self,
        collection: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(runner) = self.tool_runner(DumpJob::Dump, window, cx) else {
            return;
        };
        let today = jiff::Zoned::now().strftime("%Y-%m-%d").to_string();
        let name = dump_file_name(&self.profile, &format!("{collection}-{today}"));
        let dir = super::save_as::save_dir();
        let chosen = cx.prompt_for_new_path(&dir, Some(&name));
        let label = self.profile.name.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            cx.update(|window, cx| {
                show(
                    ToolTask::dump(DumpScope::Collection(collection)),
                    path,
                    runner,
                    &label,
                    window,
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    /**
     * Asks for a dump file and to agree, then restores it; refused on a
     * read-only connection, as the tools don't go through the session.
     */
    pub(in crate::views::workspace) fn start_restore(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.refuses_changes() {
            window.push_toast(
                cx,
                Toast::new("Nothing was restored").description(READ_ONLY),
            );
            return;
        }
        let mode = self.session.safe_mode();
        let replaces = self.profile.engine.restore_replaces();
        let Some(runner) = self.tool_runner(DumpJob::Restore, window, cx) else {
            return;
        };
        // DuckDB's dump is a folder.
        let folder = self.profile.engine == Engine::Duckdb;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some("Restore".into()),
        });
        let label = self.profile.name.clone();
        let database = self
            .profile
            .database
            .clone()
            .unwrap_or_else(|| label.clone());
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            cx.update(|window, cx| {
                let file = file_name(&path);
                let question = restore_question(mode, &file, &database, replaces);
                confirm_choice(
                    question,
                    replaces.then_some(REPLACE),
                    move |choice, window, cx| {
                        let task = ToolTask::restore(choice == 1);
                        show(task, path, runner, &label, window, cx);
                    },
                    window,
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    /// Whether `job` can run here: the engine offers it and the session has its tools.
    pub(crate) fn dumps(&self, job: DumpJob) -> bool {
        offers(&self.profile, job) && (self.is_local_file() || self.session.tools().is_some())
    }

    /// Whether the open session dumps it itself; one on a server is copied over ssh.
    fn is_local_file(&self) -> bool {
        self.profile.engine.is_file_based() && self.profile.file_server().is_none()
    }

    fn tool_runner(&self, job: DumpJob, window: &mut Window, cx: &mut App) -> Option<ToolRunner> {
        let runner = if !self.dumps(job) {
            None
        } else if self.is_local_file() {
            Some(file_runner(self.profile.clone(), self.session.clone()))
        } else {
            self.session.tools()
        };
        if runner.is_none() {
            window.push_toast(
                cx,
                Toast::new(match job {
                    DumpJob::Dump => "This database can't be dumped here",
                    DumpJob::Restore => "This database can't be restored here",
                }),
            );
        }
        runner
    }
}

/// What a snapshot of the progress dialog shows.
#[cfg(feature = "snapshot")]
#[derive(Debug, Clone, Copy)]
pub enum Preview {
    /// A stand-in for `pg_dump` at work.
    Dumping,
    /// A `mongodump` that isn't installed, its download offered.
    Missing,
    /// MongoDB's tools downloading, part of the way.
    Downloading,
}

/// The progress dialog as `look` says, for the snapshots.
#[cfg(feature = "snapshot")]
pub fn preview(look: Preview, window: &mut Window, cx: &mut App) {
    let runner: ToolRunner = Arc::new(move |_, _, on_line, _| {
        if matches!(look, Preview::Missing) {
            return Err(Error::ToolMissing {
                program: "mongodump".into(),
            });
        }
        for line in [
            "pg_dump: last built-in OID is 16383",
            "pg_dump: reading extensions",
            "pg_dump: reading schemas",
            "pg_dump: reading user-defined tables",
            "pg_dump: dumping contents of table \"public.users\"",
            "pg_dump: dumping contents of table \"public.orders\"",
            "pg_dump: warning: there are circular foreign-key constraints on this table: \
             orders. You might not be able to restore the dump without using \
             --disable-triggers or temporarily dropping the constraints.",
        ] {
            on_line(line.to_owned());
        }
        Ok(ToolReport::default())
    });
    let progress = show(
        ToolTask::dump(DumpScope::Database),
        PathBuf::from("shop-2026-10-10.dump"),
        runner,
        "shop",
        window,
        cx,
    );
    if matches!(look, Preview::Downloading) {
        progress.update(cx, |progress, cx| {
            // The stand-in's run dropped, so its end never shows.
            progress.running = Task::ready(());
            progress.console.update(cx, |console, cx| {
                for line in [
                    "Looking up MongoDB's newest database tools",
                    "Downloading MongoDB's database tools 100.20.1 (77.1 MB)",
                ] {
                    console.push(LogLine::new(LogLevel::Info, line.to_owned()), cx);
                }
            });
            progress.status = Status::Downloading(31 << 20, Some(80_808_131));
        });
    }
}

/**
 * Through the open connection: DuckDB opens a file once a process, and a SQLite
 * copy replaces the file chosen (which `VACUUM INTO` won't do itself).
 */
fn file_runner(profile: ConnectionProfile, session: LiveSession) -> ToolRunner {
    Arc::new(move |task, path, on_line, _| {
        let job = task.job;
        let ToolRun::Statements(statements) =
            tool_run(&profile, None, job, path, None, RestoreFormat::Custom)?
        else {
            return Err(Error::Query(
                "A file database runs its own statements".into(),
            ));
        };
        if job == DumpJob::Dump && path.is_file() {
            std::fs::remove_file(path)
                .map_err(|error| Error::Query(format!("Could not replace the file: {error}")))?;
        }
        for statement in &statements {
            on_line(statement.clone());
        }
        session.run_blocking(&statements)?;
        Ok(ToolReport::default())
    })
}

fn show(
    task: ToolTask,
    path: PathBuf,
    runner: ToolRunner,
    label: &str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<DumpProgress> {
    let file = file_name(&path);
    let title: SharedString = match (task.job, &task.scope) {
        (DumpJob::Dump, DumpScope::Collection(collection)) => {
            format!("Dumping {collection} to {file}")
        }
        (DumpJob::Dump, DumpScope::Database) => format!("Dumping {label} to {file}"),
        (DumpJob::Restore, _) if task.replace => {
            format!("Restoring {file} into {label}, replacing its collections")
        }
        (DumpJob::Restore, _) => format!("Restoring {file} into {label}"),
    }
    .into();
    let progress = cx.new(|cx| DumpProgress::start(task, path, &runner, window, cx));
    let shown = progress.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(title.clone())
            .width(px(WIDTH))
            .child(shown.clone())
    });
    progress
}

fn documents(count: u64) -> String {
    let noun = if count == 1 { "document" } else { "documents" };
    format!("{} {noun}", kagi_core::grouped(count))
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

enum Status {
    Running,
    Done,
    Failed(SharedString),
    /// A program Kagi can download isn't installed.
    Missing(String),
    /// Downloading it: bytes so far, of the whole where known.
    Downloading(u64, Option<u64>),
    Cancelled,
}

/// Always asked, as a restore can't be undone; as the safe mode's question where it asks.
fn restore_question(mode: SafeMode, file: &str, database: &str, replaces: bool) -> Question {
    Question {
        warning: if mode.asks() {
            Warning::SafeMode(mode)
        } else {
            Warning::Review
        },
        title: format!("Restore {file} into {database}?").into(),
        description: if replaces {
            "Restore adds what the file holds; a document whose _id is already here stays as \
             it is and counts as failed. Replace collections drops each collection the file \
             holds first, so it comes back as the file has it. Other collections are left as \
             they are."
        } else {
            "What the file holds is created in this database; objects it already has may \
             clash, and the rest is left as it is."
        }
        .into(),
        sql: None,
        action: "Restore",
        destructive: true,
    }
}

/// A dump or restore under way: the tool's output and how it ended.
pub struct DumpProgress {
    task: ToolTask,
    path: PathBuf,
    runner: ToolRunner,
    console: Entity<Console>,
    status: Status,
    /// Documents restored and failed, as the run reported.
    restored: Option<(u64, u64)>,
    cancel: Arc<AtomicBool>,
    /// Replaced by the next run, which drops it.
    running: Task<()>,
}

impl DumpProgress {
    fn start(
        task: ToolTask,
        path: PathBuf,
        runner: &ToolRunner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let console = cx.new(|cx| {
            Console::new(window, cx)
                .command_line(false)
                .toolbar(false)
                // The tool's own lines: no times, all of one level.
                .columns(false)
                .empty_text("Starting\u{2026}")
        });
        let mut progress = Self {
            task,
            path,
            runner: runner.clone(),
            console,
            status: Status::Running,
            restored: None,
            cancel: Arc::new(AtomicBool::new(false)),
            running: Task::ready(()),
        };
        progress.run_job(cx);
        progress
    }

    fn run_job(&mut self, cx: &mut Context<Self>) {
        let (task, path, runner) = (self.task.clone(), self.path.clone(), self.runner.clone());
        self.run(
            move |say, cancel| runner(&task, &path, &mut |line| say(Step::Line(line)), cancel),
            |this, outcome, _| {
                this.status = match outcome {
                    Ok(report) => {
                        this.restored = report.restored;
                        Status::Done
                    }
                    Err(Error::Cancelled) => Status::Cancelled,
                    Err(Error::ToolMissing { program }) if is_downloadable(&program) => {
                        Status::Missing(program)
                    }
                    Err(error) => Status::Failed(error.to_string().into()),
                };
            },
            cx,
        );
    }

    fn download_tools(&mut self, cx: &mut Context<Self>) {
        let Status::Missing(program) = &self.status else {
            return;
        };
        let program = program.clone();
        self.run(
            crate::platform::mongo_tools::download,
            |this, outcome, cx| match outcome {
                Ok(_) => this.run_job(cx),
                // Stopped: offered again.
                Err(Error::Cancelled) => this.status = Status::Missing(program),
                Err(error) => this.status = Status::Failed(error.to_string().into()),
            },
            cx,
        );
    }

    fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut dyn FnMut(Step), &AtomicBool) -> kagi_core::Result<T> + Send + 'static,
        ended: impl FnOnce(&mut Self, kagi_core::Result<T>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.status = Status::Running;
        self.cancel.store(false, Ordering::Relaxed);
        let (lines, said) = futures::channel::mpsc::unbounded::<Step>();
        let cancel = self.cancel.clone();
        let work = cx.background_executor().spawn(async move {
            work(
                &mut |line| {
                    lines.unbounded_send(line).ok();
                },
                &cancel,
            )
        });
        self.running = cx.spawn(async move |this, cx| {
            /*
             * Whatever has arrived goes in at once: a restore can say a line
             * for each of thousands of documents.
             */
            let mut batches = said.ready_chunks(BATCH);
            while let Some(batch) = batches.next().await {
                this.update(cx, |this, cx| {
                    let mut lines = Vec::new();
                    for news in batch {
                        match news {
                            Step::Line(line) => lines.push(LogLine::new(LogLevel::Info, line)),
                            Step::Bytes(got, total) => {
                                this.status = Status::Downloading(got, total);
                            }
                        }
                    }
                    this.console
                        .update(cx, |console, cx| console.extend(lines, cx));
                    cx.notify();
                })
                .ok();
            }
            let outcome = work.await;
            this.update(cx, |this, cx| {
                // The log's placeholder said it was starting; it ended silent.
                this.console
                    .update(cx, |console, cx| console.set_empty_text("No output", cx));
                ended(this, outcome, cx);
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    fn status_text(&self) -> SharedString {
        match (&self.status, self.task.job) {
            (Status::Running, DumpJob::Dump) => "Dumping\u{2026}".into(),
            (Status::Running, DumpJob::Restore) => "Restoring\u{2026}".into(),
            (Status::Done, DumpJob::Dump) => "Dumped.".into(),
            (Status::Done, DumpJob::Restore) => match self.restored {
                Some((0, 0)) => "Nothing was restored: the file held no documents for this \
                                 database."
                    .into(),
                Some((done, 0)) => format!("Restored {}.", documents(done)).into(),
                Some((done, failed)) => format!(
                    "Restored {}; {} failed, usually as one with the same _id was \
                     already there (the log says).",
                    documents(done),
                    documents(failed)
                )
                .into(),
                None => "Restored.".into(),
            },
            (Status::Cancelled, DumpJob::Dump) => "Stopped; a half dump was removed.".into(),
            (Status::Cancelled, DumpJob::Restore) => {
                "Stopped; what ran before is in the database.".into()
            }
            (Status::Failed(why), _) => why.clone(),
            (Status::Downloading(got, total), _) => match total {
                Some(total) => format!(
                    "Downloading MongoDB's tools\u{2026} {} of {}",
                    kagi_core::size_text(*got),
                    kagi_core::size_text(*total)
                ),
                None => format!(
                    "Downloading MongoDB's tools\u{2026} {}",
                    kagi_core::size_text(*got)
                ),
            }
            .into(),
            (Status::Missing(program), _) => format!(
                "{program} isn't installed. Kagi can download MongoDB's database tools \
                 (about 80 MB, from mongodb.org)."
            )
            .into(),
        }
    }
}

impl Drop for DumpProgress {
    fn drop(&mut self) {
        // Closing the dialog stops the tool.
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Render for DumpProgress {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let running = matches!(self.status, Status::Running | Status::Downloading(..));
        let downloaded = match self.status {
            Status::Downloading(got, Some(total)) if total > 0 => Some(got as f32 / total as f32),
            _ => None,
        };
        let failed = matches!(self.status, Status::Failed(_));
        let missing = matches!(self.status, Status::Missing(_));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .h(px(OUTPUT_HEIGHT))
                    .rounded(cx.theme().radius(Radius::Md))
                    .overflow_hidden()
                    .border_1()
                    .border_color(c.border)
                    .child(self.console.clone()),
            )
            .when_some(downloaded, |column, share| {
                column.child(Progress::new("tools-download").value(share))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(running, |row| row.child(Spinner::new().xsmall()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(if failed {
                                c.destructive
                            } else {
                                c.muted_foreground
                            })
                            .child(self.status_text()),
                    )
                    .when(missing, |row| {
                        row.child(
                            Button::new("dump-download-tools")
                                .label("Download MongoDB's tools")
                                .xsmall()
                                .on_click(cx.listener(|this, _, _, cx| this.download_tools(cx))),
                        )
                    })
                    .child(if running {
                        Button::new("dump-cancel")
                            .label("Cancel")
                            .outline()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, _| {
                                this.cancel.store(true, Ordering::Relaxed);
                            }))
                    } else {
                        Button::new("dump-close")
                            .label("Close")
                            .when(missing, Button::outline)
                            .xsmall()
                            .on_click(|_, window, cx| window.close_dialog(cx))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn a_restore_saying_a_line_a_document_ends_with_its_counts(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ui::init(cx);
            crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
        });
        let window = cx.add_window(|window, cx| {
            let blank = cx.new(|_| Blank);
            ui::Root::new(blank, window, cx)
        });
        let runner: ToolRunner = Arc::new(|_, _, on_line, _| {
            for n in 0..25_000 {
                on_line(format!(
                    "continuing through error: E11000 duplicate key error collection: \
                     shop.events index: _id_ dup key: {{ _id: {n} }}"
                ));
            }
            on_line(
                "100 document(s) restored successfully. 25000 document(s) failed to restore."
                    .into(),
            );
            Ok(ToolReport {
                restored: Some((100, 25_000)),
            })
        });
        let progress = cx
            .update_window(window.into(), |_, window, cx| {
                show(
                    ToolTask::restore(false),
                    PathBuf::from("eventco.archive.gz"),
                    runner,
                    "shop",
                    window,
                    cx,
                )
            })
            .unwrap();
        cx.run_until_parked();
        progress.read_with(cx, |progress, cx| {
            assert!(matches!(progress.status, Status::Done));
            assert_eq!(progress.restored, Some((100, 25_000)));
            assert_eq!(
                progress.status_text().as_ref(),
                "Restored 100 documents; 25,000 documents failed, usually as one with the \
                 same _id was already there (the log says)."
            );
            let console = progress.console.read(cx);
            assert!(
                !console.is_empty() && console.len() <= 25_001,
                "kept within its capacity"
            );
        });
    }

    #[test]
    fn a_restore_always_asks_and_as_the_safe_mode_where_it_asks() {
        let warning = |mode| restore_question(mode, "shop.dump", "shop", false).warning;
        assert_eq!(warning(SafeMode::Off), Warning::Review);
        for mode in [SafeMode::Ask, SafeMode::Approve] {
            assert_eq!(warning(mode), Warning::SafeMode(mode));
        }
        let question = restore_question(SafeMode::Off, "shop.dump", "shop", false);
        assert_eq!(question.title.as_ref(), "Restore shop.dump into shop?");
        assert!(question.destructive);
    }
}
