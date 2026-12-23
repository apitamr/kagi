//! Creating, emptying and dropping whole objects (a table, schema or database), as each engine spells it.

use crate::catalog::alter::column_definition;
use crate::{
    AUTO_INCREMENT, AlterPlan, ColumnField, Dialect, DraftColumn, StructureColumn, StructureDraft,
    TableStructure,
};

/// What a drop acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaTarget {
    /// A table and its rows.
    Table {
        /// Its namespace.
        namespace: String,
        /// Its name.
        name: String,
    },
    /// A view.
    View {
        /// Its namespace.
        namespace: String,
        /// Its name.
        name: String,
    },
    /// A schema (MySQL: a database) and everything in it.
    Namespace(String),
    /// A database of the server, other than the one connected to.
    Database(String),
}

impl SchemaTarget {
    /// What it is called in a sentence ("table", "schema").
    #[must_use]
    pub fn noun(&self, dialect: Dialect) -> &'static str {
        match self {
            Self::Table { .. } => "table",
            Self::View { .. } => "view",
            Self::Namespace(_) => namespace_noun(dialect),
            Self::Database(_) => "database",
        }
    }

    /// What dropping it takes with it, as the warning says it.
    #[must_use]
    pub fn drop_warning(&self) -> &'static str {
        match self {
            Self::Table { .. } => "It goes with its rows. This can't be undone.",
            Self::View { .. } => "This can't be undone.",
            Self::Namespace(_) => {
                "It goes with everything in it, rows included. This can't be undone."
            }
            Self::Database(_) => {
                "It goes with every schema and row in it, and its open tabs close. \
                 This can't be undone."
            }
        }
    }

    /// Its own name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Table { name, .. }
            | Self::View { name, .. }
            | Self::Namespace(name)
            | Self::Database(name) => name,
        }
    }
}

/// The type a new column starts with.
#[must_use]
pub fn default_column_type(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Mysql => "varchar(255)",
        Dialect::Postgres | Dialect::Sqlite | Dialect::Duckdb => "text",
        Dialect::Clickhouse => "String",
        Dialect::Sqlserver => "nvarchar(255)",
        Dialect::Trino => "varchar",
    }
}

impl Dialect {
    /// Whether namespaces are created and dropped with SQL; SQLite's are attached files.
    #[must_use]
    pub fn creates_namespaces(self) -> bool {
        self != Self::Sqlite
    }
}

/// What a namespace is called: MySQL's are its databases.
#[must_use]
pub fn namespace_noun(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Mysql | Dialect::Clickhouse => "database",
        Dialect::Sqlite
        | Dialect::Postgres
        | Dialect::Duckdb
        | Dialect::Sqlserver
        | Dialect::Trino => "schema",
    }
}

impl AlterPlan {
    /// One statement, run alone: `CREATE DATABASE` can't run in a transaction.
    #[must_use]
    pub fn single(statement: String) -> Self {
        Self {
            statements: vec![statement],
            transactional: false,
        }
    }
}

/**
 * The statement that drops `target`; a schema goes with everything in it.
 *
 * # Errors
 * Where the engine has no statement for it (SQLite's schemas, databases apart from schemas).
 */
pub fn drop_statement(dialect: Dialect, target: &SchemaTarget) -> Result<String, String> {
    Ok(match target {
        SchemaTarget::Table { namespace, name } => {
            format!("DROP TABLE {}", dialect.qualified(Some(namespace), name))
        }
        SchemaTarget::View { namespace, name } => {
            format!("DROP VIEW {}", dialect.qualified(Some(namespace), name))
        }
        SchemaTarget::Namespace(_) if !dialect.creates_namespaces() => {
            return Err(SQLITE_SCHEMAS.into());
        }
        SchemaTarget::Namespace(name) => match dialect {
            Dialect::Mysql | Dialect::Clickhouse => {
                format!("DROP DATABASE {}", dialect.quote(name))
            }
            // Only an empty one: SQL Server has no CASCADE.
            Dialect::Sqlserver => format!("DROP SCHEMA {}", dialect.quote(name)),
            _ => format!("DROP SCHEMA {} CASCADE", dialect.quote(name)),
        },
        SchemaTarget::Database(name) => match dialect {
            Dialect::Postgres | Dialect::Sqlserver => {
                format!("DROP DATABASE {}", dialect.quote(name))
            }
            _ => return Err(NO_DATABASES.into()),
        },
    })
}

/// MongoDB's command dropping `collection`, its documents and indexes.
#[must_use]
pub fn mongo_drop_command(collection: &str) -> String {
    serde_json::json!({ "drop": collection }).to_string()
}

/// MongoDB's command deleting every document of `collection`, which stays.
#[must_use]
pub fn mongo_empty_command(collection: &str) -> String {
    serde_json::json!({ "delete": collection, "deletes": [{ "q": {}, "limit": 0 }] }).to_string()
}

/// The statement that deletes every row of a table; SQLite has no `TRUNCATE`, so a `DELETE`.
#[must_use]
pub fn truncate_statement(dialect: Dialect, namespace: &str, table: &str) -> String {
    let table = dialect.qualified(Some(namespace), table);
    match dialect {
        Dialect::Sqlite => format!("DELETE FROM {table}"),
        Dialect::Postgres
        | Dialect::Mysql
        | Dialect::Duckdb
        | Dialect::Clickhouse
        | Dialect::Sqlserver
        | Dialect::Trino => {
            format!("TRUNCATE TABLE {table}")
        }
    }
}

/**
 * The statement that creates the namespace `name` (MySQL: a database).
 *
 * # Errors
 * No name, or SQLite, whose schemas are attached files.
 */
pub fn create_namespace_statement(dialect: Dialect, name: &str) -> Result<String, String> {
    if !dialect.creates_namespaces() {
        return Err(SQLITE_SCHEMAS.into());
    }
    let name = required(name, namespace_noun(dialect))?;
    Ok(match dialect {
        Dialect::Mysql | Dialect::Clickhouse => format!("CREATE DATABASE {}", dialect.quote(name)),
        _ => format!("CREATE SCHEMA {}", dialect.quote(name)),
    })
}

/**
 * The statement that creates the database `name` on the server.
 *
 * # Errors
 * No name, or an engine whose databases are its namespaces or files.
 */
pub fn create_database_statement(dialect: Dialect, name: &str) -> Result<String, String> {
    let name = required(name, "database")?;
    match dialect {
        Dialect::Postgres | Dialect::Sqlserver => {
            Ok(format!("CREATE DATABASE {}", dialect.quote(name)))
        }
        _ => Err(NO_DATABASES.into()),
    }
}

const SQLITE_SCHEMAS: &str =
    "SQLite's schemas are database files attached to it; attach or delete the file instead.";
const NO_DATABASES: &str = "This engine has no databases apart from its schemas.";

fn required<'a>(name: &'a str, noun: &str) -> Result<&'a str, String> {
    let name = name.trim();
    if name.is_empty() {
        Err(format!("A {noun} needs a name."))
    } else {
        Ok(name)
    }
}

/// A table being drawn before it is created: its columns and which make the primary key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableDraft {
    columns: StructureDraft,
    /// Whether each column is part of the primary key, by position.
    key: Vec<bool>,
}

impl TableDraft {
    /// The columns grid's headers.
    pub const CELLS: [&'static str; 5] = ["Column", "Type", "Nullable", "Default", "Primary key"];

    /// A table drawn as `structure` is: its columns, and its primary key.
    pub(crate) fn from_structure(structure: &TableStructure) -> Self {
        Self {
            columns: StructureDraft::new(structure),
            key: structure.columns.iter().map(|c| c.primary_key).collect(),
        }
    }

    /// A table with one column, `id`, the primary key, counting up where the engine can.
    #[must_use]
    pub fn new(dialect: Dialect) -> Self {
        let mut columns = StructureDraft::default();
        let (data_type, default) = match dialect {
            Dialect::Postgres => ("bigserial", None),
            Dialect::Mysql => ("bigint", Some(AUTO_INCREMENT)),
            // An INTEGER primary key is SQLite's rowid, which counts up.
            Dialect::Sqlite => ("INTEGER", None),
            Dialect::Duckdb => ("BIGINT", None),
            Dialect::Clickhouse => ("UInt64", None),
            Dialect::Sqlserver => ("bigint IDENTITY(1,1)", None),
            Dialect::Trino => ("bigint", None),
        };
        let id = columns.add_column("id", data_type);
        // Set through the draft so its rules hold; neither can fail.
        let _ = columns.set(id, ColumnField::Nullable, "NO");
        if let Some(default) = default {
            let _ = columns.set(id, ColumnField::Default, default);
        }
        Self {
            columns,
            key: vec![true],
        }
    }

    /// The columns, in order.
    #[must_use]
    pub fn columns(&self) -> &[DraftColumn] {
        self.columns.columns()
    }

    /// Whether column `ix` is part of the primary key.
    #[must_use]
    pub fn is_key(&self, ix: usize) -> bool {
        self.key.get(ix).copied().unwrap_or(false)
    }

    /**
     * Sets part `field` of column `ix` from the text typed.
     *
     * # Errors
     * As for [`StructureDraft::set`], and NULL for a key column.
     */
    pub fn set(&mut self, ix: usize, field: ColumnField, text: &str) -> Result<(), String> {
        self.columns.set(ix, field, text)?;
        if self.is_key(ix) && self.columns().get(ix).is_some_and(|c| c.nullable) {
            let _ = self.columns.set(ix, ColumnField::Nullable, "NO");
            return Err("A primary key column can't accept NULL.".into());
        }
        Ok(())
    }

    /**
     * Sets cell `column` of row `ix` of the columns grid, laid out as [`Self::CELLS`].
     *
     * # Errors
     * As for [`Self::set`] and [`Self::set_key`].
     */
    pub fn edit_cell(&mut self, ix: usize, column: usize, text: &str) -> Result<(), String> {
        const FIELDS: [ColumnField; 4] = [
            ColumnField::Name,
            ColumnField::Type,
            ColumnField::Nullable,
            ColumnField::Default,
        ];
        match FIELDS.get(column) {
            Some(field) => self.set(ix, *field, text),
            None => self.set_key(ix, text),
        }
    }

    /// The cells of row `ix` of the columns grid, laid out as [`Self::CELLS`].
    #[must_use]
    pub fn cells(&self, ix: usize) -> Option<[String; 5]> {
        let column = self.columns().get(ix)?;
        let yes_no = |on: bool| if on { "YES" } else { "NO" }.to_owned();
        Some([
            column.name.clone(),
            column.data_type.clone(),
            yes_no(column.nullable),
            column.default.clone().unwrap_or_default(),
            yes_no(self.is_key(ix)),
        ])
    }

    /**
     * Puts column `ix` in the primary key (`YES`) or out of it (`NO`); a key column takes no NULL.
     *
     * # Errors
     * Text that isn't yes or no, or a column that is gone.
     */
    pub fn set_key(&mut self, ix: usize, text: &str) -> Result<(), String> {
        let on = match text.trim().to_ascii_lowercase().as_str() {
            "yes" | "y" | "true" | "primary" => true,
            "no" | "n" | "false" | "" => false,
            _ => return Err("Primary key is YES or NO.".into()),
        };
        let key = self
            .key
            .get_mut(ix)
            .ok_or_else(|| "That column is gone.".to_owned())?;
        *key = on;
        if on {
            self.columns.set(ix, ColumnField::Nullable, "NO")?;
        }
        Ok(())
    }

    /// Adds a column of `data_type` named `column_N`, the first N free; returns its index.
    pub fn add_column(&mut self, data_type: &str) -> usize {
        let taken = |n: usize| {
            let name = format!("column_{n}");
            self.columns().iter().any(|c| c.name == name)
        };
        // One more number than there are columns is always free.
        let n = (1..=self.columns().len() + 1)
            .find(|n| !taken(*n))
            .unwrap_or_default();
        let name = format!("column_{n}");
        self.key.push(false);
        self.columns.add_column(&name, data_type)
    }

    /// Removes column `ix`.
    pub fn remove_column(&mut self, ix: usize) {
        if ix < self.key.len() {
            self.key.remove(ix);
            self.columns.set_dropped(ix, true);
        }
    }

    /**
     * The `CREATE TABLE` statement for a table `name` in `namespace`.
     *
     * # Errors
     * No name, no columns, or a counter as a default where the engine has none.
     */
    pub fn statement(
        &self,
        dialect: Dialect,
        namespace: Option<&str>,
        name: &str,
    ) -> Result<String, String> {
        let name = required(name, "table")?;
        if self.columns().is_empty() {
            return Err("A table needs at least one column.".into());
        }
        let mut lines: Vec<String> = Vec::new();
        for column in self.columns() {
            if column.default.as_deref() == Some(AUTO_INCREMENT) && dialect != Dialect::Mysql {
                return Err(format!(
                    "\u{201c}{}\u{201d}: a counter (auto_increment) is MySQL's; \
                     use a counting type or a default expression.",
                    column.name
                ));
            }
            let column = StructureColumn {
                name: column.name.clone(),
                data_type: column.data_type.clone(),
                nullable: column.nullable,
                primary_key: false,
                default: column.default.clone(),
            };
            lines.push(column_definition(dialect, &column));
        }
        let key: Vec<String> = self
            .columns()
            .iter()
            .zip(&self.key)
            .filter(|(_, key)| **key)
            .map(|(column, _)| dialect.quote(&column.name))
            .collect();
        // ClickHouse's key is its sort order, given with its engine; Trino's tables have none.
        if !key.is_empty() && !matches!(dialect, Dialect::Clickhouse | Dialect::Trino) {
            lines.push(format!("PRIMARY KEY ({})", key.join(", ")));
        }
        let engine = match dialect {
            Dialect::Clickhouse if key.is_empty() => "\nENGINE = MergeTree ORDER BY tuple()".into(),
            Dialect::Clickhouse => format!("\nENGINE = MergeTree ORDER BY ({})", key.join(", ")),
            _ => String::new(),
        };
        Ok(format!(
            "CREATE TABLE {} (\n  {}\n){engine}",
            dialect.qualified(namespace, name),
            lines.join(",\n  ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mongodb_drops_and_empties_by_json_commands() {
        let name = "odd \"name\"";
        let drop: serde_json::Value = serde_json::from_str(&mongo_drop_command(name)).unwrap();
        assert_eq!(drop, serde_json::json!({"drop": "odd \"name\""}), "escaped");
        let empty = mongo_empty_command("events");
        assert!(
            empty.starts_with(r#"{"delete":"events""#),
            "the command first: {empty}"
        );
        assert!(empty.contains(r#""limit":0"#) && empty.contains(r#""q":{}"#));
    }

    fn table(namespace: &str, name: &str) -> SchemaTarget {
        SchemaTarget::Table {
            namespace: namespace.into(),
            name: name.into(),
        }
    }

    #[test]
    fn drops_in_each_engine_s_words() {
        assert_eq!(
            drop_statement(Dialect::Postgres, &table("public", "my table")).unwrap(),
            r#"DROP TABLE "public"."my table""#
        );
        let view = SchemaTarget::View {
            namespace: "app".into(),
            name: "v".into(),
        };
        assert_eq!(
            drop_statement(Dialect::Mysql, &view).unwrap(),
            "DROP VIEW `app`.`v`"
        );
        let schema = SchemaTarget::Namespace("sales".into());
        assert_eq!(
            drop_statement(Dialect::Duckdb, &schema).unwrap(),
            r#"DROP SCHEMA "sales" CASCADE"#
        );
        assert_eq!(
            drop_statement(Dialect::Mysql, &schema).unwrap(),
            "DROP DATABASE `sales`"
        );
        assert!(drop_statement(Dialect::Sqlite, &schema).is_err());
        let database = SchemaTarget::Database("old".into());
        assert_eq!(
            drop_statement(Dialect::Postgres, &database).unwrap(),
            r#"DROP DATABASE "old""#
        );
        assert!(drop_statement(Dialect::Mysql, &database).is_err());
        assert_eq!(schema.noun(Dialect::Mysql), "database");
        assert_eq!(schema.noun(Dialect::Postgres), "schema");
    }

    #[test]
    fn truncate_is_a_delete_on_sqlite() {
        assert_eq!(
            truncate_statement(Dialect::Sqlite, "main", "t"),
            r#"DELETE FROM "main"."t""#
        );
        assert_eq!(
            truncate_statement(Dialect::Mysql, "app", "t`x"),
            "TRUNCATE TABLE `app`.`t``x`"
        );
    }

    #[test]
    fn schemas_and_databases_are_created_by_name() {
        assert_eq!(
            create_namespace_statement(Dialect::Postgres, " sales ").unwrap(),
            r#"CREATE SCHEMA "sales""#
        );
        assert_eq!(
            create_namespace_statement(Dialect::Mysql, "shop").unwrap(),
            "CREATE DATABASE `shop`"
        );
        assert_eq!(
            create_namespace_statement(Dialect::Duckdb, "  ").unwrap_err(),
            "A schema needs a name."
        );
        assert!(create_namespace_statement(Dialect::Sqlite, "x").is_err());
        assert_eq!(
            create_database_statement(Dialect::Postgres, "日本").unwrap(),
            r#"CREATE DATABASE "日本""#
        );
        assert!(create_database_statement(Dialect::Duckdb, "x").is_err());
        assert!(!AlterPlan::single("CREATE DATABASE x".into()).transactional);
    }

    #[test]
    fn a_new_table_starts_with_a_counting_key() {
        let pg = TableDraft::new(Dialect::Postgres);
        assert_eq!(
            pg.statement(Dialect::Postgres, Some("public"), "users")
                .unwrap(),
            "CREATE TABLE \"public\".\"users\" (\n  \"id\" bigserial NOT NULL,\n  PRIMARY KEY (\"id\")\n)"
        );
        let mysql = TableDraft::new(Dialect::Mysql);
        assert_eq!(
            mysql.statement(Dialect::Mysql, None, "t").unwrap(),
            "CREATE TABLE `t` (\n  `id` bigint NOT NULL AUTO_INCREMENT,\n  PRIMARY KEY (`id`)\n)"
        );
        assert!(
            mysql.statement(Dialect::Postgres, None, "t").is_err(),
            "a counter is MySQL's"
        );
    }

    #[test]
    fn columns_are_added_keyed_and_removed() {
        let mut draft = TableDraft::new(Dialect::Sqlite);
        let name = draft.add_column("TEXT");
        assert_eq!(draft.columns()[name].name, "column_1");
        draft.set(name, ColumnField::Name, "email").unwrap();
        draft.set(name, ColumnField::Default, "''").unwrap();
        draft.set_key(name, "yes").unwrap();
        assert!(
            !draft.columns()[name].nullable,
            "a key column takes no NULL"
        );
        assert_eq!(
            draft.cells(name).unwrap(),
            ["email", "TEXT", "NO", "''", "YES"].map(String::from)
        );
        draft.edit_cell(name, 4, "no").unwrap();
        draft.edit_cell(name, 4, "yes").unwrap();
        assert!(draft.cells(9).is_none());
        let extra = draft.add_column("TEXT");
        assert_eq!(
            draft.columns()[extra].name,
            "column_1",
            "the name is free again"
        );
        draft.remove_column(0);
        assert_eq!(draft.columns().len(), 2);
        assert!(draft.is_key(0) && !draft.is_key(1));
        assert_eq!(
            draft.statement(Dialect::Sqlite, Some("main"), "t").unwrap(),
            "CREATE TABLE \"main\".\"t\" (\n  \"email\" TEXT NOT NULL DEFAULT '',\n  \"column_1\" TEXT,\n  PRIMARY KEY (\"email\")\n)"
        );
        assert_eq!(
            draft.set_key(1, "maybe").unwrap_err(),
            "Primary key is YES or NO."
        );
        assert!(draft.set_key(9, "yes").is_err());
    }

    #[test]
    fn a_table_needs_a_name_and_a_column() {
        let mut draft = TableDraft::new(Dialect::Duckdb);
        assert_eq!(
            draft.statement(Dialect::Duckdb, None, " ").unwrap_err(),
            "A table needs a name."
        );
        draft.remove_column(0);
        draft.remove_column(5);
        assert_eq!(
            draft.statement(Dialect::Duckdb, None, "t").unwrap_err(),
            "A table needs at least one column."
        );
        draft.add_column("TEXT");
        assert_eq!(
            draft.statement(Dialect::Duckdb, None, "t").unwrap(),
            "CREATE TABLE \"t\" (\n  \"column_1\" TEXT\n)",
            "no key, no PRIMARY KEY"
        );
    }
}
