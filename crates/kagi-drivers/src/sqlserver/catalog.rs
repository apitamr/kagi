/*!
 * The connected database's catalog and table structures, from SQL Server's `sys` views.
 * Types are written as they are declared (`nvarchar(50)`, `decimal(10,2)`,
 * `varchar(max)`), so a cast to them keeps a value as the column holds it.
 */

use std::collections::HashMap;

use kagi_core::{
    Catalog, ColumnDef, Databases, Dialect, ForeignKeyDef, IndexDef, Namespace, Result, Routine,
    RoutineKind, SchemaKey, StructureColumn, TableDef, TableKind, TableStructure, Value,
};

use super::SqlserverSession;

const DECLARED_TYPE: &str = "CASE \
    WHEN t.name IN ('varchar', 'char', 'varbinary', 'binary') \
        THEN t.name + '(' + IIF(c.max_length = -1, 'max', CAST(c.max_length AS varchar(5))) + ')' \
    WHEN t.name IN ('nvarchar', 'nchar') \
        THEN t.name + '(' + IIF(c.max_length = -1, 'max', CAST(c.max_length / 2 AS varchar(5))) + ')' \
    WHEN t.name IN ('decimal', 'numeric') \
        THEN t.name + '(' + CAST(c.precision AS varchar(3)) + ',' + CAST(c.scale AS varchar(3)) + ')' \
    WHEN t.name IN ('datetime2', 'time', 'datetimeoffset') \
        THEN t.name + '(' + CAST(c.scale AS varchar(3)) + ')' \
    ELSE t.name END";

const IN_PRIMARY_KEY: &str = "IIF(EXISTS (SELECT 1 FROM sys.index_columns ic \
    JOIN sys.indexes i ON i.object_id = ic.object_id AND i.index_id = ic.index_id \
    WHERE i.is_primary_key = 1 AND ic.object_id = c.object_id AND ic.column_id = c.column_id), 1, 0)";

/// Leaves out SQL Server's own schemas (the others below 16384 are users').
const USER_SCHEMAS: &str =
    "s.schema_id < 16384 AND s.name NOT IN ('sys', 'INFORMATION_SCHEMA', 'guest')";

impl SqlserverSession {
    /// The database's user schemas with their tables, views, columns, routines and sequences.
    pub(super) fn read_catalog(&mut self) -> Result<Catalog> {
        let schemas = self.rows(
            &format!("SELECT s.name FROM sys.schemas s WHERE {USER_SCHEMAS} ORDER BY s.name"),
            &[],
        )?;
        let mut namespaces: Vec<Namespace> = schemas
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

        let objects = self.rows(
            &format!(
                "SELECT s.name, o.name, RTRIM(o.type) FROM sys.objects o \
                 JOIN sys.schemas s ON s.schema_id = o.schema_id \
                 WHERE {USER_SCHEMAS} AND o.is_ms_shipped = 0 \
                 AND o.type IN ('U', 'V', 'P', 'FN', 'IF', 'TF', 'SO') \
                 ORDER BY s.name, o.name"
            ),
            &[],
        )?;
        let mut table_at: HashMap<(String, String), (usize, usize)> = HashMap::new();
        for row in &objects {
            let (schema, name) = (text(row, 0), text(row, 1));
            let Some(&ns) = at.get(&schema) else {
                continue;
            };
            let namespace = &mut namespaces[ns];
            let kind = match text(row, 2).as_str() {
                "U" => Some(TableKind::Table),
                "V" => Some(TableKind::View),
                "SO" => {
                    namespace.sequences.push(name.clone());
                    None
                }
                procedure_or_function => {
                    namespace.routines.push(Routine {
                        name: name.clone(),
                        kind: if procedure_or_function == "P" {
                            RoutineKind::Procedure
                        } else {
                            RoutineKind::Function
                        },
                        arguments: String::new(),
                    });
                    None
                }
            };
            if let Some(kind) = kind {
                table_at.insert((schema, name.clone()), (ns, namespace.tables.len()));
                namespace.tables.push(TableDef {
                    name,
                    kind,
                    columns: Vec::new(),
                    publish: None,
                    caution: None,
                });
            }
        }

        let columns = self.rows(
            &format!(
                "SELECT s.name, o.name, c.name, {DECLARED_TYPE}, c.is_nullable, {IN_PRIMARY_KEY} \
                 FROM sys.columns c JOIN sys.objects o ON o.object_id = c.object_id \
                 JOIN sys.schemas s ON s.schema_id = o.schema_id \
                 JOIN sys.types t ON t.user_type_id = c.user_type_id \
                 WHERE {USER_SCHEMAS} AND o.type IN ('U', 'V') AND o.is_ms_shipped = 0 \
                 ORDER BY s.name, o.name, c.column_id"
            ),
            &[],
        )?;
        for row in &columns {
            let Some(&(ns, ix)) = table_at.get(&(text(row, 0), text(row, 1))) else {
                continue;
            };
            if let Some(table) = namespaces.get_mut(ns).and_then(|ns| ns.tables.get_mut(ix)) {
                table.columns.push(ColumnDef {
                    name: text(row, 2),
                    data_type: text(row, 3),
                    nullable: flag(row, 4),
                    primary_key: flag(row, 5),
                });
            }
        }
        // SQL Server keeps no list of its built-in functions.
        Ok(Catalog {
            namespaces,
            ..Catalog::default()
        })
    }

    /// The server's databases, the connected one first among them.
    pub(super) fn read_databases(&mut self) -> Result<Databases> {
        let current = self.rows("SELECT DB_NAME()", &[])?;
        let names = self.rows(
            "SELECT name FROM sys.databases WHERE HAS_DBACCESS(name) = 1 ORDER BY name",
            &[],
        )?;
        Ok(Databases {
            current: current.first().map_or_default(|row| text(row, 0)),
            names: names.iter().map(|row| text(row, 0)).collect(),
        })
    }

    /// `table`'s columns (defaults included), indexes and foreign keys.
    pub(super) fn read_structure(
        &mut self,
        namespace: &str,
        table: &str,
    ) -> Result<TableStructure> {
        let object = format!(
            "{}.{}",
            Dialect::Sqlserver.quote(namespace),
            Dialect::Sqlserver.quote(table)
        );
        let at = [object.as_str()];
        let columns = self
            .rows(
                &format!(
                    "SELECT c.name, {DECLARED_TYPE}, c.is_nullable, {IN_PRIMARY_KEY}, \
                     OBJECT_DEFINITION(c.default_object_id) \
                     FROM sys.columns c JOIN sys.types t ON t.user_type_id = c.user_type_id \
                     WHERE c.object_id = OBJECT_ID(@P1) ORDER BY c.column_id"
                ),
                &at,
            )?
            .iter()
            .map(|row| StructureColumn {
                name: text(row, 0),
                data_type: text(row, 1),
                nullable: flag(row, 2),
                primary_key: flag(row, 3),
                default: Some(unwrap_parens(&text(row, 4))).filter(|d| !d.is_empty()),
            })
            .collect();

        let mut indexes: Vec<IndexDef> = Vec::new();
        for row in self.rows(
            "SELECT i.name, c.name, i.is_unique, i.is_primary_key FROM sys.indexes i \
             JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
             JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
             WHERE i.object_id = OBJECT_ID(@P1) AND i.name IS NOT NULL AND ic.is_included_column = 0 \
             ORDER BY i.is_primary_key DESC, i.name, ic.key_ordinal",
            &at,
        )? {
            let name = text(&row, 0);
            match indexes.last_mut().filter(|index| index.name == name) {
                Some(index) => index.columns.push(text(&row, 1)),
                None => indexes.push(IndexDef {
                    name,
                    columns: vec![text(&row, 1)],
                    unique: flag(&row, 2),
                    primary: flag(&row, 3),
                }),
            }
        }

        let foreign_keys = self
            .keys("fk.parent_object_id = OBJECT_ID(@P1)", &at)?
            .into_iter()
            .map(|(_, key)| key)
            .collect();
        Ok(TableStructure {
            columns,
            indexes,
            foreign_keys,
        })
    }

    /// Every foreign key the tables of `namespace` declare, in one query.
    pub(super) fn namespace_keys(&mut self, namespace: &str) -> Result<Vec<SchemaKey>> {
        let keys = self.keys("SCHEMA_NAME(pt.schema_id) = @P1", &[namespace])?;
        Ok(SchemaKey::in_namespace(namespace, keys))
    }

    /// The foreign keys `filter` picks (over `fk`, the key, and `pt`, its table).
    fn keys(&mut self, filter: &str, params: &[&str]) -> Result<Vec<(String, ForeignKeyDef)>> {
        let mut keys: Vec<(String, ForeignKeyDef)> = Vec::new();
        for row in self.rows(
            &format!(
                "SELECT pt.name, fk.name, pc.name, rs.name, rt.name, rc.name, \
                 REPLACE(fk.update_referential_action_desc, '_', ' '), \
                 REPLACE(fk.delete_referential_action_desc, '_', ' '), SCHEMA_NAME(pt.schema_id) \
                 FROM sys.foreign_keys fk \
                 JOIN sys.tables pt ON pt.object_id = fk.parent_object_id \
                 JOIN sys.foreign_key_columns fkc ON fkc.constraint_object_id = fk.object_id \
                 JOIN sys.columns pc ON pc.object_id = fkc.parent_object_id AND pc.column_id = fkc.parent_column_id \
                 JOIN sys.tables rt ON rt.object_id = fkc.referenced_object_id \
                 JOIN sys.schemas rs ON rs.schema_id = rt.schema_id \
                 JOIN sys.columns rc ON rc.object_id = fkc.referenced_object_id AND rc.column_id = fkc.referenced_column_id \
                 WHERE {filter} ORDER BY pt.name, fk.name, fkc.constraint_column_id"
            ),
            params,
        )? {
            let (table, name) = (text(&row, 0), text(&row, 1));
            match keys.last_mut() {
                Some((owner, key)) if *owner == table && key.name.as_deref() == Some(&name) => {
                    key.columns.push(text(&row, 2));
                    key.ref_columns.push(text(&row, 5));
                }
                _ => {
                    let (ref_namespace, own) = (text(&row, 3), text(&row, 8));
                    keys.push((
                        table,
                        ForeignKeyDef {
                            name: Some(name),
                            columns: vec![text(&row, 2)],
                            ref_namespace: (ref_namespace != own).then_some(ref_namespace),
                            ref_table: text(&row, 4),
                            ref_columns: vec![text(&row, 5)],
                            on_update: text(&row, 6),
                            on_delete: text(&row, 7),
                        },
                    ));
                }
            }
        }
        Ok(keys)
    }

    /// The `CREATE` statement of a routine (as written) or a sequence.
    pub(super) fn read_definition(
        &mut self,
        namespace: &str,
        name: &str,
        sequence: bool,
    ) -> Result<String> {
        let object = format!(
            "{}.{}",
            Dialect::Sqlserver.quote(namespace),
            Dialect::Sqlserver.quote(name)
        );
        if !sequence {
            let rows = self.rows("SELECT OBJECT_DEFINITION(OBJECT_ID(@P1))", &[&object])?;
            return Ok(rows.first().map_or_default(|row| text(row, 0)));
        }
        let rows = self.rows(
            "SELECT TYPE_NAME(user_type_id), CAST(start_value AS nvarchar(40)), \
             CAST(increment AS nvarchar(40)), is_cycling FROM sys.sequences \
             WHERE object_id = OBJECT_ID(@P1)",
            &[&object],
        )?;
        let Some(row) = rows.first() else {
            return Ok(String::new());
        };
        Ok(format!(
            "CREATE SEQUENCE {object}\n  AS {}\n  START WITH {}\n  INCREMENT BY {}{}",
            text(row, 0),
            text(row, 1),
            text(row, 2),
            if flag(row, 3) { "\n  CYCLE" } else { "" }
        ))
    }
}

/// A default without the brackets `sys.default_constraints` wraps it in: `((0))` is `0`.
fn unwrap_parens(text: &str) -> String {
    let mut text = text.trim();
    while let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        /*
         * Only brackets around the whole: `(a) + (b)` keeps its own.
         * Brackets inside quotes don't count.
         */
        let balanced =
            inner
                .split('\'')
                .step_by(2)
                .flat_map(str::chars)
                .try_fold(0_i32, |depth, c| {
                    let depth = depth + i32::from(c == '(') - i32::from(c == ')');
                    (depth >= 0).then_some(depth)
                });
        if balanced != Some(0) {
            break;
        }
        text = inner;
    }
    text.to_owned()
}

fn text(row: &[Value], ix: usize) -> String {
    match row.get(ix) {
        Some(Value::Text(text)) => text.clone(),
        Some(Value::Int(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn flag(row: &[Value], ix: usize) -> bool {
    matches!(row.get(ix), Some(Value::Bool(true) | Value::Int(1)))
}

#[cfg(test)]
mod tests {
    use super::unwrap_parens;

    #[test]
    fn defaults_lose_only_their_outer_brackets() {
        assert_eq!(unwrap_parens("((0))"), "0");
        assert_eq!(unwrap_parens("(getdate())"), "getdate()");
        assert_eq!(unwrap_parens("((1)+(2))"), "(1)+(2)");
        assert_eq!(unwrap_parens("(N'a(b')"), "N'a(b'");
        assert_eq!(unwrap_parens(""), "");
    }
}
