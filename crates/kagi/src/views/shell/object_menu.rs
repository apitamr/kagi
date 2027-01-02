//! The sidebar menus' create, empty and drop entries, over SQL sessions only; the workspace (or the shell, for databases) asks and runs them.

use gpui::{App, Entity, SharedString, WeakEntity, Window};
use kagi_core::{
    ConnectionId, DbObject, Dialect, GrantAction, SchemaTarget, TableKind, namespace_noun,
    role_noun, saves_back,
};
use ui::prelude::*;

use super::{Shell, nav::WorkspaceKey, sidebar::database_key};
use crate::views::workspace::{Workspace, ddl::CollectionChange, schema::Node};

fn on_workspace(
    label: impl Into<SharedString>,
    icon: IconName,
    workspace: &Entity<Workspace>,
    act: impl Fn(&mut Workspace, &mut Window, &mut gpui::Context<Workspace>) + 'static,
) -> MenuItem {
    let workspace = workspace.downgrade();
    MenuItem::new(label)
        .icon(icon)
        .on_select(move |window, cx| {
            workspace.update(cx, |w, cx| act(w, window, cx)).ok();
        })
}

pub(super) fn on_shell(
    label: impl Into<SharedString>,
    icon: IconName,
    shell: &WeakEntity<Shell>,
    act: impl Fn(&mut Shell, &mut Window, &mut gpui::Context<Shell>) + 'static,
) -> MenuItem {
    let shell = shell.clone();
    MenuItem::new(label)
        .icon(icon)
        .on_select(move |window, cx| {
            shell.update(cx, |s, cx| act(s, window, cx)).ok();
        })
}

/// `None` where the connection is read-only: then nothing is created, emptied or dropped.
fn editable_dialect(workspace: &Entity<Workspace>, cx: &App) -> Option<Dialect> {
    let workspace = workspace.read(cx);
    workspace
        .dialect()
        .filter(|_| !workspace.session().refuses_changes())
}

fn with(menu: ContextMenu, item: Option<MenuItem>) -> ContextMenu {
    match item {
        Some(item) => menu.item(item),
        None => menu,
    }
}

fn new_table(workspace: &Entity<Workspace>, namespace: &str) -> MenuItem {
    let namespace = namespace.to_owned();
    on_workspace(
        "New table\u{2026}",
        IconName::Plus,
        workspace,
        move |w, window, cx| {
            w.new_table(namespace.clone(), window, cx);
        },
    )
}

fn new_namespace(workspace: &Entity<Workspace>, dialect: Dialect) -> Option<MenuItem> {
    dialect.creates_namespaces().then(|| {
        let label = format!("New {}\u{2026}", namespace_noun(dialect));
        on_workspace(label, IconName::Folder, workspace, Workspace::new_namespace)
    })
}

fn drop(workspace: &Entity<Workspace>, dialect: Dialect, target: SchemaTarget) -> MenuItem {
    let label = format!("Drop {}\u{2026}", target.noun(dialect));
    on_workspace(label, IconName::Trash, workspace, move |w, window, cx| {
        w.drop_object(target.clone(), window, cx);
    })
}

/// `menu` with a MongoDB collection's own entries: Dump collection…, then Empty and Drop.
pub(super) fn collection_entries(
    menu: ContextMenu,
    shell: &Entity<Shell>,
    key: &WorkspaceKey,
    node: Option<&Node>,
    cx: &App,
) -> ContextMenu {
    let menu = with(menu, collection_dump(shell, key, node, cx));
    let changes = collection_changes(shell, key, node, cx);
    if changes.is_empty() {
        return menu;
    }
    changes
        .into_iter()
        .fold(menu.separator(), ContextMenu::item)
}

fn collection_dump(
    shell: &Entity<Shell>,
    key: &WorkspaceKey,
    node: Option<&Node>,
    cx: &App,
) -> Option<MenuItem> {
    let workspace = shell.read(cx).workspace(key)?;
    let Node::Table { table, .. } = node? else {
        return None;
    };
    let shown = workspace.read(cx);
    let offered =
        shown.profile().engine == kagi_core::Engine::Mongo && shown.dumps(kagi_core::DumpJob::Dump);
    offered.then(|| {
        let collection = table.clone();
        on_workspace(
            "Dump collection\u{2026}",
            IconName::Download,
            workspace,
            move |w, window, cx| w.start_collection_dump(collection.clone(), window, cx),
        )
    })
}

fn collection_changes(
    shell: &Entity<Shell>,
    key: &WorkspaceKey,
    node: Option<&Node>,
    cx: &App,
) -> Vec<MenuItem> {
    let Some(workspace) = shell.read(cx).workspace(key) else {
        return Vec::new();
    };
    let Some(Node::Table { namespace, table }) = node else {
        return Vec::new();
    };
    let shown = workspace.read(cx);
    if shown.profile().engine != kagi_core::Engine::Mongo || shown.session().refuses_changes() {
        return Vec::new();
    }
    [
        (
            "Empty collection\u{2026}",
            IconName::X,
            CollectionChange::Empty,
        ),
        (
            "Drop collection\u{2026}",
            IconName::Trash,
            CollectionChange::Drop,
        ),
    ]
    .into_iter()
    .map(|(label, icon, change)| {
        let (ns, name) = (namespace.clone(), table.clone());
        on_workspace(label, icon, workspace, move |w, window, cx| {
            w.change_collection(change, &ns, &name, window, cx);
        })
    })
    .collect()
}

/// "Edit definition" on a view, function or procedure of a SQL session; also on a read-only connection, where saving is refused.
pub(super) fn edit_definition(
    shell: &Entity<Shell>,
    key: &WorkspaceKey,
    node: Option<&Node>,
    cx: &App,
) -> Option<MenuItem> {
    let workspace = shell.read(cx).workspace(key)?;
    workspace.read(cx).dialect()?;
    let object = match node? {
        Node::Object(object) if saves_back(object) => object.clone(),
        Node::Table { namespace, table } => {
            let catalog = workspace.read(cx).catalog().read(cx);
            (catalog.table(namespace, table)?.kind == TableKind::View).then(|| DbObject::View {
                namespace: namespace.clone(),
                name: table.clone(),
            })?
        }
        _ => return None,
    };
    Some(on_workspace(
        "Edit definition",
        IconName::Code,
        workspace,
        move |w, window, cx| w.open_object(object.clone(), window, cx),
    ))
}

/// `menu` with the entries for schema item `node` of session `key`.
pub(super) fn schema_entries(
    menu: ContextMenu,
    shell: &Entity<Shell>,
    key: &WorkspaceKey,
    node: Option<Node>,
    cx: &App,
) -> ContextMenu {
    let (Some(node), Some(workspace)) = (node, shell.read(cx).workspace(key)) else {
        return menu;
    };
    let Some(dialect) = editable_dialect(workspace, cx) else {
        return menu;
    };
    match node {
        Node::Table {
            namespace,
            table: name,
        } => {
            let kind = workspace
                .read(cx)
                .catalog()
                .read(cx)
                .table(&namespace, &name)
                .map(|def| def.kind);
            match kind {
                Some(TableKind::Table) => {
                    let (ns, t) = (namespace.clone(), name.clone());
                    menu.separator()
                        .item(new_table(workspace, &namespace))
                        .item(on_workspace(
                            "Empty table\u{2026}",
                            IconName::X,
                            workspace,
                            move |w, window, cx| w.truncate_table(&ns, &t, window, cx),
                        ))
                        .item(drop(
                            workspace,
                            dialect,
                            SchemaTarget::Table { namespace, name },
                        ))
                }
                Some(TableKind::View) => menu.separator().item(drop(
                    workspace,
                    dialect,
                    SchemaTarget::View { namespace, name },
                )),
                Some(TableKind::Collection) | None => menu,
            }
        }
        Node::Tables(namespace) => menu.item(new_table(workspace, &namespace)),
        Node::Namespace(namespace) => {
            let menu = with(
                menu.item(new_table(workspace, &namespace)),
                new_namespace(workspace, dialect),
            );
            if !dialect.creates_namespaces() {
                return menu;
            }
            menu.separator()
                .item(drop(workspace, dialect, SchemaTarget::Namespace(namespace)))
        }
        Node::Object(_) | Node::Column => menu,
    }
}

/// `menu` with a connected connection's entries after a separator, if it has any.
pub(super) fn connection_entries(
    menu: ContextMenu,
    shell: &WeakEntity<Shell>,
    profile: &ConnectionId,
    cx: &App,
) -> ContextMenu {
    let items = connection_items(shell, profile, cx);
    if items.is_empty() {
        return menu;
    }
    items.into_iter().fold(menu.separator(), ContextMenu::item)
}

/// New database on a server that lists them, else New schema and, where the sidebar shows a single namespace's folders at the top, New table.
fn connection_items(shell: &WeakEntity<Shell>, profile: &ConnectionId, cx: &App) -> Vec<MenuItem> {
    let Some(this) = shell.upgrade() else {
        return Vec::new();
    };
    let this = this.read(cx);
    let Some(workspace) = this.workspace(&WorkspaceKey::primary(profile.clone())) else {
        return Vec::new();
    };
    let Some(dialect) = editable_dialect(workspace, cx) else {
        return Vec::new();
    };
    if matches!(this.servers.get(profile), Some(Some(_))) {
        let profile = profile.clone();
        return vec![on_shell(
            "New database\u{2026}",
            IconName::Database,
            shell,
            move |s, window, cx| s.new_database(profile.clone(), window, cx),
        )];
    }
    let mut items: Vec<MenuItem> = new_namespace(workspace, dialect).into_iter().collect();
    let workspace_ref = workspace.read(cx);
    if let [only] = workspace_ref.catalog().read(cx).namespaces.as_slice()
        && workspace_ref.profile().engine.is_file_based()
    {
        items.push(new_table(workspace, &only.name));
    }
    items
}

/// `menu` with a server's database's entries: New schema once its session is open, and Drop for any but the one the connection is on.
pub(super) fn database_entries(
    menu: ContextMenu,
    shell: &WeakEntity<Shell>,
    profile: &ConnectionId,
    name: &str,
    cx: &App,
) -> ContextMenu {
    let Some(this) = shell.upgrade() else {
        return menu;
    };
    let this = this.read(cx);
    let Some(Some(databases)) = this.servers.get(profile) else {
        return menu;
    };
    let key = &database_key(profile, databases, name);
    // Every session of a connection shares its safe mode.
    let Some(dialect) = this
        .workspace(&WorkspaceKey::primary(profile.clone()))
        .and_then(|workspace| editable_dialect(workspace, cx))
    else {
        return menu;
    };
    let item = this
        .workspace(key)
        .and_then(|workspace| new_namespace(workspace, dialect));
    let menu = with(menu, item);
    if key.database.is_none() {
        return menu;
    }
    let (profile, name) = (key.profile.clone(), name.to_owned());
    menu.separator().item(on_shell(
        "Drop database\u{2026}",
        IconName::Trash,
        shell,
        move |s, window, cx| s.drop_database(profile.clone(), name.clone(), window, cx),
    ))
}

/// `menu` with the entries of the Users & roles folder (`role` none) or of role `role`; none on a read-only connection.
pub(super) fn role_entries(
    menu: ContextMenu,
    shell: &Entity<Shell>,
    profile: &ConnectionId,
    role: Option<&str>,
    cx: &App,
) -> ContextMenu {
    let Some(workspace) = shell
        .read(cx)
        .workspace(&WorkspaceKey::primary(profile.clone()))
    else {
        return menu;
    };
    let Some(dialect) = editable_dialect(workspace, cx) else {
        return menu;
    };
    let noun = role_noun(dialect);
    let Some(role) = role else {
        return menu.item(on_workspace(
            format!("New {noun}\u{2026}"),
            IconName::Plus,
            workspace,
            Workspace::new_role,
        ));
    };
    let item = |label: &'static str, icon: IconName, action: GrantAction| {
        let role = role.to_owned();
        on_workspace(label, icon, workspace, move |w, window, cx| {
            w.grant(role.clone(), action, window, cx);
        })
    };
    let role = role.to_owned();
    menu.separator()
        .item(item("Grant\u{2026}", IconName::Plus, GrantAction::Grant))
        .item(item("Revoke\u{2026}", IconName::X, GrantAction::Revoke))
        .separator()
        .item(on_workspace(
            format!("Drop {noun}\u{2026}"),
            IconName::Trash,
            workspace,
            move |w, window, cx| w.drop_role(&role, window, cx),
        ))
}
