//! Reading and writing the app's small TOML files (profiles, settings).

use std::{
    fmt::Write as _,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use serde::{Serialize, de::DeserializeOwned};

use crate::{ConnectionId, Durability, Error, Result, replace_file};

/**
 * Reads and parses `path`; `None` if the file does not exist yet.
 *
 * # Errors
 * [`Error::Storage`] if it exists but cannot be read or parsed.
 */
pub(crate) fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(storage_error(path, "read", error)),
    };
    toml::from_str(&text)
        .map(Some)
        .map_err(|error| storage_error(path, "parse", error))
}

/**
 * Writes `value` to `path`, creating its folder, through a temporary file renamed over the old one.
 *
 * # Errors
 * [`Error::Storage`] if it cannot be encoded or written.
 */
pub(crate) fn write<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text =
        toml::to_string_pretty(value).map_err(|error| storage_error(path, "encode", error))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)
            .map_err(|error| storage_error(path, "create the folder for", error))?;
    }
    replace_file(path, text.as_bytes(), Durability::Durable)
        .map_err(|error| storage_error(path, "write", error))
}

/**
 * Adds `value` to the end of `path`, creating it and its folder: for arrays of tables, which TOML
 * lets go on there. What a failed write left is taken off again.
 *
 * # Errors
 * [`Error::Storage`] if it cannot be encoded or written.
 */
pub(crate) fn append<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text =
        toml::to_string_pretty(value).map_err(|error| storage_error(path, "encode", error))?;
    let write = || {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        let len = file.metadata()?.len();
        let written = file
            .write_all(format!("{text}\n").as_bytes())
            .and_then(|()| file.sync_data());
        if written.is_err() {
            file.set_len(len).ok();
        }
        written
    };
    write().map_err(|error| storage_error(path, "write", error))
}

/// The file in `dir` for `connection`'s own data, named so no id can reach outside the folder.
pub(crate) fn connection_file(dir: &Path, connection: &ConnectionId) -> PathBuf {
    let id = &connection.0;
    let plain = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let stem = if plain {
        id.clone()
    } else {
        id.bytes().fold(String::from("x"), |mut stem, byte| {
            // Writing to a String cannot fail.
            let _ = write!(stem, "{byte:02x}");
            stem
        })
    };
    dir.join(format!("{stem}.toml"))
}

/// The connection whose id [`connection_file`] had to write in hex as `path`'s name.
pub(crate) fn connection_of(path: &Path) -> Option<ConnectionId> {
    let hex = path.file_stem()?.to_str()?.strip_prefix('x')?;
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok().map(ConnectionId)
}

/// "Could not read /path: reason".
pub(crate) fn storage_error(path: &Path, action: &str, error: impl std::fmt::Display) -> Error {
    Error::Storage(format!("Could not {action} {}: {error}", path.display()))
}
