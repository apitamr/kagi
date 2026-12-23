/*!
 * The sidebar's items for one session's [`Catalog`]: namespaces, a folder per kind of object, the objects and columns.
 *
 * Every id starts with a scope that names the session, so several sessions' items live in one tree.
 */

use kagi_core::{Catalog, DbObject, Engine, Namespace, Routine, RoutineKind, TableDef, TableKind};
use ui::{prelude::*, theme::LabelColor};

/**
 * Separates the parts of an item id. Not a character names contain, so ids
 * can be split back without escaping.
 */
const SEPARATOR: char = '\u{1f}';

/// What a schema tree item stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// A schema or attached database.
    Namespace(String),
    /// A table or view.
    Table {
        /// Its namespace.
        namespace: String,
        /// Its name.
        table: String,
    },
    /// A namespace's Tables folder.
    Tables(String),
    /// A function, procedure or sequence, which opens as its definition.
    Object(DbObject),
    /// A column.
    Column,
}

impl Node {
    /// Parses an item id made by [`tree_items`], without its scope.
    pub fn from_id(id: &str) -> Option<Self> {
        let parts: Vec<&str> = id.split(SEPARATOR).collect();
        match parts.as_slice() {
            ["ns", namespace] => Some(Self::Namespace((*namespace).to_owned())),
            ["t", namespace, table] => Some(Self::Table {
                namespace: (*namespace).to_owned(),
                table: (*table).to_owned(),
            }),
            ["r", namespace, kind, name, arguments] => Some(Self::Object(DbObject::Routine {
                namespace: (*namespace).to_owned(),
                routine: Routine {
                    name: (*name).to_owned(),
                    kind: if *kind == "p" {
                        RoutineKind::Procedure
                    } else {
                        RoutineKind::Function
                    },
                    arguments: (*arguments).to_owned(),
                },
            })),
            ["s", namespace, name] => Some(Self::Object(DbObject::Sequence {
                namespace: (*namespace).to_owned(),
                name: (*name).to_owned(),
            })),
            ["k", namespace, "table"] => Some(Self::Tables((*namespace).to_owned())),
            ["c", ..] => Some(Self::Column),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folder {
    Tables,
    Collections,
    Views,
    Functions,
    Procedures,
    Sequences,
}

const FOLDERS: [Folder; 6] = [
    Folder::Tables,
    Folder::Collections,
    Folder::Views,
    Folder::Functions,
    Folder::Procedures,
    Folder::Sequences,
];

/// How a kind of object shows, the same on its folder, its items and in the palette.
pub struct KindLook {
    /// What one is called ("table").
    pub noun: &'static str,
    /// Its folder's label ("Tables").
    pub folder: &'static str,
    /// Its icon.
    pub icon: IconName,
    /// Its icon's hue.
    pub color: LabelColor,
}

/// What one relation of `kind` and many are called on `engine`.
pub fn kind_nouns(kind: TableKind, engine: Engine) -> (&'static str, &'static str) {
    match (engine, kind) {
        (Engine::Elastic, TableKind::Collection) => ("index", "indices"),
        (Engine::Elastic, TableKind::View) => ("alias or stream", "aliases & streams"),
        (_, TableKind::Table) => ("table", "tables"),
        (_, TableKind::View) => ("view", "views"),
        (_, TableKind::Collection) => ("collection", "collections"),
    }
}

fn folder_label(folder: Folder, engine: Engine) -> &'static str {
    match (engine, folder) {
        (Engine::Elastic, Folder::Collections) => "Indices",
        (Engine::Elastic, Folder::Views) => "Aliases & streams",
        _ => folder_look(folder).folder,
    }
}

/// How relations of `kind` show.
pub fn kind_look(kind: TableKind) -> KindLook {
    folder_look(match kind {
        TableKind::Table => Folder::Tables,
        TableKind::View => Folder::Views,
        TableKind::Collection => Folder::Collections,
    })
}

fn folder_look(folder: Folder) -> KindLook {
    let (noun, label, icon, color) = match folder {
        Folder::Tables => ("table", "Tables", IconName::Table, LabelColor::Green),
        Folder::Views => ("view", "Views", IconName::Eye, LabelColor::Purple),
        Folder::Collections => (
            "collection",
            "Collections",
            IconName::Braces,
            LabelColor::Orange,
        ),
        Folder::Functions => (
            "function",
            "Functions",
            IconName::SquareFunction,
            LabelColor::Yellow,
        ),
        Folder::Procedures => (
            "procedure",
            "Procedures",
            IconName::SquareCode,
            LabelColor::Orange,
        ),
        Folder::Sequences => (
            "sequence",
            "Sequences",
            IconName::ListOrdered,
            LabelColor::Blue,
        ),
    };
    KindLook {
        noun,
        folder: label,
        icon,
        color,
    }
}

/**
 * Tree items for `catalog`, their ids starting with `scope`. A single namespace that only
 * repeats where the session is (a file's `main`) is left out, its folders at the top.
 */
pub fn tree_items(catalog: &Catalog, engine: Engine, scope: &str) -> Vec<TreeItem> {
    match catalog.namespaces.as_slice() {
        [only] if engine.namespace_is_the_session() => folders(only, engine, scope),
        namespaces => namespaces
            .iter()
            .map(|ns| {
                let item = TreeItem::new(
                    format!("{scope}{}", namespace_id(&ns.name)),
                    ns.name.clone(),
                );
                let databases = matches!(
                    engine,
                    Engine::Mongo | Engine::Mysql | Engine::Mariadb | Engine::Clickhouse
                );
                if engine == Engine::S3 {
                    /*
                     * A bucket is its files, opened as such: its one
                     * table, the objects, is no item of its own.
                     */
                    return item.icon(IconName::Package).icon_color(LabelColor::Yellow);
                }
                if engine.namespaces_are_folders() {
                    // Its tables are all of one kind: no folder per kind.
                    return item
                        .icon(IconName::Folder)
                        .open_icon(IconName::FolderOpen)
                        .icon_color(LabelColor::Blue)
                        .detail(ns.tables.len().to_string())
                        .children(ns.tables.iter().map(|t| table_item(&ns.name, t, scope)));
                }
                let item = if databases {
                    item.icon(IconName::Database).icon_color(LabelColor::Yellow)
                } else {
                    item.icon(IconName::Folder)
                        .open_icon(IconName::FolderOpen)
                        .icon_color(LabelColor::Blue)
                };
                item.children(folders(ns, engine, scope))
            })
            .collect(),
    }
}

/// The tree item id of a namespace, without its scope.
pub fn namespace_id(namespace: &str) -> String {
    format!("ns{SEPARATOR}{namespace}")
}

fn routine_id(namespace: &str, routine: &Routine) -> String {
    let kind = if routine.kind == RoutineKind::Procedure {
        "p"
    } else {
        "f"
    };
    format!(
        "r{SEPARATOR}{namespace}{SEPARATOR}{kind}{SEPARATOR}{}{SEPARATOR}{}",
        routine.name, routine.arguments
    )
}

/// The tree item id of a table or view, without its scope.
pub fn table_id(namespace: &str, table: &str) -> String {
    format!("t{SEPARATOR}{namespace}{SEPARATOR}{table}")
}

fn folder_id(scope: &str, namespace: &str, folder: Folder) -> String {
    format!(
        "{scope}k{SEPARATOR}{namespace}{SEPARATOR}{}",
        folder_look(folder).noun
    )
}

fn folders(ns: &Namespace, engine: Engine, scope: &str) -> Vec<TreeItem> {
    FOLDERS
        .into_iter()
        .filter_map(|folder| {
            let items = folder_items(ns, folder, scope);
            if items.is_empty() {
                return None;
            }
            let look = folder_look(folder);
            Some(
                TreeItem::new(
                    folder_id(scope, &ns.name, folder),
                    folder_label(folder, engine),
                )
                .icon(look.icon)
                .icon_color(look.color)
                .detail(items.len().to_string())
                .children(items),
            )
        })
        .collect()
}

fn folder_items(ns: &Namespace, folder: Folder, scope: &str) -> Vec<TreeItem> {
    let look = folder_look(folder);
    let relations = |kind| {
        ns.tables
            .iter()
            .filter(|t| t.kind == kind)
            .map(|t| table_item(&ns.name, t, scope))
            .collect()
    };
    let routines = |kind| {
        ns.routines
            .iter()
            .filter(|r| r.kind == kind)
            .map(|r| {
                TreeItem::new(
                    format!("{scope}{}", routine_id(&ns.name, r)),
                    r.name.clone(),
                )
                .icon(look.icon)
                .icon_color(look.color)
                // Tells overloads apart.
                .detail(format!("({})", r.arguments))
            })
            .collect()
    };
    match folder {
        Folder::Tables => relations(TableKind::Table),
        Folder::Collections => relations(TableKind::Collection),
        Folder::Views => relations(TableKind::View),
        Folder::Functions => routines(RoutineKind::Function),
        Folder::Procedures => routines(RoutineKind::Procedure),
        Folder::Sequences => ns
            .sequences
            .iter()
            .map(|name| {
                TreeItem::new(
                    format!("{scope}s{SEPARATOR}{}{SEPARATOR}{name}", ns.name),
                    name.clone(),
                )
                .icon(look.icon)
                .icon_color(look.color)
            })
            .collect(),
    }
}

fn table_item(namespace: &str, table: &TableDef, scope: &str) -> TreeItem {
    let id = format!("{scope}{}", table_id(namespace, &table.name));
    let look = kind_look(table.kind);
    TreeItem::new(id.clone(), table.name.clone())
        .icon(look.icon)
        .icon_color(look.color)
        .children(table.columns.iter().map(|column| {
            let item = TreeItem::new(
                format!("{scope}c{SEPARATOR}{id}{SEPARATOR}{}", column.name),
                column.name.clone(),
            )
            .detail(column.data_type.clone())
            // Searches find tables, not every column named alike.
            .skip_filter();
            if column.primary_key {
                item.icon(IconName::Key).icon_color(LabelColor::Yellow)
            } else {
                item.icon(IconName::Columns)
            }
        }))
}

#[cfg(test)]
mod tests {
    use kagi_core::ColumnDef;

    use super::*;

    const SCOPE: &str = "w:";

    fn catalog(namespaces: &[&str]) -> Catalog {
        Catalog {
            namespaces: namespaces
                .iter()
                .map(|name| Namespace {
                    name: (*name).into(),
                    tables: vec![TableDef {
                        name: "us\"ers".into(),
                        kind: TableKind::Table,
                        columns: vec![ColumnDef {
                            name: "id".into(),
                            data_type: "INTEGER".into(),
                            nullable: false,
                            primary_key: true,
                        }],
                        publish: None,
                        caution: None,
                    }],
                    ..Namespace::default()
                })
                .collect(),
            ..Catalog::default()
        }
    }

    fn labels(items: &[TreeItem]) -> Vec<&str> {
        items.iter().map(|i| i.label().as_ref()).collect()
    }

    fn local(item: &TreeItem) -> &str {
        item.id().strip_prefix(SCOPE).expect("scoped")
    }

    #[test]
    fn a_search_cluster_shows_its_indices_and_aliases_at_the_top() {
        let table = |name: &str, kind| TableDef {
            name: name.into(),
            kind,
            columns: Vec::new(),
            publish: None,
            caution: None,
        };
        let catalog = Catalog {
            namespaces: vec![Namespace {
                name: "indices".into(),
                tables: vec![
                    table("orders", TableKind::Collection),
                    table("shop", TableKind::View),
                ],
                ..Namespace::default()
            }],
            ..Catalog::default()
        };
        let items = tree_items(&catalog, Engine::Elastic, SCOPE);
        assert_eq!(labels(&items), ["Indices", "Aliases & streams"]);
    }

    #[test]
    fn sqlite_shows_its_single_namespace_s_folders_at_the_top() {
        for engine in [Engine::Sqlite, Engine::Duckdb, Engine::Redis] {
            let items = tree_items(&catalog(&["main"]), engine, SCOPE);
            assert_eq!(labels(&items), ["Tables"], "{engine:?}");
        }
        let items = tree_items(&catalog(&["main"]), Engine::Sqlite, SCOPE);
        assert_eq!(labels(&items), ["Tables"]);
        assert_eq!(items[0].detail_text().map(AsRef::as_ref), Some("1"));
        let table = &items[0].child_items()[0];
        assert_eq!(table.label(), "us\"ers");
        assert_eq!(
            table.child_items()[0].detail_text().map(AsRef::as_ref),
            Some("INTEGER")
        );
    }

    #[test]
    fn a_bucket_is_one_item_that_opens_as_its_files() {
        let items = tree_items(&catalog(&["photos", "logs"]), Engine::S3, SCOPE);
        assert_eq!(labels(&items), ["photos", "logs"]);
        assert!(items[0].child_items().is_empty(), "no chevron, no table");
        let one = tree_items(&catalog(&["photos"]), Engine::S3, SCOPE);
        assert_eq!(
            labels(&one),
            ["photos"],
            "a profile's one bucket still shows"
        );
    }

    #[test]
    fn a_nats_server_s_namespaces_hold_their_tables_right_under_them() {
        let items = tree_items(&catalog(&["Subjects", "Streams"]), Engine::Nats, SCOPE);
        assert_eq!(labels(&items), ["Subjects", "Streams"]);
        assert_eq!(labels(items[1].child_items()), ["us\"ers"]);
        let one = tree_items(&catalog(&["Subjects"]), Engine::Nats, SCOPE);
        assert_eq!(labels(&one), ["Subjects"], "even alone, it shows");
    }

    #[test]
    fn postgres_nests_even_a_single_schema() {
        let items = tree_items(&catalog(&["public"]), Engine::Postgres, SCOPE);
        assert_eq!(labels(&items), ["public"]);
        assert_eq!(labels(items[0].child_items()), ["Tables"]);
    }

    #[test]
    fn each_kind_gets_a_folder_in_order_and_empty_kinds_none() {
        let mut catalog = catalog(&["public"]);
        let ns = &mut catalog.namespaces[0];
        ns.tables.insert(
            0,
            TableDef {
                name: "active_users".into(),
                kind: TableKind::View,
                columns: Vec::new(),
                publish: None,
                caution: None,
            },
        );
        ns.sequences.push("users_id_seq".into());
        for (name, kind, arguments) in [
            ("tidy", RoutineKind::Procedure, ""),
            ("add", RoutineKind::Function, "a integer, b integer"),
            ("add", RoutineKind::Function, "a text"),
        ] {
            ns.routines.push(Routine {
                name: name.into(),
                kind,
                arguments: arguments.into(),
            });
        }
        let items = tree_items(&catalog, Engine::Postgres, SCOPE);
        let folders = items[0].child_items();
        assert_eq!(
            labels(folders),
            ["Tables", "Views", "Functions", "Procedures", "Sequences"]
        );
        let functions = folders[2].child_items();
        assert_eq!(labels(functions), ["add", "add"]);
        assert_eq!(
            functions[1].detail_text().map(AsRef::as_ref),
            Some("(a text)")
        );
        assert_eq!(folders[2].detail_text().map(AsRef::as_ref), Some("2"));
    }

    #[test]
    fn ids_carry_the_scope_and_round_trip() {
        let mut catalog = catalog(&["main", "aux"]);
        catalog.namespaces[1].sequences.push("seq".into());
        let routine = Routine {
            name: "add".into(),
            kind: RoutineKind::Procedure,
            arguments: "a integer".into(),
        };
        catalog.namespaces[1].routines.push(routine.clone());
        let items = tree_items(&catalog, Engine::Postgres, SCOPE);
        assert_eq!(
            Node::from_id(local(&items[1])),
            Some(Node::Namespace("aux".into()))
        );
        let [tables, procedures, sequences] = items[1].child_items() else {
            panic!("three folders");
        };
        assert_eq!(
            Node::from_id(local(tables)),
            Some(Node::Tables("aux".into()))
        );
        assert_eq!(
            Node::from_id(local(procedures)),
            None,
            "only Tables is read"
        );
        let table = &tables.child_items()[0];
        assert_eq!(
            Node::from_id(local(table)),
            Some(Node::Table {
                namespace: "aux".into(),
                table: "us\"ers".into()
            })
        );
        assert_eq!(
            Node::from_id(local(&table.child_items()[0])),
            Some(Node::Column)
        );
        assert_eq!(
            Node::from_id(local(&procedures.child_items()[0])),
            Some(Node::Object(DbObject::Routine {
                namespace: "aux".into(),
                routine
            }))
        );
        assert_eq!(
            Node::from_id(local(&sequences.child_items()[0])),
            Some(Node::Object(DbObject::Sequence {
                namespace: "aux".into(),
                name: "seq".into()
            }))
        );
        assert_eq!(Node::from_id("garbage"), None);
    }

    #[test]
    fn mongo_namespaces_are_databases() {
        let items = tree_items(&catalog(&["shop"]), Engine::Mongo, SCOPE);
        assert_eq!(labels(&items), ["shop"]);
    }
}
