//! What a result's map draws under geographic shapes: the built-in land and borders, and OpenStreetMap's tiles.

use std::{
    future::Future,
    io::Read as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime},
};

use kagi_core::{
    Durability, PART_EXTENSION,
    map_tiles::{
        KeptTile, STREET_CREDIT, TILE_CACHE_CAP, TILE_DOWNLOADS, TILE_FRESH_FOR, TILE_MAX_BYTES,
        is_tile_image, street_tile_url, tile_cache_path, tiles_to_drop,
    },
    parse_shape, replace_file,
};
use ui::{MapOutlines, MapTiles, ShapeViewPart, Tile};

use super::values::view_part;
use crate::platform::{
    http::{self, Timeouts},
    storage,
};

/// The land's source, credited on a printed map.
pub const LAND_CREDIT: &str = "Land: Natural Earth";

const WORLD: &str = include_str!("../../../../assets/basemap/world.wkt");

const TRIM_EVERY: usize = 256;

const STALE_PART: Duration = Duration::from_hours(1);

static KEPT: AtomicUsize = AtomicUsize::new(0);

const TILE_TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(5),
    answer: Duration::from_secs(10),
    body: Duration::from_secs(10),
};

static OUTLINES: OnceLock<MapOutlines> = OnceLock::new();

/// The land and borders, read on first ask (a moment's work: off the UI thread), then shared.
pub fn outlines() -> MapOutlines {
    OUTLINES
        .get_or_init(|| {
            let parts: Vec<ShapeViewPart> = WORLD
                .lines()
                .filter_map(parse_shape)
                .flat_map(|shape| shape.parts.into_iter().map(view_part))
                .collect();
            MapOutlines::new(&parts)
        })
        .clone()
}

/// The land and borders, if they have been read already.
pub fn outlines_read() -> Option<MapOutlines> {
    OUTLINES.get().cloned()
}

/// OpenStreetMap's tiles, kept in the cache folder; one source for every map.
pub fn street_tiles() -> MapTiles {
    static TILES: OnceLock<MapTiles> = OnceLock::new();
    TILES
        .get_or_init(|| {
            // Tests never go online or read the user's tiles: theirs give none.
            if cfg!(test) {
                new_street_tiles(None, false)
            } else {
                new_street_tiles(storage::tile_cache(), true)
            }
        })
        .clone()
}

fn new_street_tiles(cache: Option<PathBuf>, online: bool) -> MapTiles {
    let agent = http::agent(TILE_TIMEOUTS);
    let cache: Option<Arc<Path>> = cache.map(Arc::from);
    MapTiles::new(STREET_CREDIT, move |tile| {
        let (agent, cache) = (agent.clone(), cache.clone());
        // Offline with nothing kept (as in tests), there is nothing to do.
        let job = (online || cache.is_some()).then(|| {
            on_download_thread(move || street_tile(tile, &agent, cache.as_deref(), online))
        });
        async move { job?.await }
    })
}

/// Blocks: download threads only.
fn street_tile(
    tile: Tile,
    agent: &ureq::Agent,
    cache: Option<&Path>,
    online: bool,
) -> Option<Vec<u8>> {
    let kept = cache.map(|root| (root, tile_cache_path(root, tile.z, tile.x, tile.y)));
    if let Some((_, path)) = &kept
        && let Some(bytes) = read_kept(path, Some(TILE_FRESH_FOR))
    {
        return Some(bytes);
    }
    let fetched = online
        .then(|| fetch(agent, street_tile_url(tile.z, tile.x, tile.y)))
        .flatten();
    match fetched {
        Some(bytes) => {
            if let Some((root, path)) = &kept {
                keep(root, path, &bytes);
            }
            Some(bytes)
        }
        None => kept.and_then(|(_, path)| read_kept(&path, None)),
    }
}

type Job = Box<dyn FnOnce() + Send>;

/**
 * Runs `work` on one of [`TILE_DOWNLOADS`] threads of its own: the tile server
 * asks for no more connections, and waiting holds no executor thread.
 */
fn on_download_thread(
    work: impl FnOnce() -> Option<Vec<u8>> + Send + 'static,
) -> impl Future<Output = Option<Vec<u8>>> + Send + 'static {
    static JOBS: OnceLock<Option<mpsc::Sender<Job>>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (send, receive) = mpsc::channel::<Job>();
        let receive = Arc::new(Mutex::new(receive));
        let started = (0..TILE_DOWNLOADS)
            .flat_map(|n| {
                let receive = receive.clone();
                std::thread::Builder::new()
                    .name(format!("kagi-tiles-{n}"))
                    .spawn(move || {
                        loop {
                            // Taken on its own, so the lock goes before the job runs.
                            let next = receive
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .recv();
                            match next {
                                // A job that panics loses its tile, not the thread.
                                Ok(job) => {
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
                                        .ok();
                                }
                                Err(_) => break,
                            }
                        }
                    })
            })
            .count();
        (started > 0).then_some(send)
    });
    let (answer, answered) = futures::channel::oneshot::channel();
    // Not sent, the job and its answer drop, so the wait ends with `None`.
    if let Some(jobs) = jobs {
        jobs.send(Box::new(move || {
            // Given up while it waited (its map moved on): nothing to do.
            if !answer.is_canceled() {
                answer.send(work()).ok();
            }
        }))
        .ok();
    }
    async move { answered.await.ok().flatten() }
}

fn read_kept(path: &Path, max_age: Option<Duration>) -> Option<Vec<u8>> {
    if let Some(max_age) = max_age {
        let age = std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())?;
        if age >= max_age {
            return None;
        }
    }
    std::fs::read(path)
        .ok()
        .filter(|bytes| is_tile_image(bytes))
}

/// The first tile kept in a run, then every [`TRIM_EVERY`], trims the folder.
fn keep(root: &Path, path: &Path, bytes: &[u8]) {
    // A tile lost to a power cut is fetched again: no need to wait for disk.
    replace_file(path, bytes, Durability::Cache).ok();
    if KEPT
        .fetch_add(1, Ordering::Relaxed)
        .is_multiple_of(TRIM_EVERY)
    {
        trim(root, TILE_CACHE_CAP);
    }
}

/// A part file still being written is younger than [`STALE_PART`].
fn is_stale_part(path: &Path, meta: &std::fs::Metadata) -> bool {
    path.extension().is_some_and(|ext| ext == PART_EXTENSION)
        && meta
            .modified()
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > STALE_PART)
}

/// Runs on the thread that fetched, never the UI's.
fn trim(root: &Path, cap: u64) {
    let mut kept = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let path = entry.path();
            if meta.is_dir() {
                folders.push(path);
            } else if is_stale_part(&path, &meta) {
                std::fs::remove_file(&path).ok();
            } else if path.extension().is_some_and(|ext| ext == "png")
                && let Ok(written) = meta.modified()
            {
                kept.push(KeptTile {
                    path,
                    bytes: meta.len(),
                    written,
                });
            }
        }
    }
    for path in tiles_to_drop(kept, cap) {
        std::fs::remove_file(path).ok();
    }
}

fn fetch(agent: &ureq::Agent, url: String) -> Option<Vec<u8>> {
    let mut response = agent.get(&url).call().ok()?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(TILE_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= TILE_MAX_BYTES && is_tile_image(&bytes)).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_threads_answer_every_tile_two_at_a_time() {
        let running = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let answers = (0..8_u8).map(|n| {
            let (running, most) = (running.clone(), most.clone());
            on_download_thread(move || {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(20));
                running.fetch_sub(1, Ordering::SeqCst);
                Some(vec![n])
            })
        });
        let got = futures::executor::block_on(futures::future::join_all(answers));
        assert_eq!(got, (0..8_u8).map(|n| Some(vec![n])).collect::<Vec<_>>());
        assert!(
            most.load(Ordering::SeqCst) <= TILE_DOWNLOADS,
            "no more than the server asks"
        );
    }

    #[test]
    fn trimming_deletes_the_oldest_tiles_past_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let tile = |z: u8, age_secs: u64| {
            let path = tile_cache_path(dir.path(), z, 0, 0);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, [0_u8; 100]).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(age_secs))
                .unwrap();
            path
        };
        let (old, mid, new) = (tile(1, 300), tile(2, 200), tile(3, 100));
        let part = old.with_extension("part");
        std::fs::write(&part, [0_u8; 500]).unwrap();
        let left = mid.with_extension("part");
        std::fs::write(&left, [0_u8; 5]).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&left)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_hours(2))
            .unwrap();
        trim(dir.path(), 250);
        assert!(!old.exists(), "the oldest goes");
        assert!(mid.exists() && new.exists(), "the rest fit");
        assert!(part.exists(), "a tile still being written is left alone");
        assert!(!left.exists(), "one a crash left behind goes");
        trim(dir.path(), 1000);
        assert!(mid.exists(), "under the cap, nothing goes");
    }
}
