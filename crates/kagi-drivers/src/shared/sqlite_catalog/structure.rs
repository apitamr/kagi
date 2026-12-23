//! A table's structure from SQLite's `pragma_*` table functions.

use kagi_core::{
    ForeignKeyDef, IndexDef, Result, SchemaKey, StructureColumn, TableStructure, Value,
    quote_identifier,
};

use super::{Rows, int, next, rowid_alias, text};

/**
 * The structure of `schema.table`.
 *
 * # Errors
 * [`kagi_core::Error::Query`] when a pragma fails.
 */
pub(crate) fn read(db: &mut dyn Rows, schema: &str, table: &str) -> Result<TableStructure> {
    let params = [table, schema];
    let mut found = db
        .rows_of(&[
            (COLUMNS, &params),
            (INDEXES, &params),
            (FOREIGN_KEYS, &params),
        ])?
        .into_iter();
    let mut columns = columns(&next(&mut found)?);
    if let Some(rowid) = rowid_alias(
        columns
            .iter()
            .map(|c| (c.primary_key, c.data_type.as_str())),
    ) && let Some(column) = columns.get_mut(rowid)
    {
        column.nullable = false;
    }
    let mut indexes = indexes(&next(&mut found)?);
    // An INTEGER PRIMARY KEY is the rowid, with no index of its own: list the key anyway.
    let key: Vec<String> = columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.clone())
        .collect();
    if !key.is_empty() && !indexes.iter().any(|i| i.primary) {
        indexes.insert(
            0,
            IndexDef {
                name: "(primary key)".into(),
                columns: key,
                unique: true,
                primary: true,
            },
        );
    }
    Ok(TableStructure {
        columns,
        indexes,
        foreign_keys: grouped(&next(&mut found)?)
            .into_iter()
            .map(|(_, key)| key)
            .collect(),
    })
}

/*
 * `hidden` 1 is a virtual table's hidden column; 2 and 3 are generated
 * columns, which are real columns.
 */
const COLUMNS: &str = "SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_xinfo(?1, ?2) \
     WHERE hidden <> 1 ORDER BY cid";
/// One query for every index's key columns; an index on an expression has no column name.
const INDEXES: &str = "SELECT l.name, l.\"unique\", l.origin, x.name \
     FROM pragma_index_list(?1, ?2) AS l \
     LEFT JOIN pragma_index_xinfo(l.name, ?2) AS x ON x.key = 1 \
     ORDER BY l.origin = 'pk' DESC, l.name, x.seqno";
const FOREIGN_KEYS: &str = "SELECT ?1, id, \"table\", \"from\", \"to\", on_update, on_delete \
     FROM pragma_foreign_key_list(?1, ?2) ORDER BY id, seq";

fn columns(rows: &[Vec<Value>]) -> Vec<StructureColumn> {
    rows.iter()
        .map(|row| StructureColumn {
            name: text(row.first()),
            data_type: text(row.get(1)),
            nullable: int(row.get(2)) == 0,
            default: optional(row.get(3)),
            primary_key: int(row.get(4)) > 0,
        })
        .collect()
}

fn indexes(rows: &[Vec<Value>]) -> Vec<IndexDef> {
    let mut indexes: Vec<IndexDef> = Vec::new();
    for row in rows {
        let name = text(row.first());
        if indexes.last().is_none_or(|index| index.name != name) {
            indexes.push(IndexDef {
                columns: Vec::new(),
                unique: int(row.get(1)) != 0,
                primary: text(row.get(2)) == "pk",
                name,
            });
        }
        if let Some(index) = indexes.last_mut() {
            index
                .columns
                .push(optional(row.get(3)).unwrap_or_else(|| "(expression)".into()));
        }
    }
    indexes
}

/// Every foreign key the tables of `schema` declare, in one query.
pub(crate) fn namespace_keys(db: &mut dyn Rows, schema: &str) -> Result<Vec<SchemaKey>> {
    let parts = db.rows(
        &format!(
            "SELECT m.name, f.id, f.\"table\", f.\"from\", f.\"to\", f.on_update, f.on_delete \
             FROM {}.sqlite_master m, pragma_foreign_key_list(m.name, ?1) f \
             WHERE m.type = 'table' ORDER BY m.name, f.id, f.seq",
            quote_identifier(schema)
        ),
        &[schema],
    )?;
    Ok(SchemaKey::in_namespace(schema, grouped(&parts)))
}

/// Rows of `pragma_foreign_key_list` after their table's name: a key's rows share its table and id.
fn grouped(parts: &[Vec<Value>]) -> Vec<(String, ForeignKeyDef)> {
    let mut keys: Vec<(String, i64, ForeignKeyDef)> = Vec::new();
    for row in parts {
        let (table, id) = (text(row.first()), int(row.get(1)));
        if keys
            .last()
            .is_none_or(|(last_table, last, _)| *last_table != table || *last != id)
        {
            keys.push((
                table,
                id,
                ForeignKeyDef {
                    name: None,
                    columns: Vec::new(),
                    ref_namespace: None,
                    ref_table: text(row.get(2)),
                    ref_columns: Vec::new(),
                    on_update: text(row.get(5)),
                    on_delete: text(row.get(6)),
                },
            ));
        }
        if let Some((_, _, key)) = keys.last_mut() {
            key.columns.push(text(row.get(3)));
            // No `to`: the key points at the other table's primary key.
            key.ref_columns.extend(optional(row.get(4)));
        }
    }
    keys.into_iter()
        .map(|(table, _, key)| (table, key))
        .collect()
}

fn optional(value: Option<&Value>) -> Option<String> {
    match value {
        None | Some(Value::Null) => None,
        cell => Some(text(cell)),
    }
}

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use rusqlite::Connection;

    use super::*;

    #[test]
    fn columns_defaults_indexes_and_foreign_keys() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE teams (org INTEGER, code TEXT, PRIMARY KEY (org, code));
                 CREATE TABLE users (
                     id INTEGER PRIMARY KEY,
                     email TEXT NOT NULL UNIQUE,
                     created TEXT DEFAULT CURRENT_TIMESTAMP,
                     org INTEGER, team TEXT,
                     FOREIGN KEY (org, team) REFERENCES teams (org, code) ON DELETE CASCADE
                 );
                 CREATE INDEX users_lower_email ON users (lower(email));",
            )
            .unwrap();
        let structure = read(&mut connection, "main", "users").unwrap();

        let created = &structure.columns[2];
        assert_eq!(created.name, "created");
        assert_eq!(created.default.as_deref(), Some("CURRENT_TIMESTAMP"));
        assert!(structure.columns[0].primary_key);
        assert!(!structure.columns[0].nullable, "the rowid is never NULL");
        assert!(!structure.columns[1].nullable);
        assert_eq!(structure.columns[3].default, None);

        let indexes: Vec<(&str, Vec<&str>, bool, bool)> = structure
            .indexes
            .iter()
            .map(|i| {
                let columns = i.columns.iter().map(String::as_str).collect();
                (i.name.as_str(), columns, i.unique, i.primary)
            })
            .collect();
        assert_eq!(
            indexes,
            [
                ("(primary key)", vec!["id"], true, true),
                ("sqlite_autoindex_users_1", vec!["email"], true, false),
                ("users_lower_email", vec!["(expression)"], false, false),
            ]
        );

        assert_eq!(
            structure.foreign_keys,
            [ForeignKeyDef {
                name: None,
                columns: vec!["org".into(), "team".into()],
                ref_namespace: None,
                ref_table: "teams".into(),
                ref_columns: vec!["org".into(), "code".into()],
                on_update: "NO ACTION".into(),
                on_delete: "CASCADE".into(),
            }]
        );
    }

    #[test]
    fn a_schema_s_keys_come_at_once_each_with_its_table() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY);
                 CREATE TABLE \"odd name\" (id INTEGER PRIMARY KEY, writer INTEGER REFERENCES users);
                 CREATE TABLE orders (id INTEGER PRIMARY KEY,
                     buyer INTEGER REFERENCES users (id), seller INTEGER REFERENCES users (id));",
            )
            .unwrap();
        let keys: Vec<(String, Vec<String>, Vec<String>)> = namespace_keys(&mut connection, "main")
            .unwrap()
            .into_iter()
            .map(|k| (k.table, k.key.columns, k.key.ref_columns))
            .collect();
        let s = |v: &[&str]| v.iter().map(|&x| x.to_owned()).collect::<Vec<_>>();
        assert_eq!(
            keys,
            [
                ("odd name".to_owned(), s(&["writer"]), s(&[])),
                ("orders".to_owned(), s(&["seller"]), s(&["id"])),
                ("orders".to_owned(), s(&["buyer"]), s(&["id"])),
            ]
        );
        assert!(namespace_keys(&mut connection, "nowhere").is_err());
    }
}
