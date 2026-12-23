//! A schema as an entity-relationship diagram: its tables and a relation per foreign key.

use crate::catalog::relations::referenced_columns;
use crate::{TableDef, TableStructure};

/// A table in the diagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramTable {
    /// The table's name (unique within the diagram's namespace).
    pub name: String,
    /// Its columns, in table order.
    pub columns: Vec<DiagramColumn>,
}

/// A column in the diagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramColumn {
    /// The column's name.
    pub name: String,
    /// Its type as the database names it (empty when unknown).
    pub data_type: String,
    /// Part of the primary key.
    pub primary_key: bool,
    /// Part of a foreign key.
    pub foreign_key: bool,
    /// May hold NULL.
    pub nullable: bool,
}

/// A foreign key drawn from one table's column to another's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramRelation {
    /// The referencing table and its (first) key column.
    pub from: (String, String),
    /// The referenced table and its (first) column.
    pub to: (String, String),
    /// The key columns are the referencing table's whole primary key.
    pub one_to_one: bool,
    /// The reference may be NULL: a row can stand without it.
    pub optional: bool,
    /// The constraint's name and what deleting the referenced row does: `fk_user · CASCADE`.
    pub label: Option<String>,
}

/**
 * The diagram of a namespace's `tables`; one whose structure is `None` is drawn from the catalog's
 * columns, without relations. Foreign keys to tables outside the namespace are left out.
 */
#[must_use]
pub fn diagram(
    namespace: &str,
    tables: &[(TableDef, Option<TableStructure>)],
) -> (Vec<DiagramTable>, Vec<DiagramRelation>) {
    let mut relations = Vec::new();
    let mut shown = Vec::with_capacity(tables.len());
    for (table, structure) in tables {
        let keys = structure.as_ref().map_or(&[][..], |s| &s.foreign_keys);
        let in_key = |column: &str| keys.iter().any(|fk| fk.columns.iter().any(|c| c == column));
        let columns: Vec<DiagramColumn> = match structure {
            Some(structure) => structure
                .columns
                .iter()
                .map(|c| DiagramColumn {
                    name: c.name.clone(),
                    data_type: c.data_type.clone(),
                    primary_key: c.primary_key,
                    foreign_key: in_key(&c.name),
                    nullable: c.nullable,
                })
                .collect(),
            None => table
                .columns
                .iter()
                .map(|c| DiagramColumn {
                    name: c.name.clone(),
                    data_type: c.data_type.clone(),
                    primary_key: c.primary_key,
                    foreign_key: false,
                    nullable: c.nullable,
                })
                .collect(),
        };
        for key in keys {
            if key
                .ref_namespace
                .as_deref()
                .is_some_and(|ns| ns != namespace)
            {
                continue;
            }
            let Some(target) = tables.iter().find(|(t, _)| t.name == key.ref_table) else {
                continue;
            };
            let Some(from_column) = key.columns.first() else {
                continue;
            };
            let to_column = referenced_columns(key, &target.0).into_iter().next();
            let Some(to_column) = to_column else { continue };
            let primary: Vec<&str> = columns
                .iter()
                .filter(|c| c.primary_key)
                .map(|c| c.name.as_str())
                .collect();
            let one_to_one = !primary.is_empty()
                && primary.len() == key.columns.len()
                && key.columns.iter().all(|c| primary.contains(&c.as_str()));
            let optional = key
                .columns
                .iter()
                .any(|k| columns.iter().any(|c| &c.name == k && c.nullable));
            let action = Some(key.on_delete.as_str())
                .filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case("NO ACTION"));
            let label = match (key.name.as_deref(), action) {
                (None, None) => None,
                (Some(name), None) => Some(name.to_owned()),
                (None, Some(action)) => Some(format!("on delete {}", action.to_lowercase())),
                (Some(name), Some(action)) => {
                    Some(format!("{name} \u{b7} on delete {}", action.to_lowercase()))
                }
            };
            relations.push(DiagramRelation {
                from: (table.name.clone(), from_column.clone()),
                to: (key.ref_table.clone(), to_column),
                one_to_one,
                optional,
                label,
            });
        }
        shown.push(DiagramTable {
            name: table.name.clone(),
            columns,
        });
    }
    (shown, relations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColumnDef, ForeignKeyDef, StructureColumn, TableKind};

    fn column(name: &str, primary_key: bool, nullable: bool) -> StructureColumn {
        StructureColumn {
            name: name.into(),
            data_type: "integer".into(),
            nullable,
            primary_key,
            default: None,
        }
    }

    fn table(
        name: &str,
        columns: &[StructureColumn],
        keys: Vec<ForeignKeyDef>,
    ) -> (TableDef, Option<TableStructure>) {
        let def = TableDef {
            name: name.into(),
            kind: TableKind::Table,
            columns: columns
                .iter()
                .map(|c| ColumnDef {
                    name: c.name.clone(),
                    data_type: c.data_type.clone(),
                    nullable: c.nullable,
                    primary_key: c.primary_key,
                })
                .collect(),
            publish: None,
            caution: None,
        };
        let structure = TableStructure {
            columns: columns.to_vec(),
            indexes: Vec::new(),
            foreign_keys: keys,
        };
        (def, Some(structure))
    }

    fn key(columns: &[&str], to: &str, ref_columns: &[&str], on_delete: &str) -> ForeignKeyDef {
        ForeignKeyDef {
            name: None,
            columns: columns.iter().map(|c| (*c).into()).collect(),
            ref_namespace: None,
            ref_table: to.into(),
            ref_columns: ref_columns.iter().map(|c| (*c).into()).collect(),
            on_update: "NO ACTION".into(),
            on_delete: on_delete.into(),
        }
    }

    #[test]
    fn foreign_keys_become_relations_with_their_shape() {
        let tables = [
            table("users", &[column("id", true, false)], vec![]),
            table(
                "orders",
                &[column("id", true, false), column("user_id", false, true)],
                vec![key(&["user_id"], "users", &[], "CASCADE")],
            ),
            table(
                "profiles",
                &[column("user_id", true, false)],
                vec![ForeignKeyDef {
                    name: Some("fk_user".into()),
                    ..key(&["user_id"], "users", &["id"], "NO ACTION")
                }],
            ),
        ];
        let (shown, relations) = diagram("main", &tables);
        assert_eq!(shown.len(), 3);
        assert!(shown[1].columns[1].foreign_key);
        assert!(!shown[1].columns[0].foreign_key);
        assert_eq!(
            relations,
            [
                DiagramRelation {
                    from: ("orders".into(), "user_id".into()),
                    to: ("users".into(), "id".into()),
                    one_to_one: false,
                    optional: true,
                    label: Some("on delete cascade".into()),
                },
                DiagramRelation {
                    from: ("profiles".into(), "user_id".into()),
                    to: ("users".into(), "id".into()),
                    one_to_one: true,
                    optional: false,
                    label: Some("fk_user".into()),
                },
            ]
        );
    }

    #[test]
    fn keys_leaving_the_diagram_or_unreadable_tables_draw_nothing() {
        let tables = [
            table(
                "orders",
                &[column("id", true, false)],
                vec![
                    key(&["id"], "elsewhere", &["id"], ""),
                    ForeignKeyDef {
                        ref_namespace: Some("other".into()),
                        ..key(&["id"], "orders", &["id"], "")
                    },
                ],
            ),
            (
                TableDef {
                    name: "locked".into(),
                    kind: TableKind::View,
                    columns: vec![],
                    publish: None,
                    caution: None,
                },
                None,
            ),
        ];
        let (shown, relations) = diagram("main", &tables);
        assert_eq!(relations, []);
        assert_eq!(shown[1].columns, []);
        assert_eq!(diagram("main", &[]), (vec![], vec![]));
    }
}
