//! Shapefiles to import: a `.shp` with the files beside it, or a `.zip` of them, read into [`Records`].

mod bytes;
mod dbf;
mod prj;
mod shp;

use std::path::{Path, PathBuf};

use crate::Records;
use crate::{
    data::import::{has_extension, read_capped},
    geo::geometry::column_dims,
};

/// The files a Shapefile is made of, read.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ShapefileFiles {
    /// The `.shp` file's bytes.
    pub shp: Vec<u8>,
    /// The `.dbf` file's bytes, the attributes.
    pub dbf: Option<Vec<u8>>,
    /// The `.prj` file's text, the coordinate system.
    pub prj: Option<String>,
    /// The `.cpg` file's text, the `.dbf`'s encoding.
    pub cpg: Option<String>,
}

/// Whether `path` is a Shapefile to read with [`ShapefileFiles::read`]: a `.shp` or a `.zip`.
#[must_use]
pub fn is_shapefile(path: &Path) -> bool {
    has_extension(path, "shp") || has_extension(path, "zip")
}

impl ShapefileFiles {
    /**
     * Reads the Shapefile at `path`: a `.shp` with its files beside it, or the first in a `.zip`.
     *
     * # Errors
     * The file can't be read, is too large, or a zip holds no `.shp`.
     */
    pub fn read(path: &Path) -> Result<Self, String> {
        if has_extension(path, "zip") {
            return Self::from_zip(&read_file(path)?);
        }
        let beside = |ext: &str| sibling(path, ext);
        Ok(Self {
            shp: read_file(path)?,
            dbf: beside("dbf").map(|p| read_file(&p)).transpose()?,
            prj: beside("prj").map(|p| read_text(&p)).transpose()?,
            cpg: beside("cpg").map(|p| read_text(&p)).transpose()?,
        })
    }

    /**
     * The first `.shp` in the zip archive `bytes`, with its files (`__MACOSX` copies skipped).
     *
     * # Errors
     * Not a zip, no `.shp` in it, or an entry too large or unreadable.
     */
    pub fn from_zip(bytes: &[u8]) -> Result<Self, String> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|e| format!("this isn't a zip file ({e})."))?;
        let names = archive
            .file_names()
            .map(|name| name.map(std::borrow::Cow::into_owned))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let shp = names
            .iter()
            .filter(|name| !name.starts_with("__MACOSX/"))
            .find(|name| has_extension(name, "shp"))
            .ok_or("the zip file holds no .shp file.")?;
        let stem = &shp[..shp.len() - ".shp".len()];
        let mut entry = |ext: &str| -> Result<Option<Vec<u8>>, String> {
            // Any case, as the files beside a .shp on disk are found.
            let Some(name) = names.iter().find(|name| {
                name.len() == stem.len() + 1 + ext.len()
                    && name.is_char_boundary(stem.len())
                    && name[..stem.len()].eq_ignore_ascii_case(stem)
                    && has_extension(name, ext)
            }) else {
                return Ok(None);
            };
            let file = archive.by_name(name).map_err(|e| e.to_string())?;
            read_capped(file, name).map(Some)
        };
        let text = |bytes: Option<Vec<u8>>| bytes.map(|b| String::from_utf8_lossy(&b).into_owned());
        Ok(Self {
            shp: entry("shp")?.unwrap_or_default(),
            dbf: entry("dbf")?,
            prj: text(entry("prj")?),
            cpg: text(entry("cpg")?),
        })
    }

    fn srid(&self) -> Option<u32> {
        self.prj.as_deref().and_then(prj::srid_of)
    }
}

/**
 * `files` as records to import: each record's attributes, then its shape as EWKT under `geometry_key`.
 *
 * # Errors
 * A `.shp` or `.dbf` that isn't one or is cut short.
 */
pub fn shapefile_records(
    files: &ShapefileFiles,
    geometry_key: &str,
    column_type: Option<&str>,
) -> Result<Records, String> {
    let shapes = shp::read_shapes(&files.shp, column_dims(column_type))?;
    let utf8 = files
        .cpg
        .as_deref()
        .is_some_and(|cpg| cpg.trim().to_ascii_uppercase().replace('-', "") == "UTF8");
    let table = match &files.dbf {
        Some(bytes) => dbf::read_table(bytes, utf8)?,
        None => dbf::Table::default(),
    };
    let prefix = files.srid().map_or_default(|srid| format!("SRID={srid};"));
    let mut values = table.rows.into_iter();
    let rows = shapes.into_iter().map(|shape| {
        (
            values.next().unwrap_or_default(),
            shape.map(|wkt| format!("{prefix}{wkt}")),
        )
    });
    Ok(Records::with_shapes(&table.names, geometry_key, rows))
}

fn sibling(path: &Path, ext: &str) -> Option<PathBuf> {
    [ext.to_owned(), ext.to_ascii_uppercase()]
        .into_iter()
        .map(|ext| path.with_extension(ext))
        .find(|candidate| candidate.is_file())
}

fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path)
        .map_err(|e| format!("{} couldn't be read ({e}).", path.display()))?;
    read_capped(file, &path.display().to_string())
}

fn read_text(path: &Path) -> Result<String, String> {
    read_file(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests;
