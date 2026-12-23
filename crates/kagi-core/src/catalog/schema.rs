/// A column of a table, as introspected from the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDef {
    /// Column name.
    pub name: String,
    /// The engine's own type name, shown as-is.
    pub data_type: String,
    /// Whether the column accepts NULL.
    pub nullable: bool,
    /// Whether the column is part of the primary key.
    pub primary_key: bool,
}

/// What kind of relation a [`TableDef`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableKind {
    /// A regular table.
    Table,
    /// A view.
    View,
    /// A collection of documents with no fixed columns (MongoDB): its columns are the fields read.
    Collection,
}

/// A table, view or collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableDef {
    /// Relation name.
    pub name: String,
    /// Table or view.
    pub kind: TableKind,
    /// Columns; empty when the engine has no fixed columns.
    pub columns: Vec<ColumnDef>,
    /// What a Publish fills from the selected row, where its rows are messages or where they go; `None` offers no Publish.
    pub publish: Option<PublishFrom>,
    /// What reading it does that its tab says (a RabbitMQ queue's messages are taken and put back).
    pub caution: Option<&'static str>,
}

/// The columns a Publish fills a message from, declared by the driver so the app reads no column names of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishFrom {
    /// The column naming where it goes (a topic, a subject, a routing key).
    pub to: Option<&'static str>,
    /// The column naming a RabbitMQ exchange it goes through, else its default exchange.
    pub exchange: Option<&'static str>,
    /// The column holding its Kafka key, where the rows carry one.
    pub key: Option<&'static str>,
    /// The column holding its body, where the rows carry one.
    pub body: Option<&'static str>,
    /// The column holding its MQTT quality of service, where it has one.
    pub qos: Option<&'static str>,
    /// The column saying whether the broker retained it, where it has one.
    pub retain: Option<&'static str>,
}

impl PublishFrom {
    /// Rows naming where a message goes, `to`, and nothing else a Publish keeps.
    #[must_use]
    pub const fn to(to: &'static str) -> Self {
        Self {
            to: Some(to),
            exchange: None,
            key: None,
            body: None,
            qos: None,
            retain: None,
        }
    }

    /// Rows naming only the RabbitMQ exchange a message goes through, its routing key typed.
    #[must_use]
    pub const fn exchange(exchange: &'static str) -> Self {
        Self {
            to: None,
            exchange: Some(exchange),
            key: None,
            body: None,
            qos: None,
            retain: None,
        }
    }

    /// With the exchange it goes through in column `exchange`.
    #[must_use]
    pub const fn through(self, exchange: &'static str) -> Self {
        Self {
            exchange: Some(exchange),
            ..self
        }
    }

    /// With its Kafka key in column `key`.
    #[must_use]
    pub const fn keyed(self, key: &'static str) -> Self {
        Self {
            key: Some(key),
            ..self
        }
    }

    /// With its body in column `body`.
    #[must_use]
    pub const fn body(self, body: &'static str) -> Self {
        Self {
            body: Some(body),
            ..self
        }
    }
}

/// Whether a [`Routine`] is a function or a procedure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutineKind {
    /// Returns a value; called in a query.
    Function,
    /// Returns nothing; run with `CALL`.
    Procedure,
}

/// A function or procedure stored in the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routine {
    /// Its name; overloads share it.
    pub name: String,
    /// Function or procedure.
    pub kind: RoutineKind,
    /// Its argument types as the engine writes them (`a integer, b text`), which tell overloads apart.
    pub arguments: String,
}

/// A role (a user or a group) of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Role {
    /// Role name.
    pub name: String,
    /// Whether it may log in, i.e. is a user rather than a group.
    pub can_login: bool,
    /// Whether it bypasses every permission check.
    pub superuser: bool,
}

/// The databases of a server (see [`crate::Session::databases`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Databases {
    /// The one the session is on.
    pub current: String,
    /// All of them by name, the current one included, in server order.
    pub names: Vec<String>,
}

/// A database object whose definition can be read (see [`crate::Session::definition`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DbObject {
    /// A function or procedure.
    Routine {
        /// Its namespace.
        namespace: String,
        /// The routine; its arguments pick the overload.
        routine: Routine,
    },
    /// A sequence.
    Sequence {
        /// Its namespace.
        namespace: String,
        /// Its name.
        name: String,
    },
    /// A role of the server.
    Role(String),
    /// A view (PostgreSQL: or a materialized view).
    View {
        /// Its namespace.
        namespace: String,
        /// Its name.
        name: String,
    },
}

impl DbObject {
    /// Its own name, without its namespace.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Routine { routine, .. } => &routine.name,
            Self::Sequence { name, .. } | Self::View { name, .. } | Self::Role(name) => name,
        }
    }
}

/// A schema (Postgres), database (Mongo) or the single `main` of SQLite.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Namespace {
    /// Namespace name.
    pub name: String,
    /// Relations inside it.
    pub tables: Vec<TableDef>,
    /// Functions and procedures, by name; empty where the engine has none.
    pub routines: Vec<Routine>,
    /// Sequence names; empty where the engine has none.
    pub sequences: Vec<String>,
}

impl Namespace {
    /// Its tables proper: no views or collections, which hold no keys.
    pub fn base_tables(&self) -> impl Iterator<Item = &TableDef> {
        self.tables.iter().filter(|t| t.kind == TableKind::Table)
    }
}

/// Everything a connection exposes; feeds the sidebar tree and the ERD.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    /// Namespaces in server order.
    pub namespaces: Vec<Namespace>,
    /// The server's roles; empty where the engine has none to list.
    pub roles: Vec<Role>,
    /// The server's own functions, for autocomplete; empty where it lists none.
    pub functions: Vec<BuiltinFunction>,
}

/// A function the server has built in (`sleep`, `now`), as it lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinFunction {
    /// Its name, as typed.
    pub name: String,
    /// Its arguments as a hint, `(duration)`; `(…)` where the server doesn't say them.
    pub args: String,
}

impl Catalog {
    /// Looks a table up by namespace and name.
    #[must_use]
    pub fn table(&self, namespace: &str, name: &str) -> Option<&TableDef> {
        self.namespaces
            .iter()
            .find(|ns| ns.name == namespace)?
            .tables
            .iter()
            .find(|t| t.name == name)
    }

    /// Total number of tables and views.
    #[must_use]
    pub fn table_count(&self) -> usize {
        self.namespaces.iter().map(|ns| ns.tables.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Catalog {
        Catalog {
            namespaces: vec![Namespace {
                name: "public".into(),
                tables: vec![TableDef {
                    name: "users".into(),
                    kind: TableKind::Table,
                    columns: Vec::new(),
                    publish: None,
                    caution: None,
                }],
                ..Namespace::default()
            }],
            ..Catalog::default()
        }
    }

    #[test]
    fn finds_tables_by_namespace_and_name() {
        let c = catalog();
        assert!(c.table("public", "users").is_some());
        assert!(c.table("public", "nope").is_none());
        assert!(c.table("other", "users").is_none());
        assert_eq!(c.table_count(), 1);
        assert_eq!(Catalog::default().table_count(), 0);
    }
}

/// What a table's Structure view shows, read when asked for, not with the catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableStructure {
    /// The columns, in table order.
    pub columns: Vec<StructureColumn>,
    /// The indexes, the primary key's first.
    pub indexes: Vec<IndexDef>,
    /// The foreign keys this table holds.
    pub foreign_keys: Vec<ForeignKeyDef>,
}

impl TableStructure {
    /// The structure of a table the driver makes up: `table`'s columns without defaults, no indexes.
    #[must_use]
    pub fn virtual_table(table: TableDef, foreign_keys: Vec<ForeignKeyDef>) -> Self {
        Self {
            columns: table
                .columns
                .into_iter()
                .map(|column| StructureColumn {
                    name: column.name,
                    data_type: column.data_type,
                    nullable: column.nullable,
                    primary_key: column.primary_key,
                    default: None,
                })
                .collect(),
            indexes: Vec::new(),
            foreign_keys,
        }
    }
}

/// The default a MySQL counter column shows; restating the column keeps it `AUTO_INCREMENT`.
pub const AUTO_INCREMENT: &str = "auto_increment";

/// A column as the Structure view shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructureColumn {
    /// Column name.
    pub name: String,
    /// The engine's own type name, shown as-is.
    pub data_type: String,
    /// Whether the column accepts NULL.
    pub nullable: bool,
    /// Whether the column is part of the primary key.
    pub primary_key: bool,
    /// The default as SQL (`nextval(…)`, `'x'`), or [`AUTO_INCREMENT`].
    pub default: Option<String>,
}

/// An index on a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexDef {
    /// Its name (SQLite names the ones it makes itself `sqlite_autoindex_…`).
    pub name: String,
    /// The indexed columns, or expressions, in key order.
    pub columns: Vec<String>,
    /// Whether two rows may not share a key.
    pub unique: bool,
    /// Whether it is the primary key.
    pub primary: bool,
}

/// A foreign key: some of this table's columns point at another table's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKeyDef {
    /// The constraint's name, if it has one (SQLite's don't).
    pub name: Option<String>,
    /// This table's columns, in key order.
    pub columns: Vec<String>,
    /// The referenced table's namespace, when not this table's.
    pub ref_namespace: Option<String>,
    /// The referenced table.
    pub ref_table: String,
    /// The referenced columns; empty means its primary key.
    pub ref_columns: Vec<String>,
    /// What an update of the referenced key does (`CASCADE`, `NO ACTION`…).
    pub on_update: String,
    /// What a delete of the referenced row does.
    pub on_delete: String,
}

impl ForeignKeyDef {
    /// A link a driver makes up between its own tables, so following a cell opens what it names.
    #[must_use]
    pub fn link(name: &str, column: &str, ref_table: &str, ref_column: &str) -> Self {
        Self {
            name: Some(name.into()),
            columns: vec![column.into()],
            ref_namespace: None,
            ref_table: ref_table.into(),
            ref_columns: vec![ref_column.into()],
            on_update: "NO ACTION".into(),
            on_delete: "NO ACTION".into(),
        }
    }
}
