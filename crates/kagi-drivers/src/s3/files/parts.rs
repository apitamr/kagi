/*!
 * A big file's parts sent [`PARTS_AT_ONCE`] at a time, each worker on a
 * connection of its own. The transfer's thread watches them: a part that
 * stalls or whose connection fails goes again on a fresh one, up to
 * [`ATTEMPTS`] times; Cancel or the first failure for good closes them all.
 */

use std::{
    fs::File,
    io::{Seek, SeekFrom},
    path::Path,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use kagi_core::{Error, Result};

use super::{
    super::{
        http::{ATTEMPTS, Client, Outgoing, goes_again},
        watch::{Moved, STALL, Sockets},
    },
    part_size, unreadable,
};

/**
 * Each part its own connection, so a fast link isn't held to one request's
 * pace.
 */
const PARTS_AT_ONCE: usize = 4;
const LOOK_EVERY: Duration = Duration::from_millis(100);

/// The multipart upload whose parts are sent.
pub(super) struct Upload<'a> {
    /// The transfer's client, whose settings each lane's copies.
    pub client: &'a Client,
    pub namespace: &'a str,
    pub key: &'a str,
    /// The upload's id.
    pub id: &'a str,
    pub file: &'a Path,
    pub size: u64,
    /**
     * Kept going while a part is on its way, as each lane's own clock watches
     * that part.
     */
    pub moving: &'a Moved,
}

/**
 * Sends `upload`'s parts, calling `sent` with the bytes sent so far; their
 * `ETag`s in order.
 *
 * # Errors
 * [`Error::Cancelled`] when `cancel` is set; else the first part to fail for
 * good.
 */
pub(super) fn send(
    upload: &Upload<'_>,
    cancel: &AtomicBool,
    sent: &mut dyn FnMut(u64),
) -> Result<Vec<String>> {
    send_within(upload, cancel, STALL, PARTS_AT_ONCE, sent)
}

fn send_within(
    upload: &Upload<'_>,
    cancel: &AtomicBool,
    stall: Duration,
    at_once: usize,
    sent: &mut dyn FnMut(u64),
) -> Result<Vec<String>> {
    let part = part_size(upload.size);
    let count = u16::try_from(upload.size.div_ceil(part))
        .map_err(|_| Error::Query(format!("{} is too big to upload", upload.key)))?;
    let lanes: Vec<Lane> = (0..at_once.clamp(1, usize::from(count)))
        .map(|_| {
            let (client, sockets) = upload.client.for_transfer();
            Lane {
                client,
                sockets,
                moved: Moved::idle(),
                stalled: AtomicBool::new(false),
            }
        })
        .collect();
    let work = Work {
        upload,
        lanes: &lanes,
        cancel,
        stall,
        part,
        count,
        next: AtomicU64::new(0),
        bytes: AtomicU64::new(0),
        halt: AtomicBool::new(false),
        failed: Mutex::new(None),
    };
    let tagged = thread::scope(|scope| {
        let here = thread::current();
        let mut workers = Vec::new();
        for lane in &lanes {
            let (work, here) = (&work, here.clone());
            let started = thread::Builder::new().spawn_scoped(scope, move || {
                let tagged = work.run(lane);
                // Wakes the watching below to see it end.
                here.unpark();
                tagged
            });
            match started {
                Ok(worker) => workers.push(worker),
                Err(error) => {
                    work.fail(Error::Query(format!("Could not start an upload: {error}")));
                    break;
                }
            }
        }
        let mut told = 0;
        loop {
            let ended = workers.iter().all(thread::ScopedJoinHandle::is_finished);
            let now = work.bytes.load(Ordering::Relaxed);
            if now != told {
                told = now;
                sent(now);
            }
            if ended {
                break;
            }
            work.watch();
            if lanes.iter().any(|lane| lane.moved.busy()) {
                upload.moving.touch();
            }
            thread::park_timeout(LOOK_EVERY);
        }
        workers
            .into_iter()
            .filter_map(|worker| worker.join().ok())
            .flatten()
            .collect::<Vec<(u16, String)>>()
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    if let Some(error) = work
        .failed
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
    {
        return Err(error);
    }
    let mut etags = vec![None; usize::from(count)];
    for (number, etag) in tagged {
        if let Some(slot) = etags.get_mut(usize::from(number) - 1) {
            *slot = Some(etag);
        }
    }
    // A part missing without a failure said: a worker that panicked.
    etags
        .into_iter()
        .map(|etag| etag.ok_or_else(|| Error::Query("A part of the upload was lost".into())))
        .collect()
}

struct Lane {
    client: Client,
    sockets: Sockets,
    moved: Moved,
    /**
     * Set when its connection was closed for a stall, so the failure says so
     * and the part goes again.
     */
    stalled: AtomicBool,
}

struct Work<'a> {
    upload: &'a Upload<'a>,
    lanes: &'a [Lane],
    cancel: &'a AtomicBool,
    stall: Duration,
    part: u64,
    count: u16,
    next: AtomicU64,
    bytes: AtomicU64,
    /// Set on the first failure for good, so the others take no more.
    halt: AtomicBool,
    failed: Mutex<Option<Error>>,
}

impl Work<'_> {
    fn watch(&self) {
        let ending = self.cancel.load(Ordering::Relaxed) || self.halt.load(Ordering::Relaxed);
        for lane in self.lanes {
            if ending {
                lane.sockets.close();
            } else if lane.moved.stalled_for(self.stall) {
                lane.stalled.store(true, Ordering::Relaxed);
                lane.sockets.close();
            }
        }
    }

    fn run(&self, lane: &Lane) -> Vec<(u16, String)> {
        let upload = self.upload;
        let mut tagged = Vec::new();
        let mut from = match File::open(upload.file) {
            Ok(from) => from,
            Err(error) => {
                self.fail(unreadable(upload.file, &error));
                return tagged;
            }
        };
        loop {
            let index = self.next.fetch_add(1, Ordering::Relaxed);
            // Numbered from 1, up to `count`.
            let Some(number) = u16::try_from(index + 1).ok().filter(|n| *n <= self.count) else {
                return tagged;
            };
            match self.send_part(lane, &mut from, index, number) {
                Ok(Some(etag)) => tagged.push((number, etag)),
                Ok(None) => return tagged,
                Err(error) => {
                    self.fail(error);
                    return tagged;
                }
            }
        }
    }

    /// `None` when halted or cancelled first.
    fn send_part(
        &self,
        lane: &Lane,
        from: &mut File,
        index: u64,
        number: u16,
    ) -> Result<Option<String>> {
        let upload = self.upload;
        let offset = index * self.part;
        let size = self.part.min(upload.size.saturating_sub(offset));
        let mut attempt = 1;
        loop {
            if self.halt.load(Ordering::Relaxed) || self.cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            from.seek(SeekFrom::Start(offset))
                .map_err(|error| unreadable(upload.file, &error))?;
            lane.stalled.store(false, Ordering::Relaxed);
            lane.moved.touch();
            let mut counted = 0;
            let body = Outgoing {
                from: &mut *from,
                size,
                progress: &mut |sent| {
                    self.bytes.fetch_add(sent - counted, Ordering::Relaxed);
                    counted = sent;
                    lane.moved.touch();
                },
                cancel: self.cancel,
            };
            let sent =
                lane.client
                    .upload_part(upload.namespace, upload.key, upload.id, number, body);
            lane.moved.rest();
            let stalled = lane.stalled.swap(false, Ordering::Relaxed);
            let error = match sent {
                Ok(etag) => return Ok(Some(etag)),
                Err(error) => error,
            };
            // What it sent doesn't count: it goes again, or not at all.
            self.bytes.fetch_sub(counted, Ordering::Relaxed);
            let again = stalled || goes_again(&error);
            if !again || attempt >= ATTEMPTS {
                return Err(if stalled {
                    Error::Connection(format!(
                        "Part {number} of {} moved nothing for {:?}, {attempt} times: \
                         the connection stalled",
                        upload.key, self.stall
                    ))
                } else {
                    error
                });
            }
            attempt += 1;
        }
    }

    fn fail(&self, error: Error) {
        // The others' failures follow from the halt: the first says why.
        if !self.halt.swap(true, Ordering::Relaxed) {
            *self.failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
            for lane in self.lanes {
                lane.sockets.close();
            }
        }
    }
}

#[cfg(test)]
mod tests;
