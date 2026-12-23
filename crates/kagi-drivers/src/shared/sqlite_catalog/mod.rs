/*!
 * SQLite's schema read through its own SQL (`sqlite_master` and the
 * `pragma_*` table functions), so a local file (`rusqlite`) and a libSQL
 * server (Turso, over HTTP) share it: each answers [`Rows`].
 *
 * A schema's tables and columns come in one query, as a server round trip
 * costs more than the query; a view that can't list its columns fails it, and
 * then each table is read on its own.
 */

mod structure;

use kagi_core::{
    BuiltinFunction, Catalog, ColumnDef, DbObject, Error, Namespace, Result, TableDef, TableKind,
    Value, quote_identifier,
};

pub(crate) use structure::{namespace_keys, read as structure};

/// What runs SQLite's statements: a file or a libSQL server.
pub(crate) trait Rows {
    /**
     * The rows of `sql`, its `?` bound to `params` as text.
     *
     * # Errors
     * [`Error::Query`] when the statement fails.
     */
    fn rows(&mut self, sql: &str, params: &[&str]) -> Result<Vec<Vec<Value>>>;

    /**
     * The rows of each of `queries`, whose failures don't stop the next: in one round trip where
     * the driver can.
     *
     * # Errors
     * The connection failing.
     */
    fn rows_of(&mut self, queries: &[(&str, &[&str])]) -> Result<Vec<Found>> {
        Ok(queries
            .iter()
            .map(|(sql, params)| self.rows(sql, params))
            .collect())
    }
}

/// A query's rows, or why it failed.
pub(crate) type Found = Result<Vec<Vec<Value>>>;

/// The next of [`Rows::rows_of`]'s answers.
fn next(found: &mut impl Iterator<Item = Found>) -> Found {
    found
        .next()
        .unwrap_or_else(|| Err(Error::Query("SQLite answered too little".into())))
}

/**
 * Every schema's tables and views with their columns, and SQLite's own
 * functions.
 *
 * # Errors
 * [`Error::Query`] when the schemas or tables can't be listed.
 */
pub(crate) fn catalog(db: &mut dyn Rows) -> Result<Catalog> {
    let listed = "SELECT name FROM pragma_database_list WHERE name <> 'temp' ORDER BY seq";
    let mut found = db.rows_of(&[(listed, &[]), (FUNCTIONS, &[])])?.into_iter();
    let names: Vec<String> = next(&mut found)?
        .iter()
        .map(|row| text(row.first()))
        .collect();
    let functions = functions(next(&mut found));
    let joined: Vec<String> = names.iter().map(|name| joined_sql(name)).collect();
    let params: Vec<[&str; 1]> = names.iter().map(|name| [name.as_str()]).collect();
    let queries: Vec<(&str, &[&str])> = joined
        .iter()
        .zip(&params)
        .map(|(sql, name)| (sql.as_str(), name.as_slice()))
        .collect();
    let found = db.rows_of(&queries)?;
    let namespaces = names
        .iter()
        .zip(found)
        .map(|(name, found)| {
            Ok(Namespace {
                tables: match found {
                    Ok(rows) => group_columns(&rows),
                    Err(_) => tables_one_by_one(db, name)?,
                },
                name: name.clone(),
                ..Namespace::default()
            })
        })
        .collect::<Result<_>>()?;
    Ok(Catalog {
        namespaces,
        functions,
        ..Catalog::default()
    })
}

/**
 * A view's `CREATE VIEW` as the database keeps it; SQLite has no other
 * objects with a definition.
 *
 * # Errors
 * [`Error::Query`] for another object, or one no longer there.
 */
pub(crate) fn definition(db: &mut dyn Rows, object: &DbObject) -> Result<String> {
    let DbObject::View { namespace, name } = object else {
        return Err(Error::Query("SQLite has no such objects.".into()));
    };
    let sql = format!(
        "SELECT sql FROM {}.sqlite_master WHERE type = 'view' AND name = ?1",
        quote_identifier(namespace)
    );
    db.rows(&sql, &[name])?
        .first()
        .map(|row| format!("{};", text(row.first())))
        .ok_or_else(|| Error::gone(name))
}

const FUNCTIONS: &str = "SELECT name, max(narg) FROM pragma_function_list \
     WHERE builtin AND name GLOB '[a-z]*' GROUP BY name ORDER BY name";

/// None where the list can't be read.
fn functions(found: Found) -> Vec<BuiltinFunction> {
    found.map_or_default(|rows| {
        rows.iter()
            .map(|row| BuiltinFunction {
                name: text(row.first()),
                args: if int(row.get(1)) == 0 {
                    "()"
                } else {
                    "(\u{2026})"
                }
                .into(),
            })
            .collect()
    })
}

/// The tables and views, not SQLite's own.
const SHOWN: &str = "m.type IN ('table', 'view') AND substr(m.name, 1, 7) <> 'sqlite_'";

/// Every table of `schema` with its columns.
fn joined_sql(schema: &str) -> String {
    let source = format!("{}.sqlite_master AS m", quote_identifier(schema));
    format!(
        "SELECT m.name, m.type, p.name, p.type, p.\"notnull\", p.pk FROM {source} \
         LEFT JOIN pragma_table_info(m.name, ?1) AS p WHERE {SHOWN} ORDER BY m.name, p.cid"
    )
}

/// [`joined_sql`]'s tables where a view that can't list its columns fails it.
fn tables_one_by_one(db: &mut dyn Rows, schema: &str) -> Result<Vec<TableDef>> {
    let source = format!("{}.sqlite_master AS m", quote_identifier(schema));
    let listed = db.rows(
        &format!("SELECT m.name, m.type FROM {source} WHERE {SHOWN} ORDER BY m.name"),
        &[],
    )?;
    listed
        .iter()
        .map(|row| {
            let name = text(row.first());
            /*
             * Kept with no columns rather than failing the catalog, unless
             * the connection itself failed.
             */
            let columns = match columns(db, schema, &name) {
                Ok(columns) => columns,
                Err(Error::Query(_)) => Vec::new(),
                Err(error) => return Err(error),
            };
            Ok(TableDef {
                columns,
                kind: kind(row.get(1)),
                name,
                publish: None,
                caution: None,
            })
        })
        .collect()
}

fn columns(db: &mut dyn Rows, schema: &str, table: &str) -> Result<Vec<ColumnDef>> {
    let rows = db.rows(
        "SELECT name, type, \"notnull\", pk FROM pragma_table_info(?1, ?2) ORDER BY cid",
        &[table, schema],
    )?;
    let mut columns: Vec<ColumnDef> = rows.iter().map(|row| column(row)).collect();
    mark_rowid(&mut columns);
    Ok(columns)
}

/**
 * The joined query's rows (table, its type, then a column's name, type,
 * not-null and key flags, all null for a table without columns) as tables.
 */
fn group_columns(rows: &[Vec<Value>]) -> Vec<TableDef> {
    let mut tables: Vec<TableDef> = Vec::new();
    for row in rows {
        let name = text(row.first());
        if tables.last().is_none_or(|table| table.name != name) {
            tables.push(TableDef {
                name,
                kind: kind(row.get(1)),
                columns: Vec::new(),
                publish: None,
                caution: None,
            });
        }
        if let (Some(table), Some(rest)) = (tables.last_mut(), row.get(2..))
            && !matches!(rest.first(), None | Some(Value::Null))
        {
            table.columns.push(column(rest));
        }
    }
    for table in &mut tables {
        mark_rowid(&mut table.columns);
    }
    tables
}

/// A column from `pragma_table_info`'s name, type, not-null and key.
fn column(row: &[Value]) -> ColumnDef {
    ColumnDef {
        name: text(row.first()),
        data_type: text(row.get(1)),
        nullable: int(row.get(2)) == 0,
        primary_key: int(row.get(3)) > 0,
    }
}

fn kind(value: Option<&Value>) -> TableKind {
    if text(value) == "view" {
        TableKind::View
    } else {
        TableKind::Table
    }
}

fn mark_rowid(columns: &mut [ColumnDef]) {
    let alias = rowid_alias(
        columns
            .iter()
            .map(|c| (c.primary_key, c.data_type.as_str())),
    );
    if let Some(column) = alias.and_then(|ix| columns.get_mut(ix)) {
        column.nullable = false;
    }
}

/**
 * The rowid under another name (a lone `INTEGER PRIMARY KEY`). SQLite reports
 * it as nullable, but a NULL there gets the next rowid.
 */
fn rowid_alias<'a>(columns: impl Iterator<Item = (bool, &'a str)>) -> Option<usize> {
    let keys: Vec<(usize, &str)> = columns
        .enumerate()
        .filter(|(_, (key, _))| *key)
        .map(|(ix, (_, data_type))| (ix, data_type))
        .collect();
    match keys.as_slice() {
        [(ix, data_type)] if data_type.eq_ignore_ascii_case("INTEGER") => Some(*ix),
        _ => None,
    }
}

/// A cell as text: empty for NULL or a missing cell.
pub(crate) fn text(value: Option<&Value>) -> String {
    value
        .and_then(Value::export_text)
        .map_or_default(String::from)
}

/// A cell as a number: 0 for NULL or anything else.
pub(crate) fn int(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Int(int)) => *int,
        Some(Value::Text(text)) => text.parse().unwrap_or_default(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[Value]) -> Vec<Value> {
        cells.to_vec()
    }

    #[test]
    fn joined_rows_become_tables_with_their_columns() {
        let t = |s: &str| Value::Text(s.into());
        let rows = [
            row(&[
                t("a"),
                t("table"),
                t("id"),
                t("INTEGER"),
                Value::Int(0),
                Value::Int(1),
            ]),
            row(&[
                t("a"),
                t("table"),
                t("name"),
                t("TEXT"),
                Value::Int(1),
                Value::Int(0),
            ]),
            row(&[
                t("empty"),
                t("view"),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
            ]),
        ];
        let tables = group_columns(&rows);
        assert_eq!(tables.len(), 2);
        assert_eq!(tables[0].columns.len(), 2);
        assert!(!tables[0].columns[0].nullable, "the rowid is never NULL");
        assert!(!tables[0].columns[1].nullable);
        assert_eq!(tables[1].kind, TableKind::View);
        assert_eq!(tables[1].columns, []);
    }

    #[test]
    fn only_a_lone_integer_key_is_the_rowid() {
        assert_eq!(rowid_alias([(true, "integer")].into_iter()), Some(0));
        assert_eq!(rowid_alias([(true, "INT")].into_iter()), None);
        assert_eq!(
            rowid_alias([(true, "INTEGER"), (true, "INTEGER")].into_iter()),
            None
        );
    }
}
