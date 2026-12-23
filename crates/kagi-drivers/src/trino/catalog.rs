//! A Trino catalog's schemas, tables, columns and functions; its tables have no keys, so pages stay read only.

use std::collections::BTreeMap;

use kagi_core::{
    BuiltinFunction, Catalog, ColumnDef, Dialect, Namespace, Result, StructureColumn, TableDef,
    TableKind, TableStructure, Value,
};

use super::TrinoSession;

impl TrinoSession {
    /// The current catalog's schemas with their tables and columns.
    pub(super) fn read_catalog(&mut self) -> Result<Catalog> {
        let Some(catalog) = self.place.catalog.clone() else {
            return Ok(Catalog::default());
        };
        let schema_of = |table: &str| information_schema(&catalog, table);
        let mut namespaces: BTreeMap<String, Namespace> = BTreeMap::new();
        for row in self.rows(&format!(
            "SELECT schema_name FROM {} WHERE schema_name <> 'information_schema'",
            schema_of("schemata")
        ))? {
            let name = text(&row, 0);
            namespaces.insert(
                name.clone(),
                Namespace {
                    name,
                    ..Namespace::default()
                },
            );
        }
        let mut tables: BTreeMap<(String, String), TableDef> = BTreeMap::new();
        for row in self.rows(&format!(
            "SELECT table_schema, table_name, table_type FROM {} \
             WHERE table_schema <> 'information_schema'",
            schema_of("tables")
        ))? {
            let kind = if text(&row, 2) == "VIEW" {
                TableKind::View
            } else {
                TableKind::Table
            };
            let name = text(&row, 1);
            let table = TableDef {
                name: name.clone(),
                kind,
                columns: Vec::new(),
                publish: None,
                caution: None,
            };
            tables.insert((text(&row, 0), name), table);
        }
        for row in self.rows(&format!(
            "SELECT table_schema, table_name, column_name, data_type, is_nullable FROM {} \
             WHERE table_schema <> 'information_schema' \
             ORDER BY table_schema, table_name, ordinal_position",
            schema_of("columns")
        ))? {
            if let Some(table) = tables.get_mut(&(text(&row, 0), text(&row, 1))) {
                table.columns.push(ColumnDef {
                    name: text(&row, 2),
                    data_type: text(&row, 3),
                    nullable: text(&row, 4) == "YES",
                    primary_key: false,
                });
            }
        }
        for ((schema, _), table) in tables {
            namespaces
                .entry(schema.clone())
                .or_insert_with(|| Namespace {
                    name: schema,
                    ..Namespace::default()
                })
                .tables
                .push(table);
        }
        Ok(Catalog {
            namespaces: namespaces.into_values().collect(),
            // A server that won't list them still opens.
            functions: self.functions().unwrap_or_default(),
            ..Catalog::default()
        })
    }

    fn functions(&mut self) -> Result<Vec<BuiltinFunction>> {
        let mut seen = std::collections::HashSet::new();
        Ok(self
            .rows("SHOW FUNCTIONS")?
            .into_iter()
            .filter_map(|row| {
                let name = text(&row, 0);
                (!name.is_empty() && seen.insert(name.clone())).then(|| BuiltinFunction {
                    args: format!("({})", text(&row, 2)),
                    name,
                })
            })
            .collect())
    }

    /// `table`'s columns; no indexes or keys, which Trino's tables don't have.
    pub(super) fn read_structure(&mut self, schema: &str, table: &str) -> Result<TableStructure> {
        let Some(catalog) = self.place.catalog.clone() else {
            return Ok(TableStructure::default());
        };
        let rows = self.rows(&format!(
            "SELECT column_name, data_type, is_nullable, column_default FROM {} \
             WHERE table_schema = {} AND table_name = {} ORDER BY ordinal_position",
            information_schema(&catalog, "columns"),
            Dialect::Trino.string_literal(schema),
            Dialect::Trino.string_literal(table)
        ))?;
        Ok(TableStructure {
            columns: rows
                .iter()
                .map(|row| StructureColumn {
                    name: text(row, 0),
                    data_type: text(row, 1),
                    nullable: text(row, 2) == "YES",
                    primary_key: false,
                    default: match row.get(3) {
                        Some(Value::Text(default)) => Some(default.clone()),
                        _ => None,
                    },
                })
                .collect(),
            ..TableStructure::default()
        })
    }
}

fn information_schema(catalog: &str, table: &str) -> String {
    format!(
        "{}.information_schema.{table}",
        Dialect::Trino.quote(catalog)
    )
}

/// Cell `ix` of `row` as text, empty where it isn't any.
pub(super) fn text(row: &[Value], ix: usize) -> String {
    match row.get(ix) {
        Some(Value::Text(text)) => text.clone(),
        Some(Value::Int(n)) => n.to_string(),
        _ => String::new(),
    }
}
