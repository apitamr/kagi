/*!
 * Moving files between a database's own storage and the disk. A session
 * hands out its [`Files`] at connect, so a transfer runs without its lock.
 */

use std::{
    fs::{self, File},
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
};

use crate::{Error, Result};

/// How far a transfer got.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Transfer {
    /// Bytes moved so far.
    pub bytes: u64,
    /// Bytes to move in all, as listed.
    pub total_bytes: u64,
    /// Files finished.
    pub files: usize,
    /// Files to move in all.
    pub total_files: usize,
    /// Whether folders are still being listed, so the totals still grow.
    pub listing: bool,
}

/// A size a download is asked about before going past: files or bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    /// Files.
    pub files: usize,
    /// Bytes.
    pub bytes: u64,
}

/// How big a folder's download gets before it asks whether to go on.
pub const BIG_DOWNLOAD: Limit = Limit {
    files: 10_000,
    bytes: 10 * 1024 * 1024 * 1024,
};

/// Largest file read to preview; a bigger one opens in its own app.
pub const PREVIEW_CAP: u64 = 8 * 1024 * 1024;

/// What a file is to the value panel's preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// Read and shown: text, a picture the panel draws, or a hex dump.
    Previewed,
    /// What the panel can't show, by what it is: it opens in its own app.
    InApp(&'static str),
}

impl FileKind {
    /// Whether the system's previewer (Quick Look) shows such a file: all but archives.
    #[must_use]
    pub fn previews_elsewhere(self) -> bool {
        self != Self::InApp("archive")
    }
}

const IN_APP: [(&str, &[&str]); 6] = [
    (
        "video",
        &[
            "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "3gp",
        ],
    ),
    (
        "sound",
        &[
            "mp3", "wav", "flac", "m4a", "aac", "ogg", "oga", "opus", "aif", "aiff", "wma", "mid",
            "midi",
        ],
    ),
    ("PDF", &["pdf"]),
    (
        "document",
        &[
            "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "key", "pages",
            "numbers", "rtf", "epub",
        ],
    ),
    (
        "archive",
        &[
            "zip", "tar", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "dmg", "iso",
        ],
    ),
    (
        "picture",
        &["heic", "heif", "avif", "psd", "raw", "cr2", "nef", "dng"],
    ),
];

/// What file `name` is to its preview, by its extension, else by `content_type`.
#[must_use]
pub fn file_kind(name: &str, content_type: Option<&str>) -> FileKind {
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    if let Some(extension) = extension {
        for (kind, extensions) in IN_APP {
            if extensions.contains(&extension.as_str()) {
                return FileKind::InApp(kind);
            }
        }
    }
    let content_type = content_type.unwrap_or_default().to_ascii_lowercase();
    if content_type.starts_with("video/") {
        FileKind::InApp("video")
    } else if content_type.starts_with("audio/") {
        FileKind::InApp("sound")
    } else if content_type == "application/pdf" {
        FileKind::InApp("PDF")
    } else {
        FileKind::Previewed
    }
}

impl Transfer {
    /// Whether its totals are past `limit`, in files or bytes.
    #[must_use]
    pub fn past(&self, limit: Limit) -> bool {
        self.total_files > limit.files || self.total_bytes > limit.bytes
    }
}

/// One file or folder to download (a folder's `path` ends in `/`), and where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    /// Its path in the store.
    pub path: String,
    /// Where it goes.
    pub to: PathBuf,
    /// Whether a file already at `to` is replaced; otherwise the download is refused.
    pub replace: bool,
}

/// One file to upload: where it is on the disk, and the key it gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    /// The file.
    pub from: PathBuf,
    /// Its key in the store (`reports/2026/october.csv`).
    pub key: String,
}

/// A session's files, reachable without its lock.
pub trait Files: Send + Sync {
    /**
     * The store whose files table `table` of `namespace` lists, as the
     * other methods name it; `None` when its rows aren't files.
     */
    fn store(&self, namespace: &str, _table: &str) -> Option<String> {
        Some(namespace.to_owned())
    }

    /// Whether [`Self::make_folder`] makes an empty folder (a NATS object store has none).
    fn makes_folders(&self) -> bool {
        true
    }

    /**
     * Writes each of `items` of `namespace` to the disk and returns what
     * was moved. A folder's files come as it is listed, so `progress`'s
     * totals grow ([`Transfer::listing`]). `go_on` is asked once, when a
     * folder passes [`BIG_DOWNLOAD`]; `false` stops it as `cancel` does.
     * The files written before a stop or a failure stay.
     *
     * # Errors
     * [`Error::Cancelled`] when stopped; [`Error::Connection`] or [`Error::Query`] when the store fails or a file can't be written where it should go.
     */
    fn download(
        &self,
        namespace: &str,
        items: &[Download],
        progress: &mut dyn FnMut(Transfer),
        cancel: &AtomicBool,
        go_on: &dyn Fn(Transfer) -> bool,
    ) -> Result<Transfer>;

    /**
     * Puts each of `items`' files into `namespace` under its key, replacing
     * an object there, and returns what was moved; stops when `cancel` is set.
     *
     * # Errors
     * As for [`Self::download`]; the files sent before a failure stay.
     */
    fn upload(
        &self,
        namespace: &str,
        items: &[Upload],
        progress: &mut dyn FnMut(Transfer),
        cancel: &AtomicBool,
    ) -> Result<Transfer>;

    /**
     * Makes folder `key` (ending in `/`) in `namespace`.
     *
     * # Errors
     * [`Error::Query`] when the folder is there already; that or [`Error::Connection`] when the store fails.
     */
    fn make_folder(&self, namespace: &str, key: &str) -> Result<()>;

    /**
     * Which of `keys` name objects in `namespace` already.
     *
     * # Errors
     * [`Error::Connection`] or [`Error::Query`] when the store fails.
     */
    fn existing(&self, namespace: &str, keys: &[String]) -> Result<Vec<String>>;
}

/**
 * Where object `key`, found under folder `prefix`, goes inside folder `to`.
 * A key that would leave `to` (a `..`, an absolute path) is refused.
 *
 * # Errors
 * [`Error::Query`] naming the key.
 */
pub fn download_path(to: &Path, prefix: &str, key: &str) -> Result<PathBuf> {
    let rest = key.strip_prefix(prefix).unwrap_or(key);
    let mut path = to.to_path_buf();
    for part in rest.split('/').filter(|part| !part.is_empty()) {
        let mut components = Path::new(part).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(name)), None) => path.push(name),
            _ => {
                return Err(Error::Query(format!(
                    "{key} isn't downloaded: its name would leave the folder"
                )));
            }
        }
    }
    if path == to {
        return Err(Error::Query(format!("{key} names no file")));
    }
    Ok(path)
}

/**
 * Takes `file` for a download: refused when another object goes there too,
 * or (unless `replace`) a file is there already.
 *
 * # Errors
 * [`Error::Query`] saying which.
 */
pub fn claim_download<S: std::hash::BuildHasher>(
    targets: &mut std::collections::HashSet<PathBuf, S>,
    file: &Path,
    replace: bool,
) -> Result<()> {
    if !targets.insert(file.to_path_buf()) {
        return Err(Error::Query(format!(
            "Two of these would be saved as {}: download them apart",
            file.display()
        )));
    }
    if !replace && file.exists() {
        return Err(Error::Query(format!(
            "{} is there already: download into another folder",
            file.display()
        )));
    }
    Ok(())
}

/**
 * Writes `file` (and its folders) through `write`; a failed write leaves no half file.
 *
 * # Errors
 * [`Error::Query`] when the file can't be made or written, or `write`'s own error.
 */
pub fn write_new_file(
    file: &Path,
    write: impl FnOnce(&mut dyn std::io::Write) -> Result<u64>,
) -> Result<u64> {
    let failed = |error: std::io::Error| {
        Error::Query(format!("Could not write {}: {error}", file.display()))
    };
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(failed)?;
    }
    let mut out = File::create(file).map_err(failed)?;
    let written = write(&mut out);
    if written.is_err() {
        drop(out);
        let _ = fs::remove_file(file);
    }
    written
}

/// `bytes` as people read sizes: `512 B`, `3.2 KB`, `10.0 MB`.
#[must_use]
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    // Up a unit at what would round to 1024.0 too.
    while size >= 1023.95 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_land_under_the_folder_and_never_outside() {
        let to = Path::new("/tmp/out");
        assert_eq!(
            download_path(to, "photos/", "photos/2026/cat.png").unwrap(),
            Path::new("/tmp/out/2026/cat.png")
        );
        assert_eq!(
            download_path(to, "", "a//b.txt").unwrap(),
            Path::new("/tmp/out/a/b.txt"),
            "empty parts are skipped"
        );
        assert_eq!(
            download_path(to, "x/", "x/caf\u{e9} & co.txt").unwrap(),
            Path::new("/tmp/out/caf\u{e9} & co.txt")
        );
        for bad in ["x/../etc/passwd", "x/./a", "x/"] {
            assert!(download_path(to, "x/", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn past_a_limit_is_past_either_of_its_sizes() {
        let limit = Limit {
            files: 2,
            bytes: 10,
        };
        let at = Transfer {
            total_files: 2,
            total_bytes: 10,
            ..Transfer::default()
        };
        assert!(!at.past(limit), "at it is not past it");
        assert!(
            Transfer {
                total_files: 3,
                ..at
            }
            .past(limit)
        );
        assert!(
            Transfer {
                total_bytes: 11,
                ..at
            }
            .past(limit)
        );
    }

    #[test]
    fn sizes_read_as_people_say_them() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1024), "1.0 KB");
        assert_eq!(size_text(10 * 1024 * 1024), "10.0 MB");
        assert_eq!(size_text(1024 * 1024 - 1), "1.0 MB", "not 1024.0 KB");
        assert_eq!(size_text(u64::MAX), "16384.0 PB");
    }

    #[test]
    fn a_failed_write_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("deep/a.txt");
        let written = write_new_file(&file, |out| {
            out.write_all(b"hi")
                .map_err(|e| Error::Query(e.to_string()))?;
            Ok(2)
        });
        assert_eq!(written.unwrap(), 2);
        assert_eq!(std::fs::read(&file).unwrap(), b"hi");
        let stopped = write_new_file(&file, |out| {
            out.write_all(b"half").ok();
            Err(Error::Cancelled)
        });
        assert!(matches!(stopped, Err(Error::Cancelled)));
        assert!(!file.exists());
    }

    #[test]
    fn media_opens_in_its_app_and_the_rest_previews() {
        assert_eq!(file_kind("promo.MP4", None), FileKind::InApp("video"));
        assert_eq!(file_kind("song.flac", None), FileKind::InApp("sound"));
        assert_eq!(file_kind("q3.pdf", None), FileKind::InApp("PDF"));
        assert_eq!(file_kind("plan.docx", None), FileKind::InApp("document"));
        assert_eq!(file_kind("backup.tar.gz", None), FileKind::InApp("archive"));
        assert_eq!(file_kind("me.heic", None), FileKind::InApp("picture"));
        assert_eq!(
            file_kind("clip", Some("video/webm")),
            FileKind::InApp("video")
        );
        assert_eq!(
            file_kind("talk", Some("Audio/MPEG")),
            FileKind::InApp("sound")
        );
        assert_eq!(
            file_kind("scan", Some("application/pdf")),
            FileKind::InApp("PDF")
        );
        for name in [
            "notes.md",
            "cat.png",
            "logo.svg",
            "data.json",
            "Makefile",
            ".env",
        ] {
            assert_eq!(file_kind(name, None), FileKind::Previewed, "{name}");
        }
        assert_eq!(file_kind("README", Some("text/plain")), FileKind::Previewed);
        assert!(file_kind("q3.pdf", None).previews_elsewhere());
        assert!(!file_kind("backup.zip", None).previews_elsewhere());
    }
}
