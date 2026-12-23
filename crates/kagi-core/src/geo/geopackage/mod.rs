//! GeoPackage layers to import: a `.gpkg` is a SQLite database, read into [`Records`]. No GPUI.

mod blob;

use std::path::Path;

use rusqlite::{Connection, OpenFlags, types::ValueRef};

use crate::Records;
use crate::{
    data::import::{MAX_SOURCE_BYTES, has_extension, too_large},
    geo::geometry::column_dims,
};

/// Whether `path` is a GeoPackage, by its extension.
#[must_use]
pub fn is_geopackage(path: &Path) -> bool {
    has_extension(path, "gpkg")
}

/// A GeoPackage layer read to import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeoPackageLayer {
    /// The layer's table, as the file names it.
    pub name: String,
    /// Its rows, the shape last under the table's spatial column.
    pub records: Records,
}

struct Layer {
    table: String,
    column: String,
    srid: Option<u32>,
}

/**
 * The layer of `path` named `prefer` (any case), else its first, shapes as EWKT under `geometry_key`.
 *
 * # Errors
 * Not a GeoPackage, no feature tables, an unreadable shape, or a layer too large to import.
 */
pub fn geopackage_records(
    path: &Path,
    prefer: &str,
    geometry_key: &str,
    column_type: Option<&str>,
) -> Result<GeoPackageLayer, String> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("{} couldn't be opened ({e}).", path.display()))?;
    let layers = layers(&db)?;
    let layer = layers
        .iter()
        .find(|layer| layer.table.eq_ignore_ascii_case(prefer))
        .or_else(|| layers.first())
        .ok_or("the GeoPackage has no feature tables.")?;
    let records = read_layer(&db, layer, geometry_key, column_type)?;
    Ok(GeoPackageLayer {
        name: layer.table.clone(),
        records,
    })
}

fn layers(db: &Connection) -> Result<Vec<Layer>, String> {
    let not_one = |e: rusqlite::Error| format!("this isn't a GeoPackage ({e}).");
    let mut statement = db
        .prepare(
            "SELECT c.table_name, g.column_name, s.organization, s.organization_coordsys_id \
             FROM gpkg_contents c \
             JOIN gpkg_geometry_columns g ON g.table_name = c.table_name \
             LEFT JOIN gpkg_spatial_ref_sys s ON s.srs_id = g.srs_id \
             WHERE c.data_type = 'features' ORDER BY c.rowid",
        )
        .map_err(not_one)?;
    let rows = statement
        .query_map([], |row| {
            let organization: Option<String> = row.get(2)?;
            let code: Option<i64> = row.get(3)?;
            Ok(Layer {
                table: row.get(0)?,
                column: row.get(1)?,
                srid: organization
                    .filter(|org| org.eq_ignore_ascii_case("EPSG"))
                    .and(code)
                    .and_then(|code| u32::try_from(code).ok())
                    .filter(|code| *code > 0),
            })
        })
        .map_err(not_one)?;
    rows.collect::<Result<_, _>>().map_err(not_one)
}

fn read_layer(
    db: &Connection,
    layer: &Layer,
    geometry_key: &str,
    column_type: Option<&str>,
) -> Result<Records, String> {
    let failed = |e: rusqlite::Error| format!("{} couldn't be read ({e}).", layer.table);
    let mut statement = db
        .prepare(&format!("SELECT * FROM {}", quote(&layer.table)))
        .map_err(failed)?;
    let names: Vec<String> = statement
        .column_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let shape_at = names
        .iter()
        .position(|name| name.eq_ignore_ascii_case(&layer.column))
        .ok_or_else(|| format!("{} has no column {}.", layer.table, layer.column))?;
    let keep = column_dims(column_type);
    let prefix = layer.srid.map_or_default(|srid| format!("SRID={srid};"));
    let attributes: Vec<String> = names
        .iter()
        .enumerate()
        .filter(|(ix, _)| *ix != shape_at)
        .map(|(_, name)| name.clone())
        .collect();

    let mut rows = Vec::new();
    let mut size = 0;
    let mut query = statement.query([]).map_err(failed)?;
    while let Some(row) = query.next().map_err(failed)? {
        let mut values = Vec::with_capacity(attributes.len());
        let mut shape = None;
        for ix in 0..names.len() {
            let value = row.get_ref(ix).map_err(failed)?;
            if ix == shape_at {
                shape = match value {
                    ValueRef::Blob(bytes) => {
                        let wkt = blob::ewkt(bytes, keep).map_err(|e| {
                            format!("row {} of {}: {e}", rows.len() + 1, layer.table)
                        })?;
                        Some(format!("{prefix}{wkt}"))
                    }
                    _ => None,
                };
            } else {
                values.push(text_of(value));
            }
        }
        size += values.iter().flatten().map(String::len).sum::<usize>()
            + shape.as_ref().map_or(0, String::len);
        if size as u64 > MAX_SOURCE_BYTES {
            return Err(too_large(&layer.table));
        }
        rows.push((values, shape));
    }
    Ok(Records::with_shapes(&attributes, geometry_key, rows))
}

fn text_of(value: ValueRef) -> Option<String> {
    match value {
        ValueRef::Null => None,
        ValueRef::Integer(n) => Some(n.to_string()),
        ValueRef::Real(n) => Some(n.to_string()),
        ValueRef::Text(text) => Some(String::from_utf8_lossy(text).into_owned()),
        ValueRef::Blob(bytes) => Some(
            std::iter::once("\\x".to_owned())
                .chain(bytes.iter().map(|b| format!("{b:02x}")))
                .collect(),
        ),
    }
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
mod tests;
