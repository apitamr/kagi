//! Following a foreign key from a row to the row it references, and guessing keys never declared from column names.

use crate::{CompareOp, Filter, ForeignKeyDef, Namespace, Value};

/// Where following a foreign key leads: a table, filtered to the referenced row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowLink {
    /// The referenced table's namespace.
    pub namespace: String,
    /// The referenced table.
    pub table: String,
    /// `= value` on each referenced column.
    pub filters: Vec<(String, Filter)>,
}

/// The positions in `columns` of the columns some key in `keys` is made of.
#[must_use]
pub fn link_columns(keys: &[ForeignKeyDef], columns: &[String]) -> Vec<usize> {
    columns
        .iter()
        .enumerate()
        .filter(|(_, name)| keys.iter().any(|key| key.columns.contains(name)))
        .map(|(ix, _)| ix)
        .collect()
}

/// The columns of `target` that `key` references: its own list, else `target`'s primary key.
#[must_use]
pub fn referenced_columns(key: &ForeignKeyDef, target: &crate::TableDef) -> Vec<String> {
    if key.ref_columns.is_empty() {
        target
            .columns
            .iter()
            .filter(|c| c.primary_key)
            .map(|c| c.name.clone())
            .collect()
    } else {
        key.ref_columns.clone()
    }
}

/**
 * Keys `own` likely has but never declared: a `<thing>_id` column points at the one-column primary key
 * of `<thing>`, `<thing>s`, `<thing>es` or `<thing>ies` in `namespace`, never at `own` itself.
 */
#[must_use]
pub fn guessed_keys(
    namespace: &Namespace,
    own: &crate::TableDef,
    declared: &[ForeignKeyDef],
) -> Vec<ForeignKeyDef> {
    let own_key: Vec<&str> = own
        .columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.as_str())
        .collect();
    // Lowercased once: each `_id` column looks through them all.
    let tables: Vec<(String, &crate::TableDef)> = namespace
        .tables
        .iter()
        .filter(|t| t.name != own.name)
        .map(|t| (t.name.to_lowercase(), t))
        .collect();
    own.columns
        .iter()
        .filter(|column| {
            !declared
                .iter()
                .any(|key| key.columns.contains(&column.name))
        })
        .filter(|column| own_key != [column.name.as_str()])
        .filter_map(|column| {
            let lower = column.name.to_lowercase();
            let thing = lower.strip_suffix("_id").filter(|t| !t.is_empty())?;
            let names = [
                thing.to_owned(),
                format!("{thing}s"),
                format!("{thing}es"),
                thing
                    .strip_suffix('y')
                    .map_or_default(|stem| format!("{stem}ies")),
            ];
            let table = names.iter().filter(|n| !n.is_empty()).find_map(|name| {
                tables
                    .iter()
                    .find(|(lower, _)| lower == name)
                    .map(|(_, t)| *t)
            })?;
            let [key] = table
                .columns
                .iter()
                .filter(|c| c.primary_key)
                .collect::<Vec<_>>()[..]
            else {
                return None;
            };
            Some(ForeignKeyDef {
                name: None,
                columns: vec![column.name.clone()],
                ref_namespace: None,
                ref_table: table.name.clone(),
                ref_columns: vec![key.name.clone()],
                on_update: String::new(),
                on_delete: String::new(),
            })
        })
        .collect()
}

/**
 * Follows the first key in `keys` that `column` is part of, from `row`, to the referenced row.
 *
 * `None` when no key holds the column, a key value is NULL or binary, or the referenced columns don't match the key's.
 */
#[must_use]
pub fn follow_key(
    keys: &[ForeignKeyDef],
    namespace: &str,
    columns: &[String],
    row: &[Value],
    column: usize,
    primary_key: impl Fn(&str, &str) -> Vec<String>,
) -> Option<RowLink> {
    let name = columns.get(column)?;
    let key = keys.iter().find(|key| key.columns.contains(name))?;
    let target_namespace = key.ref_namespace.as_deref().unwrap_or(namespace);
    let referenced = if key.ref_columns.is_empty() {
        primary_key(target_namespace, &key.ref_table)
    } else {
        key.ref_columns.clone()
    };
    if referenced.len() != key.columns.len() {
        return None;
    }
    let filters = key
        .columns
        .iter()
        .zip(referenced)
        .map(|(own, referenced)| {
            let at = columns.iter().position(|c| c == own)?;
            let value = row.get(at)?;
            if matches!(value, Value::Bytes(_)) && value.bytes_as_text().is_none() {
                return None;
            }
            let text = value.cell_text()?.to_string();
            Some((referenced, Filter::Compare(CompareOp::Eq, text)))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(RowLink {
        namespace: target_namespace.to_owned(),
        table: key.ref_table.clone(),
        filters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(columns: &[&str], to: &str, ref_columns: &[&str]) -> ForeignKeyDef {
        ForeignKeyDef {
            name: None,
            columns: columns.iter().map(|c| (*c).into()).collect(),
            ref_namespace: None,
            ref_table: to.into(),
            ref_columns: ref_columns.iter().map(|c| (*c).into()).collect(),
            on_update: String::new(),
            on_delete: String::new(),
        }
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).into()).collect()
    }

    fn no_key(_: &str, _: &str) -> Vec<String> {
        Vec::new()
    }

    #[test]
    fn a_key_cell_leads_to_the_referenced_row() {
        let keys = [key(&["user_id"], "users", &["id"])];
        let columns = names(&["id", "user_id", "total"]);
        assert_eq!(link_columns(&keys, &columns), [1]);
        let row = [Value::Int(9), Value::Int(7), Value::Float(1.5)];
        assert_eq!(
            follow_key(&keys, "public", &columns, &row, 1, no_key),
            Some(RowLink {
                namespace: "public".into(),
                table: "users".into(),
                filters: vec![("id".into(), Filter::Compare(CompareOp::Eq, "7".into()))],
            })
        );
        assert_eq!(follow_key(&keys, "public", &columns, &row, 0, no_key), None);
        let null = [Value::Int(9), Value::Null, Value::Null];
        assert_eq!(
            follow_key(&keys, "public", &columns, &null, 1, no_key),
            None
        );
    }

    #[test]
    fn implicit_composite_and_cross_schema_keys() {
        let keys = [key(&["owner"], "users", &[])];
        let columns = names(&["owner"]);
        let row = [Value::Text("ana".into())];
        let pk = |ns: &str, table: &str| {
            assert_eq!((ns, table), ("main", "users"));
            names(&["login"])
        };
        let link = follow_key(&keys, "main", &columns, &row, 0, pk).unwrap();
        assert_eq!(
            link.filters,
            [(
                "login".to_owned(),
                Filter::Compare(CompareOp::Eq, "ana".into())
            )]
        );
        assert_eq!(follow_key(&keys, "main", &columns, &row, 0, no_key), None);

        let keys = [ForeignKeyDef {
            ref_namespace: Some("billing".into()),
            ..key(&["a", "b"], "pairs", &["x", "y"])
        }];
        let columns = names(&["b", "a"]);
        let row = [Value::Int(2), Value::Text("é".into())];
        let link = follow_key(&keys, "public", &columns, &row, 0, no_key).unwrap();
        assert_eq!(link.namespace, "billing");
        assert_eq!(
            link.filters,
            [
                ("x".to_owned(), Filter::Compare(CompareOp::Eq, "é".into())),
                ("y".to_owned(), Filter::Compare(CompareOp::Eq, "2".into()))
            ]
        );
        assert_eq!(
            follow_key(&keys, "public", &names(&["b"]), &row, 0, no_key),
            None,
            "a half missing"
        );
        assert_eq!(link_columns(&[], &columns), Vec::<usize>::new());
    }

    mod guessing {
        use super::*;
        use crate::{ColumnDef, TableDef, TableKind};

        fn table(name: &str, columns: &[(&str, bool)]) -> TableDef {
            TableDef {
                name: name.into(),
                kind: TableKind::Table,
                columns: columns
                    .iter()
                    .map(|(name, key)| ColumnDef {
                        name: (*name).into(),
                        data_type: "integer".into(),
                        nullable: !key,
                        primary_key: *key,
                    })
                    .collect(),
                publish: None,
                caution: None,
            }
        }

        fn namespace(tables: Vec<TableDef>) -> Namespace {
            Namespace {
                name: "public".into(),
                tables,
                routines: Vec::new(),
                sequences: Vec::new(),
            }
        }

        fn targets(keys: &[ForeignKeyDef]) -> Vec<(String, String, String)> {
            keys.iter()
                .map(|k| {
                    (
                        k.columns[0].clone(),
                        k.ref_table.clone(),
                        k.ref_columns[0].clone(),
                    )
                })
                .collect()
        }

        #[test]
        fn id_columns_point_at_the_table_they_name() {
            let orders = table(
                "orders",
                &[
                    ("id", true),
                    ("user_id", false),
                    ("Category_ID", false),
                    ("box_id", false),
                    ("person_id", false),
                    ("total", false),
                ],
            );
            let ns = namespace(vec![
                orders.clone(),
                table("users", &[("id", true), ("name", false)]),
                table("Categories", &[("code", true)]),
                table("boxes", &[("id", true)]),
            ]);
            assert_eq!(
                targets(&guessed_keys(&ns, &orders, &[])),
                [
                    ("user_id".into(), "users".into(), "id".into()),
                    ("Category_ID".into(), "Categories".into(), "code".into()),
                    ("box_id".into(), "boxes".into(), "id".into()),
                ],
                "no table for person"
            );
        }

        #[test]
        fn declared_keys_composite_keys_and_the_table_itself_stay_unguessed() {
            let orders = table(
                "orders",
                &[("id", true), ("user_id", false), ("order_id", false)],
            );
            let ns = namespace(vec![
                orders.clone(),
                table("users", &[("org", true), ("id", true)]),
            ]);
            assert_eq!(
                guessed_keys(&ns, &orders, &[]),
                Vec::new(),
                "a two-column key, and orders itself"
            );
            let ns = namespace(vec![orders.clone(), table("users", &[("id", true)])]);
            let declared = [key(&["user_id"], "users", &["id"])];
            assert_eq!(
                guessed_keys(&ns, &orders, &declared),
                Vec::new(),
                "declared"
            );
            let tags = table("tags", &[("tag_id", true)]);
            let ns = namespace(vec![tags.clone(), table("tag", &[("id", true)])]);
            assert_eq!(guessed_keys(&ns, &tags, &[]), Vec::new());
            let bare = table("t", &[("_id", true), ("x", false)]);
            assert_eq!(
                guessed_keys(&namespace(vec![bare.clone()]), &bare, &[]),
                Vec::new()
            );
        }
    }
}
