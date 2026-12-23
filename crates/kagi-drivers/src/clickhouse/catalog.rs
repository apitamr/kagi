/*!
 * ClickHouse's databases, tables and columns from its `system` tables.
 * A table's primary key isn't unique, so the catalog reports no key column.
 */

use std::collections::HashMap;

use kagi_core::{
    BuiltinFunction, Catalog, ColumnDef, IndexDef, Namespace, Result, StructureColumn, TableDef,
    TableKind, TableStructure, Value,
};

use super::{ClickhouseSession, values};

const SYSTEM: &str = "('system', 'INFORMATION_SCHEMA', 'information_schema')";

impl ClickhouseSession {
    /// Every user database (or the connection's alone) with its tables, views and columns.
    pub(super) fn read_catalog(&mut self) -> Result<Catalog> {
        let only = self.http.database.clone();
        let filter = match &only {
            Some(_) => "= {db:String}".to_owned(),
            None => format!("NOT IN {SYSTEM}"),
        };
        let params: Vec<(String, String)> =
            only.iter().map(|db| ("db".into(), db.clone())).collect();
        let databases = self.rows(
            &format!("SELECT name FROM system.databases WHERE name {filter} ORDER BY name"),
            params.clone(),
        )?;
        let tables = self.rows(
            &format!(
                "SELECT database, name, engine FROM system.tables \
                 WHERE database {filter} AND NOT is_temporary ORDER BY database, name"
            ),
            params.clone(),
        )?;
        let columns = self.rows(
            &format!(
                "SELECT database, table, name, type FROM system.columns \
                 WHERE database {filter} ORDER BY database, table, position"
            ),
            params,
        )?;
        let mut namespaces: Vec<Namespace> = databases
            .iter()
            .map(|row| Namespace {
                name: text(row, 0),
                tables: Vec::new(),
                routines: Vec::new(),
                sequences: Vec::new(),
            })
            .collect();
        let at: HashMap<String, usize> = namespaces
            .iter()
            .enumerate()
            .map(|(ix, ns)| (ns.name.clone(), ix))
            .collect();
        let mut table_at: HashMap<(String, String), (usize, usize)> = HashMap::new();
        for row in &tables {
            let Some(&ns) = at.get(&text(row, 0)) else {
                continue;
            };
            let namespace = &mut namespaces[ns];
            table_at.insert((text(row, 0), text(row, 1)), (ns, namespace.tables.len()));
            let kind = match text(row, 2).as_str() {
                "View" | "MaterializedView" | "LiveView" | "WindowView" => TableKind::View,
                _ => TableKind::Table,
            };
            namespace.tables.push(TableDef {
                name: text(row, 1),
                kind,
                columns: Vec::new(),
                publish: None,
                caution: None,
            });
        }
        for row in &columns {
            let table = table_at
                .get(&(text(row, 0), text(row, 1)))
                .and_then(|&(ns, ix)| namespaces.get_mut(ns)?.tables.get_mut(ix));
            if let Some(table) = table {
                let ty = text(row, 3);
                table.columns.push(ColumnDef {
                    name: text(row, 2),
                    data_type: values::base_type(&ty).to_owned(),
                    nullable: values::is_nullable(&ty),
                    primary_key: false,
                });
            }
        }
        Ok(Catalog {
            namespaces,
            roles: Vec::new(),
            functions: self.functions(),
        })
    }

    fn functions(&mut self) -> Vec<BuiltinFunction> {
        self.rows(
            "SELECT name FROM system.functions \
             WHERE match(name, '^[a-zA-Z][a-zA-Z0-9_]*$') ORDER BY name",
            Vec::new(),
        )
        .map_or_default(|rows| {
            rows.iter()
                .map(|row| BuiltinFunction {
                    name: text(row, 0),
                    args: "(\u{2026})".into(),
                })
                .collect()
        })
    }

    /// `table`'s columns, keys and data-skipping indexes.
    pub(super) fn read_structure(
        &mut self,
        namespace: &str,
        table: &str,
    ) -> Result<TableStructure> {
        let at = || {
            vec![
                ("db".to_owned(), namespace.to_owned()),
                ("t".to_owned(), table.to_owned()),
            ]
        };
        let columns = self
            .rows(
                "SELECT name, type, default_kind, default_expression, is_in_primary_key \
                 FROM system.columns WHERE database = {db:String} AND table = {t:String} \
                 ORDER BY position",
                at(),
            )?
            .iter()
            .map(|row| {
                let ty = text(row, 1);
                let default = match (text(row, 2).as_str(), text(row, 3)) {
                    (_, expression) if expression.is_empty() => None,
                    ("DEFAULT", expression) => Some(expression),
                    // MATERIALIZED, ALIAS, EPHEMERAL: a computed column.
                    (kind, expression) => Some(format!("{kind} {expression}")),
                };
                StructureColumn {
                    name: text(row, 0),
                    data_type: values::base_type(&ty).to_owned(),
                    nullable: values::is_nullable(&ty),
                    primary_key: row.get(4) == Some(&Value::Int(1)),
                    default,
                }
            })
            .collect();
        let keys = self.rows(
            "SELECT primary_key, sorting_key FROM system.tables \
             WHERE database = {db:String} AND name = {t:String}",
            at(),
        )?;
        let mut indexes = Vec::new();
        if let Some(row) = keys.first() {
            let (primary, sorting) = (text(row, 0), text(row, 1));
            let split = |key: &str| key_parts(key);
            if !primary.is_empty() {
                indexes.push(IndexDef {
                    name: "PRIMARY KEY".into(),
                    columns: split(&primary),
                    unique: false,
                    primary: true,
                });
            }
            if !sorting.is_empty() && sorting != primary {
                indexes.push(IndexDef {
                    name: "ORDER BY".into(),
                    columns: split(&sorting),
                    unique: false,
                    primary: false,
                });
            }
        }
        let skipping = self.rows(
            "SELECT name, type_full, expr FROM system.data_skipping_indices \
             WHERE database = {db:String} AND table = {t:String} ORDER BY name",
            at(),
        )?;
        indexes.extend(skipping.iter().map(|row| IndexDef {
            name: format!("{} ({})", text(row, 0), text(row, 1)),
            columns: vec![text(row, 2)],
            unique: false,
            primary: false,
        }));
        Ok(TableStructure {
            columns,
            indexes,
            foreign_keys: Vec::new(),
        })
    }
}

/// Split at commas outside brackets and quotes: `toStartOfDay(ts), cityHash64(a, b)` is two.
fn key_parts(key: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let (mut depth, mut quote, mut start) = (0_usize, None, 0);
    for (ix, c) in key.char_indices() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (None, '\'' | '"' | '`') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => {
                parts.push(key[start..ix].trim().to_owned());
                start = ix + 1;
            }
            _ => {}
        }
    }
    parts.push(key[start..].trim().to_owned());
    parts.retain(|part| !part.is_empty());
    parts
}

fn text(row: &[Value], ix: usize) -> String {
    match row.get(ix) {
        Some(Value::Text(text)) => text.clone(),
        Some(Value::Int(n)) => n.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::key_parts;

    #[test]
    fn a_key_splits_only_at_its_own_commas() {
        assert_eq!(key_parts("id, name"), ["id", "name"]);
        assert_eq!(
            key_parts("toStartOfDay(ts), cityHash64(a, b), tuple('x,y')"),
            ["toStartOfDay(ts)", "cityHash64(a, b)", "tuple('x,y')"]
        );
        assert_eq!(key_parts(""), Vec::<String>::new());
    }
}
