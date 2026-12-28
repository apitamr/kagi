//! The sidebar: the saved connections by group, and under a connected one its databases, schemas, objects and roles.

use crate::state::keymap::{self, Shortcut};
use crate::views::bottom_bar::bottom_bar;
use std::collections::HashSet;

use gpui::{
    App, Context, Entity, IntoElement, KeyDownEvent, WeakEntity, Window, actions, div, prelude::*,
};
use kagi_core::{Catalog, ConnectionId, ConnectionProfile, Databases, DbObject, Role};
use ui::{prelude::*, theme::LabelColor};

use super::{
    NewFrom, Shell, ShellEvent,
    nav::{NavId, WorkspaceKey},
    object_menu,
};
use crate::{
    assets::profile_icon,
    views::{
        backup_dialog, connection_color,
        workspace::{Workspace, relation_count, schema},
    },
};

actions!(shell_sidebar, [EditItem, DeleteItem]);

const SIDEBAR_CONTEXT: &str = "ShellSidebar";

/// The sidebar's shortcuts.
pub(super) fn shortcuts() -> Vec<Shortcut> {
    let ctx = Some(SIDEBAR_CONTEXT);
    vec![
        Shortcut::new(
            "edit-item",
            "Edit the connection",
            "Sidebar",
            "secondary-e",
            ctx,
            || Box::new(EditItem),
        ),
        Shortcut::new(
            "delete-item",
            "Delete the connection",
            "Sidebar",
            "secondary-backspace",
            ctx,
            || Box::new(DeleteItem),
        ),
    ]
}

/// The sidebar's tree, with a menu that asks `cx`'s shell what it offers.
pub(super) fn new_tree(cx: &mut Context<Shell>) -> Entity<Tree> {
    let shell = cx.weak_entity();
    cx.new(|cx| {
        Tree::new(cx)
            .empty_text("Your connections will be listed here.")
            .focus_ring(false)
            /*
             * A double-click opens what an item stands for (a table, not
             * its columns), and opens in the tree only what opens nothing:
             * `open_nav`.
             */
            .confirm_toggles(false)
            .small()
            // Connections move between groups by dragging; nothing else moves.
            .draggable(true)
            .can_drag(|id| matches!(NavId::parse(id), Some(NavId::Connection(_))))
            /*
             * Onto a group, or beside a connection (into its group, or out
             * of any beside an ungrouped one); never beside a group, which
             * would read as joining it.
             */
            .can_drop(|_, target, place| match NavId::parse(target) {
                Some(NavId::Group(_) | NavId::Ungrouped) => place == DropPlace::Into,
                Some(NavId::Connection(_)) => place != DropPlace::Into,
                _ => false,
            })
            .context_menu(move |menu, item, _, cx| item_menu(menu, item, &shell, cx))
    })
}

impl Shell {
    /// Builds the tree again from the saved connections and their sessions; what is open, selected and scrolled to stays.
    pub(super) fn rebuild_tree(&mut self, cx: &mut Context<Self>) {
        // Nothing open leaves nothing to narrow to.
        self.only_open &= !self.servers.is_empty() || !self.connecting.is_empty();
        let saved = self.profiles.read(cx);
        let shown = |p: &&ConnectionProfile| !self.only_open || self.is_open(&p.id);
        let connections = |group: Option<&str>| -> Vec<TreeItem> {
            saved
                .list()
                .iter()
                .filter(|p| p.group.as_deref() == group)
                .filter(shown)
                .map(|p| self.connection_item(p, cx))
                .collect()
        };
        // An empty group stays until it is deleted, but has nothing open to show.
        let mut items: Vec<TreeItem> = Vec::new();
        for name in saved.groups() {
            let members = connections(Some(name));
            if members.is_empty() && self.only_open {
                continue;
            }
            let id = NavId::Group(name.clone()).to_id();
            items.push(TreeItem::new(id, name.clone()).heading().children(members));
        }
        let ungrouped = connections(None);
        if items.is_empty() {
            items = ungrouped;
        } else if !ungrouped.is_empty() {
            let id = NavId::Ungrouped.to_id();
            items.push(TreeItem::new(id, "No group").heading().children(ungrouped));
        }
        let mut exist: HashSet<String> = saved
            .groups()
            .iter()
            .map(|name| NavId::Group(name.clone()).to_id())
            .collect();
        if !exist.is_empty() {
            exist.insert(NavId::Ungrouped.to_id());
        }
        self.group_open.retain(|id, _| exist.contains(id));
        let group_open = &mut self.group_open;
        self.tree.update(cx, |tree, cx| {
            for (id, open) in group_open.iter_mut() {
                if tree.item(id).is_some() {
                    *open = tree.is_expanded(id);
                }
            }
            // A group starts open, so a connection moved into a new one stays in sight.
            let open = exist
                .into_iter()
                .filter(|id| *group_open.entry(id.clone()).or_insert(true))
                .collect::<Vec<_>>();
            tree.set_items_open(items, open, cx);
        });
    }

    /// Whether connection `id` is connected, or connecting.
    pub(crate) fn is_open(&self, id: &ConnectionId) -> bool {
        self.servers.contains_key(id)
            || self
                .connecting
                .contains_key(&WorkspaceKey::primary(id.clone()))
    }

    /// Opens connection `id`'s item in the tree.
    pub(super) fn expand_connection(&self, id: &ConnectionId, cx: &mut Context<Self>) {
        let item = NavId::Connection(id.clone()).to_id();
        self.tree
            .update(cx, |tree, cx| tree.set_expanded(&item, true, cx));
    }

    /// Closes connection `id`'s item in the tree, for a snapshot showing many open connections.
    #[cfg(feature = "snapshot")]
    pub fn fold_connection(&self, id: &ConnectionId, cx: &mut Context<Self>) {
        let item = NavId::Connection(id.clone()).to_id();
        self.tree
            .update(cx, |tree, cx| tree.set_expanded(&item, false, cx));
    }

    fn edit_current(&mut self, cx: &mut Context<Self>) {
        match self.current_nav(cx) {
            Some(NavId::Connection(id)) => cx.emit(ShellEvent::EditConnection(id)),
            Some(NavId::Group(name)) => cx.emit(ShellEvent::RenameGroup(name)),
            _ => {}
        }
    }

    fn delete_current(&mut self, cx: &mut Context<Self>) {
        match self.current_nav(cx) {
            Some(NavId::Connection(id)) => cx.emit(ShellEvent::DeleteConnection(id)),
            Some(NavId::Group(name)) => cx.emit(ShellEvent::DeleteGroup(name)),
            _ => {}
        }
    }

    /// The tree is built again either way, as it keeps the saved order, not the dropped one.
    fn dropped(&mut self, id: &str, target: &str, place: DropPlace, cx: &mut Context<Self>) {
        let group = match NavId::parse(target) {
            Some(NavId::Group(name)) if place == DropPlace::Into => Some(name),
            Some(NavId::Connection(beside)) => self
                .profiles
                .read(cx)
                .get(&beside)
                .and_then(|profile| profile.group.clone()),
            _ => None,
        };
        if let Some(NavId::Connection(moved)) = NavId::parse(id) {
            let now = self.profiles.read(cx).get(&moved).map(|p| p.group.clone());
            if now.is_some_and(|now| now != group) {
                cx.emit(ShellEvent::MoveToGroup { id: moved, group });
            }
        }
        self.rebuild_tree(cx);
    }

    fn current_nav(&self, cx: &App) -> Option<NavId> {
        NavId::parse(self.tree.read(cx).current_id()?)
    }

    fn connection_item(&self, profile: &ConnectionProfile, cx: &App) -> TreeItem {
        let mut item = TreeItem::new(
            NavId::Connection(profile.id.clone()).to_id(),
            profile.name.clone(),
        )
        .image(profile_icon(profile, cx))
        // The one whose tabs show, in bold: nothing else names it.
        .strong(
            self.front
                .as_ref()
                .is_some_and(|front| front.profile == profile.id),
        )
        .quiet(!self.is_open(&profile.id))
        .alert(
            self.failed
                .contains_key(&WorkspaceKey::primary(profile.id.clone())),
        )
        .menu_button();
        // Its color marks its row, so production in red can't be missed.
        if let Some(color) = profile.color {
            item = item.accent(connection_color::label(color));
        }
        let Some(databases) = self.servers.get(&profile.id) else {
            // Its children are its session's, once it connects.
            return item.lazy();
        };
        let primary = WorkspaceKey::primary(profile.id.clone());
        let own = self.catalog_of(&primary, cx);
        let mut children = match (databases, own) {
            (Some(databases), _) => self.database_items(profile, databases, cx),
            (None, Some(own)) => schema::tree_items(own, profile.engine, &primary.scope()),
            (None, None) => Vec::new(),
        };
        children.extend(own.and_then(|own| roles_item(&profile.id, &own.roles)));
        item.dot(LabelColor::Green).children(children)
    }

    fn catalog_of<'a>(&self, key: &WorkspaceKey, cx: &'a App) -> Option<&'a Catalog> {
        let workspace = self.workspace(key)?.read(cx);
        Some(workspace.catalog().read(cx))
    }

    fn database_items(
        &self,
        profile: &ConnectionProfile,
        databases: &Databases,
        cx: &App,
    ) -> Vec<TreeItem> {
        databases
            .names
            .iter()
            .map(|name| {
                let item = TreeItem::new(
                    NavId::Database {
                        profile: profile.id.clone(),
                        name: name.clone(),
                    }
                    .to_id(),
                    name.clone(),
                )
                .icon(IconName::Database)
                .icon_color(LabelColor::Yellow);
                let key = database_key(&profile.id, databases, name);
                match self.catalog_of(&key, cx) {
                    Some(catalog) => {
                        item.children(schema::tree_items(catalog, profile.engine, &key.scope()))
                    }
                    None => item.lazy(),
                }
            })
            .collect()
    }

    pub(super) fn on_tree_event(
        &mut self,
        event: &TreeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TreeEvent::Confirm(id) => self.open_nav(id, window, cx),
            TreeEvent::Move { id, target, place } => self.dropped(id, target, *place, cx),
            TreeEvent::LoadChildren(id) => match NavId::parse(id) {
                Some(NavId::Connection(profile)) => {
                    self.request_connect(WorkspaceKey::primary(profile), cx);
                }
                Some(NavId::Database { profile, name }) => self.request_connect(
                    WorkspaceKey {
                        profile,
                        database: Some(name),
                    },
                    cx,
                ),
                _ => {}
            },
            // Closing an item that is still connecting gives up on it.
            TreeEvent::Collapse(id) => {
                let key = match NavId::parse(id) {
                    Some(NavId::Connection(profile)) => WorkspaceKey::primary(profile),
                    Some(NavId::Database { profile, name }) => WorkspaceKey {
                        profile,
                        database: Some(name),
                    },
                    _ => return,
                };
                self.cancel_attempt(&key, cx);
            }
            _ => {}
        }
    }

    /// Does what double-clicking sidebar item `id` means; what holds others and opens nothing (a schema, a folder, a group) opens or closes in the tree instead.
    pub(super) fn open_nav(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match NavId::parse(id) {
            Some(NavId::Session { key, local }) => {
                let workspace = self.workspace(&key).cloned();
                let Some(workspace) = workspace.filter(|w| w.read(cx).opens_item(&local)) else {
                    self.toggle_item(id, cx);
                    return;
                };
                self.set_front(key, window, cx);
                workspace.update(cx, |workspace, cx| workspace.open_item(&local, window, cx));
            }
            Some(NavId::Role { profile, name }) => {
                let key = WorkspaceKey::primary(profile);
                if let Some(workspace) = self.workspace(&key).cloned() {
                    self.set_front(key, window, cx);
                    workspace.update(cx, |workspace, cx| {
                        workspace.open_object(DbObject::Role(name), window, cx);
                    });
                }
            }
            /*
             * Only the chevron opens one: a double-click brings an open one
             * forward with its own tabs, or connects it.
             */
            Some(NavId::Connection(profile)) => self.open_connection(&profile, window, cx),
            Some(NavId::Database { profile, name }) => {
                if let Some(Some(databases)) = self.servers.get(&profile) {
                    let key = database_key(&profile, databases, &name);
                    if !self.activate_session(&profile, key.database.as_deref(), window, cx) {
                        self.request_connect(key, cx);
                    }
                }
            }
            Some(NavId::Roles(_) | NavId::Group(_) | NavId::Ungrouped) => self.toggle_item(id, cx),
            None => {}
        }
    }

    fn toggle_item(&mut self, id: &str, cx: &mut Context<Self>) {
        self.tree.update(cx, |tree, cx| {
            let open = tree.is_expanded(id);
            tree.set_expanded(id, !open, cx);
        });
    }

    /// Opens item `id`, which connects a connection or database not yet open (its menu's Connect).
    fn connect_item(&mut self, id: &str, cx: &mut Context<Self>) {
        self.tree
            .update(cx, |tree, cx| tree.set_expanded(id, true, cx));
    }

    /// Selects the front table in the tree, showing the sidebar if hidden and clearing the search only if it hides the table.
    pub(super) fn locate_front_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.front_table_item(cx) else {
            return;
        };
        self.show_sidebar(window, cx);
        if self.tree.update(cx, |tree, cx| tree.select(&id, cx)) {
            return;
        }
        // Setting the text emits no change, so the tree is cleared here.
        self.search.update(cx, |search, cx| search.set_text("", cx));
        self.tree.update(cx, |tree, cx| {
            tree.set_filter("", cx);
            tree.select(&id, cx);
        });
    }

    /// Selects the front table in the sidebar whenever another comes to the front; a click in the sidebar meanwhile stays until then.
    pub(super) fn follow_front_table(&mut self, cx: &mut Context<Self>) {
        let front = self.front_table_item(cx);
        if front == self.followed {
            return;
        }
        self.followed.clone_from(&front);
        if let Some(id) = front {
            self.tree.update(cx, |tree, cx| tree.select(&id, cx));
        }
    }

    /// A shortcut pressed in the sidebar that nothing here took (GPUI tries every binding along the focus path before key listeners) is played in the front tab; plain typing stays.
    fn forward_to_tab(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = &event.keystroke;
        let function_key = keys
            .key
            .strip_prefix('f')
            .is_some_and(|n| n.parse::<u8>().is_ok());
        if !(keys.modifiers.secondary(cx) || keys.modifiers.alt || function_key)
            || !self.has_open_tab(cx)
        {
            return;
        }
        let Some(workspace) = self.active_workspace().cloned() else {
            return;
        };
        cx.stop_propagation();
        self.show_session(cx);
        workspace.update(cx, |workspace, cx| workspace.focus(window, cx));
        let keys = keys.clone();
        window.defer(cx, move |window, cx| {
            window.dispatch_keystroke(keys, cx);
        });
    }

    /// The sidebar item of the table in front, if a table tab is.
    pub(super) fn front_table_item(&self, cx: &App) -> Option<String> {
        let key = self.front.clone()?;
        let local = self.workspace(&key)?.read(cx).front_table_item()?;
        Some(NavId::Session { key, local }.to_id())
    }

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = cx.theme().colors;
        let front = self.active_workspace().map(|workspace| workspace.read(cx));
        let error = front.and_then(|workspace| workspace.schema_error().cloned());
        let footer = front.map_or_else(
            || {
                let n = self.profiles.read(cx).list().len();
                format!("{n} connection{}", if n == 1 { "" } else { "s" })
            },
            |workspace| relation_count(workspace.catalog().read(cx), workspace.profile().engine),
        );
        let search = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(cx.theme().bar_height(Size::Small))
            .px_2()
            .border_b_1()
            .border_color(c.border)
            .bg(c.panel)
            .child(div().flex_1().min_w_0().child(self.search.clone()))
            .children(self.render_open_filter(cx))
            .child(new_menu(cx));
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::forward_to_tab))
            .child(search)
            .children(error.map(|error| {
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(c.destructive)
                    .child(format!("Could not refresh: {error}"))
            }))
            .child(
                // Its keys act on the tree's item, never from the editor.
                div()
                    .key_context(SIDEBAR_CONTEXT)
                    .on_action(cx.listener(|this, _: &EditItem, _, cx| this.edit_current(cx)))
                    .on_action(cx.listener(|this, _: &DeleteItem, _, cx| this.delete_current(cx)))
                    .flex_1()
                    .min_h_0()
                    .child(self.tree.clone()),
            )
            .child(bottom_bar(cx).child(div().flex_1().min_w_0().truncate().child(footer)));
        // The resizable panel draws the divider.
        Sidebar::new("schema")
            .fluid(true)
            .border(false)
            .xsmall()
            .content(body)
    }
}

impl Shell {
    /// The switch narrowing the list to the open connections; none while none is.
    fn render_open_filter(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        (!self.servers.is_empty()).then(|| {
            div().debug_selector(|| "only-open".into()).child(
                Toggle::new("only-open")
                    .outline()
                    .dot(LabelColor::Green)
                    .pressed(self.only_open)
                    .tooltip(if self.only_open {
                        "Show every connection"
                    } else {
                        "Show the open connections only"
                    })
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.only_open = *on;
                        this.rebuild_tree(cx);
                        cx.notify();
                    })),
            )
        })
    }
}

fn new_menu(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let shell = cx.weak_entity();
    let emit = move |event: ShellEvent| {
        let shell = shell.clone();
        move |_: &mut Window, cx: &mut App| {
            shell.update(cx, |_, cx| cx.emit(event.clone())).ok();
        }
    };
    div().debug_selector(|| "sidebar-new".into()).child(
        DropdownMenu::new(
            "sidebar-new",
            Button::new("sidebar-new-button")
                .icon(IconName::Plus)
                .outline()
                .xsmall()
                .tooltip("New connection or group, or import"),
        )
        .item(
            MenuItem::new("New connection\u{2026}")
                .icon(IconName::Plus)
                .shortcut(keymap::hint("new-connection", cx).unwrap_or_default())
                .on_select(emit(ShellEvent::NewConnection(NewFrom::Picker))),
        )
        .item(
            MenuItem::new("New group\u{2026}")
                .icon(IconName::Folder)
                .on_select(emit(ShellEvent::NewGroup(None))),
        )
        .separator()
        .item(
            MenuItem::new("Import connections\u{2026}")
                .icon(IconName::Upload)
                .on_select(emit(ShellEvent::ImportConnections)),
        )
        .item(
            MenuItem::new("Export connections\u{2026}")
                .icon(IconName::Download)
                .on_select(emit(ShellEvent::ExportConnections)),
        ),
    )
}

/// What can be done with a saved connection, open or not: edited, copied, moved among `groups`, backed up, deleted.
fn saved_entries(
    menu: ContextMenu,
    profile: &ConnectionProfile,
    groups: &[String],
    emit: impl Fn(String, IconName, ShellEvent) -> MenuItem,
) -> ContextMenu {
    let id = &profile.id;
    let into = |group: Option<String>| ShellEvent::MoveToGroup {
        id: id.clone(),
        group,
    };
    let menu = menu
        .separator()
        .item(emit(
            "Edit\u{2026}".into(),
            IconName::Pencil,
            ShellEvent::EditConnection(id.clone()),
        ))
        .item(emit(
            "Duplicate".into(),
            IconName::Copy,
            ShellEvent::DuplicateConnection(id.clone()),
        ));
    let menu = groups
        .iter()
        .filter(|group| profile.group.as_ref() != Some(*group))
        .fold(menu.separator(), |menu, group| {
            menu.item(emit(
                format!("Move to {group}"),
                IconName::Folder,
                into(Some(group.clone())),
            ))
        })
        .item(emit(
            "New group\u{2026}".into(),
            IconName::Plus,
            ShellEvent::NewGroup(Some(id.clone())),
        ));
    let menu = if profile.group.is_some() {
        menu.item(emit("Out of the group".into(), IconName::Minus, into(None)))
    } else {
        menu
    };
    let backed_up = profile.clone();
    menu.separator()
        .item(
            MenuItem::new("Backups\u{2026}")
                .icon(IconName::Clock)
                .on_select(move |window, cx| backup_dialog::open(&backed_up, window, cx)),
        )
        .item(emit(
            "Delete\u{2026}".into(),
            IconName::Trash,
            ShellEvent::DeleteConnection(id.clone()),
        ))
}

/// The session a database item stands for: the connection's own for the database it is on.
pub(super) fn database_key(
    profile: &ConnectionId,
    databases: &Databases,
    name: &str,
) -> WorkspaceKey {
    WorkspaceKey {
        profile: profile.clone(),
        database: (name != databases.current).then(|| name.to_owned()),
    }
}

fn roles_item(profile: &ConnectionId, roles: &[Role]) -> Option<TreeItem> {
    if roles.is_empty() {
        return None;
    }
    Some(
        TreeItem::new(NavId::Roles(profile.clone()).to_id(), "Users & roles")
            .icon(IconName::User)
            .detail(roles.len().to_string())
            .children(roles.iter().map(|role| {
                let item = TreeItem::new(
                    NavId::Role {
                        profile: profile.clone(),
                        name: role.name.clone(),
                    }
                    .to_id(),
                    role.name.clone(),
                )
                .icon(IconName::User);
                if role.superuser {
                    item.detail("superuser")
                } else if role.can_login {
                    item
                } else {
                    item.detail("group")
                }
            })),
    )
}

fn session_entries(
    menu: ContextMenu,
    shell: &WeakEntity<Shell>,
    key: WorkspaceKey,
    workspace: Entity<Workspace>,
    cx: &App,
) -> ContextMenu {
    let profile = key.profile.clone();
    let beside = shell
        .upgrade()
        .and_then(|this| this.read(cx).sides_entry(shell, &profile));
    let queries = workspace.read(cx).takes_queries();
    let activity = workspace
        .read(cx)
        .profile()
        .engine
        .lists_activity()
        .then(|| {
            let (shell, workspace, key) = (shell.clone(), workspace.clone(), key.clone());
            MenuItem::new("Server activity")
                .icon(IconName::Zap)
                .on_select(move |window, cx| {
                    shell
                        .update(cx, |this, cx| {
                            this.set_front(key.clone(), window, cx);
                            workspace.update(cx, |w, cx| w.open_activity(window, cx));
                        })
                        .ok();
                })
        });
    let new_query = {
        let shell = shell.clone();
        move |window: &mut Window, cx: &mut App| {
            shell
                .update(cx, |this, cx| {
                    this.set_front(key.clone(), window, cx);
                    workspace.update(cx, |w, cx| w.new_query_tab(window, cx));
                })
                .ok();
        }
    };
    let disconnect = {
        let shell = shell.clone();
        move |window: &mut Window, cx: &mut App| {
            shell
                .update(cx, |this, cx| {
                    this.request_close(profile.clone(), window, cx);
                })
                .ok();
        }
    };
    let menu = if queries {
        menu.item(
            MenuItem::new("New query")
                .icon(IconName::Code)
                .on_select(new_query),
        )
    } else {
        menu
    };
    let menu = [activity, beside]
        .into_iter()
        .flatten()
        .fold(menu, ContextMenu::item);
    menu.item(
        MenuItem::new("Disconnect")
            .icon(IconName::LogOut)
            .on_select(disconnect),
    )
}

fn item_menu(
    menu: ContextMenu,
    item: &TreeItem,
    shell: &WeakEntity<Shell>,
    cx: &App,
) -> ContextMenu {
    let Some(this) = shell.upgrade() else {
        return menu;
    };
    let id = item.id().clone();
    let shell = shell.clone();
    let open = |label: &'static str, icon: IconName| {
        let (id, shell) = (id.clone(), shell.clone());
        MenuItem::new(label)
            .icon(icon)
            .on_select(move |window, cx| {
                shell
                    .update(cx, |this, cx| this.open_nav(&id, window, cx))
                    .ok();
            })
    };
    let connect = {
        let (id, shell) = (id.clone(), shell.clone());
        MenuItem::new("Connect")
            .icon(IconName::Database)
            .on_select(move |_, cx| {
                shell.update(cx, |this, cx| this.connect_item(&id, cx)).ok();
            })
    };
    let emit = |label: String, icon: IconName, event: ShellEvent| {
        let shell = shell.clone();
        MenuItem::new(label).icon(icon).on_select(move |_, cx| {
            shell.update(cx, |_, cx| cx.emit(event.clone())).ok();
        })
    };
    match NavId::parse(&id) {
        Some(NavId::Group(name)) => menu
            .item(emit(
                "Rename\u{2026}".into(),
                IconName::Pencil,
                ShellEvent::RenameGroup(name.clone()),
            ))
            .item(emit(
                "Delete group\u{2026}".into(),
                IconName::Trash,
                ShellEvent::DeleteGroup(name),
            )),
        Some(NavId::Connection(profile)) => {
            let saved = this.read(cx).profiles.read(cx);
            let kept = saved.get(&profile);
            let edits = |menu: ContextMenu| match kept {
                Some(kept) => saved_entries(menu, kept, saved.groups(), emit),
                None => menu,
            };
            let key = WorkspaceKey::primary(profile.clone());
            let Some(workspace) = this.read(cx).workspace(&key).cloned() else {
                return edits(menu.item(connect));
            };
            let menu = session_entries(menu, &shell, key, workspace, cx);
            edits(object_menu::connection_entries(menu, &shell, &profile, cx))
        }
        Some(NavId::Database { profile, name }) => {
            let menu = if item.child_items().is_empty() {
                menu.item(connect)
            } else {
                menu
            };
            object_menu::database_entries(menu, &shell, &profile, &name, cx)
        }
        Some(NavId::Roles(profile)) => object_menu::role_entries(menu, &this, &profile, None, cx),
        Some(NavId::Role { profile, name }) => object_menu::role_entries(
            menu.item(open("Show definition", IconName::Code)),
            &this,
            &profile,
            Some(&name),
            cx,
        ),
        Some(NavId::Session { key, local }) => {
            let node = schema::Node::from_id(&local);
            let editing = object_menu::edit_definition(&this, &key, node.as_ref(), cx);
            let menu = match &node {
                Some(schema::Node::Table { .. }) => menu.item(open("Open", IconName::Table)),
                // What can't be saved back is only shown.
                Some(schema::Node::Object(_)) if editing.is_none() => {
                    menu.item(open("Show definition", IconName::Code))
                }
                _ => menu,
            };
            let menu = match editing {
                Some(item) => menu.item(item),
                None => menu,
            };
            let menu = object_menu::collection_entries(menu, &this, &key, node.as_ref(), cx);
            object_menu::schema_entries(menu, &this, &key, node, cx)
        }
        _ => menu,
    }
}
