//! Comparing two schemas' tables: a canonical text each for a line diff, and the SQL that brings the target in line.

use std::{collections::BTreeMap, fmt::Write as _};

use crate::catalog::ddl::TableDraft;
use crate::{
    AlterTarget, Dialect, ForeignKeyDef, IndexDef, NewColumn, SchemaTarget, StructureChange,
    StructureColumn, TableStructure, alter_statements, drop_statement,
};

/// A schema's tables to compare, by name.
pub type SchemaTables = BTreeMap<String, TableStructure>;

/// How a table of the source differs on the target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableDifference {
    /// Only the source has it: the target creates it.
    Missing,
    /// Only the target has it: the target drops it.
    Extra,
    /// Both have it, unlike: the changes the target makes.
    Changed(Vec<StructureChange>),
}

/// A table that differs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableDiff {
    /// Its name.
    pub table: String,
    /// How it differs.
    pub difference: TableDifference,
    /// What no change here can say: its primary key differs, which is changed by hand.
    pub note: Option<String>,
}

/// The tables of `target` that differ from `source`'s, by name.
#[must_use]
pub fn compare_schemas(source: &SchemaTables, target: &SchemaTables) -> Vec<TableDiff> {
    let names: std::collections::BTreeSet<&String> = source.keys().chain(target.keys()).collect();
    names
        .into_iter()
        .filter_map(|name| {
            let difference = match (source.get(name), target.get(name)) {
                (Some(_), None) => TableDifference::Missing,
                (None, Some(_)) => TableDifference::Extra,
                (Some(want), Some(have)) => {
                    let changes = table_changes(want, have);
                    let note = key_note(want, have);
                    if changes.is_empty() && note.is_none() {
                        return None;
                    }
                    return Some(TableDiff {
                        table: name.clone(),
                        difference: TableDifference::Changed(changes),
                        note,
                    });
                }
                (None, None) => return None,
            };
            Some(TableDiff {
                table: name.clone(),
                difference,
                note: None,
            })
        })
        .collect()
}

/// In an order every engine takes: keys and indexes dropped first, then columns changed and added, before the indexes and keys that may name them.
fn table_changes(want: &TableStructure, have: &TableStructure) -> Vec<StructureChange> {
    let mut changes = Vec::new();
    let keyed = |keys: &[ForeignKeyDef]| -> BTreeMap<String, ForeignKeyDef> {
        keys.iter().map(|key| (key_id(key), key.clone())).collect()
    };
    let (want_keys, have_keys) = (keyed(&want.foreign_keys), keyed(&have.foreign_keys));
    let indexed = |indexes: &[IndexDef]| -> BTreeMap<String, IndexDef> {
        indexes
            .iter()
            .filter(|index| !index.primary)
            .map(|index| (index.name.clone(), index.clone()))
            .collect()
    };
    let (want_indexes, have_indexes) = (indexed(&want.indexes), indexed(&have.indexes));

    for (id, key) in &have_keys {
        if want_keys
            .get(id)
            .is_none_or(|wanted| !same_key(wanted, key))
            && let Some(name) = &key.name
        {
            changes.push(StructureChange::DropForeignKey(name.clone()));
        }
    }
    for (name, index) in &have_indexes {
        if want_indexes
            .get(name)
            .is_none_or(|wanted| !same_index(wanted, index))
        {
            changes.push(StructureChange::DropIndex(name.clone()));
        }
    }
    for column in &have.columns {
        if !want.columns.iter().any(|c| c.name == column.name) {
            changes.push(StructureChange::DropColumn(column.name.clone()));
        }
    }
    for wanted in &want.columns {
        let Some(column) = have.columns.iter().find(|c| c.name == wanted.name) else {
            continue;
        };
        if normalized(&wanted.data_type) != normalized(&column.data_type) {
            changes.push(StructureChange::SetType {
                column: wanted.name.clone(),
                data_type: wanted.data_type.clone(),
            });
        }
        if wanted.nullable != column.nullable {
            changes.push(StructureChange::SetNullable {
                column: wanted.name.clone(),
                nullable: wanted.nullable,
            });
        }
        if wanted.default.as_deref().map(str::trim) != column.default.as_deref().map(str::trim) {
            changes.push(StructureChange::SetDefault {
                column: wanted.name.clone(),
                default: wanted.default.clone(),
            });
        }
    }
    for wanted in &want.columns {
        if !have.columns.iter().any(|c| c.name == wanted.name) {
            changes.push(StructureChange::AddColumn(NewColumn {
                name: wanted.name.clone(),
                data_type: wanted.data_type.clone(),
                nullable: wanted.nullable,
                default: wanted.default.clone(),
            }));
        }
    }
    for (name, index) in &want_indexes {
        if have_indexes
            .get(name)
            .is_none_or(|had| !same_index(index, had))
        {
            changes.push(StructureChange::AddIndex {
                name: name.clone(),
                columns: index.columns.clone(),
                unique: index.unique,
            });
        }
    }
    for (id, key) in &want_keys {
        if have_keys.get(id).is_none_or(|had| !same_key(key, had)) {
            changes.push(StructureChange::AddForeignKey(key.clone()));
        }
    }
    changes
}

fn key_note(want: &TableStructure, have: &TableStructure) -> Option<String> {
    let key = |table: &TableStructure| -> Vec<String> {
        table
            .columns
            .iter()
            .filter(|c| c.primary_key)
            .map(|c| c.name.clone())
            .collect()
    };
    let (wanted, had) = (key(want), key(have));
    (wanted != had).then(|| {
        let list = |columns: &[String]| match columns {
            [] => "none".to_owned(),
            columns => columns.join(", "),
        };
        format!(
            "its primary key is ({}) here and should be ({}): change it by hand",
            list(&had),
            list(&wanted)
        )
    })
}

/// `tables` as text to diff: a block a table, its columns in order, then its indexes and foreign keys by name.
#[must_use]
pub fn schema_text(tables: &SchemaTables) -> String {
    let mut text = String::new();
    for (name, table) in tables {
        let _ = writeln!(text, "TABLE {name}");
        for column in &table.columns {
            let _ = writeln!(text, "  {}", column_line(column));
        }
        let mut indexes: Vec<&IndexDef> = table.indexes.iter().collect();
        indexes.sort_by(|a, b| a.name.cmp(&b.name));
        for index in indexes {
            let kind = match (index.primary, index.unique) {
                (true, _) => "PRIMARY KEY",
                (false, true) => "UNIQUE INDEX",
                (false, false) => "INDEX",
            };
            let _ = writeln!(
                text,
                "  {kind} {} ({})",
                index.name,
                index.columns.join(", ")
            );
        }
        let mut keys: Vec<&ForeignKeyDef> = table.foreign_keys.iter().collect();
        keys.sort_by_key(|key| key_id(key));
        for key in keys {
            let _ = writeln!(text, "  {}", key_line(key));
        }
        text.push('\n');
    }
    text
}

/**
 * The SQL that brings the target's tables in `namespace` in line with `source`, for the target's `dialect`.
 * A change the target's engine can't make is a comment saying why; so is a source of another engine.
 */
#[must_use]
pub fn sync_script(
    dialect: Dialect,
    source_dialect: Option<Dialect>,
    namespace: Option<&str>,
    diffs: &[TableDiff],
    source: &SchemaTables,
    target: &SchemaTables,
) -> String {
    let mut script = String::new();
    if source_dialect.is_some_and(|source| source != dialect) && !diffs.is_empty() {
        script.push_str(
            "-- The source is another engine: its column types are written as it has them; \
             check them before running this.\n\n",
        );
    }
    for diff in diffs {
        let table = diff.table.as_str();
        if let Some(note) = &diff.note {
            let _ = writeln!(script, "-- {table}: {note}");
        }
        let statements = match &diff.difference {
            TableDifference::Missing => source.get(table).map_or_else(
                || Ok(Vec::new()),
                |want| create(dialect, namespace, table, want),
            ),
            TableDifference::Extra => drop_statement(
                dialect,
                &SchemaTarget::Table {
                    namespace: namespace.unwrap_or_default().to_owned(),
                    name: table.to_owned(),
                },
            )
            .map(|statement| vec![statement]),
            TableDifference::Changed(changes) => {
                let columns = target.get(table).map_or(&[][..], |have| &have.columns[..]);
                let at = AlterTarget {
                    namespace,
                    table,
                    columns,
                };
                alter_statements(dialect, &at, changes)
                    .map(|plan| plan.statements)
                    .map_err(|refused| refused.why)
            }
        };
        match statements {
            Ok(statements) => {
                for statement in statements {
                    let _ = writeln!(script, "{statement};");
                }
            }
            Err(why) => {
                let _ = writeln!(script, "-- {table}: {}", why.replace('\n', " "));
            }
        }
        script.push('\n');
    }
    script.trim_end().to_owned()
}

/// Its indexes and keys a statement each, so one the engine refuses is a comment of its own beside the rest.
fn create(
    dialect: Dialect,
    namespace: Option<&str>,
    table: &str,
    want: &TableStructure,
) -> Result<Vec<String>, String> {
    let mut statements =
        vec![TableDraft::from_structure(want).statement(dialect, namespace, table)?];
    let changes: Vec<StructureChange> = want
        .indexes
        .iter()
        .filter(|index| !index.primary)
        .map(|index| StructureChange::AddIndex {
            name: index.name.clone(),
            columns: index.columns.clone(),
            unique: index.unique,
        })
        .chain(
            want.foreign_keys
                .iter()
                .cloned()
                .map(StructureChange::AddForeignKey),
        )
        .collect();
    let at = AlterTarget {
        namespace,
        table,
        columns: &want.columns,
    };
    for change in changes {
        match alter_statements(dialect, &at, std::slice::from_ref(&change)) {
            Ok(plan) => statements.extend(plan.statements),
            /*
             * A comment line: `sync_script` ends statements with `;`, which
             * a comment doesn't mind.
             */
            Err(refused) => statements.push(format!("-- {table}: {}", refused.why)),
        }
    }
    Ok(statements)
}

fn column_line(column: &StructureColumn) -> String {
    let mut line = format!("{} {}", column.name, column.data_type);
    line.push_str(if column.nullable {
        " NULL"
    } else {
        " NOT NULL"
    });
    if let Some(default) = &column.default {
        let _ = write!(line, " DEFAULT {default}");
    }
    if column.primary_key {
        line.push_str(" PRIMARY KEY");
    }
    line
}

fn key_line(key: &ForeignKeyDef) -> String {
    let mut line = format!(
        "FOREIGN KEY {}({}) REFERENCES {}{} ({})",
        key.name.as_ref().map_or_default(|name| format!("{name} ")),
        key.columns.join(", "),
        key.ref_namespace
            .as_ref()
            .map_or_default(|ns| format!("{ns}.")),
        key.ref_table,
        key.ref_columns.join(", ")
    );
    for (event, action) in [("UPDATE", &key.on_update), ("DELETE", &key.on_delete)] {
        if !action.is_empty() {
            let _ = write!(line, " ON {event} {action}");
        }
    }
    line
}

/// Its name, or (SQLite's have none) its columns and the table they reference.
fn key_id(key: &ForeignKeyDef) -> String {
    key.name
        .clone()
        .unwrap_or_else(|| format!("({}) {}", key.columns.join(", "), key.ref_table))
}

fn same_key(a: &ForeignKeyDef, b: &ForeignKeyDef) -> bool {
    a.columns == b.columns
        && a.ref_table == b.ref_table
        && a.ref_columns == b.ref_columns
        && a.on_update.eq_ignore_ascii_case(&b.on_update)
        && a.on_delete.eq_ignore_ascii_case(&b.on_delete)
}

fn same_index(a: &IndexDef, b: &IndexDef) -> bool {
    a.columns == b.columns && a.unique == b.unique
}

fn normalized(data_type: &str) -> String {
    data_type
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests;
