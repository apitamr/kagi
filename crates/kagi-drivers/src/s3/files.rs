/*!
 * Downloading objects and folders to the disk and uploading files,
 * outside the session's lock: [`S3Files`] shares the session's [`Client`].
 */

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use kagi_core::{
    BIG_DOWNLOAD, Download, Error, Files, Limit, Result, Transfer, Upload, download_path,
    key_folder, write_new_file,
};

use super::{
    http::{Client, Outgoing, PAGE_KEYS, Under, retried},
    watch::{Moved, watching},
};
use crate::shared::object_browser::Object;

mod parts;

/**
 * The smallest part of a multipart upload, and the biggest file sent
 * whole: S3 takes parts of 5 MiB and up.
 */
pub(super) const PART: u64 = 16 * 1024 * 1024;
const MAX_PARTS: u64 = 10_000;

fn part_size(size: u64) -> u64 {
    PART.max(size.div_ceil(MAX_PARTS))
}

/**
 * The most keys looked up one by one before their folders are listed
 * instead.
 */
const FEW_KEYS: usize = 20;

/// A session's files, by its client.
pub(super) struct S3Files {
    client: Arc<Client>,
    /// How big a folder's download gets before it asks whether to go on.
    big: Limit,
}

impl S3Files {
    /// `client`'s files, asking at [`BIG_DOWNLOAD`].
    pub fn new(client: Arc<Client>) -> Self {
        Self {
            client,
            big: BIG_DOWNLOAD,
        }
    }

    /// `client`'s files, asking past `big`.
    #[cfg(test)]
    pub fn asking_past(client: Arc<Client>, big: Limit) -> Self {
        Self { client, big }
    }
}

impl Files for S3Files {
    fn download(
        &self,
        namespace: &str,
        items: &[Download],
        progress: &mut dyn FnMut(Transfer),
        cancel: &AtomicBool,
        go_on: &dyn Fn(Transfer) -> bool,
    ) -> Result<Transfer> {
        // A client of its own, whose sockets Cancel and a stall close.
        let (client, sockets) = self.client.for_transfer();
        let moved = Moved::now();
        watching(&sockets, cancel, &moved, || {
            let transfer = Sending {
                client: &client,
                session: &self.client,
                namespace,
                progress,
                cancel,
                moved: &moved,
            };
            transfer.download(
                items,
                Asking {
                    big: self.big,
                    go_on,
                },
            )
        })
    }

    fn make_folder(&self, namespace: &str, key: &str) -> Result<()> {
        // A marker or any object under it: the folder is there.
        let listing = self.client.list(namespace, key, false, 1)?;
        if !listing.objects.is_empty() {
            return Err(Error::Query(format!("{key} is there already")));
        }
        self.client.put_new_empty(namespace, key)
    }

    fn existing(&self, namespace: &str, keys: &[String]) -> Result<Vec<String>> {
        let there = named(&self.client, namespace, keys, None)?;
        Ok(keys
            .iter()
            .filter(|key| there.contains_key(*key))
            .cloned()
            .collect())
    }

    fn upload(
        &self,
        namespace: &str,
        items: &[Upload],
        progress: &mut dyn FnMut(Transfer),
        cancel: &AtomicBool,
    ) -> Result<Transfer> {
        let (client, sockets) = self.client.for_transfer();
        let moved = Moved::now();
        watching(&sockets, cancel, &moved, || {
            let transfer = Sending {
                client: &client,
                session: &self.client,
                namespace,
                progress,
                cancel,
                moved: &moved,
            };
            transfer.upload(items)
        })
    }
}

struct Sending<'a> {
    client: &'a Client,
    /**
     * The session's own client, for what must still get through once the
     * transfer's sockets are closed: aborting a multipart upload.
     */
    session: &'a Client,
    namespace: &'a str,
    progress: &'a mut dyn FnMut(Transfer),
    cancel: &'a AtomicBool,
    moved: &'a Moved,
}

struct Asking<'a> {
    big: Limit,
    go_on: &'a dyn Fn(Transfer) -> bool,
}

impl Sending<'_> {
    fn tell(&mut self, transfer: Transfer) {
        self.moved.touch();
        (self.progress)(transfer);
    }

    /**
     * Each folder a page of keys at a time, each page fetched before the next
     * is listed, so a big folder starts at once.
     */
    fn download(mut self, items: &[Download], asking: Asking<'_>) -> Result<Transfer> {
        let mut asked = false;
        let (folders, files): (Vec<&Download>, Vec<&Download>) =
            items.iter().partition(|item| item.path.ends_with('/'));
        let paths: Vec<String> = files.iter().map(|item| item.path.clone()).collect();
        let under = Under {
            cancel: self.cancel,
            moved: self.moved,
        };
        let found = named(self.client, self.namespace, &paths, Some(under))?;
        let mut targets = HashSet::new();
        let mut planned = Vec::new();
        for item in files {
            let object = found
                .get(&item.path)
                .cloned()
                .ok_or_else(|| Error::Query(format!("{} is gone", item.path)))?;
            kagi_core::claim_download(&mut targets, &item.to, item.replace)?;
            planned.push((object, item.to.clone()));
        }
        let mut transfer = Transfer {
            listing: !folders.is_empty(),
            ..Transfer::default()
        };
        count(&planned, &mut transfer);
        self.fetch(planned, &mut transfer)?;
        let (client, namespace) = (self.client, self.namespace);
        let under = Under {
            cancel: self.cancel,
            moved: self.moved,
        };
        for (n, item) in folders.iter().enumerate() {
            let path = item.path.as_str();
            let last_folder = n + 1 == folders.len();
            client.pages(
                namespace,
                path,
                false,
                PAGE_KEYS,
                Some(under),
                &mut |_, objects, last| {
                    if self.cancel.load(Ordering::Relaxed) {
                        return Err(Error::Cancelled);
                    }
                    let mut page = Vec::new();
                    // A console's empty marker objects are folders, not files.
                    for object in objects.into_iter().filter(|o| !o.key.ends_with('/')) {
                        let file = download_path(&item.to, path, &object.key)?;
                        kagi_core::claim_download(&mut targets, &file, item.replace)?;
                        page.push((object, file));
                    }
                    transfer.listing = !(last && last_folder);
                    count(&page, &mut transfer);
                    // Asked before more is fetched; what came before stays.
                    if !asked && transfer.past(asking.big) {
                        asked = true;
                        // Waiting on the user is no stall.
                        self.moved.rest();
                        let go_on = (asking.go_on)(transfer);
                        self.moved.touch();
                        if !go_on {
                            return Err(Error::Cancelled);
                        }
                    }
                    self.fetch(page, &mut transfer)?;
                    Ok(true)
                },
            )?;
        }
        Ok(transfer)
    }

    fn fetch(&mut self, planned: Vec<(Object, PathBuf)>, transfer: &mut Transfer) -> Result<()> {
        // A page of folder markers only, not the last: nothing to tell.
        if planned.is_empty() && transfer.listing {
            return Ok(());
        }
        self.tell(*transfer);
        let (client, namespace, cancel) = (self.client, self.namespace, self.cancel);
        for (object, file) in planned {
            let before = transfer.bytes;
            let moved = self.moved;
            // Fetched again from its start when the connection drops or stalls.
            let written = retried(
                cancel,
                || moved.touch(),
                || {
                    write_new_file(&file, |out| {
                        let written = client.stream(
                            namespace,
                            &object.key,
                            out,
                            &mut |done| {
                                transfer.bytes = before + done;
                                self.tell(*transfer);
                            },
                            cancel,
                        )?;
                        // Cut short, or replaced since it was listed.
                        if written != object.size {
                            return Err(Error::Query(format!(
                                "{} came in at {written} bytes, not the {} listed: download it again",
                                object.key, object.size
                            )));
                        }
                        Ok(written)
                    })
                },
            )?;
            transfer.bytes = before + written;
            transfer.files += 1;
            self.tell(*transfer);
        }
        Ok(())
    }

    fn upload(mut self, items: &[Upload]) -> Result<Transfer> {
        let sizes = items
            .iter()
            .map(|item| {
                fs::metadata(&item.from)
                    .map(|meta| meta.len())
                    .map_err(|error| unreadable(&item.from, &error))
            })
            .collect::<Result<Vec<u64>>>()?;
        let mut transfer = Transfer {
            total_bytes: sizes.iter().sum(),
            total_files: items.len(),
            ..Transfer::default()
        };
        self.tell(transfer);
        for (item, size) in items.iter().zip(sizes) {
            let before = transfer.bytes;
            self.upload_file(&item.key, &item.from, size, &mut |sending, sent| {
                transfer.bytes = before + sent;
                sending.tell(transfer);
            })?;
            transfer.bytes = before + size;
            transfer.files += 1;
            self.tell(transfer);
        }
        Ok(transfer)
    }

    fn upload_file(
        &mut self,
        key: &str,
        file: &Path,
        size: u64,
        sent: &mut dyn FnMut(&mut Self, u64),
    ) -> Result<()> {
        let (client, namespace, cancel) = (self.client, self.namespace, self.cancel);
        if size <= part_size(size) {
            let moved = self.moved;
            // Sent again whole on a fresh connection when it drops or stalls.
            return retried(
                cancel,
                || moved.touch(),
                || {
                    let mut from = File::open(file).map_err(|error| unreadable(file, &error))?;
                    let body = Outgoing {
                        from: &mut from,
                        size,
                        progress: &mut |bytes| sent(self, bytes),
                        cancel,
                    };
                    client.put(namespace, key, body)
                },
            );
        }
        let id = client.start_upload(namespace, key)?;
        let done = self
            .send_parts(key, &id, file, size, sent)
            .and_then(|etags| client.finish_upload(namespace, key, &id, &etags));
        if done.is_err() {
            // Its parts would linger, and cost, until aborted.
            let _ = self.session.abort_upload(namespace, key, &id);
        }
        done
    }

    fn send_parts(
        &mut self,
        key: &str,
        id: &str,
        file: &Path,
        size: u64,
        sent: &mut dyn FnMut(&mut Self, u64),
    ) -> Result<Vec<String>> {
        let upload = parts::Upload {
            client: self.client,
            namespace: self.namespace,
            key,
            id,
            file,
            size,
            moving: self.moved,
        };
        let cancel = self.cancel;
        parts::send(&upload, cancel, &mut |total| sent(self, total))
    }
}

/**
 * A few keys looked up one by one, many by listing their folders, so a whole
 * folder's selection costs a listing, not a request each.
 */
fn named(
    client: &Client,
    namespace: &str,
    keys: &[String],
    under: Option<Under<'_>>,
) -> Result<HashMap<String, Object>> {
    let mut found = HashMap::new();
    if keys.len() <= FEW_KEYS {
        for key in keys {
            client.pages(namespace, key, true, 1, under, &mut |_, objects, _| {
                if let Some(object) = objects.into_iter().find(|o| o.key == *key) {
                    found.insert(key.clone(), object);
                }
                Ok(false)
            })?;
        }
        return Ok(found);
    }
    let mut by_folder: HashMap<&str, HashSet<&str>> = HashMap::new();
    for key in keys {
        by_folder.entry(key_folder(key)).or_default().insert(key);
    }
    for (folder, mut wanted) in by_folder {
        client.pages(
            namespace,
            folder,
            true,
            PAGE_KEYS,
            under,
            &mut |_, objects, _| {
                for object in objects {
                    if wanted.remove(object.key.as_str()) {
                        found.insert(object.key.clone(), object);
                    }
                }
                Ok(!wanted.is_empty())
            },
        )?;
    }
    Ok(found)
}

fn count(planned: &[(Object, PathBuf)], transfer: &mut Transfer) {
    transfer.total_bytes += planned.iter().map(|(object, _)| object.size).sum::<u64>();
    transfer.total_files += planned.len();
}

fn unreadable(file: &Path, error: &std::io::Error) -> Error {
    Error::Query(format!("Could not read {}: {error}", file.display()))
}
