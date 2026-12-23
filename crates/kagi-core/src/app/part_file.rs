/*!
 * Putting a file in place whole or not at all: written beside its target under a name of its
 * own, then moved over it, so a crash leaves the old file or none, never half of one.
 */

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

/// The extension of a [`PartFile`] before it is moved into place; a crash's leftovers have it.
pub const PART_EXTENSION: &str = "part";

/// How sure a replaced file must be to survive a power cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// On disk before it replaces the old one: slow, but never an empty file after a power cut.
    Durable,
    /// Left to the system to write: a power cut may lose it, which a cache can bear.
    Cache,
}

/// A file written beside `target` to replace it on [`Self::commit`]; dropped without, it is removed.
#[derive(Debug)]
pub struct PartFile {
    open: Option<(File, PathBuf)>,
    target: PathBuf,
}

impl PartFile {
    /**
     * Starts a file to replace `target`, making its folder when missing.
     *
     * # Errors
     * The folder or the file can't be made.
     */
    pub fn create(target: &Path) -> io::Result<Self> {
        static WRITES: AtomicUsize = AtomicUsize::new(0);
        if let Some(folder) = target.parent() {
            fs::create_dir_all(folder)?;
        }
        let turn = WRITES.fetch_add(1, Ordering::Relaxed);
        let mut name = target.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{}-{turn}.{PART_EXTENSION}", std::process::id()));
        let part = target.with_file_name(name);
        Ok(Self {
            open: Some((File::create(&part)?, part)),
            target: target.to_path_buf(),
        })
    }

    /**
     * Lets it run as a program once in place (an AppImage); nothing to do off Unix.
     *
     * # Errors
     * Its permissions can't be set.
     */
    pub fn executable(&self) -> io::Result<()> {
        #[cfg(unix)]
        if let Some((_, part)) = &self.open {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(part, fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    }

    /**
     * Moves it over its target, on disk first when `durability` says.
     *
     * # Errors
     * The write or the move failing; the part file is removed.
     */
    pub fn commit(mut self, durability: Durability) -> io::Result<()> {
        let Some((file, part)) = self.open.take() else {
            return Ok(());
        };
        let done = match durability {
            Durability::Durable => file.sync_all(),
            Durability::Cache => Ok(()),
        }
        .and_then(|()| {
            drop(file);
            fs::rename(&part, &self.target)
        });
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        done
    }
}

impl Write for PartFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match &mut self.open {
            Some((file, _)) => file.write(bytes),
            None => Err(io::Error::other("already committed")),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.open.as_mut().map_or(Ok(()), |(file, _)| file.flush())
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if let Some((file, part)) = self.open.take() {
            drop(file);
            let _ = fs::remove_file(part);
        }
    }
}

/**
 * Puts `bytes` at `path` whole or not at all (see [`PartFile`]).
 *
 * # Errors
 * The folder, the write or the move failing; nothing is left behind.
 */
pub fn replace_file(path: &Path, bytes: &[u8], durability: Durability) -> io::Result<()> {
    let mut part = PartFile::create(path)?;
    part.write_all(bytes)?;
    part.commit(durability)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_file_is_whole_and_leaves_nothing_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep/in/it.png");
        replace_file(&path, b"first", Durability::Durable).unwrap();
        replace_file(&path, b"second", Durability::Cache).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let beside: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(beside.len(), 1, "no part file left");
        let blocked = dir.path().join("deep");
        assert!(replace_file(&blocked, b"x", Durability::Cache).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_part_file_dropped_unfinished_leaves_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app");
        fs::write(&path, b"old").unwrap();
        let mut part = PartFile::create(&path).unwrap();
        part.write_all(b"half").unwrap();
        drop(part);
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            1,
            "the part removed"
        );

        let mut part = PartFile::create(&path).unwrap();
        part.write_all(b"new").unwrap();
        part.executable().unwrap();
        part.commit(Durability::Durable).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
    }
}
