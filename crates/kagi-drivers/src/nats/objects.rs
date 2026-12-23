/*!
 * Object stores: streams named `OBJ_<store>`, each object's description the
 * last message on `$O.<store>.M.<name in URL-safe base64>`, its bytes in chunks
 * on `$O.<store>.C.<nuid>`, as the NATS clients write them. A deleted object
 * keeps a description marked deleted, its chunks purged.
 */

use std::{
    collections::BTreeSet,
    io::Read as _,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use base64::Engine as _;
use kagi_core::{BIG_DOWNLOAD, Download, Error, Files, Result, Transfer, Upload};
use serde_json::{Value as Json, json};

use super::{
    jetstream::{From, JetStream, OBJECT_PREFIX},
    link::Link,
    proto::Headers,
    tables::OBJECTS_NAMESPACE,
};
use crate::shared::object_browser::{Lister, Listing, Object};

/// Most descriptions read from a store.
pub(super) const OBJECT_CAP: usize = 100_000;
/// The size of each chunk an upload sends, as the NATS clients' default.
const CHUNK: usize = 128 * 1024;
/// How long a stopped or failed upload waits, in all, for its chunks to be stored before purging them.
const CLEANUP_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);
/// Names an upload's check looks up one at a time, rather than listing the store.
const LOOKUPS_AT_MOST: usize = 16;
/// Chunks sent before waiting for the oldest's acknowledgement: a round trip a chunk would make a big file crawl.
const IN_FLIGHT: usize = 16;

/// An object's description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Meta {
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) chunks: u64,
    /// RFC 3339; when the description was stored where it names none.
    pub(super) modified: String,
    pub(super) nuid: String,
}

impl Meta {
    /// `stored` is when the description was, for one with Go's zero time.
    fn of(json: &Json, stored: Option<jiff::Timestamp>) -> Option<Self> {
        if json["deleted"].as_bool() == Some(true) {
            return None;
        }
        let text = |key: &str| json[key].as_str().map(str::to_owned);
        let modified = text("mtime")
            .and_then(|t| t.parse::<jiff::Timestamp>().ok())
            .filter(|at| at.as_second() > 0)
            .or(stored)
            .map_or_default(|at| at.to_string());
        Some(Self {
            name: text("name")?,
            size: json["size"].as_u64().unwrap_or(0),
            chunks: json["chunks"].as_u64().unwrap_or(0),
            modified,
            nuid: text("nuid").unwrap_or_default(),
        })
    }
}

fn stream_of(store: &str) -> String {
    format!("{OBJECT_PREFIX}{store}")
}

fn meta_subject(store: &str, name: &str) -> String {
    format!(
        "$O.{store}.M.{}",
        base64::engine::general_purpose::URL_SAFE.encode(name)
    )
}

/**
 * `store`'s objects by name, from up to `max` descriptions, and whether that cap left some out.
 *
 * # Errors
 * As [`JetStream::read`]'s.
 */
pub(super) fn list(js: &JetStream, store: &str, max: usize) -> Result<(Vec<Meta>, bool)> {
    let stored = js.read(
        &stream_of(store),
        From::LastPerSubject,
        Some(&format!("$O.{store}.M.>")),
        max,
    )?;
    let capped = stored.len() >= max;
    let mut metas: Vec<Meta> = stored
        .iter()
        .filter_map(|s| Meta::of(&serde_json::from_slice::<Json>(&s.payload).ok()?, s.time))
        .collect();
    metas.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((metas, capped))
}

fn meta(js: &JetStream, store: &str, name: &str) -> Result<Option<Meta>> {
    let query = json!({ "last_by_subj": meta_subject(store, name) });
    Ok(js
        .message(&stream_of(store), &query)?
        .and_then(|s| Meta::of(&serde_json::from_slice::<Json>(&s.payload).ok()?, s.time)))
}

fn chunks(
    js: &JetStream,
    store: &str,
    meta: &Meta,
    each: &mut dyn FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let wanted = usize::try_from(meta.chunks).unwrap_or(usize::MAX);
    js.read_each(
        &stream_of(store),
        From::Seq(1),
        Some(&format!("$O.{store}.C.{}", meta.nuid)),
        wanted,
        &mut |stored| each(&stored.payload),
    )
}

/// Marks `name` deleted and purges its chunks.
fn delete(js: &JetStream, store: &str, name: &str) -> Result<()> {
    let Some(meta) = meta(js, store, name)? else {
        return Ok(());
    };
    let gone = json!({
        "name": name, "bucket": store, "nuid": meta.nuid, "size": 0, "chunks": 0,
        "digest": "", "deleted": true, "mtime": jiff::Timestamp::now().to_string(),
    });
    js.publish(
        &meta_subject(store, name),
        Some(&Headers::of(&[("Nats-Rollup", "sub")])),
        gone.to_string().as_bytes(),
    )?;
    purge_chunks(js, store, &meta.nuid)
}

fn purge_chunks(js: &JetStream, store: &str, nuid: &str) -> Result<()> {
    js.api(
        &format!("STREAM.PURGE.{}", stream_of(store)),
        &json!({ "filter": format!("$O.{store}.C.{nuid}") }),
    )?;
    Ok(())
}

fn nuid() -> String {
    let seed = std::collections::hash_map::RandomState::new();
    let a = std::hash::BuildHasher::hash_one(&seed, std::process::id());
    let b = std::hash::BuildHasher::hash_one(&seed, jiff::Timestamp::now().as_nanosecond());
    format!("{a:016x}{b:06x}")
}

/// Sends the file at `from` as `name`, its chunks then its description, purging a replaced object's chunks.
fn put(
    js: &JetStream,
    store: &str,
    name: &str,
    from: &Path,
    sent: &mut dyn FnMut(u64),
    cancel: &AtomicBool,
) -> Result<()> {
    let old = meta(js, store, name)?;
    let mut file = std::fs::File::open(from)
        .map_err(|error| Error::Query(format!("{}: {error}", from.display())))?;
    let id = nuid();
    let subject = format!("$O.{store}.C.{id}");
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let (mut size, mut chunks) = (0_u64, 0_u64);
    let mut buffer = vec![0; CHUNK];
    let mut in_flight = std::collections::VecDeque::new();
    let sending = (|| {
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            let n = read_full(&mut file, &mut buffer)
                .map_err(|error| Error::Query(format!("{}: {error}", from.display())))?;
            if n == 0 {
                break;
            }
            let part = &buffer[..n];
            in_flight.push_back((js.send(&subject, None, part)?, n as u64));
            digest.update(part);
            size += n as u64;
            chunks += 1;
            if in_flight.len() >= IN_FLIGHT
                && let Some((oldest, bytes)) = in_flight.pop_front()
            {
                js.acked(oldest)?;
                sent(bytes);
            }
        }
        while let Some((oldest, bytes)) = in_flight.pop_front() {
            js.acked(oldest)?;
            sent(bytes);
        }
        Ok(())
    })();
    if let Err(error) = sending {
        /*
         * The stream stores the chunks sent on a queue of its own, apart
         * from the API's: the purge waits until they are stored (past a
         * Stop, which may be what got here), up to `CLEANUP_WITHIN` in all.
         */
        let never = || false;
        let cleanup = JetStream {
            cancelled: &never,
            ..*js
        };
        let until = std::time::Instant::now() + CLEANUP_WITHIN;
        for (unread, _) in in_flight.drain(..) {
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() || cleanup.acked_within(unread, left).is_err() {
                break;
            }
        }
        let purged = purge_chunks(&cleanup, store, &id);
        return Err(match (error, purged) {
            (error, Ok(())) | (error @ Error::Cancelled, Err(_)) => error,
            (error, Err(purge)) => Error::Query(format!(
                "{error}; its chunks sent so far stay in the store ({purge})"
            )),
        });
    }
    let digest = base64::engine::general_purpose::URL_SAFE.encode(digest.finish());
    let description = json!({
        "name": name, "bucket": store, "nuid": id, "size": size, "chunks": chunks,
        "mtime": jiff::Timestamp::now().to_string(), "digest": format!("SHA-256={digest}"),
        "options": { "max_chunk_size": CHUNK },
    });
    js.publish(
        &meta_subject(store, name),
        Some(&Headers::of(&[("Nats-Rollup", "sub")])),
        description.to_string().as_bytes(),
    )?;
    if let Some(old) = old.filter(|old| old.nuid != id) {
        purge_chunks(js, store, &old.nuid)?;
    }
    Ok(())
}

fn read_full(file: &mut std::fs::File, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut at = 0;
    while at < buffer.len() {
        match file.read(&mut buffer[at..])? {
            0 => break,
            n => at += n,
        }
    }
    Ok(at)
}

/// One store as the object browser lists it: its descriptions read once per browse or save, as a store lists no prefix itself.
pub(super) struct Store<'a> {
    js: &'a JetStream<'a>,
    name: &'a str,
    listed: std::cell::RefCell<Option<(Vec<Meta>, bool)>>,
}

impl<'a> Store<'a> {
    pub(super) fn new(js: &'a JetStream<'a>, name: &'a str) -> Self {
        Self {
            js,
            name,
            listed: std::cell::RefCell::new(None),
        }
    }
}

impl Lister for Store<'_> {
    fn list(&self, prefix: &str, delimiter: bool, cap: usize) -> Result<Listing> {
        let mut listed = self.listed.borrow_mut();
        if listed.is_none() {
            *listed = Some(list(self.js, self.name, OBJECT_CAP)?);
        }
        let Some((metas, capped)) = listed.as_ref() else {
            return Ok(Listing::default());
        };
        let capped = *capped;
        let mut listing = Listing {
            capped,
            ..Listing::default()
        };
        let mut folders = BTreeSet::new();
        for meta in metas.iter().filter(|m| m.name.starts_with(prefix)) {
            let rest = &meta.name[prefix.len()..];
            match rest.find('/') {
                Some(at) if delimiter => {
                    folders.insert(format!("{prefix}{}", &rest[..=at]));
                }
                _ => listing.objects.push(Object {
                    key: meta.name.clone(),
                    size: meta.size,
                    modified: meta.modified.clone(),
                }),
            }
            if listing.objects.len() + folders.len() >= cap {
                listing.capped = true;
                break;
            }
        }
        listing.folders = folders.into_iter().collect();
        Ok(listing)
    }

    fn object(&self, key: &str, limit: u64) -> Result<(Vec<u8>, Option<String>)> {
        let Some(meta) = meta(self.js, self.name, key)? else {
            return Err(Error::Query(format!("{key} isn't in {}", self.name)));
        };
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let mut bytes = Vec::new();
        chunks(self.js, self.name, &meta, &mut |chunk| {
            let room = limit.saturating_sub(bytes.len());
            bytes.extend_from_slice(&chunk[..chunk.len().min(room)]);
            Ok(())
        })?;
        Ok((bytes, None))
    }

    fn delete(&self, keys: &[String]) -> Result<()> {
        self.listed.borrow_mut().take();
        for key in keys {
            delete(self.js, self.name, key)?;
        }
        Ok(())
    }
}

/// A session's object stores' files, reachable without its lock.
pub(super) struct NatsFiles {
    pub(super) link: Arc<Link>,
    /// The session's count of store writes, which an upload adds to.
    pub(super) writes: Arc<AtomicU64>,
    pub(super) api: String,
}

impl NatsFiles {
    fn with_js<T>(
        &self,
        cancel: &AtomicBool,
        work: impl FnOnce(&JetStream) -> Result<T>,
    ) -> Result<T> {
        let cancelled = || cancel.load(Ordering::SeqCst);
        work(&JetStream {
            link: &self.link,
            cancelled: &cancelled,
            api: &self.api,
        })
    }

    fn fetch(
        js: &JetStream,
        store: &str,
        meta: &Meta,
        to: &Path,
        moved: &mut Transfer,
        progress: &mut dyn FnMut(Transfer),
    ) -> Result<()> {
        kagi_core::write_new_file(to, |out| {
            let mut written = 0;
            chunks(js, store, meta, &mut |chunk| {
                out.write_all(chunk)
                    .map_err(|error| Error::Query(format!("{}: {error}", to.display())))?;
                written += chunk.len() as u64;
                moved.bytes += chunk.len() as u64;
                progress(*moved);
                Ok(())
            })?;
            Ok(written)
        })?;
        moved.files += 1;
        progress(*moved);
        Ok(())
    }
}

impl Files for NatsFiles {
    fn store(&self, namespace: &str, table: &str) -> Option<String> {
        (namespace == OBJECTS_NAMESPACE).then(|| table.to_owned())
    }

    fn download(
        &self,
        namespace: &str,
        items: &[Download],
        progress: &mut dyn FnMut(Transfer),
        cancel: &AtomicBool,
        go_on: &dyn Fn(Transfer) -> bool,
    ) -> Result<Transfer> {
        let store = namespace;
        self.with_js(cancel, |js| {
            // The whole store is listed for a folder only; a file is looked up by name.
            let folders = items.iter().any(|item| item.path.ends_with('/'));
            let metas = if folders {
                list(js, store, OBJECT_CAP)?.0
            } else {
                Vec::new()
            };
            // Never two to one file, nor over one there (unless replacing): checked before any is written.
            let mut jobs = Vec::new();
            let mut targets = std::collections::HashSet::new();
            for item in items {
                if item.path.ends_with('/') {
                    for meta in metas.iter().filter(|m| m.name.starts_with(&item.path)) {
                        let to = kagi_core::download_path(&item.to, &item.path, &meta.name)?;
                        kagi_core::claim_download(&mut targets, &to, item.replace)?;
                        jobs.push((meta.clone(), to));
                    }
                } else {
                    let meta = meta(js, store, &item.path)?
                        .ok_or_else(|| Error::Query(format!("{} isn't in {store}", item.path)))?;
                    kagi_core::claim_download(&mut targets, &item.to, item.replace)?;
                    jobs.push((meta, item.to.clone()));
                }
            }
            let mut moved = Transfer {
                total_files: jobs.len(),
                total_bytes: jobs.iter().map(|(m, _)| m.size).sum(),
                ..Transfer::default()
            };
            if moved.past(BIG_DOWNLOAD) && !go_on(moved) {
                return Err(Error::Cancelled);
            }
            progress(moved);
            for (meta, to) in &jobs {
                Self::fetch(js, store, meta, to, &mut moved, progress)?;
            }
            Ok(moved)
        })
    }

    fn upload(
        &self,
        namespace: &str,
        items: &[Upload],
        progress: &mut dyn FnMut(Transfer),
        cancel: &AtomicBool,
    ) -> Result<Transfer> {
        let mut moved = Transfer {
            total_files: items.len(),
            ..Transfer::default()
        };
        for item in items {
            let size = std::fs::metadata(&item.from)
                .map_err(|error| Error::Query(format!("{}: {error}", item.from.display())))?
                .len();
            moved.total_bytes += size;
        }
        progress(moved);
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.with_js(cancel, |js| {
            for item in items {
                let mut sent = |n: u64| {
                    moved.bytes += n;
                    progress(moved);
                };
                put(js, namespace, &item.key, &item.from, &mut sent, cancel)?;
                moved.files += 1;
                progress(moved);
            }
            Ok(moved)
        })
    }

    fn makes_folders(&self) -> bool {
        false
    }

    fn make_folder(&self, _namespace: &str, _key: &str) -> Result<()> {
        Err(Error::Query(
            "A NATS object store has no folders of its own: upload a file and its name makes \
             its folder, such as reports/october.csv."
                .into(),
        ))
    }

    fn existing(&self, namespace: &str, keys: &[String]) -> Result<Vec<String>> {
        let never = AtomicBool::new(false);
        self.with_js(&never, |js| {
            if keys.len() <= LOOKUPS_AT_MOST {
                let mut there = Vec::new();
                for key in keys {
                    if meta(js, namespace, key)?.is_some() {
                        there.push(key.clone());
                    }
                }
                return Ok(there);
            }
            let (metas, _) = list(js, namespace, OBJECT_CAP)?;
            let names: BTreeSet<&str> = metas.iter().map(|m| m.name.as_str()).collect();
            Ok(keys
                .iter()
                .filter(|key| names.contains(key.as_str()))
                .cloned()
                .collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_read_and_deleted_ones_go() {
        let json = serde_json::json!({
            "name": "logo.png", "size": 2048, "chunks": 1, "nuid": "abc",
            "mtime": "2026-11-07T10:00:00Z",
        });
        let meta = Meta::of(&json, None).unwrap();
        assert_eq!(meta.name, "logo.png");
        assert_eq!(meta.nuid, "abc");
        assert_eq!(
            Meta::of(&serde_json::json!({"name": "x", "deleted": true}), None),
            None
        );
        let stored = jiff::Timestamp::from_second(1_800_000_000).unwrap();
        let zero = serde_json::json!({"name": "y", "mtime": "0001-01-01T00:00:00Z"});
        assert_eq!(
            Meta::of(&zero, Some(stored)).unwrap().modified,
            stored.to_string(),
            "Go's zero time is no time"
        );
    }

    #[test]
    fn names_go_in_subjects_as_url_safe_base64() {
        assert_eq!(meta_subject("assets", "a/b?"), "$O.assets.M.YS9iPw==");
        assert_ne!(nuid(), nuid());
    }
}
