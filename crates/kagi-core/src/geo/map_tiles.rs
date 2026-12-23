/*!
 * The street map under a result's shapes: OpenStreetMap's tiles, their URLs and disk cache.
 * Its usage policy: name the app, credit the map, keep tiles a week, fetch only what is shown.
 */

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// The credit shown on the map while its tiles show.
pub const STREET_CREDIT: &str = "\u{a9} OpenStreetMap contributors";

/// How long a kept tile serves before it is fetched again.
pub const TILE_FRESH_FOR: Duration = Duration::from_hours(7 * 24);

/// The biggest tile taken; anything larger isn't a tile.
pub const TILE_MAX_BYTES: u64 = 1 << 20;

/// Downloads from the tile server at once, across every map, as its usage policy asks.
pub const TILE_DOWNLOADS: usize = 2;

/// The most the kept tiles take on disk before the oldest go.
pub const TILE_CACHE_CAP: u64 = 256 << 20;

/// A tile kept on disk, as [`tiles_to_drop`] weighs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptTile {
    /// Its file.
    pub path: PathBuf,
    /// Its size in bytes.
    pub bytes: u64,
    /// When it was written, as a time to sort by (oldest first).
    pub written: std::time::SystemTime,
}

/// The tiles to delete so the rest take at most `cap` bytes, the oldest written first.
#[must_use]
pub fn tiles_to_drop(mut kept: Vec<KeptTile>, cap: u64) -> Vec<PathBuf> {
    let mut total: u64 = kept.iter().map(|tile| tile.bytes).sum();
    let mut dropped = Vec::new();
    if total <= cap {
        return dropped;
    }
    kept.sort_by_key(|tile| tile.written);
    for tile in kept {
        if total <= cap {
            break;
        }
        total = total.saturating_sub(tile.bytes);
        dropped.push(tile.path);
    }
    dropped
}

/// Whether `bytes` are a whole tile image (PNG, JPEG or WebP), not a captive portal's page.
#[must_use]
pub fn is_tile_image(bytes: &[u8]) -> bool {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => bytes.ends_with(b"IEND\xae\x42\x60\x82"),
        [0xFF, 0xD8, 0xFF, ..] => bytes.ends_with(&[0xFF, 0xD9]),
        _ if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") => {
            // RIFF's size counts all but its first eight bytes.
            let size = bytes.get(4..8).and_then(|size| size.try_into().ok());
            size.map(u32::from_le_bytes)
                .is_some_and(|size| u64::from(size) + 8 == bytes.len() as u64)
        }
        _ => false,
    }
}

/// Where tile `z`/`x`/`y` is fetched from.
#[must_use]
pub fn street_tile_url(z: u8, x: u32, y: u32) -> String {
    format!("https://tile.openstreetmap.org/{z}/{x}/{y}.png")
}

/// Where tile `z`/`x`/`y` is kept under the cache folder `root`.
#[must_use]
pub fn tile_cache_path(root: &Path, z: u8, x: u32, y: u32) -> PathBuf {
    root.join("openstreetmap")
        .join(z.to_string())
        .join(x.to_string())
        .join(format!("{y}.png"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_is_named_and_kept_by_its_zoom_column_and_row() {
        assert_eq!(
            street_tile_url(10, 815, 529),
            "https://tile.openstreetmap.org/10/815/529.png"
        );
        assert_eq!(
            tile_cache_path(Path::new("/c"), 10, 815, 529),
            Path::new("/c/openstreetmap/10/815/529.png")
        );
    }

    #[test]
    fn the_oldest_tiles_go_until_the_rest_fit() {
        let at = |secs| std::time::UNIX_EPOCH + Duration::from_secs(secs);
        let tile = |name: &str, bytes, secs| KeptTile {
            path: PathBuf::from(name),
            bytes,
            written: at(secs),
        };
        let kept = vec![
            tile("new", 40, 30),
            tile("old", 50, 10),
            tile("mid", 30, 20),
        ];
        assert_eq!(
            tiles_to_drop(kept.clone(), 120),
            Vec::<PathBuf>::new(),
            "fits"
        );
        assert_eq!(tiles_to_drop(kept.clone(), 80), [PathBuf::from("old")]);
        assert_eq!(
            tiles_to_drop(kept.clone(), 39),
            [
                PathBuf::from("old"),
                PathBuf::from("mid"),
                PathBuf::from("new")
            ]
        );
        assert_eq!(tiles_to_drop(Vec::new(), 0), Vec::<PathBuf>::new());
    }

    #[test]
    fn only_whole_images_are_tiles() {
        assert!(is_tile_image(b"\x89PNG\r\n\x1a\n...IEND\xae\x42\x60\x82"));
        assert!(!is_tile_image(b"\x89PNG\r\n\x1a\n..."), "cut short");
        assert!(is_tile_image(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0xFF, 0xD9]));
        assert!(is_tile_image(b"RIFF\x06\0\0\0WEBPVP"));
        assert!(!is_tile_image(b"RIFF\x40\0\0\0WEBPVP"), "cut short");
        assert!(!is_tile_image(b"<html>sign in</html>"));
        assert!(!is_tile_image(b""));
    }
}
