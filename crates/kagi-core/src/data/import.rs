//! Rows read from a file (CSV, JSON, GeoJSON, a Shapefile) turned into inserts for a table.

use std::io::Read;

use crate::{CellInput, ColumnValue, EditTarget, RowChange};

/// The most a file read into [`Records`] may take, read whole in memory (an archive's entry too).
pub const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

/// Whether `path` (a file's path or an archive entry's name) ends in `.ext`, any case.
pub(crate) fn has_extension(path: impl AsRef<std::path::Path>, ext: &str) -> bool {
    path.as_ref()
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// What `name` holds when it is larger than [`MAX_SOURCE_BYTES`].
pub(crate) fn too_large(name: &str) -> String {
    let mb = MAX_SOURCE_BYTES / (1024 * 1024);
    format!("{name} is larger than {mb} MB, the most a file can hold to import.")
}

/// All of `reader` (`name` in messages), refused past [`MAX_SOURCE_BYTES`].
pub(crate) fn read_capped(reader: impl Read, name: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    reader
        .take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("{name} couldn't be read ({e})."))?;
    if out.len() as u64 > MAX_SOURCE_BYTES {
        return Err(too_large(name));
    }
    Ok(out)
}

/// Rows read from a file the import panel doesn't read itself: column names, then each row's values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Records {
    /// The columns' names.
    pub columns: Vec<String>,
    /// Each row's values, one per column.
    pub rows: Vec<Vec<Option<String>>>,
}

impl Records {
    /// Attributes `names` plus a shape in a last column `geometry_key`; an attribute so named gives way.
    pub(crate) fn with_shapes(
        names: &[String],
        geometry_key: &str,
        rows: impl IntoIterator<Item = (Vec<Option<String>>, Option<String>)>,
    ) -> Self {
        let kept: Vec<usize> = (0..names.len())
            .filter(|ix| names[*ix] != geometry_key)
            .collect();
        let columns = kept
            .iter()
            .map(|ix| names[*ix].clone())
            .chain([geometry_key.to_owned()])
            .collect();
        let rows = rows
            .into_iter()
            .map(|(mut values, shape)| {
                kept.iter()
                    .map(|ix| values.get_mut(*ix).and_then(Option::take))
                    .chain([shape])
                    .collect()
            })
            .collect();
        Self { columns, rows }
    }
}

/**
 * An insert per row of `rows` giving only the mapped columns, so the others take their defaults.
 * `mapping[i]` is the column source column `i` fills; an empty cell in a non-text column is NULL.
 */
#[must_use]
pub fn insert_changes(
    target: &EditTarget,
    mapping: &[Option<usize>],
    rows: &[Vec<CellInput>],
) -> Vec<RowChange> {
    let mapped: Vec<(usize, usize)> = mapping
        .iter()
        .enumerate()
        .filter_map(|(source, target_ix)| Some((source, (*target_ix)?)))
        .filter(|(_, target_ix)| *target_ix < target.columns.len())
        .collect();
    rows.iter()
        .map(|row| RowChange::Insert {
            values: mapped
                .iter()
                .map(|&(source, target_ix)| {
                    let def = &target.columns[target_ix];
                    let text_like = is_text_type(&def.data_type);
                    let value = row
                        .get(source)
                        .cloned()
                        .flatten()
                        .filter(|cell| text_like || !cell.is_empty());
                    ColumnValue {
                        column: def.name.clone(),
                        data_type: def.data_type.clone(),
                        value,
                        binary: is_binary_type(&def.data_type),
                    }
                })
                .collect(),
        })
        .collect()
}

/// Whether a column of this type takes the empty string as a value.
fn is_text_type(data_type: &str) -> bool {
    let data_type = data_type.to_lowercase();
    // SQLite columns may have no declared type: anything goes there.
    data_type.is_empty()
        || ["char", "text", "clob", "string", "name", "citext"]
            .iter()
            .any(|t| data_type.contains(t))
}

/// Whether a column stores bytes, so the text is bound as its UTF-8 bytes.
fn is_binary_type(data_type: &str) -> bool {
    let data_type = data_type.to_lowercase();
    data_type.contains("blob") || data_type == "bytea"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ColumnDef;

    fn target() -> EditTarget {
        let column = |name: &str, data_type: &str| ColumnDef {
            name: name.into(),
            data_type: data_type.into(),
            nullable: true,
            primary_key: name == "id",
        };
        EditTarget {
            namespace: None,
            table: "t".into(),
            columns: vec![
                column("id", "INTEGER"),
                column("name", "varchar(20)"),
                column("born", "date"),
                column("photo", "bytea"),
            ],
        }
    }

    fn values(change: &RowChange) -> Vec<(&str, Option<&str>, bool)> {
        let RowChange::Insert { values } = change else {
            panic!("an insert");
        };
        values
            .iter()
            .map(|v| (v.column.as_str(), v.value.as_deref(), v.binary))
            .collect()
    }

    #[test]
    fn only_mapped_columns_are_given_and_empty_non_text_is_null() {
        // Source columns: born, name, (ignored), photo; `id` is left to its default.
        let mapping = [Some(2), Some(1), None, Some(3)];
        let rows = vec![
            vec![
                Some("1990-01-02".into()),
                Some(String::new()),
                Some("x".into()),
                Some("png".into()),
            ],
            vec![Some(String::new()), None, None, None],
        ];
        let changes = insert_changes(&target(), &mapping, &rows);
        assert_eq!(
            values(&changes[0]),
            [
                ("born", Some("1990-01-02"), false),
                ("name", Some(""), false),
                ("photo", Some("png"), true),
            ]
        );
        assert_eq!(
            values(&changes[1]),
            [
                ("born", None, false),
                ("name", None, false),
                ("photo", None, true)
            ],
            "an empty date is NULL; a NULL stays NULL"
        );
    }

    #[test]
    fn a_mapping_past_the_columns_is_ignored() {
        let changes = insert_changes(&target(), &[Some(9)], &[vec![Some("x".into())]]);
        assert_eq!(values(&changes[0]), []);
    }
}
