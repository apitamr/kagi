//! The dialog over a transfer of files (downloads and uploads), run on the background executor. Closing it stops the work.

use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use gpui::{
    App, Context, IntoElement, PromptLevel, Render, SharedString, Window, div, prelude::*, px,
};
use kagi_core::{Error, Result, Transfer, size_text};
use ui::prelude::*;

const WIDTH: f32 = 440.;
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// Runs `work` moving files `way`, its progress in a dialog titled `title`; `then` runs once it ended.
pub fn show(
    title: SharedString,
    way: Way,
    work: Work,
    then: Option<Then>,
    window: &mut Window,
    cx: &mut App,
) {
    let progress = cx.new(|cx| TransferProgress::start(way, work, then, window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(title.clone())
            .width(px(WIDTH))
            .child(progress.clone())
    });
}

/// The dialog mid-download, or still `listing`, for the snapshots: nothing running.
#[cfg(feature = "snapshot")]
pub fn preview(listing: bool, window: &mut Window, cx: &mut App) {
    let transfer = if listing {
        Transfer {
            bytes: 1_572_864,
            total_bytes: 52_428_800,
            files: 412,
            total_files: 1000,
            listing,
        }
    } else {
        Transfer {
            bytes: 3_355_443,
            total_bytes: 10_485_760,
            files: 1,
            total_files: 3,
            listing,
        }
    };
    let progress = cx.new(|_| TransferProgress {
        way: Way::Down,
        transfer: Arc::new(Mutex::new(transfer)),
        status: Status::Running,
        cancel: Arc::default(),
        shown: 0.0,
    });
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title("Downloading reports/")
            .width(px(WIDTH))
            .child(progress.clone())
    });
}

enum Status {
    Running,
    Done,
    Failed(SharedString),
    Cancelled,
}

/// Which way files move, for what the dialog says.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// From the store to the disk.
    Down,
    /// From the disk to the store.
    Up,
}

/**
 * The work a dialog runs: given its progress callback, its stop flag, and the question
 * whether a big download goes on.
 */
pub type Work = Box<
    dyn FnOnce(&mut dyn FnMut(Transfer), &AtomicBool, &dyn Fn(Transfer) -> bool) -> Result<Transfer>
        + Send
        + 'static,
>;

/// A question the work waits on and where the answer goes (dropped unanswered, it is no).
type Question = (Transfer, mpsc::Sender<bool>);

/// What runs once the work ended, however it did.
pub type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

/// A transfer under way: how far it got and how it ended.
pub struct TransferProgress {
    way: Way,
    transfer: Arc<Mutex<Transfer>>,
    status: Status,
    cancel: Arc<AtomicBool>,
    /// The bar's fill last shown, which it never falls below.
    shown: f32,
}

impl TransferProgress {
    fn start(
        way: Way,
        work: Work,
        then: Option<Then>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let transfer = Arc::new(Mutex::new(Transfer::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let asking: Arc<Mutex<Option<Question>>> = Arc::default();
        let asks = crate::state::app_settings::confirm(cx).big_downloads;
        let work = {
            let (transfer, cancel, finished) = (transfer.clone(), cancel.clone(), finished.clone());
            let asking = asking.clone();
            cx.background_executor().spawn(async move {
                let go_on = |found| !asks || wait_for_answer(found, &asking, &cancel);
                let outcome = work(
                    &mut |now| {
                        *transfer.lock().unwrap_or_else(PoisonError::into_inner) = now;
                    },
                    &cancel,
                    &go_on,
                );
                finished.store(true, Ordering::Relaxed);
                outcome
            })
        };
        /*
         * Not dropped with the dialog: closed, it still ends the work (the
         * cancel) and runs `then`, so the table shows what was sent.
         */
        cx.spawn_in(window, async move |this, cx| {
            let mut shown = None;
            while !finished.load(Ordering::Relaxed) {
                let question = asking.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some((found, answer)) = question {
                    this.update_in(cx, |_, window, cx| ask(found, answer, window, cx))
                        .ok();
                }
                this.update(cx, |this, cx| {
                    let now = Some(this.transfer());
                    if now != shown {
                        shown = now;
                        cx.notify();
                    }
                })
                .ok();
                cx.background_executor().timer(PROGRESS_EVERY).await;
            }
            let outcome = work.await;
            if let Some(then) = then {
                cx.update(then).ok();
            }
            this.update(cx, |this, cx| {
                this.status = match outcome {
                    Ok(_) => Status::Done,
                    Err(Error::Cancelled) => Status::Cancelled,
                    Err(error) => Status::Failed(error.to_string().into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self {
            way,
            transfer,
            status: Status::Running,
            cancel,
            shown: 0.0,
        }
    }

    fn transfer(&self) -> Transfer {
        *self.transfer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn status_text(&self) -> SharedString {
        let t = self.transfer();
        match (&self.status, self.way) {
            (Status::Running, _) => progress_text(t).into(),
            (Status::Done, Way::Down) => format!("Downloaded {}.", progress_text(t)).into(),
            (Status::Done, Way::Up) => format!("Uploaded {}.", progress_text(t)).into(),
            (Status::Cancelled, Way::Down) => "Stopped; the file being written was removed.".into(),
            (Status::Cancelled, Way::Up) => {
                "Stopped; the file being sent wasn't kept, the ones before it were.".into()
            }
            (Status::Failed(why), _) => why.clone(),
        }
    }
}

/// Waits, on the work's thread, for the dialog's answer; no when it closes or Cancel is pressed meanwhile.
fn wait_for_answer(found: Transfer, asking: &Mutex<Option<Question>>, cancel: &AtomicBool) -> bool {
    let (answer, answered) = mpsc::channel();
    *asking.lock().unwrap_or_else(PoisonError::into_inner) = Some((found, answer));
    loop {
        match answered.recv_timeout(PROGRESS_EVERY) {
            Ok(go_on) => return go_on,
            Err(mpsc::RecvTimeoutError::Timeout) if !cancel.load(Ordering::Relaxed) => {}
            Err(_) => return false,
        }
    }
}

/// Answered after the download stopped, it says so.
fn ask(found: Transfer, answer: mpsc::Sender<bool>, window: &mut Window, cx: &mut App) {
    let (title, detail) = big_question(found);
    crate::windows::confirm::choose(
        PromptLevel::Warning,
        &title,
        &detail,
        &["Keep downloading"],
        move |_, window, cx| {
            if answer.send(true).is_err() {
                window.push_toast(
                    cx,
                    Toast::new("The download had stopped already")
                        .description("Download the folder again to go on.")
                        .variant(ToastVariant::Warning),
                );
            }
        },
        window,
        cx,
    );
}

fn big_question(found: Transfer) -> (String, String) {
    (
        "This download is big".into(),
        format!(
            "{} files ({}) found so far{}. What came before stays if you stop.",
            found.total_files,
            size_text(found.total_bytes),
            if found.listing {
                ", and more still listing"
            } else {
                ""
            }
        ),
    )
}

/**
 * `None` (a sweep) while folders are listed; else the share moved, never below `shown`
 * (a file sent again takes its bytes back, the bar doesn't).
 */
fn fill(t: Transfer, running: bool, shown: f32) -> Option<f32> {
    if running && t.listing {
        return None;
    }
    let share = if t.total_bytes == 0 {
        if running { 0.0 } else { 1.0 }
    } else {
        t.bytes as f32 / t.total_bytes as f32
    };
    Some(share.max(shown))
}

/// `3.2 KB of 10.0 MB · 1 of 3 files`, or just the bytes for one file.
fn progress_text(t: Transfer) -> String {
    if t.listing {
        // Still listing a folder: the totals are of what was found so far.
        if t.total_files == 0 {
            return "Listing\u{2026}".into();
        }
        let noun = if t.total_files == 1 { "file" } else { "files" };
        return format!(
            "{} \u{b7} {} of {}+ {noun}, listing",
            size_text(t.bytes),
            t.files,
            t.total_files
        );
    }
    let bytes = if t.bytes == t.total_bytes {
        size_text(t.total_bytes)
    } else {
        format!("{} of {}", size_text(t.bytes), size_text(t.total_bytes))
    };
    match t.total_files {
        0 | 1 => bytes,
        files => format!("{bytes} \u{b7} {} of {files} files", t.files),
    }
}

impl Drop for TransferProgress {
    fn drop(&mut self) {
        // Closing the dialog stops the transfer.
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Render for TransferProgress {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let t = self.transfer();
        let running = matches!(self.status, Status::Running);
        let failed = matches!(self.status, Status::Failed(_));
        let bar = Progress::new("transfer-progress");
        let bar = match fill(t, running, self.shown) {
            Some(share) => {
                self.shown = share;
                bar.value(share)
            }
            None => bar.indeterminate(),
        };
        div().flex().flex_col().gap_3().child(bar).child(
            div()
                .flex()
                .items_center()
                .gap_2()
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
                .child(if running {
                    Button::new("transfer-cancel")
                        .label("Cancel")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(|this, _, _, _| {
                            this.cancel.store(true, Ordering::Relaxed);
                        }))
                } else {
                    Button::new("transfer-close")
                        .label("Close")
                        .xsmall()
                        .on_click(|_, window, cx| window.close_dialog(cx))
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_waits_for_the_answer_and_takes_no_answer_as_no() {
        let asking: Mutex<Option<Question>> = Mutex::new(None);
        let cancel = AtomicBool::new(false);
        let answer_with = |reply: Option<bool>| {
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    loop {
                        if let Some((_, answer)) = asking.lock().unwrap().take() {
                            if let Some(reply) = reply {
                                answer.send(reply).unwrap();
                            }
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                });
                wait_for_answer(Transfer::default(), &asking, &cancel)
            })
        };
        assert!(answer_with(Some(true)), "kept downloading");
        assert!(!answer_with(Some(false)));
        assert!(!answer_with(None), "the alert closed unanswered");
        cancel.store(true, Ordering::Relaxed);
        assert!(
            !wait_for_answer(Transfer::default(), &Mutex::new(None), &cancel),
            "Cancel while it waits"
        );
    }

    #[test]
    fn a_big_download_says_what_it_found() {
        let found = Transfer {
            total_files: 10_500,
            total_bytes: 2048,
            listing: true,
            ..Transfer::default()
        };
        assert_eq!(
            big_question(found),
            (
                "This download is big".to_owned(),
                "10500 files (2.0 KB) found so far, and more still listing. \
                 What came before stays if you stop."
                    .to_owned()
            )
        );
    }

    #[test]
    fn the_bar_sweeps_while_listing_and_never_goes_back() {
        let half = Transfer {
            bytes: 50,
            total_bytes: 100,
            ..Transfer::default()
        };
        assert_eq!(
            fill(
                Transfer {
                    listing: true,
                    ..half
                },
                true,
                0.0
            ),
            None
        );
        assert_eq!(fill(half, true, 0.0), Some(0.5));
        let taken_back = Transfer { bytes: 20, ..half };
        assert_eq!(fill(taken_back, true, 0.5), Some(0.5), "a try sent again");
        assert_eq!(
            fill(Transfer::default(), false, 0.0),
            Some(1.0),
            "nothing to move"
        );
    }

    #[test]
    fn progress_reads_as_bytes_then_files() {
        let t = Transfer {
            bytes: 2048,
            total_bytes: 10 * 1024 * 1024,
            files: 1,
            total_files: 3,
            listing: false,
        };
        assert_eq!(progress_text(t), "2.0 KB of 10.0 MB \u{b7} 1 of 3 files");
        let one = Transfer {
            bytes: 5,
            total_bytes: 5,
            files: 1,
            total_files: 1,
            listing: false,
        };
        assert_eq!(progress_text(one), "5 B");
        let starting = Transfer {
            listing: true,
            ..Transfer::default()
        };
        assert_eq!(progress_text(starting), "Listing\u{2026}");
        let listing = Transfer {
            bytes: 2048,
            total_bytes: 4096,
            files: 3,
            total_files: 1000,
            listing: true,
        };
        assert_eq!(
            progress_text(listing),
            "2.0 KB \u{b7} 3 of 1000+ files, listing"
        );
    }
}
