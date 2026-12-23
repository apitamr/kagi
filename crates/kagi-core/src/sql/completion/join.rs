/*!
 * After `JOIN`: whole joins along the foreign keys between a table the statement reads and another,
 * `orders o ON o.user_id = u.id`, by the declared keys and [`guessed_keys`].
 */

use std::collections::{HashMap, HashSet};

use super::{Completion, CompletionKind, Scope, needs_quotes, vocab};
use crate::catalog::relations::referenced_columns;
use crate::{Catalog, Dialect, ForeignKeyDef, TableDef, guessed_keys};

/// A foreign key a table of the schema declares, for [`JoinGraph::new`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaKey {
    /// The namespace of the table holding the key.
    pub namespace: String,
    /// The table holding the key.
    pub table: String,
    /// The key.
    pub key: ForeignKeyDef,
}

impl SchemaKey {
    /// `keys`, each with the name of its table, as the keys of `namespace`.
    pub fn in_namespace(
        namespace: &str,
        keys: impl IntoIterator<Item = (String, ForeignKeyDef)>,
    ) -> Vec<Self> {
        keys.into_iter()
            .map(|(table, key)| Self {
                namespace: namespace.to_owned(),
                table,
                key,
            })
            .collect()
    }
}

/// One key seen from its end `near`; each is kept both ways, so a table reaches those it references and those referencing it.
struct Link {
    near_ns: String,
    near: String,
    near_columns: Vec<String>,
    far_ns: String,
    far: String,
    far_columns: Vec<String>,
    guessed: bool,
}

/// Every key of a schema's tables, both ways; built once per schema, not per completion, as guessing keys looks through every table.
#[derive(Default)]
pub struct JoinGraph {
    links: Vec<Link>,
}

impl JoinGraph {
    /// The declared `keys` of `catalog`'s tables, then the guessed ones, each with both ends in the catalog.
    #[must_use]
    pub fn new(catalog: &Catalog, keys: &[SchemaKey]) -> Self {
        Self {
            links: links(catalog, keys),
        }
    }
}

/**
 * The joins to offer after `JOIN`, one per key linking a table of `near` (named before the cursor) with
 * another, the tables named last first; no alias is one a table of `statement` goes by.
 */
pub(super) fn joins(
    catalog: &Catalog,
    graph: &JoinGraph,
    dialect: Option<Dialect>,
    near: &Scope,
    statement: &Scope,
) -> Vec<Completion> {
    let nested = catalog.namespaces.len() > 1;
    let taken: HashSet<String> = statement
        .iter()
        .map(|(table, alias)| alias.as_deref().unwrap_or(&table.name).to_lowercase())
        .collect();
    let mut offer: Vec<Completion> = Vec::new();
    for (table, alias) in near.iter().rev() {
        let Some(ns) = namespace_of(catalog, table) else {
            continue;
        };
        let near = alias.clone().unwrap_or_else(|| name(&table.name, dialect));
        // A key to its own table joins it again.
        let here = |l: &&Link| l.near_ns == ns && l.near == table.name;
        for link in graph.links.iter().filter(here) {
            let far_alias = alias_for(&link.far, &taken);
            let on = link
                .far_columns
                .iter()
                .zip(&link.near_columns)
                .map(|(far_col, near_col)| {
                    format!(
                        "{far_alias}.{} = {near}.{}",
                        name(far_col, dialect),
                        name(near_col, dialect)
                    )
                })
                .collect::<Vec<_>>()
                .join(" AND ");
            let far_name = if nested && link.far_ns != ns {
                format!(
                    "{}.{}",
                    name(&link.far_ns, dialect),
                    name(&link.far, dialect)
                )
            } else {
                name(&link.far, dialect)
            };
            let label = format!("{far_name} {far_alias} ON {on}");
            if offer.iter().any(|c| c.label == label) {
                continue;
            }
            let detail = if link.guessed {
                "join, guessed key"
            } else {
                "join"
            };
            offer.push(Completion {
                label,
                detail: Some(detail.into()),
                kind: CompletionKind::Join,
                insert_text: None,
            });
        }
    }
    offer
}

fn links(catalog: &Catalog, keys: &[SchemaKey]) -> Vec<Link> {
    let mut declared_by: HashMap<(&str, &str), Vec<ForeignKeyDef>> = HashMap::new();
    for k in keys {
        declared_by
            .entry((k.namespace.as_str(), k.table.as_str()))
            .or_default()
            .push(k.key.clone());
    }
    let mut links = Vec::new();
    for ns in &catalog.namespaces {
        for table in ns.base_tables() {
            let declared = declared_by
                .remove(&(ns.name.as_str(), table.name.as_str()))
                .unwrap_or_default();
            let guessed = guessed_keys(ns, table, &declared);
            let all = declared
                .into_iter()
                .map(|k| (k, false))
                .chain(guessed.into_iter().map(|k| (k, true)));
            for (key, guessed) in all {
                let to_ns = match &key.ref_namespace {
                    Some(name) => catalog.namespaces.iter().find(|n| &n.name == name),
                    None => Some(ns),
                };
                let Some((to_ns, to)) = to_ns.and_then(|to_ns| {
                    Some((
                        to_ns,
                        to_ns.tables.iter().find(|t| t.name == key.ref_table)?,
                    ))
                }) else {
                    continue;
                };
                let to_columns = referenced_columns(&key, to);
                if to_columns.is_empty() || to_columns.len() != key.columns.len() {
                    continue;
                }
                links.push(Link {
                    near_ns: ns.name.clone(),
                    near: table.name.clone(),
                    near_columns: key.columns.clone(),
                    far_ns: to_ns.name.clone(),
                    far: to.name.clone(),
                    far_columns: to_columns.clone(),
                    guessed,
                });
                links.push(Link {
                    near_ns: to_ns.name.clone(),
                    near: to.name.clone(),
                    near_columns: to_columns,
                    far_ns: ns.name.clone(),
                    far: table.name.clone(),
                    far_columns: key.columns,
                    guessed,
                });
            }
        }
    }
    links
}

/// Matched by the whole table, so a same-named one in another namespace isn't taken for it.
fn namespace_of<'a>(catalog: &'a Catalog, table: &TableDef) -> Option<&'a str> {
    catalog
        .namespaces
        .iter()
        .find(|ns| ns.tables.contains(table))
        .map(|ns| ns.name.as_str())
}

/// The initials of `table`'s words (`order_items` → `oi`), numbered when taken or a keyword.
fn alias_for(table: &str, taken: &HashSet<String>) -> String {
    let initials: String = table
        .split(['_', ' ', '-'])
        .filter_map(|word| word.chars().next())
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let base = if initials.is_empty() {
        "t".to_owned()
    } else {
        initials
    };
    let free = |alias: &str| !taken.contains(alias) && !vocab::is_any_keyword(alias);
    if free(&base) {
        return base;
    }
    let mut n = 2;
    loop {
        let alias = format!("{base}{n}");
        if free(&alias) {
            return alias;
        }
        n += 1;
    }
}

fn name(name: &str, dialect: Option<Dialect>) -> String {
    if !needs_quotes(name) {
        return name.to_owned();
    }
    match dialect {
        Some(dialect) => dialect.quote(name),
        None => crate::quote_identifier(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::completion::complete_with_joins;
    use crate::{ColumnDef, Namespace, TableKind};

    fn column(name: &str, primary_key: bool) -> ColumnDef {
        ColumnDef {
            name: name.into(),
            data_type: "integer".into(),
            nullable: !primary_key,
            primary_key,
        }
    }

    fn table(name: &str, columns: &[&str]) -> TableDef {
        TableDef {
            name: name.into(),
            kind: TableKind::Table,
            columns: columns.iter().map(|c| column(c, *c == "id")).collect(),
            publish: None,
            caution: None,
        }
    }

    fn catalog() -> Catalog {
        Catalog {
            namespaces: vec![Namespace {
                name: "public".into(),
                tables: vec![
                    table("users", &["id", "name"]),
                    table("orders", &["id", "user_id", "total"]),
                    table("order_items", &["id", "order_ref", "qty"]),
                    table("employees", &["id", "manager_id"]),
                    table("Audit Log", &["id", "author_id"]),
                ],
                ..Namespace::default()
            }],
            ..Catalog::default()
        }
    }

    fn declared(table: &str, column: &str, ref_table: &str) -> SchemaKey {
        SchemaKey {
            namespace: "public".into(),
            table: table.into(),
            key: ForeignKeyDef {
                name: None,
                columns: vec![column.into()],
                ref_namespace: None,
                ref_table: ref_table.into(),
                ref_columns: Vec::new(),
                on_update: "NO ACTION".into(),
                on_delete: "NO ACTION".into(),
            },
        }
    }

    fn keys() -> Vec<SchemaKey> {
        vec![
            declared("order_items", "order_ref", "orders"),
            declared("employees", "manager_id", "employees"),
            declared("Audit Log", "author_id", "users"),
        ]
    }

    fn joins_at(before: &str) -> Vec<String> {
        complete_with_joins(
            &catalog(),
            &JoinGraph::new(&catalog(), &keys()),
            Some(Dialect::Postgres),
            before,
            before,
        )
        .into_iter()
        .filter(|c| c.kind == CompletionKind::Join)
        .map(|c| c.label)
        .collect()
    }

    #[test]
    fn after_join_come_the_tables_keys_lead_to_either_way() {
        assert_eq!(
            joins_at("SELECT * FROM users u JOIN "),
            [
                "orders o ON o.user_id = u.id",
                "\"Audit Log\" al ON al.author_id = u.id",
            ]
        );
        assert_eq!(
            joins_at("SELECT * FROM orders JOIN "),
            [
                "users u ON u.id = orders.user_id",
                "order_items oi ON oi.order_ref = orders.id",
            ]
        );
    }

    #[test]
    fn guessed_keys_say_so_and_declared_ones_dont() {
        let offer = complete_with_joins(
            &catalog(),
            &JoinGraph::new(&catalog(), &keys()),
            Some(Dialect::Postgres),
            "SELECT * FROM users u join ",
            "SELECT * FROM users u join ",
        );
        let detail = |prefix: &str| {
            offer
                .iter()
                .find(|c| c.label.starts_with(prefix))
                .and_then(|c| c.detail.clone())
        };
        assert_eq!(detail("orders").as_deref(), Some("join, guessed key"));
        assert_eq!(detail("\"Audit Log\"").as_deref(), Some("join"));
        assert_eq!(offer.first().map(|c| c.kind), Some(CompletionKind::Join));
    }

    #[test]
    fn the_last_table_named_comes_first_and_aliases_never_clash() {
        assert_eq!(
            joins_at("SELECT * FROM order_items o JOIN orders o2 ON o2.id = o.order_ref JOIN "),
            [
                "users u ON u.id = o2.user_id",
                "order_items oi ON oi.order_ref = o2.id",
                "orders o3 ON o3.id = o.order_ref",
            ]
        );
    }

    #[test]
    fn cross_and_natural_joins_take_no_on_and_get_none() {
        let none: [String; 0] = [];
        assert_eq!(joins_at("SELECT * FROM users u CROSS JOIN "), none);
        assert_eq!(joins_at("SELECT * FROM users u natural join "), none);
        assert_ne!(joins_at("SELECT * FROM users u LEFT JOIN "), none);
    }

    #[test]
    fn an_alias_written_later_in_the_statement_is_taken_too() {
        let statement = "SELECT * FROM users u JOIN  JOIN orders o ON o.id = u.id";
        let before = "SELECT * FROM users u JOIN ";
        let offer = complete_with_joins(
            &catalog(),
            &JoinGraph::new(&catalog(), &keys()),
            Some(Dialect::Postgres),
            before,
            statement,
        );
        assert!(
            offer
                .iter()
                .any(|c| c.label == "orders o2 ON o2.user_id = u.id"),
            "{:?}",
            offer.iter().map(|c| &c.label).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_key_to_its_own_table_joins_it_again() {
        assert_eq!(
            joins_at("SELECT * FROM employees e JOIN "),
            [
                "employees e2 ON e2.id = e.manager_id",
                "employees e2 ON e2.manager_id = e.id",
            ]
        );
    }

    #[test]
    fn nothing_without_a_table_before_or_outside_a_join() {
        let none: [String; 0] = [];
        assert_eq!(joins_at("SELECT * FROM "), none);
        assert_eq!(joins_at("SELECT * FROM nowhere n JOIN "), none);
        assert_eq!(joins_at("SELECT * FROM users u WHERE "), none);
    }

    #[test]
    fn mysql_quotes_with_backticks_and_keywords_are_never_aliases() {
        let mut catalog = catalog();
        catalog.namespaces[0]
            .tables
            .push(table("or_rules", &["id", "user_id"]));
        let offer = complete_with_joins(
            &catalog,
            &JoinGraph::new(&catalog, &keys()),
            Some(Dialect::Mysql),
            "SELECT * FROM users u JOIN ",
            "SELECT * FROM users u JOIN ",
        );
        let labels: Vec<&str> = offer
            .iter()
            .filter(|c| c.kind == CompletionKind::Join)
            .map(|c| c.label.as_str())
            .collect();
        assert!(
            labels.contains(&"`Audit Log` al ON al.author_id = u.id"),
            "{labels:?}"
        );
        assert!(
            labels.contains(&"or_rules or2 ON or2.user_id = u.id"),
            "{labels:?}"
        );
    }
}
