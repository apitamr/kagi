/*!
 * Reading the schema from `pg_catalog`: a query per kind of object for the whole
 * database, not one per table.
 */

use std::collections::HashMap;

use kagi_core::{
    BuiltinFunction, Catalog, ColumnDef, Databases, Namespace, Result, Role, Routine, RoutineKind,
    TableDef, TableKind,
};
use postgres::Client;

use super::{Server, query_error};

const USER_SCHEMAS: &str = "n.nspname NOT IN \
     ('pg_catalog', 'information_schema', 'crdb_internal', 'pg_extension') \
     AND n.nspname NOT LIKE 'pg\\_toast%' AND n.nspname NOT LIKE 'pg\\_temp\\_%'";

/// `blob` is left out: no SQL reads its tables.
const CRATE_SCHEMAS: &str = "n.nspname NOT IN \
     ('pg_catalog', 'information_schema', 'sys', 'blob')";

/**
 * `CrateDB` lists an object column's keys as columns (`address['city']`); its
 * names refuse square brackets, which tells them apart.
 */
const CRATE_COLUMNS: &str = "a.attname NOT LIKE '%[%'";

/**
 * Partitions are left out (their parent stands for them); `CockroachDB` leaves
 * `relispartition` null.
 */
const RELATIONS: &str =
    "c.relkind IN ('r', 'p', 'f', 'v', 'm') AND NOT COALESCE(c.relispartition, false)";

/**
 * The schemas, relations and columns of the connected database; `version` is
 * `server_version_num`.
 */
pub fn read(client: &mut Client, version: i32, server: Server) -> Result<Catalog> {
    let crate_db = server == Server::Crate;
    let mut namespaces = if crate_db {
        read_relations(client, CRATE_SCHEMAS, CRATE_COLUMNS)?
    } else {
        read_relations(client, USER_SCHEMAS, "true")?
    };
    if !crate_db {
        read_routines(client, &mut namespaces, version)?;
        read_sequences(client, &mut namespaces)?;
    }
    Ok(Catalog {
        namespaces,
        roles: read_roles(client)?,
        functions: if crate_db {
            read_crate_functions(client)
        } else {
            read_functions(client)
        },
    })
}

/// `schemas_shown` and `columns_shown` are SQL conditions.
fn read_relations(
    client: &mut Client,
    schemas_shown: &str,
    columns_shown: &str,
) -> Result<Vec<Namespace>> {
    let schemas: Vec<String> = client
        .query(
            &format!("SELECT n.nspname FROM pg_namespace n WHERE {schemas_shown} ORDER BY 1"),
            &[],
        )
        .map_err(query_error)?
        .iter()
        .map(|row| row.get(0))
        .collect();

    let mut tables: HashMap<(String, String), TableDef> = HashMap::new();
    let mut order: Vec<(String, String)> = Vec::new();
    for row in client
        .query(
            &format!(
                "SELECT n.nspname, c.relname, c.relkind::text \
                 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE {RELATIONS} AND {schemas_shown} ORDER BY 1, 2"
            ),
            &[],
        )
        .map_err(query_error)?
    {
        let (schema, name, kind): (String, String, String) = (row.get(0), row.get(1), row.get(2));
        let kind = if matches!(kind.as_str(), "v" | "m") {
            TableKind::View
        } else {
            TableKind::Table
        };
        let key = (schema, name.clone());
        order.push(key.clone());
        tables.insert(
            key,
            TableDef {
                name,
                kind,
                columns: Vec::new(),
                publish: None,
                caution: None,
            },
        );
    }

    for row in client
        .query(
            &format!(
                "SELECT n.nspname, c.relname, a.attname, \
                        format_type(a.atttypid, a.atttypmod), a.attnotnull, \
                        COALESCE(a.attnum = ANY(i.indkey), false) \
                 FROM pg_attribute a \
                 JOIN pg_class c ON c.oid = a.attrelid \
                 JOIN pg_namespace n ON n.oid = c.relnamespace \
                 LEFT JOIN pg_index i ON i.indrelid = c.oid AND i.indisprimary \
                 WHERE a.attnum > 0 AND NOT a.attisdropped AND {RELATIONS} AND {schemas_shown} \
                   AND {columns_shown} \
                 ORDER BY n.nspname, c.relname, a.attnum"
            ),
            &[],
        )
        .map_err(query_error)?
    {
        let key: (String, String) = (row.get(0), row.get(1));
        if let Some(table) = tables.get_mut(&key) {
            let not_null: bool = row.get(4);
            table.columns.push(ColumnDef {
                name: row.get(2),
                data_type: row.get(3),
                nullable: !not_null,
                primary_key: row.get(5),
            });
        }
    }

    let mut namespaces: Vec<Namespace> = schemas
        .into_iter()
        .map(|name| Namespace {
            name,
            ..Namespace::default()
        })
        .collect();
    for key in order {
        let Some(table) = tables.remove(&key) else {
            continue;
        };
        if let Some(ns) = namespaces.iter_mut().find(|ns| ns.name == key.0) {
            ns.tables.push(table);
        }
    }
    Ok(namespaces)
}

/// The server's own functions, each name once; none where they can't be read.
fn read_functions(client: &mut Client) -> Vec<BuiltinFunction> {
    let sql = "SELECT DISTINCT ON (p.proname) p.proname::text, \
               pg_get_function_arguments(p.oid) \
               FROM pg_proc p \
               WHERE p.pronamespace = 'pg_catalog'::regnamespace \
                 AND p.prokind IN ('f', 'a', 'w') AND p.proname !~ '^_' \
                 AND p.prorettype::regtype::text NOT IN ('internal', 'trigger', \
                   'event_trigger', 'cstring', 'language_handler', 'fdw_handler', \
                   'index_am_handler', 'table_am_handler', 'tsm_handler') \
                 AND NOT EXISTS (SELECT 1 FROM unnest(p.proargtypes) AS a(t) \
                   WHERE a.t::regtype::text IN ('internal', 'cstring')) \
                 AND NOT EXISTS (SELECT 1 FROM pg_operator o WHERE o.oprcode = p.oid) \
               ORDER BY p.proname, p.pronargs";
    client.query(sql, &[]).map_or_default(|rows| {
        rows.iter()
            .filter_map(|row| {
                Some(BuiltinFunction {
                    name: row.try_get(0).ok()?,
                    args: format!("({})", row.try_get::<_, String>(1).ok()?),
                })
            })
            .collect()
    })
}

/// `CrateDB` doesn't say its functions' arguments.
fn read_crate_functions(client: &mut Client) -> Vec<BuiltinFunction> {
    let sql = "SELECT DISTINCT proname FROM pg_proc \
               WHERE proname NOT LIKE 'op\\_%' AND proname NOT LIKE '\\_%' ORDER BY 1";
    client.query(sql, &[]).map_or_default(|rows| {
        rows.iter()
            .filter_map(|row| {
                Some(BuiltinFunction {
                    name: row.try_get(0).ok()?,
                    args: "(\u{2026})".into(),
                })
            })
            .collect()
    })
}

/// The databases a session could be opened on, and the connected one.
pub fn databases(client: &mut Client, server: Server) -> Result<Option<Databases>> {
    let current: String = client
        .query_one("SELECT current_database()::text", &[])
        .map_err(query_error)?
        .get(0);
    let names = client
        .query(
            "SELECT datname::text FROM pg_database \
             WHERE datallowconn AND NOT datistemplate ORDER BY 1",
            &[],
        )
        .map_err(query_error)?
        .iter()
        .map(|row| row.get(0))
        .filter(|name: &String| !(server == Server::Cockroach && name == "system"))
        .collect();
    Ok(Some(Databases { current, names }))
}

/**
 * Aggregates and window functions are left out: the server writes no `CREATE`
 * statement for them.
 */
fn read_routines(client: &mut Client, namespaces: &mut [Namespace], version: i32) -> Result<()> {
    let (kind, plain) = routine_columns(version);
    for row in client
        .query(
            &format!(
                "SELECT n.nspname, p.proname, {kind}, \
                        pg_get_function_identity_arguments(p.oid) \
                 FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
                 WHERE {plain} AND {USER_SCHEMAS} \
                 ORDER BY 1, 2, 4"
            ),
            &[],
        )
        .map_err(query_error)?
    {
        let (schema, kind): (String, String) = (row.get(0), row.get(2));
        if let Some(ns) = namespaces.iter_mut().find(|ns| ns.name == schema) {
            ns.routines.push(Routine {
                name: row.get(1),
                kind: if kind == "p" {
                    RoutineKind::Procedure
                } else {
                    RoutineKind::Function
                },
                arguments: row.get::<_, Option<String>>(3).unwrap_or_default(),
            });
        }
    }
    Ok(())
}

/**
 * `prokind` came in PostgreSQL 11 with procedures; before it, flags mark
 * aggregates and window functions.
 */
fn routine_columns(version: i32) -> (&'static str, &'static str) {
    if version >= 110_000 {
        ("p.prokind::text", "p.prokind IN ('f', 'p')")
    } else {
        ("'f'", "NOT p.proisagg AND NOT p.proiswindow")
    }
}

fn read_sequences(client: &mut Client, namespaces: &mut [Namespace]) -> Result<()> {
    for row in client
        .query(
            &format!(
                "SELECT n.nspname, c.relname \
                 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE c.relkind = 'S' AND {USER_SCHEMAS} ORDER BY 1, 2"
            ),
            &[],
        )
        .map_err(query_error)?
    {
        let schema: String = row.get(0);
        if let Some(ns) = namespaces.iter_mut().find(|ns| ns.name == schema) {
            ns.sequences.push(row.get(1));
        }
    }
    Ok(())
}

fn read_roles(client: &mut Client) -> Result<Vec<Role>> {
    Ok(client
        .query(
            "SELECT rolname, rolcanlogin, rolsuper FROM pg_roles \
             WHERE rolname NOT LIKE 'pg\\_%' ORDER BY 1",
            &[],
        )
        .map_err(query_error)?
        .iter()
        .map(|row| Role {
            name: row.get(0),
            can_login: row.get(1),
            superuser: row.get(2),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_before_11_have_no_prokind() {
        assert_eq!(routine_columns(180_000).0, "p.prokind::text");
        assert_eq!(routine_columns(110_000).0, "p.prokind::text");
        let (kind, plain) = routine_columns(100_023);
        assert_eq!(kind, "'f'");
        assert!(!plain.contains("prokind"), "{plain}");
    }
}
