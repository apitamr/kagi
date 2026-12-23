//! A table's structure changes and each engine's statements for them, refused where it can't make one in place.

use std::fmt::Write as _;

mod cratedb;
mod doris;

use crate::{AUTO_INCREMENT, Dialect, ForeignKeyDef, Planner, StructureColumn};

/// One change to a table's structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructureChange {
    /// A new column, after the others.
    AddColumn(NewColumn),
    /// A column renamed.
    RenameColumn {
        /// Its name now.
        from: String,
        /// Its new name.
        to: String,
    },
    /// A column dropped, with its data.
    DropColumn(String),
    /// A column's type changed (the engine converts the values).
    SetType {
        /// The column.
        column: String,
        /// The new type, as the engine spells it.
        data_type: String,
    },
    /// A column made to accept NULL, or not.
    SetNullable {
        /// The column.
        column: String,
        /// Whether it accepts NULL.
        nullable: bool,
    },
    /// A column's default set (an SQL expression) or dropped.
    SetDefault {
        /// The column.
        column: String,
        /// The default as SQL (`0`, `'x'`, `CURRENT_TIMESTAMP`), or none.
        default: Option<String>,
    },
    /// A new index.
    AddIndex {
        /// Its name.
        name: String,
        /// The indexed columns, in key order.
        columns: Vec<String>,
        /// Whether two rows may not share a key.
        unique: bool,
    },
    /// An index dropped.
    DropIndex(String),
    /// A new foreign key.
    AddForeignKey(ForeignKeyDef),
    /// A foreign key dropped, by its constraint name.
    DropForeignKey(String),
    /// The primary key dropped, by its constraint's name where the engine names it.
    DropPrimaryKey(Option<String>),
    /// A primary key made of these columns, in key order.
    AddPrimaryKey(Vec<String>),
}

/// A column to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewColumn {
    /// Its name.
    pub name: String,
    /// Its type, as the engine spells it.
    pub data_type: String,
    /// Whether it accepts NULL.
    pub nullable: bool,
    /// Its default as SQL, if any.
    pub default: Option<String>,
}

/// The statements that make a set of changes, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlterPlan {
    /// Each statement, run in turn.
    pub statements: Vec<String>,
    /// Whether a failure undoes the statements before it (MySQL commits each DDL statement).
    pub transactional: bool,
}

/// A change the engine can't make in place.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{why}")]
pub struct AlterRefused {
    /// The refused change's position in the list.
    pub change: usize,
    /// Why, in a sentence.
    pub why: String,
}

/// The table changed and its columns as they are (MySQL's `MODIFY` restates a whole column).
pub struct AlterTarget<'a> {
    /// The table's namespace (schema, or MySQL database).
    pub namespace: Option<&'a str>,
    /// The table.
    pub table: &'a str,
    /// Its columns before the changes.
    pub columns: &'a [StructureColumn],
}

const NOT_A_DEFAULT: &str =
    "A counter (auto_increment) isn't a default here; give a value or an expression.";

/**
 * The statements that make `changes` to `target` on `server`.
 *
 * # Errors
 * The first change the engine can't make with `ALTER TABLE`, or one to a column the table lacks.
 */
pub fn alter_statements(
    server: impl Into<Planner>,
    target: &AlterTarget<'_>,
    changes: &[StructureChange],
) -> Result<AlterPlan, AlterRefused> {
    let server = server.into();
    let dialect = server.dialect();
    let mut table = Altered {
        server,
        namespace: target.namespace,
        bare: target.table,
        name: dialect.qualified(target.namespace, target.table),
        columns: target.columns.to_vec(),
    };
    let statements = changes
        .iter()
        .enumerate()
        .map(|(ix, change)| {
            table
                .statement(change)
                .map_err(|why| AlterRefused { change: ix, why })
        })
        .collect::<Result<_, _>>()?;
    Ok(AlterPlan {
        statements,
        // MySQL commits each DDL statement; ClickHouse and CrateDB have no transactions.
        transactional: !matches!(
            dialect,
            Dialect::Mysql | Dialect::Clickhouse | Dialect::Trino
        ) && server != Planner::Crate,
    })
}

/// The table as the changes so far left it, as MySQL restates a column whole.
struct Altered<'a> {
    server: Planner,
    namespace: Option<&'a str>,
    bare: &'a str,
    /// Qualified and quoted.
    name: String,
    columns: Vec<StructureColumn>,
}

impl Altered<'_> {
    fn statement(&mut self, change: &StructureChange) -> Result<String, String> {
        let refusals = match self.server {
            Planner::Crate => Some(&cratedb::REFUSALS),
            Planner::Doris => Some(&doris::REFUSALS),
            _ => None,
        };
        if let Some(why) = refusals.and_then(|refusals| refusals.of(change)) {
            return Err(why.into());
        }
        let (dialect, table) = (self.server.dialect(), self.name.clone());
        let q = |name: &str| dialect.quote(name);
        Ok(match change {
            StructureChange::AddColumn(column) => {
                if column.default.as_deref() == Some(AUTO_INCREMENT) && dialect != Dialect::Mysql {
                    return Err(NOT_A_DEFAULT.into());
                }
                self.columns.push(StructureColumn {
                    name: column.name.clone(),
                    data_type: column.data_type.clone(),
                    nullable: column.nullable,
                    primary_key: false,
                    default: column.default.clone(),
                });
                let definition = self.columns.last().map(|c| column_definition(dialect, c));
                // SQL Server adds a column without the word COLUMN.
                let add = if dialect == Dialect::Sqlserver {
                    "ADD"
                } else {
                    "ADD COLUMN"
                };
                format!(
                    "ALTER TABLE {table} {add} {}",
                    definition.unwrap_or_default()
                )
            }
            StructureChange::RenameColumn { from, to } => {
                self.column(from)?.name.clone_from(to);
                if dialect == Dialect::Sqlserver {
                    // `sp_rename` takes the old name in full, the new one alone.
                    let old = dialect.string_literal(&format!("{table}.{}", q(from)));
                    format!(
                        "EXEC sp_rename {old}, {}, 'COLUMN'",
                        dialect.string_literal(to)
                    )
                } else if self.server == Planner::Singlestore {
                    // Its `CHANGE` renames, given no type.
                    format!("ALTER TABLE {table} CHANGE {} {}", q(from), q(to))
                } else if self.server == Planner::Doris {
                    // Its rename has no `TO`.
                    format!("ALTER TABLE {table} RENAME COLUMN {} {}", q(from), q(to))
                } else {
                    format!("ALTER TABLE {table} RENAME COLUMN {} TO {}", q(from), q(to))
                }
            }
            StructureChange::DropColumn(name) => {
                self.columns.retain(|column| column.name != *name);
                format!("ALTER TABLE {table} DROP COLUMN {}", q(name))
            }
            StructureChange::SetType { column, data_type } => {
                self.column(column)?.data_type.clone_from(data_type);
                self.alter_column(
                    column,
                    &format!("TYPE {data_type}"),
                    "change a column's type",
                )?
            }
            StructureChange::SetNullable { column, nullable } => {
                self.column(column)?.nullable = *nullable;
                let action = if *nullable {
                    "DROP NOT NULL"
                } else {
                    "SET NOT NULL"
                };
                self.alter_column(column, action, "change whether a column accepts NULL")?
            }
            StructureChange::SetDefault { column, default } => {
                // MySQL makes a counter with MODIFY, not as a default.
                if default.as_deref() == Some(AUTO_INCREMENT) {
                    return Err(NOT_A_DEFAULT.into());
                }
                self.column(column)?.default.clone_from(default);
                let action = default
                    .as_ref()
                    .map_or_else(|| "DROP DEFAULT".to_owned(), |d| format!("SET DEFAULT {d}"));
                match dialect {
                    Dialect::Sqlserver => return Err(SQLSERVER_DEFAULTS.into()),
                    // MySQL changes a default without restating the column.
                    Dialect::Mysql => {
                        format!("ALTER TABLE {table} ALTER COLUMN {} {action}", q(column))
                    }
                    _ => self.alter_column(column, &action, "change a column's default")?,
                }
            }
            _ => self.key_statement(change)?,
        })
    }

    fn alter_column(&mut self, column: &str, action: &str, what: &str) -> Result<String, String> {
        let (dialect, table) = (self.server.dialect(), &self.name);
        match dialect {
            Dialect::Postgres | Dialect::Duckdb | Dialect::Trino => {
                // Trino changes a type and lets a column take NULL, nothing more.
                let action = match (dialect, action.strip_prefix("TYPE ")) {
                    (Dialect::Trino, Some(data_type)) => format!("SET DATA TYPE {data_type}"),
                    (Dialect::Trino, None) if action != "DROP NOT NULL" => {
                        return Err(format!("Trino can't {what}."));
                    }
                    _ => action.to_owned(),
                };
                Ok(format!(
                    "ALTER TABLE {table} ALTER COLUMN {} {action}",
                    dialect.quote(column)
                ))
            }
            /*
             * MODIFY drops what it leaves out (default, NOT NULL, a counter) and what the
             * structure doesn't hold (a collation, `ON UPDATE`, a comment).
             */
            Dialect::Mysql | Dialect::Clickhouse => {
                let definition = column_definition(dialect, self.column(column)?);
                Ok(format!(
                    "ALTER TABLE {} MODIFY COLUMN {definition}",
                    self.name
                ))
            }
            // The column restated, but for its default, a constraint of its own there.
            Dialect::Sqlserver => {
                let column = StructureColumn {
                    default: None,
                    ..self.column(column)?.clone()
                };
                Ok(format!(
                    "ALTER TABLE {} ALTER COLUMN {}",
                    self.name,
                    column_definition(dialect, &column)
                ))
            }
            Dialect::Sqlite => Err(in_place_of(dialect, what)),
        }
    }

    fn key_statement(&self, change: &StructureChange) -> Result<String, String> {
        let (dialect, table) = (self.server.dialect(), &self.name);
        let q = |name: &str| dialect.quote(name);
        let singlestore = self.server == Planner::Singlestore;
        Ok(match change {
            StructureChange::AddForeignKey(_) | StructureChange::DropForeignKey(_)
                if singlestore =>
            {
                return Err(SINGLESTORE_KEYS.into());
            }
            StructureChange::AddPrimaryKey(_) | StructureChange::DropPrimaryKey(_)
                if singlestore =>
            {
                return Err(SINGLESTORE_PRIMARY.into());
            }
            StructureChange::AddIndex { .. } if dialect == Dialect::Clickhouse => {
                return Err(CLICKHOUSE_INDEXES.into());
            }
            StructureChange::AddIndex { .. }
            | StructureChange::DropIndex(_)
            | StructureChange::AddForeignKey(_)
            | StructureChange::DropForeignKey(_)
            | StructureChange::AddPrimaryKey(_)
            | StructureChange::DropPrimaryKey(_)
                if dialect == Dialect::Trino =>
            {
                return Err(TRINO_KEYS.into());
            }
            StructureChange::AddIndex {
                name,
                columns,
                unique,
            } => {
                let keys: Vec<String> = columns.iter().map(|c| q(c)).collect();
                let unique = if *unique { "UNIQUE " } else { "" };
                // SQLite names an index's schema on the index, the others on the table.
                let (name, on) = match dialect {
                    Dialect::Sqlite => (dialect.qualified(self.namespace, name), q(self.bare)),
                    _ => (q(name), table.clone()),
                };
                format!("CREATE {unique}INDEX {name} ON {on} ({})", keys.join(", "))
            }
            StructureChange::DropIndex(name) => match dialect {
                Dialect::Mysql | Dialect::Sqlserver => format!("DROP INDEX {} ON {table}", q(name)),
                Dialect::Clickhouse => format!("ALTER TABLE {table} DROP INDEX {}", q(name)),
                _ => format!("DROP INDEX {}", dialect.qualified(self.namespace, name)),
            },
            StructureChange::AddForeignKey(key) => match dialect {
                Dialect::Postgres | Dialect::Mysql | Dialect::Sqlserver => format!(
                    "ALTER TABLE {table} ADD {}",
                    foreign_key(dialect, self.namespace, key)
                ),
                Dialect::Sqlite | Dialect::Duckdb => {
                    return Err(in_place_of(dialect, "add a foreign key to a table"));
                }
                Dialect::Clickhouse => return Err(CLICKHOUSE_KEYS.into()),
                Dialect::Trino => return Err(TRINO_KEYS.into()),
            },
            StructureChange::DropForeignKey(name) => match dialect {
                Dialect::Postgres | Dialect::Sqlserver => {
                    format!("ALTER TABLE {table} DROP CONSTRAINT {}", q(name))
                }
                Dialect::Mysql => format!("ALTER TABLE {table} DROP FOREIGN KEY {}", q(name)),
                Dialect::Sqlite | Dialect::Duckdb => {
                    return Err(in_place_of(dialect, "drop a foreign key from a table"));
                }
                Dialect::Clickhouse => return Err(CLICKHOUSE_KEYS.into()),
                Dialect::Trino => return Err(TRINO_KEYS.into()),
            },
            StructureChange::DropPrimaryKey(name) => match (dialect, name) {
                (Dialect::Sqlite | Dialect::Duckdb | Dialect::Clickhouse | Dialect::Trino, _) => {
                    return Err(primary_key_refusal(dialect, true).unwrap_or_default());
                }
                (Dialect::Mysql, _) => format!("ALTER TABLE {table} DROP PRIMARY KEY"),
                (Dialect::Postgres | Dialect::Sqlserver, Some(name)) => {
                    format!("ALTER TABLE {table} DROP CONSTRAINT {}", q(name))
                }
                (Dialect::Postgres | Dialect::Sqlserver, None) => {
                    return Err(UNNAMED_KEY.into());
                }
            },
            StructureChange::AddPrimaryKey(columns) => {
                // SQL Server won't make a NULL-accepting column a key.
                let open = columns
                    .iter()
                    .find(|name| self.columns.iter().any(|c| c.name == **name && c.nullable));
                if let Some(why) = primary_key_refusal(dialect, false) {
                    return Err(why);
                }
                if let (Dialect::Sqlserver, Some(open)) = (dialect, open) {
                    return Err(format!(
                        "SQL Server's key columns can't accept NULL: set \u{201c}{open}\u{201d}'s Nullable to NO first."
                    ));
                }
                let keys: Vec<String> = columns.iter().map(|c| q(c)).collect();
                format!("ALTER TABLE {table} ADD PRIMARY KEY ({})", keys.join(", "))
            }
            _ => unreachable!("column changes are made by `statement`"),
        })
    }

    fn column(&mut self, name: &str) -> Result<&mut StructureColumn, String> {
        self.columns
            .iter_mut()
            .find(|column| column.name == name)
            .ok_or_else(|| format!("The table has no column \u{201c}{name}\u{201d}."))
    }
}

/// Why `CrateDB` and Doris, which only add, rename and drop columns, refuse each other change.
struct Refusals {
    columns: &'static str,
    indexes: &'static str,
    keys: &'static str,
    primary: &'static str,
}

impl Refusals {
    const fn of(&self, change: &StructureChange) -> Option<&'static str> {
        match change {
            StructureChange::AddColumn(_)
            | StructureChange::RenameColumn { .. }
            | StructureChange::DropColumn(_) => None,
            StructureChange::SetType { .. }
            | StructureChange::SetNullable { .. }
            | StructureChange::SetDefault { .. } => Some(self.columns),
            StructureChange::AddIndex { .. } | StructureChange::DropIndex(_) => Some(self.indexes),
            StructureChange::AddForeignKey(_) | StructureChange::DropForeignKey(_) => {
                Some(self.keys)
            }
            StructureChange::AddPrimaryKey(_) | StructureChange::DropPrimaryKey(_) => {
                Some(self.primary)
            }
        }
    }
}

const SQLSERVER_DEFAULTS: &str = "SQL Server keeps a column's default as a constraint: \
     drop it and ADD DEFAULT … FOR the column in a query tab.";
const UNNAMED_KEY: &str = "The primary key's name wasn't read, so it can't be dropped here.";
const CLICKHOUSE_PRIMARY: &str =
    "ClickHouse's primary key is the table's sorting key, set when it is created.";
const TRINO_KEYS: &str =
    "Trino tables have no keys or indexes: what a table keeps is up to its connector.";
const CLICKHOUSE_KEYS: &str = "ClickHouse has no foreign keys.";
const SINGLESTORE_KEYS: &str = "SingleStore has no foreign keys.";
const SINGLESTORE_PRIMARY: &str =
    "SingleStore sets a table's primary key when it creates it; it can't be changed afterwards.";
const CLICKHOUSE_INDEXES: &str = "ClickHouse's indexes skip data by a type and granularity: \
     add one with ALTER TABLE … ADD INDEX in a query tab.";

/// Why `server` can't change a table's primary key in place (`has_key`: one to drop first), if so.
#[must_use]
pub fn primary_key_refusal(server: impl Into<Planner>, has_key: bool) -> Option<String> {
    let server = server.into();
    if server == Planner::Singlestore {
        return Some(SINGLESTORE_PRIMARY.into());
    }
    if server == Planner::Crate {
        return Some(cratedb::REFUSALS.primary.into());
    }
    if server == Planner::Doris {
        return Some(doris::REFUSALS.primary.into());
    }
    let dialect = server.dialect();
    match dialect {
        Dialect::Sqlite => Some(in_place_of(dialect, "change a table's primary key")),
        Dialect::Clickhouse => Some(CLICKHOUSE_PRIMARY.into()),
        Dialect::Trino => Some(TRINO_KEYS.into()),
        Dialect::Duckdb if has_key => Some(in_place_of(dialect, "drop a table's primary key")),
        _ => None,
    }
}

/// Whether `server` adds and drops foreign keys with `ALTER TABLE`.
#[must_use]
pub fn alters_foreign_keys(server: impl Into<Planner>) -> bool {
    let server = server.into();
    matches!(server.dialect(), Dialect::Postgres | Dialect::Mysql)
        && !matches!(
            server,
            Planner::Singlestore | Planner::Crate | Planner::Doris
        )
}

fn in_place_of(dialect: Dialect, what: &str) -> String {
    let engine = match dialect {
        Dialect::Sqlite => "SQLite",
        Dialect::Duckdb => "DuckDB",
        Dialect::Postgres => "PostgreSQL",
        Dialect::Mysql => "MySQL",
        Dialect::Clickhouse => "ClickHouse",
        Dialect::Sqlserver => "SQL Server",
        Dialect::Trino => "Trino",
    };
    format!("{engine} can't {what} in place; it takes a new table with the rows copied over.")
}

/// `name type [NOT NULL] [DEFAULT …]`.
pub(crate) fn column_definition(dialect: Dialect, column: &StructureColumn) -> String {
    let mut text = format!("{} ", dialect.quote(&column.name));
    match dialect {
        // A ClickHouse type takes NULL only when it says so.
        Dialect::Clickhouse if column.nullable && !column.data_type.starts_with("Nullable(") => {
            let _ = write!(text, "Nullable({})", column.data_type);
        }
        Dialect::Clickhouse => text.push_str(&column.data_type),
        // NULL said either way: what's left out depends on the session.
        Dialect::Sqlserver => {
            text.push_str(&column.data_type);
            text.push_str(if column.nullable {
                " NULL"
            } else {
                " NOT NULL"
            });
        }
        _ => {
            text.push_str(&column.data_type);
            if !column.nullable {
                text.push_str(" NOT NULL");
            }
        }
    }
    match column.default.as_deref() {
        Some(AUTO_INCREMENT) if dialect == Dialect::Mysql => text.push_str(" AUTO_INCREMENT"),
        Some(default) => {
            text.push_str(" DEFAULT ");
            text.push_str(default);
        }
        None => {}
    }
    text
}

fn foreign_key(dialect: Dialect, namespace: Option<&str>, key: &ForeignKeyDef) -> String {
    let list = |names: &[String]| {
        names
            .iter()
            .map(|n| dialect.quote(n))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut text = key
        .name
        .as_ref()
        .map_or_default(|name| format!("CONSTRAINT {} ", dialect.quote(name)));
    let referenced = dialect.qualified(key.ref_namespace.as_deref().or(namespace), &key.ref_table);
    let _ = write!(
        text,
        "FOREIGN KEY ({}) REFERENCES {referenced}",
        list(&key.columns)
    );
    if !key.ref_columns.is_empty() {
        let _ = write!(text, " ({})", list(&key.ref_columns));
    }
    for (event, action) in [("UPDATE", &key.on_update), ("DELETE", &key.on_delete)] {
        if !action.is_empty() {
            let _ = write!(text, " ON {event} {action}");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(
        name: &str,
        data_type: &str,
        nullable: bool,
        default: Option<&str>,
    ) -> StructureColumn {
        StructureColumn {
            name: name.into(),
            data_type: data_type.into(),
            nullable,
            primary_key: false,
            default: default.map(Into::into),
        }
    }

    fn plan(
        server: impl Into<Planner>,
        changes: &[StructureChange],
    ) -> Result<AlterPlan, AlterRefused> {
        let columns = [
            column("id", "integer", false, None),
            column("name", "varchar(20)", true, Some("'x'")),
        ];
        let target = AlterTarget {
            namespace: Some("app"),
            table: "users",
            columns: &columns,
        };
        alter_statements(server, &target, changes)
    }

    #[test]
    fn singlestore_renames_with_change_and_keeps_its_keys() {
        let rename = [StructureChange::RenameColumn {
            from: "name".into(),
            to: "full name".into(),
        }];
        let renamed = plan(Planner::Singlestore, &rename).unwrap();
        assert_eq!(
            renamed.statements,
            ["ALTER TABLE `app`.`users` CHANGE `name` `full name`"]
        );
        assert!(!renamed.transactional, "its DDL commits as MySQL's does");
        let key = [StructureChange::AddPrimaryKey(vec!["id".into()])];
        assert!(plan(Planner::Singlestore, &key).is_err());
        assert!(primary_key_refusal(Planner::Singlestore, false).is_some());
        let foreign = [StructureChange::DropForeignKey("users_team".into())];
        assert_eq!(
            plan(Planner::Singlestore, &foreign).unwrap_err().why,
            SINGLESTORE_KEYS
        );
        let index = [StructureChange::AddIndex {
            name: "by_name".into(),
            columns: vec!["name".into()],
            unique: false,
        }];
        assert_eq!(
            plan(Planner::Singlestore, &index).unwrap().statements,
            ["CREATE INDEX `by_name` ON `app`.`users` (`name`)"]
        );
    }

    #[test]
    fn columns_are_added_renamed_and_dropped() {
        let changes = [
            StructureChange::AddColumn(NewColumn {
                name: "age".into(),
                data_type: "int".into(),
                nullable: false,
                default: Some("0".into()),
            }),
            StructureChange::RenameColumn {
                from: "name".into(),
                to: "full name".into(),
            },
            StructureChange::DropColumn("age".into()),
        ];
        let pg = plan(Dialect::Postgres, &changes).unwrap();
        assert_eq!(
            pg.statements,
            [
                r#"ALTER TABLE "app"."users" ADD COLUMN "age" int NOT NULL DEFAULT 0"#,
                r#"ALTER TABLE "app"."users" RENAME COLUMN "name" TO "full name""#,
                r#"ALTER TABLE "app"."users" DROP COLUMN "age""#,
            ]
        );
        assert!(pg.transactional);
        let mysql = plan(Dialect::Mysql, &changes).unwrap();
        assert_eq!(
            mysql.statements[1],
            "ALTER TABLE `app`.`users` RENAME COLUMN `name` TO `full name`"
        );
        assert!(!mysql.transactional, "MySQL commits each DDL statement");
    }

    #[test]
    fn mysql_restates_the_whole_column() {
        let changes = [
            StructureChange::SetType {
                column: "name".into(),
                data_type: "varchar(80)".into(),
            },
            StructureChange::SetNullable {
                column: "name".into(),
                nullable: false,
            },
        ];
        assert_eq!(
            plan(Dialect::Mysql, &changes).unwrap().statements,
            [
                "ALTER TABLE `app`.`users` MODIFY COLUMN `name` varchar(80) DEFAULT 'x'",
                "ALTER TABLE `app`.`users` MODIFY COLUMN `name` varchar(80) NOT NULL DEFAULT 'x'",
            ]
        );
        let counter = [column("id", "int", false, Some(AUTO_INCREMENT))];
        let target = AlterTarget {
            namespace: None,
            table: "t",
            columns: &counter,
        };
        let bigger = StructureChange::SetType {
            column: "id".into(),
            data_type: "bigint".into(),
        };
        assert_eq!(
            alter_statements(Dialect::Mysql, &target, &[bigger])
                .unwrap()
                .statements,
            ["ALTER TABLE `t` MODIFY COLUMN `id` bigint NOT NULL AUTO_INCREMENT"],
            "a counter stays one"
        );
        assert_eq!(
            plan(Dialect::Postgres, &changes).unwrap().statements,
            [
                r#"ALTER TABLE "app"."users" ALTER COLUMN "name" TYPE varchar(80)"#,
                r#"ALTER TABLE "app"."users" ALTER COLUMN "name" SET NOT NULL"#,
            ]
        );
    }

    #[test]
    fn defaults_are_set_and_dropped() {
        let set = StructureChange::SetDefault {
            column: "id".into(),
            default: Some("42".into()),
        };
        let drop = StructureChange::SetDefault {
            column: "name".into(),
            default: None,
        };
        assert_eq!(
            plan(Dialect::Duckdb, &[set, drop]).unwrap().statements,
            [
                r#"ALTER TABLE "app"."users" ALTER COLUMN "id" SET DEFAULT 42"#,
                r#"ALTER TABLE "app"."users" ALTER COLUMN "name" DROP DEFAULT"#,
            ]
        );
    }

    #[test]
    fn indexes_and_foreign_keys() {
        let changes = [
            StructureChange::AddIndex {
                name: "users_name".into(),
                columns: vec!["name".into(), "id".into()],
                unique: true,
            },
            StructureChange::DropIndex("old".into()),
            StructureChange::AddForeignKey(ForeignKeyDef {
                name: Some("users_team".into()),
                columns: vec!["team_id".into()],
                ref_namespace: None,
                ref_table: "teams".into(),
                ref_columns: vec!["id".into()],
                on_update: String::new(),
                on_delete: "CASCADE".into(),
            }),
            StructureChange::DropForeignKey("users_org".into()),
        ];
        assert_eq!(
            plan(Dialect::Postgres, &changes).unwrap().statements,
            [
                r#"CREATE UNIQUE INDEX "users_name" ON "app"."users" ("name", "id")"#,
                r#"DROP INDEX "app"."old""#,
                r#"ALTER TABLE "app"."users" ADD CONSTRAINT "users_team" FOREIGN KEY ("team_id") REFERENCES "app"."teams" ("id") ON DELETE CASCADE"#,
                r#"ALTER TABLE "app"."users" DROP CONSTRAINT "users_org""#,
            ]
        );
        let mysql = plan(Dialect::Mysql, &changes).unwrap().statements;
        assert_eq!(mysql[1], "DROP INDEX `old` ON `app`.`users`");
        assert_eq!(
            mysql[3],
            "ALTER TABLE `app`.`users` DROP FOREIGN KEY `users_org`"
        );
    }

    #[test]
    fn what_sqlite_cant_do_in_place_is_refused() {
        let changes = [
            StructureChange::DropColumn("name".into()),
            StructureChange::SetType {
                column: "id".into(),
                data_type: "text".into(),
            },
        ];
        let refused = plan(Dialect::Sqlite, &changes).unwrap_err();
        assert_eq!(refused.change, 1);
        assert!(
            refused
                .why
                .starts_with("SQLite can't change a column's type"),
            "{}",
            refused.why
        );
        let key = StructureChange::DropForeignKey("k".into());
        assert!(
            plan(Dialect::Duckdb, &[key])
                .unwrap_err()
                .why
                .starts_with("DuckDB")
        );
    }

    #[test]
    fn a_counter_is_no_default() {
        let counter = StructureChange::SetDefault {
            column: "id".into(),
            default: Some(AUTO_INCREMENT.into()),
        };
        assert_eq!(
            plan(Dialect::Mysql, &[counter]).unwrap_err().why,
            NOT_A_DEFAULT
        );
        let add = StructureChange::AddColumn(NewColumn {
            name: "n".into(),
            data_type: "int".into(),
            nullable: true,
            default: Some(AUTO_INCREMENT.into()),
        });
        assert!(plan(Dialect::Postgres, std::slice::from_ref(&add)).is_err());
        assert_eq!(
            plan(Dialect::Mysql, &[add]).unwrap().statements,
            ["ALTER TABLE `app`.`users` ADD COLUMN `n` int AUTO_INCREMENT"]
        );
    }

    #[test]
    fn a_missing_column_is_refused_and_nothing_is_empty() {
        let rename = StructureChange::RenameColumn {
            from: "nope".into(),
            to: "x".into(),
        };
        assert_eq!(
            plan(Dialect::Postgres, &[rename]).unwrap_err().why,
            "The table has no column \u{201c}nope\u{201d}."
        );
        assert_eq!(
            plan(Dialect::Postgres, &[]).unwrap().statements,
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_primary_key_is_dropped_and_made_per_engine() {
        let changes = [
            StructureChange::DropPrimaryKey(Some("users_pkey".into())),
            StructureChange::AddPrimaryKey(vec!["id".into(), "name".into()]),
        ];
        assert_eq!(
            plan(Dialect::Postgres, &changes).unwrap().statements,
            [
                r#"ALTER TABLE "app"."users" DROP CONSTRAINT "users_pkey""#,
                r#"ALTER TABLE "app"."users" ADD PRIMARY KEY ("id", "name")"#,
            ]
        );
        assert_eq!(
            plan(Dialect::Mysql, &changes).unwrap().statements,
            [
                "ALTER TABLE `app`.`users` DROP PRIMARY KEY",
                "ALTER TABLE `app`.`users` ADD PRIMARY KEY (`id`, `name`)",
            ]
        );
        let add_only = [StructureChange::AddPrimaryKey(vec!["id".into()])];
        assert_eq!(
            plan(Dialect::Duckdb, &add_only).unwrap().statements,
            [r#"ALTER TABLE "app"."users" ADD PRIMARY KEY ("id")"#],
            "a table without one gets one"
        );
        assert_eq!(
            plan(Dialect::Sqlserver, &add_only).unwrap().statements,
            [r"ALTER TABLE [app].[users] ADD PRIMARY KEY ([id])"]
        );
        let why = plan(Dialect::Sqlserver, &changes).unwrap_err();
        assert_eq!(why.change, 1);
        assert!(why.why.contains("Nullable to NO"), "{}", why.why);
        let nullable_fixed = [
            StructureChange::SetNullable {
                column: "name".into(),
                nullable: false,
            },
            changes[1].clone(),
        ];
        assert!(
            plan(Dialect::Sqlserver, &nullable_fixed).is_ok(),
            "once NOT NULL"
        );

        for (dialect, change) in [
            (Dialect::Sqlite, 0),
            (Dialect::Duckdb, 0),
            (Dialect::Clickhouse, 0),
        ] {
            assert_eq!(
                plan(dialect, &changes).unwrap_err().change,
                change,
                "{dialect:?}"
            );
        }
        assert!(plan(Dialect::Sqlite, &add_only).is_err());
        assert_eq!(
            plan(Dialect::Postgres, &[StructureChange::DropPrimaryKey(None)])
                .unwrap_err()
                .why,
            UNNAMED_KEY
        );
    }
}
