/*!
 * What a MySQL server holds, read from `information_schema`: the catalog
 * (databases as namespaces), a table's structure, and objects' definitions.
 */

use std::collections::HashMap;

use kagi_core::{
    AUTO_INCREMENT, BuiltinFunction, Catalog, ColumnDef, DbObject, Dialect, Error, ForeignKeyDef,
    IndexDef, Namespace, Result, Role, Routine, RoutineKind, StructureColumn, TableDef, TableKind,
    TableStructure,
};
use mysql::{Conn, Value as MyValue, prelude::Queryable as _};

use super::{Server, bind::Binding, query_error};

/// Whether `name` is one of the server's own databases, left out of the catalog.
fn is_system(name: &str, server: Server) -> bool {
    matches!(
        name,
        "mysql" | "information_schema" | "performance_schema" | "sys" | "_vt"
    ) || (server == Server::Singlestore && matches!(name, "cluster" | "memsql"))
        || (server == Server::Doris && name == "__internal_schema")
}

/**
 * A Doris unique-key table's key (`UNI`) is its primary key, as only those
 * tables take `UPDATE`.
 */
fn is_key(column_key: &str, server: Server) -> bool {
    column_key == "PRI" || (server == Server::Doris && column_key == "UNI")
}

/**
 * Which of `names` a row's `table_schema` is; with one database asked for,
 * every row is its (Vitess answers with the shard's name, `vt_shop_0`).
 */
fn owner(names: &[String], schema: &str) -> Option<usize> {
    match names {
        [_] => Some(0),
        names => names.iter().position(|name| name == schema),
    }
}

/// The catalog: `database` alone when given, else every database but the system ones.
pub(super) fn read(conn: &mut Conn, database: Option<&str>, server: Server) -> Result<Catalog> {
    let names: Vec<String> = if let Some(name) = database {
        vec![name.to_owned()]
    } else {
        // Vitess's `information_schema` lists its shards' own names.
        let sql = match server {
            Server::Vitess => "SHOW DATABASES",
            Server::Mysql | Server::Mariadb | Server::Singlestore | Server::Doris => {
                "SELECT schema_name FROM information_schema.schemata ORDER BY schema_name"
            }
        };
        let all: Vec<String> = conn.query(sql).map_err(query_error)?;
        all.into_iter()
            .filter(|name| !is_system(name, server))
            .collect()
    };
    if names.is_empty() {
        return Ok(Catalog::default());
    }
    // Vitess answers about one database per `information_schema` query.
    let per_query = if server == Server::Vitess {
        1
    } else {
        names.len()
    };
    let mut namespaces = Vec::new();
    for group in names.chunks(per_query) {
        namespaces.extend(read_namespaces(conn, server, group)?);
    }
    Ok(Catalog {
        namespaces,
        roles: users(conn, server),
        functions: functions(conn),
    })
}

/**
 * The server's own functions, from MySQL's and MariaDB's help tables; none
 * where they are empty or can't be read (`SingleStore`, Vitess).
 */
fn functions(conn: &mut Conn) -> Vec<BuiltinFunction> {
    conn.query::<(String, String), _>("SELECT name, description FROM mysql.help_topic")
        .map_or_default(|rows| {
            rows.into_iter()
                .filter_map(|(name, description)| help_function(&name, &description))
                .collect()
        })
}

/**
 * The function a help topic describes: its first line calling `name(…)`
 * gives the arguments. `MariaDB` 11.8's topics have no syntax: those filed under
 * functions and calling theirs are ones, their arguments unsaid.
 */
fn help_function(name: &str, description: &str) -> Option<BuiltinFunction> {
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    if !description.starts_with("Syntax") {
        let called = description.contains(&format!("{name}("));
        return (called && description.contains("/sql-functions/")).then(|| BuiltinFunction {
            name: name.to_lowercase(),
            args: "(\u{2026})".into(),
        });
    }
    let args = description.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.get(name.len()..)?;
        (line[..name.len()].eq_ignore_ascii_case(name) && rest.starts_with('(')).then_some(rest)
    })?;
    Some(BuiltinFunction {
        name: name.to_lowercase(),
        args: args.to_owned(),
    })
}

fn read_namespaces(conn: &mut Conn, server: Server, names: &[String]) -> Result<Vec<Namespace>> {
    let binding = Binding::of(server);
    let mut namespaces: Vec<Namespace> = names
        .iter()
        .map(|name| Namespace {
            name: name.clone(),
            ..Namespace::default()
        })
        .collect();

    let (within, params) = within(names);

    let tables: Vec<(String, String, String)> = binding
        .rows(
            conn,
            &format!(
                "SELECT table_schema, table_name, table_type FROM information_schema.tables \
                 WHERE table_schema IN ({within}) ORDER BY table_schema, table_name"
            ),
            params.clone(),
        )
        .map_err(query_error)?;
    for (schema, name, kind) in tables {
        let Some(namespace) = owner(names, &schema).and_then(|ix| namespaces.get_mut(ix)) else {
            continue;
        };
        match kind.as_str() {
            "SEQUENCE" => namespace.sequences.push(name),
            "VIEW" | "SYSTEM VIEW" => namespace.tables.push(table(name, TableKind::View)),
            _ => namespace.tables.push(table(name, TableKind::Table)),
        }
    }

    let columns: Vec<(String, String, String, String, String, String)> = binding
        .rows(
            conn,
            &format!(
                "SELECT table_schema, table_name, column_name, column_type, is_nullable, \
                 column_key FROM information_schema.columns WHERE table_schema IN ({within}) \
                 ORDER BY table_schema, table_name, ordinal_position"
            ),
            params.clone(),
        )
        .map_err(query_error)?;
    for (schema, table, name, data_type, nullable, key) in columns {
        let found = owner(names, &schema)
            .and_then(|ix| namespaces.get_mut(ix))
            .and_then(|ns| ns.tables.iter_mut().find(|t| t.name == table));
        if let Some(table) = found {
            table.columns.push(ColumnDef {
                name,
                data_type,
                nullable: nullable == "YES",
                primary_key: is_key(&key, server),
            });
        }
    }

    // Doris has none, nor `GROUP_CONCAT`'s `SEPARATOR` to read them by.
    if server != Server::Doris {
        add_routines(conn, binding, &mut namespaces, names, &within, params)?;
    }
    Ok(namespaces)
}

fn add_routines(
    conn: &mut Conn,
    binding: Binding,
    namespaces: &mut [Namespace],
    names: &[String],
    within: &str,
    params: Vec<MyValue>,
) -> Result<()> {
    let arguments: HashMap<(String, String), String> = binding
        .rows::<(String, String, Option<String>)>(
            conn,
            &format!(
                "SELECT specific_schema, specific_name, GROUP_CONCAT(CONCAT_WS(' ', \
                 IF(routine_type = 'FUNCTION', NULL, parameter_mode), parameter_name, \
                 dtd_identifier) ORDER BY ordinal_position \
                 SEPARATOR ', ') FROM information_schema.parameters \
                 WHERE specific_schema IN ({within}) AND ordinal_position > 0 \
                 GROUP BY specific_schema, specific_name"
            ),
            params.clone(),
        )
        .map_err(query_error)?
        .into_iter()
        .map(|(schema, name, arguments)| ((schema, name), arguments.unwrap_or_default()))
        .collect();
    let routines: Vec<(String, String, String)> = binding
        .rows(
            conn,
            &format!(
                "SELECT routine_schema, routine_name, routine_type \
                 FROM information_schema.routines WHERE routine_schema IN ({within}) \
                 ORDER BY routine_schema, routine_name"
            ),
            params,
        )
        .map_err(query_error)?;
    for (schema, name, kind) in routines {
        let Some(namespace) = owner(names, &schema).and_then(|ix| namespaces.get_mut(ix)) else {
            continue;
        };
        let arguments = arguments
            .get(&(schema, name.clone()))
            .cloned()
            .unwrap_or_default();
        namespace.routines.push(Routine {
            name,
            kind: if kind == "PROCEDURE" {
                RoutineKind::Procedure
            } else {
                RoutineKind::Function
            },
            arguments,
        });
    }

    Ok(())
}

/**
 * The server's users; none when the session may not read `mysql.user`.
 * Doris's has no privilege columns: its built-in `root` and `admin` are the
 * ones with every right.
 */
fn users(conn: &mut Conn, server: Server) -> Vec<Role> {
    let superuser = if server == Server::Doris {
        "IF(user IN ('root', 'admin'), 'Y', 'N')"
    } else {
        "super_priv"
    };
    conn.query::<(String, String, String), _>(format!(
        "SELECT user, host, {superuser} FROM mysql.user ORDER BY user, host"
    ))
    .map_or_default(|rows| {
        rows.into_iter()
            .map(|(user, host, superuser)| Role {
                name: format!("{user}@{host}"),
                can_login: true,
                superuser: superuser == "Y",
            })
            .collect()
    })
}

fn table(name: String, kind: TableKind) -> TableDef {
    TableDef {
        name,
        kind,
        columns: Vec::new(),
        publish: None,
        caution: None,
    }
}

/// `?, ?, …` for `names`, and them as parameters.
fn within(names: &[String]) -> (String, Vec<MyValue>) {
    let slots = vec!["?"; names.len()].join(", ");
    let params = names.iter().map(|n| MyValue::from(n.as_str())).collect();
    (slots, params)
}

/// The structure of `namespace.table` (`None`: the session's database).
pub(super) fn structure(
    conn: &mut Conn,
    server: Server,
    namespace: Option<&str>,
    table: &str,
) -> Result<TableStructure> {
    let (binding, mariadb) = (Binding::of(server), server == Server::Mariadb);
    let schema: String = match namespace {
        Some(name) => name.to_owned(),
        None => conn
            .query_first::<Option<String>, _>("SELECT DATABASE()")
            .map_err(query_error)?
            .flatten()
            .ok_or_else(|| Error::Query("No database is selected".into()))?,
    };
    let params = || vec![MyValue::from(schema.as_str()), MyValue::from(table)];

    let columns = binding
        .rows::<(
            String,
            String,
            String,
            String,
            Option<String>,
            String,
            String,
        )>(
            conn,
            "SELECT column_name, column_type, is_nullable, column_key, column_default, extra, \
             COALESCE(generation_expression, '') \
             FROM information_schema.columns WHERE table_schema = ? AND table_name = ? \
             ORDER BY ordinal_position",
            params(),
        )
        .map_err(query_error)?
        .into_iter()
        .map(
            |(name, data_type, nullable, key, default, extra, generated)| StructureColumn {
                default: column_default(default, &data_type, &extra, mariadb),
                data_type: column_type(data_type, &generated, &extra),
                name,
                nullable: nullable == "YES",
                primary_key: is_key(&key, server),
            },
        )
        .collect();

    let mut indexes: Vec<IndexDef> = Vec::new();
    let parts: Vec<(String, Option<String>, i64)> = binding
        .rows(
            conn,
            "SELECT index_name, column_name, non_unique FROM information_schema.statistics \
             WHERE table_schema = ? AND table_name = ? \
             ORDER BY index_name <> 'PRIMARY', index_name, seq_in_index",
            params(),
        )
        .map_err(query_error)?;
    for (name, column, non_unique) in parts {
        // A functional index part has no column name.
        let column = column.unwrap_or_else(|| "(expression)".into());
        match indexes.last_mut() {
            Some(index) if index.name == name => index.columns.push(column),
            _ => indexes.push(IndexDef {
                primary: name == "PRIMARY",
                unique: non_unique == 0,
                columns: vec![column],
                name,
            }),
        }
    }

    let foreign_keys = keys(conn, binding, &schema, Some(table))?
        .into_iter()
        .map(|(_, key)| key)
        .collect();

    Ok(TableStructure {
        columns,
        indexes,
        foreign_keys,
    })
}

/**
 * A foreign key's column: its table, the key's name, the column, the
 * referenced schema, table and column, the update and delete rules.
 */
type KeyColumn = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
);

/// The foreign keys of `table` in `schema`, or of every table there, each with its table's name.
pub(super) fn keys(
    conn: &mut Conn,
    binding: Binding,
    schema: &str,
    table: Option<&str>,
) -> Result<Vec<(String, ForeignKeyDef)>> {
    let mut params = vec![MyValue::from(schema)];
    params.extend(table.map(MyValue::from));
    let one_table = if table.is_some() {
        "AND k.table_name = ?"
    } else {
        ""
    };
    let links: Vec<KeyColumn> = binding
        .rows(
            conn,
            &format!(
                "SELECT k.table_name, k.constraint_name, k.column_name, \
                 k.referenced_table_schema, k.referenced_table_name, k.referenced_column_name, \
                 r.update_rule, r.delete_rule \
                 FROM information_schema.key_column_usage k \
                 JOIN information_schema.referential_constraints r \
                   ON r.constraint_schema = k.constraint_schema \
                  AND r.constraint_name = k.constraint_name AND r.table_name = k.table_name \
                 WHERE k.table_schema = ? {one_table} \
                   AND k.referenced_table_name IS NOT NULL \
                 ORDER BY k.table_name, k.constraint_name, k.ordinal_position"
            ),
            params,
        )
        .map_err(query_error)?;
    let mut keys: Vec<(String, ForeignKeyDef)> = Vec::new();
    for (table, name, column, ref_schema, ref_table, ref_column, on_update, on_delete) in links {
        match keys.last_mut() {
            Some((owner, key)) if *owner == table && key.name.as_deref() == Some(name.as_str()) => {
                key.columns.push(column);
                key.ref_columns.push(ref_column);
            }
            _ => keys.push((
                table,
                ForeignKeyDef {
                    name: Some(name),
                    columns: vec![column],
                    ref_namespace: (ref_schema != schema).then_some(ref_schema),
                    ref_table,
                    ref_columns: vec![ref_column],
                    on_update,
                    on_delete,
                },
            )),
        }
    }
    Ok(keys)
}

/**
 * A generated column's type with its expression, which a plain type would
 * drop when the column is restated.
 */
fn column_type(data_type: String, generated: &str, extra: &str) -> String {
    if generated.is_empty() {
        return data_type;
    }
    let kind = if extra.to_uppercase().contains("STORED") {
        "STORED"
    } else {
        "VIRTUAL"
    };
    format!("{data_type} GENERATED ALWAYS AS ({generated}) {kind}")
}

/**
 * A column's default as SQL: MariaDB writes it so (and no default as
 * `NULL`); MySQL 8 gives a literal's bare value (`'007'` stays text) and an
 * expression without its parentheses (`DEFAULT_GENERATED`).
 */
fn column_default(
    default: Option<String>,
    data_type: &str,
    extra: &str,
    mariadb: bool,
) -> Option<String> {
    let Some(default) = default.filter(|text| !(mariadb && text == "NULL")) else {
        return extra
            .contains("auto_increment")
            .then(|| AUTO_INCREMENT.to_owned());
    };
    let lower = data_type.to_lowercase();
    let numeric = ["int", "decimal", "numeric", "float", "double", "real"]
        .iter()
        .any(|t| lower.contains(t));
    let bare_function = ["current_timestamp", "localtimestamp", "now("]
        .iter()
        .any(|f| default.to_lowercase().starts_with(f));
    Some(if mariadb || default.starts_with("b'") {
        default
    } else if extra.contains("DEFAULT_GENERATED") {
        if bare_function {
            default
        } else {
            format!("({default})")
        }
    } else if numeric && default.parse::<f64>().is_ok_and(f64::is_finite) {
        default
    } else {
        Dialect::Mysql.string_literal(&default)
    })
}

/// The `CREATE` statement of `object`, as `SHOW CREATE` writes it.
pub(super) fn definition(conn: &mut Conn, server: Server, object: &DbObject) -> Result<String> {
    if let (Server::Doris, DbObject::Role(name)) = (server, object) {
        return doris_user(conn, name);
    }
    let quote = |name: &str| Dialect::Mysql.quote(name);
    let (sql, column) = match object {
        DbObject::Routine { namespace, routine } => {
            let kind = match routine.kind {
                RoutineKind::Function => "FUNCTION",
                RoutineKind::Procedure => "PROCEDURE",
            };
            (
                format!(
                    "SHOW CREATE {kind} {}.{}",
                    quote(namespace),
                    quote(&routine.name)
                ),
                2,
            )
        }
        DbObject::Sequence { namespace, name } => (
            format!("SHOW CREATE SEQUENCE {}.{}", quote(namespace), quote(name)),
            1,
        ),
        DbObject::View { namespace, name } => (
            format!("SHOW CREATE VIEW {}.{}", quote(namespace), quote(name)),
            1,
        ),
        DbObject::Role(name) => {
            let (user, host) = name.rsplit_once('@').unwrap_or((name, "%"));
            (
                format!(
                    "SHOW CREATE USER {}@{}",
                    Dialect::Mysql.string_literal(user),
                    Dialect::Mysql.string_literal(host)
                ),
                0,
            )
        }
    };
    let row: Option<mysql::Row> = conn.query_first(sql).map_err(query_error)?;
    let text = row
        .and_then(|row| row.get_opt::<Option<String>, _>(column))
        .and_then(std::result::Result::ok)
        .flatten();
    text.map(|text| format!("{text};"))
        .ok_or_else(|| Error::Query("Its definition is not readable (no right to it?)".into()))
}

/// Doris writes no `CREATE` for a user: put together from `SHOW GRANTS`.
fn doris_user(conn: &mut Conn, name: &str) -> Result<String> {
    let who = kagi_core::mysql_account(name);
    let row: Option<mysql::Row> = conn
        .query_first(format!("SHOW GRANTS FOR {who}"))
        .map_err(query_error)?;
    let row = row.ok_or_else(|| Error::gone(name))?;
    let column = |name: &str| -> String {
        row.get_opt::<Option<String>, _>(name)
            .and_then(std::result::Result::ok)
            .flatten()
            .unwrap_or_default()
    };
    Ok(doris_user_sql(
        &who,
        &column("Roles"),
        &column("GlobalPrivs"),
    ))
}

fn doris_user_sql(who: &str, roles: &str, privileges: &str) -> String {
    let listed = |text: &str| -> Vec<String> {
        text.split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty() && *part != "NULL")
            .map(str::to_owned)
            .collect()
    };
    let roles: Vec<String> = listed(roles)
        .iter()
        .map(|role| Dialect::Mysql.string_literal(role))
        .collect();
    let default_roles = if roles.is_empty() {
        String::new()
    } else {
        format!(" DEFAULT ROLE {}", roles.join(", "))
    };
    let privileges = listed(privileges);
    let grant = if privileges.is_empty() {
        String::new()
    } else {
        format!("\nGRANT {} ON *.*.* TO {who};", privileges.join(", "))
    };
    format!("CREATE USER {who}{default_roles};{grant}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_doris_user_is_written_from_its_grants() {
        assert_eq!(
            doris_user_sql("'root'@'%'", "operator", "Node_priv,Admin_priv"),
            "CREATE USER 'root'@'%' DEFAULT ROLE 'operator';\n\
             GRANT Node_priv, Admin_priv ON *.*.* TO 'root'@'%';"
        );
        assert_eq!(
            doris_user_sql("'app'@'%'", "", "NULL"),
            "CREATE USER 'app'@'%';"
        );
    }

    #[test]
    fn a_row_belongs_to_its_database_or_the_only_one_asked_for() {
        let names = ["shop".to_owned(), "crm".to_owned()];
        assert_eq!(owner(&names, "crm"), Some(1));
        assert_eq!(
            owner(&names, "vt_shop_0"),
            None,
            "two asked for: by name only"
        );
        let one = ["shop".to_owned()];
        assert_eq!(owner(&one, "vt_shop_0"), Some(0), "Vitess's shard");
        let mysql = |name| is_system(name, Server::Mysql);
        assert!(mysql("_vt") && mysql("mysql") && !mysql("shop"));
        assert!(!mysql("cluster"), "a MySQL database may be called so");
        assert!(
            is_system("memsql", Server::Singlestore) && is_system("cluster", Server::Singlestore)
        );
    }

    #[test]
    fn help_topics_give_functions_with_their_arguments() {
        let sleep = help_function("SLEEP", "Syntax:\nSLEEP(duration)\n\nSleeps.").unwrap();
        assert_eq!(sleep.name, "sleep");
        assert_eq!(sleep.args, "(duration)");
        let now = help_function("NOW", "Syntax\n------\nNOW([precision])\n").unwrap();
        assert_eq!(now.args, "([precision])");
        assert!(help_function("SELECT", "Syntax:\nSELECT\n  [ALL]").is_none());
        assert!(help_function("ALTER TABLE", "Syntax:\nALTER TABLE t").is_none());
        assert!(help_function("NOWHERE", "Syntax:\nNOW()").is_none());
        let url = "URL: https://mariadb.com/docs/server/reference/sql-functions/x";
        let newer =
            |name, text: &str| help_function(name, &format!("Description\n---\n{text}{url}"));
        let day = newer("DAY", "DAY() is a synonym for DAYOFMONTH().\n").unwrap();
        assert_eq!(
            (day.name.as_str(), day.args.as_str()),
            ("day", "(\u{2026})")
        );
        assert!(
            newer("LIKE", "SELECT a LIKE 'b';\n").is_none(),
            "an operator"
        );
        assert!(help_function("BACKUP", "Description\n---\nBACKUP(1)").is_none());
    }

    #[test]
    fn defaults_read_as_written_with_counters_named() {
        let mysql =
            |default: &str, extra: &str| column_default(Some(default.into()), "int", extra, false);
        assert_eq!(
            column_default(None, "int", "auto_increment", false),
            Some(AUTO_INCREMENT.into())
        );
        assert_eq!(
            column_default(Some("NULL".into()), "int", "", true),
            None,
            "MariaDB's none"
        );
        assert_eq!(
            column_default(Some("'x'".into()), "text", "", true).as_deref(),
            Some("'x'"),
            "MariaDB's SQL"
        );
        assert_eq!(
            mysql("CURRENT_TIMESTAMP", "DEFAULT_GENERATED").as_deref(),
            Some("CURRENT_TIMESTAMP")
        );
        assert_eq!(
            mysql("rand()", "DEFAULT_GENERATED").as_deref(),
            Some("(rand())")
        );
        assert_eq!(mysql("it's", "").as_deref(), Some("'it''s'"));
        assert_eq!(mysql("1.5", "").as_deref(), Some("1.5"));
        assert_eq!(
            mysql("CURRENT_TIMESTAMP(6)", "DEFAULT_GENERATED").as_deref(),
            Some("CURRENT_TIMESTAMP(6)")
        );
        let text = |default: &str| column_default(Some(default.into()), "varchar(9)", "", false);
        assert_eq!(
            text("007").as_deref(),
            Some("'007'"),
            "text that reads as a number"
        );
        assert_eq!(mysql("b'1'", "").as_deref(), Some("b'1'"));
        assert_eq!(
            column_type("int".into(), "`a` + 1", "STORED GENERATED"),
            "int GENERATED ALWAYS AS (`a` + 1) STORED"
        );
        assert_eq!(column_type("int".into(), "", ""), "int");
    }

    #[test]
    fn names_are_quoted_and_strings_escaped() {
        assert_eq!(
            Dialect::Mysql.string_literal("o'brien\\x"),
            "'o''brien\\\\x'"
        );
        let (slots, params) = within(&["a".into(), "b".into()]);
        assert_eq!(slots, "?, ?");
        assert_eq!(params.len(), 2);
    }
}
