//! What a DuckDB file holds, read from its `duckdb_*` table functions.

use std::collections::HashMap;

use duckdb::{Connection, params, types::Value as DuckValue};
use kagi_core::{
    BuiltinFunction, Catalog, ColumnDef, DbObject, Error, ForeignKeyDef, IndexDef, Namespace,
    Result, Routine, RoutineKind, SchemaKey, StructureColumn, TableDef, TableKind, TableStructure,
};

use super::query_error;

/// The catalog of the file's own database (not ones attached to it).
pub(super) fn read(conn: &Connection) -> Result<Catalog> {
    let mut namespaces: Vec<Namespace> = strings(
        conn,
        "SELECT schema_name FROM duckdb_schemas() WHERE database_name = current_database() \
         AND schema_name NOT IN ('information_schema', 'pg_catalog') ORDER BY schema_name",
    )?
    .into_iter()
    .map(|name| Namespace {
        name,
        ..Namespace::default()
    })
    .collect();
    let index: HashMap<String, usize> = namespaces
        .iter()
        .enumerate()
        .map(|(ix, ns)| (ns.name.clone(), ix))
        .collect();

    for (schema, name, view) in query_rows(
        conn,
        "SELECT schema_name, table_name, false FROM duckdb_tables() \
         WHERE database_name = current_database() \
         UNION ALL SELECT schema_name, view_name, true FROM duckdb_views() \
         WHERE database_name = current_database() AND NOT internal ORDER BY 1, 2",
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
            ))
        },
    )? {
        if let Some(ns) = index.get(&schema).and_then(|ix| namespaces.get_mut(*ix)) {
            ns.tables.push(TableDef {
                name,
                kind: if view {
                    TableKind::View
                } else {
                    TableKind::Table
                },
                columns: Vec::new(),
                publish: None,
                caution: None,
            });
        }
    }

    add_columns(conn, &mut namespaces, &index)?;

    for (schema, name, arguments) in query_rows(
        conn,
        "SELECT schema_name, function_name, \
         list_aggregate(parameters, 'string_agg', ', ') FROM duckdb_functions() \
         WHERE database_name = current_database() AND NOT internal \
         AND function_type IN ('macro', 'table_macro') ORDER BY 1, 2",
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        },
    )? {
        if let Some(ns) = index.get(&schema).and_then(|ix| namespaces.get_mut(*ix)) {
            ns.routines.push(Routine {
                name,
                kind: RoutineKind::Function,
                arguments: arguments.unwrap_or_default(),
            });
        }
    }

    for (schema, name, ()) in query_rows(
        conn,
        "SELECT schema_name, sequence_name FROM duckdb_sequences() \
         WHERE database_name = current_database() AND NOT temporary ORDER BY 1, 2",
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, ())),
    )? {
        if let Some(ns) = index.get(&schema).and_then(|ix| namespaces.get_mut(*ix)) {
            ns.sequences.push(name);
        }
    }

    Ok(Catalog {
        namespaces,
        roles: Vec::new(),
        functions: functions(conn),
    })
}

fn functions(conn: &Connection) -> Vec<BuiltinFunction> {
    query_rows(
        conn,
        "SELECT function_name, any_value(array_to_string(parameters, ', ')) \
         FROM duckdb_functions() \
         WHERE internal AND function_type IN ('scalar', 'aggregate', 'table', 'macro', \
           'table_macro') \
           AND regexp_full_match(function_name, '[a-z][a-z0-9_]*') \
         GROUP BY function_name ORDER BY function_name",
        |row| {
            Ok(BuiltinFunction {
                name: row.get(0)?,
                args: format!("({})", row.get::<_, Option<String>>(1)?.unwrap_or_default()),
            })
        },
    )
    .unwrap_or_default()
}

fn add_columns(
    conn: &Connection,
    namespaces: &mut [Namespace],
    index: &HashMap<String, usize>,
) -> Result<()> {
    let keys = primary_keys(conn, None, None)?;
    let mut statement = conn
        .prepare(
            "SELECT schema_name, table_name, column_name, data_type, is_nullable \
             FROM duckdb_columns() WHERE database_name = current_database() \
             ORDER BY schema_name, table_name, column_index",
        )
        .map_err(query_error)?;
    let columns = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, bool>(4)?,
            ))
        })
        .map_err(query_error)?;
    for column in columns {
        let (schema, table, name, data_type, nullable) = column.map_err(query_error)?;
        let primary_key = keys.contains(&(schema.clone(), table.clone(), name.clone()));
        let found = index
            .get(&schema)
            .and_then(|ix| namespaces.get_mut(*ix))
            .and_then(|ns| ns.tables.iter_mut().find(|t| t.name == table));
        if let Some(table) = found {
            table.columns.push(ColumnDef {
                name,
                data_type,
                nullable,
                primary_key,
            });
        }
    }
    Ok(())
}

fn primary_keys(
    conn: &Connection,
    schema: Option<&str>,
    table: Option<&str>,
) -> Result<Vec<(String, String, String)>> {
    let mut statement = conn
        .prepare(
            "SELECT schema_name, table_name, unnest(constraint_column_names) \
             FROM duckdb_constraints() WHERE database_name = current_database() \
             AND constraint_type = 'PRIMARY KEY' \
             AND ($1::text IS NULL OR schema_name = $1) AND ($2::text IS NULL OR table_name = $2)",
        )
        .map_err(query_error)?;
    let rows = statement
        .query_map(params![schema, table], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(query_error)?;
    rows.collect::<duckdb::Result<_>>().map_err(query_error)
}

fn strings(conn: &Connection, sql: &str) -> Result<Vec<String>> {
    let mut statement = conn.prepare(sql).map_err(query_error)?;
    let rows = statement
        .query_map([], |row| row.get(0))
        .map_err(query_error)?;
    rows.collect::<duckdb::Result<_>>().map_err(query_error)
}

fn query_rows<T>(
    conn: &Connection,
    sql: &str,
    read: impl FnMut(&duckdb::Row<'_>) -> duckdb::Result<T>,
) -> Result<Vec<T>> {
    let mut statement = conn.prepare(sql).map_err(query_error)?;
    let rows = statement.query_map([], read).map_err(query_error)?;
    rows.collect::<duckdb::Result<_>>().map_err(query_error)
}

/// The columns, indexes and foreign keys of `namespace.table` (`None`: `main`).
pub(super) fn structure(
    conn: &Connection,
    namespace: Option<&str>,
    table: &str,
) -> Result<TableStructure> {
    let schema = namespace.unwrap_or("main");
    let keys: Vec<String> = primary_keys(conn, Some(schema), Some(table))?
        .into_iter()
        .map(|(_, _, column)| column)
        .collect();

    let mut statement = conn
        .prepare(
            "SELECT column_name, data_type, is_nullable, column_default FROM duckdb_columns() \
             WHERE database_name = current_database() AND schema_name = $1 AND table_name = $2 \
             ORDER BY column_index",
        )
        .map_err(query_error)?;
    let columns = statement
        .query_map(params![schema, table], |row| {
            Ok(StructureColumn {
                name: row.get(0)?,
                data_type: row.get(1)?,
                nullable: row.get(2)?,
                primary_key: false,
                default: row.get(3)?,
            })
        })
        .map_err(query_error)?
        .collect::<duckdb::Result<Vec<_>>>()
        .map_err(query_error)?
        .into_iter()
        .map(|column| StructureColumn {
            primary_key: keys.contains(&column.name),
            ..column
        })
        .collect();

    // Keys are constraints, other indexes `CREATE INDEX`es.
    let mut statement = conn
        .prepare(
            "SELECT constraint_type, constraint_name, constraint_column_names, \
             referenced_table, referenced_column_names FROM duckdb_constraints() \
             WHERE database_name = current_database() AND schema_name = $1 AND table_name = $2 \
             AND constraint_type IN ('PRIMARY KEY', 'UNIQUE', 'FOREIGN KEY') \
             ORDER BY constraint_type <> 'PRIMARY KEY', constraint_index",
        )
        .map_err(query_error)?;
    let constraints = statement
        .query_map(params![schema, table], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                list(row.get(2)?),
                row.get::<_, Option<String>>(3)?,
                list(row.get(4)?),
            ))
        })
        .map_err(query_error)?
        .collect::<duckdb::Result<Vec<_>>>()
        .map_err(query_error)?;
    let mut indexes = Vec::new();
    let mut foreign_keys = Vec::new();
    for (kind, name, columns, ref_table, ref_columns) in constraints {
        match (kind.as_str(), ref_table) {
            ("FOREIGN KEY", Some(ref_table)) => foreign_keys.push(ForeignKeyDef {
                name,
                columns,
                ref_namespace: None,
                ref_table,
                ref_columns,
                // DuckDB has no referential actions.
                on_update: "NO ACTION".into(),
                on_delete: "NO ACTION".into(),
            }),
            ("FOREIGN KEY", None) => {}
            (kind, _) => indexes.push(IndexDef {
                name: name.unwrap_or_else(|| kind.to_lowercase()),
                columns,
                unique: true,
                primary: kind == "PRIMARY KEY",
            }),
        }
    }
    let mut statement = conn
        .prepare(
            "SELECT index_name, is_unique, expressions FROM duckdb_indexes() \
             WHERE database_name = current_database() AND schema_name = $1 AND table_name = $2 \
             ORDER BY index_name",
        )
        .map_err(query_error)?;
    let created = statement
        .query_map(params![schema, table], |row| {
            Ok(IndexDef {
                name: row.get(0)?,
                unique: row.get(1)?,
                primary: false,
                columns: index_columns(&row.get::<_, Option<String>>(2)?.unwrap_or_default()),
            })
        })
        .map_err(query_error)?
        .collect::<duckdb::Result<Vec<_>>>()
        .map_err(query_error)?;
    indexes.extend(created);

    Ok(TableStructure {
        columns,
        indexes,
        foreign_keys,
    })
}

/// Every foreign key the tables of `schema` declare, in one query.
pub(super) fn namespace_keys(conn: &Connection, schema: &str) -> Result<Vec<SchemaKey>> {
    let mut statement = conn
        .prepare(
            "SELECT table_name, constraint_name, constraint_column_names, referenced_table, \
             referenced_column_names FROM duckdb_constraints() \
             WHERE database_name = current_database() AND schema_name = $1 \
             AND constraint_type = 'FOREIGN KEY' AND referenced_table IS NOT NULL \
             ORDER BY table_name, constraint_index",
        )
        .map_err(query_error)?;
    let keys = statement
        .query_map(params![schema], |row| {
            Ok((
                row.get::<_, String>(0)?,
                ForeignKeyDef {
                    name: row.get(1)?,
                    columns: list(row.get(2)?),
                    ref_namespace: None,
                    ref_table: row.get(3)?,
                    ref_columns: list(row.get(4)?),
                    // DuckDB has no referential actions.
                    on_update: "NO ACTION".into(),
                    on_delete: "NO ACTION".into(),
                },
            ))
        })
        .map_err(query_error)?
        .collect::<duckdb::Result<Vec<_>>>()
        .map_err(query_error)?;
    Ok(SchemaKey::in_namespace(schema, keys))
}

fn list(value: DuckValue) -> Vec<String> {
    match value {
        DuckValue::List(items) | DuckValue::Array(items) => items
            .into_iter()
            .filter_map(|item| match item {
                DuckValue::Text(text) => Some(text),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// An index's key expressions from DuckDB's `[a, "B c"]` notation.
fn index_columns(expressions: &str) -> Vec<String> {
    let inner = expressions
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']');
    inner
        .split(", ")
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.strip_prefix('"')
                .and_then(|p| p.strip_suffix('"'))
                .map_or_else(|| part.to_owned(), |p| p.replace("\"\"", "\""))
        })
        .collect()
}

/// The `CREATE` statement of a view, macro or sequence.
pub(super) fn definition(conn: &Connection, object: &DbObject) -> Result<String> {
    let found: Option<String> = match object {
        DbObject::Routine { namespace, routine } => {
            let mut statement = conn
                .prepare(
                    "SELECT function_type, macro_definition, \
                     list_aggregate(parameters, 'string_agg', ', ') FROM duckdb_functions() \
                     WHERE database_name = current_database() AND schema_name = $1 \
                     AND function_name = $2 AND function_type IN ('macro', 'table_macro') \
                     LIMIT 1",
                )
                .map_err(query_error)?;
            let mut rows = statement
                .query(params![namespace, routine.name])
                .map_err(query_error)?;
            match rows.next().map_err(query_error)? {
                Some(row) => {
                    let kind: String = row.get(0).map_err(query_error)?;
                    let body: Option<String> = row.get(1).map_err(query_error)?;
                    let parameters: Option<String> = row.get(2).map_err(query_error)?;
                    body.map(|body| {
                        let table = if kind == "table_macro" { "TABLE " } else { "" };
                        format!(
                            "CREATE MACRO {}.{}({}) AS {table}{body};",
                            kagi_core::Dialect::Duckdb.quote(namespace),
                            kagi_core::Dialect::Duckdb.quote(&routine.name),
                            parameters.unwrap_or_default()
                        )
                    })
                }
                None => None,
            }
        }
        DbObject::Sequence { namespace, name } => conn
            .query_row(
                "SELECT sql FROM duckdb_sequences() WHERE database_name = current_database() \
                 AND schema_name = $1 AND sequence_name = $2",
                params![namespace, name],
                |row| row.get(0),
            )
            .ok(),
        DbObject::View { namespace, name } => conn
            .query_row(
                "SELECT sql FROM duckdb_views() WHERE database_name = current_database() \
                 AND schema_name = $1 AND view_name = $2",
                params![namespace, name],
                |row| row.get(0),
            )
            .ok(),
        DbObject::Role(_) => None,
    };
    found.ok_or_else(|| Error::Query("Its definition is not readable".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_expressions_read_as_column_names() {
        assert_eq!(index_columns("[a, \"B c\"]"), ["a", "B c"]);
        assert_eq!(index_columns("[lower(name)]"), ["lower(name)"]);
        assert_eq!(index_columns(""), Vec::<String>::new());
    }
}
