//! The workspace window's view: a sidebar of connections and the front connection's tab strip over its tab's content.

mod databases;
mod nav;
mod object_menu;
mod pages;
pub mod recent_work;
mod sidebar;
mod sidebar_slide;
mod sides;
#[cfg(test)]
mod sides_tests;
mod tabs;
#[cfg(test)]
mod tests;
mod title_bar;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use crate::state::keymap::{self, Shortcut};
use gpui::{
    App, Context, Div, Entity, EventEmitter, FocusHandle, IntoElement, PromptLevel, Render,
    Stateful, Subscription, Window, actions, div, prelude::*,
};
use kagi_core::{
    Appearance, Catalog, ConnectionId, ConnectionProfile, DatabaseType, Databases, Profiles,
    SafeMode, TabSplit, UrlDraft,
};
use ui::prelude::*;

use self::{
    nav::{NavId, WorkspaceKey},
    pages::Page,
};
use crate::views::{
    connection_dialog::ConnectionDialog,
    settings::{OpenSettings, appearance_icon},
    workspace::{
        Commit, FocusOtherPane, Kept, NewQueryTab, OpenDiagram, OpenFile, OpenHistory, Rollback,
        TabShown, ToggleAssistant, Workspace,
    },
};
use crate::{
    state::{app_settings, connections::Connected, session::LiveSession},
    windows::confirm,
};

actions!(
    shell,
    [
        NewConnection,
        CloseWindow,
        OpenConnection,
        OpenPalette,
        NextConnection,
        PrevConnection,
        CloseConnection,
        ReloadSchema,
        FocusSidebarSearch,
        ToggleSidebar,
        ShowHome,
        ToggleSides
    ]
);

const KEY_CONTEXT: &str = "Shell";
/// The shell's with a page over the session: the workspace's keys reach the shell too.
const PAGE_KEY_CONTEXT: &str = "Shell Workspace";
const CONNECTION_PREFIX: &str = "connection:";
const NEW_CONNECTION: &str = "new-connection";
const NEW_GROUP: &str = "new-group";
const IMPORT_CONNECTIONS: &str = "import-connections";
const EXPORT_CONNECTIONS: &str = "export-connections";
const SHOW_CONNECTIONS: &str = "show-connections";
const SETTINGS: &str = "settings";
const TOGGLE_SIDEBAR: &str = "toggle-sidebar";
/// In percent of the window.
const SIDEBAR_SIZE: f32 = 24.;
const CHECK_FOR_UPDATES: &str = "check-for-updates";
const QUIT: &str = "quit";
const LOCATE_TABLE: &str = "locate-table";
const APPEARANCE_PREFIX: &str = "appearance:";
const PALETTE_GROUP_LIMIT: usize = 50;

/// Registers the window's keybindings.
pub fn init(cx: &mut App) {
    keymap::bind_defaults(shortcuts(), cx);
}

/// The workspace window's shortcuts (see [`crate::state::keymap`]).
pub fn shortcuts() -> Vec<Shortcut> {
    let ctx = Some(KEY_CONTEXT);
    let mut shortcuts = vec![
        Shortcut::new(
            "new-connection",
            "New connection",
            "Connections",
            "secondary-n",
            ctx,
            || Box::new(NewConnection),
        ),
        // Bound across the window (ui's `Root`); a tab strip's own Cmd+W, bound deeper, wins.
        Shortcut::new(
            // The id keymaps saved it under when it closed the launcher.
            "close-launcher",
            "Close the window",
            "Connections",
            "secondary-w",
            Some("Root"),
            || Box::new(CloseWindow),
        ),
        Shortcut::new(
            "switch-connection",
            "Switch connection",
            "Connections",
            "secondary-shift-o",
            ctx,
            || Box::new(OpenConnection),
        ),
        Shortcut::new(
            "next-connection",
            "Next connection",
            "Connections",
            "secondary-shift-]",
            ctx,
            || Box::new(NextConnection),
        )
        // Ctrl+Shift+[ and ] fold in the editor there.
        .elsewhere("ctrl-shift-pagedown"),
        Shortcut::new(
            "previous-connection",
            "Previous connection",
            "Connections",
            "secondary-shift-[",
            ctx,
            || Box::new(PrevConnection),
        )
        .elsewhere("ctrl-shift-pageup"),
        Shortcut::new(
            "close-connection",
            "Disconnect",
            "Connections",
            "secondary-shift-w",
            ctx,
            || Box::new(CloseConnection),
        ),
        Shortcut::new(
            "reload-schema",
            "Refresh everything: the schema and the open table",
            "Connections",
            "secondary-shift-r",
            ctx,
            || Box::new(ReloadSchema),
        ),
        Shortcut::new(
            "focus-sidebar-search",
            "Search the sidebar",
            "Navigate",
            "secondary-shift-f",
            ctx,
            || Box::new(FocusSidebarSearch),
        ),
        Shortcut::new(
            TOGGLE_SIDEBAR,
            "Show or hide the sidebar",
            "App",
            "secondary-b",
            ctx,
            || Box::new(ToggleSidebar),
        ),
        // Browsers' keys for it.
        Shortcut::new("home", "Home", "Navigate", "secondary-shift-h", ctx, || {
            Box::new(ShowHome)
        })
        .elsewhere("alt-home"),
        // Not Cmd+K: the SQL editor's chords (Cmd+K Cmd+0…) start with it.
        Shortcut::new(
            "palette",
            "Go to anything",
            "App",
            "secondary-p",
            ctx,
            || Box::new(OpenPalette),
        ),
    ];
    shortcuts.push(sides::shortcut());
    shortcuts.extend(sidebar::shortcuts());
    shortcuts
}

/// Where a new connection starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewFrom {
    /// Picking its database type.
    Picker,
    /// The form of a type already picked.
    Type(&'static DatabaseType),
    /// The form, filled in from a URL.
    Url(Box<UrlDraft>),
}

/// What the user asked the window to do that it can't do alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    /// Open a session with a saved profile, or on another database of its server.
    Connect {
        /// The saved connection.
        profile: ConnectionId,
        /// The other database, if not its own.
        database: Option<String>,
        /// Which connect this is, as [`Shell::awaits`] takes it.
        attempt: u64,
    },
    /// Create a new connection profile.
    NewConnection(NewFrom),
    /// Import connection profiles from a file.
    ImportConnections,
    /// Export the connection profiles to a file.
    ExportConnections,
    /// Edit a saved connection.
    EditConnection(ConnectionId),
    /// Save a copy of a connection, under a new id and name.
    DuplicateConnection(ConnectionId),
    /// Make a new group, putting a connection in it if one is given.
    NewGroup(Option<ConnectionId>),
    /// Delete a saved connection, asking first.
    DeleteConnection(ConnectionId),
    /// Rename a group of connections, asking for the name.
    RenameGroup(String),
    /// Delete a group, asking whether its connections go with it.
    DeleteGroup(String),
    /// Change a saved connection's safe mode, as the title bar's menu asked.
    SetSafeMode {
        /// The saved connection.
        id: ConnectionId,
        /// The mode it goes to.
        mode: SafeMode,
    },
    /// Put a connection in a group, or (`None`) in none, as a drop asked.
    MoveToGroup {
        /// The saved connection.
        id: ConnectionId,
        /// The group, or none.
        group: Option<String>,
    },
    /// The connections open now changed: the ones to open again next time.
    OpenConnections(Vec<ConnectionId>),
}

/// A session opened on a connect thread, ready to join the window.
pub struct Opened {
    /// The saved connection it was opened with.
    pub profile: ConnectionProfile,
    /// The other database of its server it is on, if not its own.
    pub database: Option<String>,
    /// The session.
    pub session: LiveSession,
    /// Its schema.
    pub catalog: Catalog,
    /// Its server's databases (read with a connection's own session only).
    pub databases: Option<Databases>,
    /// Its tabs and history from the last run.
    pub kept: Kept,
}

struct OpenSession {
    key: WorkspaceKey,
    workspace: Entity<Workspace>,
    _subscriptions: [Subscription; 4],
}

/// A session being connected.
struct OnItsWay {
    /// Tells its result from that of an earlier connect to the same place, cancelled since.
    id: u64,
    /// How long each of its steps that ended took ([`kagi_core::connection_steps`]).
    done: Vec<Duration>,
}

/// The workspace window's view.
pub struct Shell {
    profiles: Entity<Profiles>,
    /// In the order they were opened.
    sessions: Vec<OpenSession>,
    /// The front table's sidebar item last selected, so the sidebar follows only when another table comes to the front.
    followed: Option<String>,
    /// `None` for engines without that level.
    servers: HashMap<ConnectionId, Option<Databases>>,
    /// Sessions asked for that haven't opened yet, so opening an item twice connects once.
    connecting: HashMap<WorkspaceKey, OnItsWay>,
    /// The last connect asked for.
    last_attempt: u64,
    /// Why the last try of each session didn't open it.
    failed: HashMap<WorkspaceKey, String>,
    page: Page,
    /// The page was opened from Home, which closing it goes back to.
    over_home: bool,
    /// Connection forms left for another page with something typed, to go back to from the home page.
    left_forms: Vec<Entity<ConnectionDialog>>,
    /// The sessions closed in this run, whose tabs come back when they open again.
    closed: HashSet<WorkspaceKey>,
    recent_work: recent_work::RecentWork,
    /// Narrows the home page's connections.
    home_search: Entity<TextInput>,
    /// How tall those are unsearched, kept while a search shortens them so the centred page stays put.
    home_height: Rc<Cell<gpui::Pixels>>,
    /// The first start's connection URL.
    url: Entity<TextInput>,
    url_error: Option<&'static str>,
    /// The sidebar lists the open connections only.
    only_open: bool,
    front: Option<WorkspaceKey>,
    last_front: HashMap<ConnectionId, WorkspaceKey>,
    sides: Option<TabSplit>,
    side_sizes: Vec<f32>,
    /// The strip's tabs ([`NavId::Session`] ids) of every session, in order.
    tab_order: Vec<String>,
    /// The strip's tab in front when last brought in line, so closing it brings its neighbor forward.
    last_active: Option<String>,
    tree: Entity<Tree>,
    /// Whether each group is open, those the open-only filter hides included.
    group_open: HashMap<String, bool>,
    sidebar_hidden: bool,
    sidebar_slide: Option<sidebar_slide::Slide>,
    /// In percent, as last dragged; handed back to the panel group, which forgets them while the sidebar is hidden.
    sidebar_sizes: Vec<f32>,
    search: Entity<TextInput>,
    palette: Entity<CommandPalette>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    /// A window listing the saved connections; [`Self::add`] opens sessions in it.
    pub fn new(profiles: Entity<Profiles>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let palette = cx.new(|cx| {
            CommandPalette::new(window, cx)
                .empty_text("Nothing matches.")
                .fit_list(true)
                .max_per_group(PALETTE_GROUP_LIMIT)
        });
        let tree = sidebar::new_tree(cx);
        let search = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Search")
                .prefix_icon(IconName::Search)
                .xsmall()
        });
        let url = pages::new_url_input(window, cx);
        let home_search = pages::new_home_search(window, cx);
        let mut subscriptions = vec![
            cx.subscribe_in(
                &palette,
                window,
                |this, _, event: &CommandPaletteEvent, window, cx| {
                    if let CommandPaletteEvent::Run(id) = event {
                        this.run_command(id, window, cx);
                    }
                },
            ),
            cx.subscribe_in(&tree, window, |this, _, event: &TreeEvent, window, cx| {
                this.on_tree_event(event, window, cx);
            }),
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change(text) = event {
                    this.tree.update(cx, |tree, cx| tree.set_filter(text, cx));
                }
            }),
            cx.observe(&profiles, |this, _, cx| {
                this.sync_modes(cx);
                this.drop_forms_of_deleted(cx);
                this.rebuild_tree(cx);
            }),
            cx.observe_global::<crate::platform::updater::Updater>(|_, cx| cx.notify()),
            /*
             * The focused element went (the sidebar hidden with its tree
             * focused, a tab closed): the keys would reach nothing, Cmd+B
             * and the other shortcuts included, so the front tab takes it.
             */
            cx.on_focus_lost(window, |this, window, cx| this.restore_focus(window, cx)),
        ];
        /*
         * Focus moving between the sidebar and the tabs redraws the strip at
         * once, so its active tab's focused edge follows.
         */
        for handle in [
            gpui::Focusable::focus_handle(&tree, cx),
            gpui::Focusable::focus_handle(&search, cx),
        ] {
            subscriptions.push(cx.on_focus_in(&handle, window, |_, _, cx| cx.notify()));
            subscriptions.push(cx.on_focus_out(&handle, window, |_, _, _, cx| cx.notify()));
        }
        let mut shell = Self {
            profiles,
            sessions: Vec::new(),
            servers: HashMap::new(),
            connecting: HashMap::new(),
            last_attempt: 0,
            failed: HashMap::new(),
            page: Page::default(),
            left_forms: Vec::new(),
            closed: HashSet::new(),
            url,
            url_error: None,
            recent_work: recent_work::RecentWork::default(),
            home_search,
            home_height: Rc::default(),
            over_home: false,
            only_open: false,
            followed: None,
            front: None,
            last_front: HashMap::new(),
            sides: None,
            side_sizes: Vec::new(),
            tab_order: Vec::new(),
            last_active: None,
            tree,
            group_open: HashMap::new(),
            sidebar_hidden: false,
            sidebar_slide: None,
            sidebar_sizes: Vec::new(),
            search,
            palette,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        shell.rebuild_tree(cx);
        shell.read_recent_work(cx);
        /*
         * Something must hold focus for the shortcuts to reach the shell;
         * a session opened next takes it for its tab.
         */
        window.focus(&shell.focus_handle, cx);
        shell
    }

    /// Adds an opened session and brings it to the front; one already open comes to the front instead and the new one is dropped.
    pub fn add(&mut self, opened: Opened, window: &mut Window, cx: &mut Context<Self>) {
        let Opened {
            profile,
            database,
            session,
            catalog,
            databases,
            mut kept,
        } = opened;
        let key = WorkspaceKey {
            profile: profile.id.clone(),
            database,
        };
        self.connecting.remove(&key);
        self.failed.remove(&key);
        if self.workspace(&key).is_some() {
            self.set_front(key, window, cx);
            return;
        }
        /*
         * Another database's session that arrives after its connection was
         * closed is dropped, not let in to bring the connection back.
         */
        if key.database.is_some() && !self.servers.contains_key(&key.profile) {
            return;
        }
        if key.database.is_none() {
            self.servers.insert(key.profile.clone(), databases);
        }
        let profile = ConnectionProfile {
            database: key.database.clone().or(profile.database),
            ..profile
        };
        session.set_safe_mode(profile.engine, profile.safe_mode, cx);
        session.set_commit_mode(profile.engine, profile.commit);
        kept.reopened = self.closed.remove(&key);
        // Its tabs take focus as they open, which a page that stays keeps.
        let focused = window.focused(cx);
        let workspace = cx.new(|cx| Workspace::new(profile, session, &catalog, kept, window, cx));
        // The Compare tab picks among the open sessions, read when it asks.
        let shell = cx.entity().downgrade();
        workspace.update(cx, |workspace, _| {
            workspace.set_peers(Rc::new(move |cx: &App| {
                shell.upgrade().map_or_default(|shell| {
                    shell
                        .read(cx)
                        .sessions
                        .iter()
                        .map(|open| open.workspace.read(cx).compare_side())
                        .collect()
                })
            }));
        });
        let catalog_entity = workspace.read(cx).catalog().clone();
        let focus = workspace.read(cx).root_focus().clone();
        let focused_key = key.clone();
        let subscriptions = [
            cx.observe(&workspace, |this, _, cx| {
                this.sync_tabs(cx);
                cx.notify();
            }),
            cx.observe(&catalog_entity, |this, _, cx| this.rebuild_tree(cx)),
            // One shown from a sidebar menu or a dialog, over whichever page.
            cx.subscribe_in(&workspace, window, {
                let key = key.clone();
                move |this, _, _: &TabShown, window, cx| {
                    if !matches!(this.page, Page::Session) {
                        this.set_front(key.clone(), window, cx);
                    }
                }
            }),
            cx.on_focus_in(&focus, window, move |this, window, cx| {
                this.session_focused(&focused_key, window, cx);
            }),
        ];
        self.sessions.push(OpenSession {
            key: key.clone(),
            workspace,
            _subscriptions: subscriptions,
        });
        self.rebuild_tree(cx);
        if key.database.is_none() {
            self.tell_open_connections(cx);
            self.expand_connection(&key.profile, cx);
        }
        self.sync_tabs(cx);
        // One opening meanwhile leaves the form being typed in, or Settings, as it is.
        if matches!(self.page, Page::Form(_) | Page::Settings(_)) {
            self.forget_wanted_work(&key);
            self.mark_front(key, window, cx);
            if let Some(focused) = focused {
                window.focus(&focused, cx);
            }
        } else {
            self.set_front(key.clone(), window, cx);
            self.open_wanted_work(&key, window, cx);
        }
    }

    /// Whether connect `attempt` is still wanted.
    pub fn awaits(&self, attempt: u64) -> bool {
        self.connecting
            .values()
            .any(|on_its_way| on_its_way.id == attempt)
    }

    /// Connect `attempt` ended its next step, which `took` this long.
    pub fn connect_step_done(&mut self, attempt: u64, took: Duration, cx: &mut Context<Self>) {
        let on_its_way = self.connecting.values_mut().find(|it| it.id == attempt);
        if let Some(on_its_way) = on_its_way {
            on_its_way.done.push(took);
            cx.notify();
        }
    }

    /// Stops the spinner of a session that didn't open, and says `why` (none when its connection is gone): on its page, or in a toast when another page shows.
    pub fn connect_failed(
        &mut self,
        profile: &ConnectionId,
        database: Option<String>,
        why: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = WorkspaceKey {
            profile: profile.clone(),
            database,
        };
        self.connecting.remove(&key);
        if let Some(why) = why {
            if !matches!(&self.page, Page::Attempt(shown) if *shown == key) {
                let name = self.profile_name(&key.profile, cx);
                window.push_toast(
                    cx,
                    Toast::new(format!("Could not connect to \u{201c}{name}\u{201d}"))
                        .description(why.clone())
                        .variant(ToastVariant::Destructive),
                );
            }
            self.failed.insert(key.clone(), why);
        }
        if key.database.is_none() {
            self.tell_open_connections(cx);
            self.rebuild_tree(cx);
        }
        cx.notify();
        self.collapse(key, cx);
    }

    /// Closes `key`'s sidebar item, which has nothing to show.
    fn collapse(&self, key: WorkspaceKey, cx: &mut Context<Self>) {
        let id = match &key.database {
            Some(name) => NavId::Database {
                profile: key.profile,
                name: name.clone(),
            },
            None => NavId::Connection(key.profile),
        };
        self.tree
            .update(cx, |tree, cx| tree.set_expanded(&id.to_id(), false, cx));
    }

    fn workspace(&self, key: &WorkspaceKey) -> Option<&Entity<Workspace>> {
        self.sessions
            .iter()
            .find(|open| &open.key == key)
            .map(|open| &open.workspace)
    }

    /// The workspace in front.
    pub fn active_workspace(&self) -> Option<&Entity<Workspace>> {
        self.workspace(self.front.as_ref()?)
    }

    /// Brings the connection of profile `id` to the front, if it is open.
    pub fn activate_profile(
        &mut self,
        id: &ConnectionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Back to the session that was in front in it.
        let database = self
            .last_front
            .get(id)
            .and_then(|key| key.database.clone())
            .filter(|database| {
                self.workspace(&WorkspaceKey {
                    profile: id.clone(),
                    database: Some(database.clone()),
                })
                .is_some()
            });
        self.activate_session(id, database.as_deref(), window, cx)
    }

    /// Brings the session of profile `id` (on `database`, or its own) to the front, if it is open.
    pub fn activate_session(
        &mut self,
        id: &ConnectionId,
        database: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = WorkspaceKey {
            profile: id.clone(),
            database: database.map(str::to_owned),
        };
        let found = self.workspace(&key).is_some();
        if found {
            self.set_front(key, window, cx);
        }
        found
    }

    fn set_front(&mut self, key: WorkspaceKey, window: &mut Window, cx: &mut Context<Self>) {
        self.show_session(cx);
        self.mark_front(key, window, cx);
        if let Some(workspace) = self.active_workspace().cloned() {
            workspace.update(cx, |workspace, cx| workspace.focus(window, cx));
        }
    }

    /// Makes session `key` the front one, leaving focus where it is.
    fn mark_front(&mut self, key: WorkspaceKey, window: &mut Window, cx: &mut Context<Self>) {
        self.last_front.insert(key.profile.clone(), key.clone());
        let switched = self.front.as_ref().map(|front| &front.profile) != Some(&key.profile);
        self.front = Some(key);
        if switched {
            self.rebuild_tree(cx);
        }
        if let Some(workspace) = self.active_workspace() {
            // Names the window in the Dock, Mission Control and the Window menu.
            window.set_window_title(&workspace.read(cx).profile().name);
        }
        self.sync_tabs(cx);
        cx.notify();
    }

    /// Starts connecting profile `id`, as opening its sidebar item does.
    pub(crate) fn start_connecting(&mut self, id: &ConnectionId, cx: &mut Context<Self>) {
        self.request_connect(WorkspaceKey::primary(id.clone()), cx);
    }

    /// Whether profile `id` shows as connecting (its item spinning).
    #[cfg(test)]
    pub(crate) fn is_connecting(&self, id: &ConnectionId) -> bool {
        self.connecting.keys().any(|key| key.profile == *id)
    }

    fn request_connect(&mut self, key: WorkspaceKey, cx: &mut Context<Self>) {
        let again = matches!(&self.page, Page::Attempt(shown) if *shown == key);
        self.go_to(Page::Attempt(key.clone()), cx);
        if self.connecting.contains_key(&key) {
            return;
        }
        // Asked for on an attempt that failed and was left since.
        if !again {
            self.forget_wanted_work(&key);
        }
        self.last_attempt += 1;
        let attempt = self.last_attempt;
        self.connecting.insert(
            key.clone(),
            OnItsWay {
                id: attempt,
                done: Vec::new(),
            },
        );
        self.failed.remove(&key);
        if key.database.is_none() {
            self.tell_open_connections(cx);
            self.rebuild_tree(cx);
            self.expand_connection(&key.profile, cx);
        }
        cx.emit(ShellEvent::Connect {
            profile: key.profile,
            database: key.database,
            attempt,
        });
    }

    fn connected(&self) -> Vec<ConnectionId> {
        self.sessions
            .iter()
            .filter(|open| open.key.database.is_none())
            .map(|open| open.key.profile.clone())
            .collect()
    }

    /// Gives up on session `key`, still on its way.
    pub(super) fn cancel_attempt(&mut self, key: &WorkspaceKey, cx: &mut Context<Self>) {
        if self.connecting.remove(key).is_none() {
            return;
        }
        self.forget_wanted_work(key);
        if matches!(&self.page, Page::Attempt(shown) if shown == key) {
            self.page = self.page_under();
        }
        if key.database.is_none() {
            self.tell_open_connections(cx);
            self.rebuild_tree(cx);
        }
        self.collapse(key.clone(), cx);
        cx.notify();
    }

    /// Tells which connections are open now: connected ones, then those still connecting (by id), so a quit while one connects keeps it.
    pub(super) fn tell_open_connections(&self, cx: &mut Context<Self>) {
        let mut open = self.connected();
        let mut connecting: Vec<ConnectionId> = self
            .connecting
            .keys()
            .filter(|key| key.database.is_none() && !open.contains(&key.profile))
            .map(|key| key.profile.clone())
            .collect();
        connecting.sort_by(|a, b| a.0.cmp(&b.0));
        open.extend(connecting);
        cx.emit(ShellEvent::OpenConnections(open));
    }

    fn cycle(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let connected = self.connected();
        let count = connected.len();
        let Some(at) = self
            .front
            .as_ref()
            .and_then(|front| connected.iter().position(|id| *id == front.profile))
        else {
            return;
        };
        let next = if forward {
            (at + 1) % count
        } else {
            (at + count - 1) % count
        };
        self.activate_profile(&connected[next], window, cx);
    }

    /// Closes connection `id` and its sessions, asking first when they hold unapplied edits.
    pub(super) fn request_close(
        &mut self,
        id: ConnectionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = self
            .sessions
            .iter()
            .any(|open| open.key.profile == id && open.workspace.read(cx).has_pending_changes(cx));
        if !pending || !app_settings::confirm(cx).discard_edits {
            self.close(&id, window, cx);
            return;
        }
        let name = self.profile_name(&id, cx);
        let this = cx.weak_entity();
        confirm_discard(
            &format!("Disconnect \u{201c}{name}\u{201d}?"),
            "It has changes that were not applied or committed. Disconnecting discards them.",
            move |window, cx| {
                this.update(cx, |this, cx| this.close(&id, window, cx)).ok();
            },
            window,
            cx,
        );
    }

    /// Whether the window may close now; it asks first where a warning applies, and closes the window itself if told to.
    pub fn may_close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Unapplied edits first: that question says closing loses them.
        if !self.may_discard(
            "Close the window?",
            "Closing",
            |window, _| window.remove_window(),
            window,
            cx,
        ) {
            return false;
        }
        if self.sessions.is_empty() || !app_settings::confirm(cx).close_window {
            return true;
        }
        confirm::confirm(
            PromptLevel::Info,
            "Close the window?",
            "Its connections close, and Kagi quits.",
            "Close",
            |window, _| window.remove_window(),
            window,
            cx,
        );
        false
    }

    /// Whether the app may quit now; with unapplied edits or a form not saved it asks first, and goes on through `then` if told to.
    pub fn may_quit(
        &mut self,
        then: impl FnOnce(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.may_discard("Quit Kagi?", "Quitting", then, window, cx)
    }

    /// Asks with `title` (`doing` names the action), going on through `then`; only about what its warning is on for.
    fn may_discard(
        &self,
        title: &'static str,
        doing: &'static str,
        then: impl FnOnce(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let asks = app_settings::confirm(cx);
        let pending: HashSet<&ConnectionId> = self
            .sessions
            .iter()
            .filter(|open| asks.discard_edits && open.workspace.read(cx).has_pending_changes(cx))
            .map(|open| &open.key.profile)
            .collect();
        let edits = match pending.len() {
            0 => None,
            1 => Some("A connection has changes that were not applied or committed.".to_owned()),
            n => Some(format!(
                "{n} connections have changes that were not applied or committed."
            )),
        };
        let unsaved = if asks.discard_form {
            self.unsaved_forms(cx)
        } else {
            0
        };
        let forms = match unsaved {
            0 => None,
            1 => Some("A connection form is not saved.".to_owned()),
            n => Some(format!("{n} connection forms are not saved.")),
        };
        let lost: Vec<String> = edits.into_iter().chain(forms).collect();
        let what = match lost.len() {
            0 => return true,
            1 if pending.is_empty() && unsaved == 1 => "it",
            _ => "them",
        };
        confirm_discard(
            title,
            &format!("{} {doing} discards {what}.", lost.join(" ")),
            then,
            window,
            cx,
        );
        false
    }

    /// Whether connection `id` is open, and with unapplied changes, as deleting it asks.
    pub fn connected_state(&self, id: &ConnectionId, cx: &App) -> Connected {
        let mut sessions = self
            .sessions
            .iter()
            .filter(|open| open.key.profile == *id)
            .peekable();
        if sessions.peek().is_none() {
            Connected::No
        } else if sessions.any(|open| open.workspace.read(cx).has_pending_changes(cx)) {
            Connected::WithEdits
        } else {
            Connected::Yes
        }
    }

    /// Closes connection `id` and its sessions without asking.
    pub fn disconnect(&mut self, id: &ConnectionId, window: &mut Window, cx: &mut Context<Self>) {
        if self.servers.contains_key(id) {
            self.close(id, window, cx);
        }
    }

    fn close(&mut self, id: &ConnectionId, window: &mut Window, cx: &mut Context<Self>) {
        // Asked before the strip is brought in line, which may move it.
        let was_front = self
            .front
            .as_ref()
            .is_some_and(|front| front.profile == *id);
        let (closing, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.sessions)
            .into_iter()
            .partition(|open| open.key.profile == *id);
        self.sessions = kept;
        for open in closing {
            // Its tabs are kept as they are now, typing included.
            open.workspace.update(cx, Workspace::flush_tabs);
            self.closed.insert(open.key);
        }
        self.servers.remove(id);
        self.read_recent_work(cx);
        self.tell_open_connections(cx);
        self.last_front.remove(id);
        // Sessions still on their way are dropped when they arrive.
        self.connecting.retain(|key, _| key.profile != *id);
        self.failed.retain(|key, _| key.profile != *id);
        self.recent_work.forget(id);
        if matches!(&self.page, Page::Attempt(key) if key.profile == *id) {
            self.page = self.page_under();
        }
        let connection = NavId::Connection(id.clone()).to_id();
        self.tree
            .update(cx, |tree, cx| tree.set_expanded(&connection, false, cx));
        self.rebuild_tree(cx);
        self.sync_tabs(cx);
        if was_front {
            let next = self
                .tab_order
                .first()
                .and_then(|tab| match NavId::parse(tab) {
                    Some(NavId::Session { key, .. }) => Some(key),
                    _ => None,
                })
                .or_else(|| self.sessions.first().map(|open| open.key.clone()));
            if let Some(key) = next {
                self.set_front(key, window, cx);
            } else {
                self.front = None;
                self.rebuild_tree(cx);
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
        }
    }

    fn sync_modes(&self, cx: &App) {
        for open in &self.sessions {
            if let Some(profile) = self.profiles.read(cx).get(&open.key.profile) {
                let session = open.workspace.read(cx).session();
                session.set_safe_mode(profile.engine, profile.safe_mode, cx);
                session.set_commit_mode(profile.engine, profile.commit);
            }
        }
    }

    /// Closes the session `key` on another database of its server; the connection's own comes forward if it was in front.
    fn close_session(&mut self, key: &WorkspaceKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.sessions.iter().position(|open| open.key == *key) else {
            return;
        };
        let open = self.sessions.remove(at);
        open.workspace.update(cx, Workspace::flush_tabs);
        if self.last_front.get(&key.profile) == Some(key) {
            self.last_front.remove(&key.profile);
        }
        self.rebuild_tree(cx);
        self.sync_tabs(cx);
        if self.front.as_ref() == Some(key) {
            self.set_front(WorkspaceKey::primary(key.profile.clone()), window, cx);
        }
    }

    fn profile_name(&self, id: &ConnectionId, cx: &App) -> String {
        self.profile(id, cx).map_or_default(|p| p.name)
    }

    /// As last saved (so an edit made after connecting shows at once), else as connected with.
    fn profile(&self, id: &ConnectionId, cx: &App) -> Option<ConnectionProfile> {
        self.profiles.read(cx).get(id).cloned().or_else(|| {
            self.workspace(&WorkspaceKey::primary(id.clone()))
                .map(|workspace| workspace.read(cx).profile().clone())
        })
    }

    fn open_everything(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut commands = self
            .active_workspace()
            .map_or_default(|workspace| workspace.read(cx).palette_commands(cx));
        commands.extend(self.connection_commands(cx));
        commands.extend(Appearance::ALL.map(|appearance| {
            let command = Command::new(
                format!("{APPEARANCE_PREFIX}{}", appearance.key()),
                appearance.label(),
            )
            .group("Appearance")
            .keywords(["theme", "mode"]);
            match appearance_icon(appearance) {
                Some(icon) => command.icon(icon),
                None => command,
            }
        }));
        commands.push(
            Command::new(
                TOGGLE_SIDEBAR,
                if self.sidebar_hidden() {
                    "Show the sidebar"
                } else {
                    "Hide the sidebar"
                },
            )
            .group("App")
            .icon(IconName::PanelLeft),
        );
        if self.front_table_item(cx).is_some() {
            commands.push(
                Command::new(LOCATE_TABLE, "Show the front table in the sidebar")
                    .group("App")
                    .keywords(["locate", "reveal", "tree"])
                    .icon(IconName::LocateFixed),
            );
        }
        commands.push(
            Command::new(SETTINGS, "Settings\u{2026}")
                .group("App")
                .keywords(["preferences", "vim"])
                .icon(IconName::Settings),
        );
        commands.push(
            Command::new(CHECK_FOR_UPDATES, "Check for updates")
                .group("App")
                .keywords(["upgrade", "version", "new"]),
        );
        commands.push(
            Command::new(QUIT, "Quit Kagi")
                .group("App")
                .keywords(["exit", "close"]),
        );
        self.palette
            .update(cx, |palette, cx| palette.set_commands(commands, cx));
        CommandPalette::open(&self.palette, window, cx);
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let commands = self.connection_commands(cx);
        self.palette
            .update(cx, |palette, cx| palette.set_commands(commands, cx));
        CommandPalette::open(&self.palette, window, cx);
    }

    fn connection_commands(&self, cx: &App) -> Vec<Command> {
        let saved = self.profiles.read(cx).list();
        let is_open = |profile: &&ConnectionProfile| self.servers.contains_key(&profile.id);
        let (open, closed): (Vec<_>, Vec<_>) = saved.iter().partition(is_open);
        let command = |profile: &ConnectionProfile, group: &'static str, icon: IconName| {
            Command::new(
                format!("{CONNECTION_PREFIX}{}", profile.id.0),
                profile.name.clone(),
            )
            .group(group)
            .description(summary(profile, profile.short_address()))
            .keywords([profile.address()])
            .icon(icon)
        };
        let front = self.front.as_ref().map(|front| &front.profile);
        let beside: Vec<Command> = open
            .iter()
            .filter(|profile| Some(&profile.id) != front)
            .map(|profile| {
                Command::new(
                    format!("{}{}", sides::BESIDE_PREFIX, profile.id.0),
                    format!("Show {} beside", profile.name),
                )
                .group("Side by side")
                .keywords(["split", "two connections"])
                .icon(IconName::Columns2)
            })
            .chain(self.has_sides().then(|| {
                Command::new(sides::CLOSE_SIDES, "Close side by side")
                    .group("Side by side")
                    .icon(IconName::Columns2)
            }))
            .collect();
        open.into_iter()
            .map(|profile| command(profile, "Open", IconName::Check))
            .chain(beside)
            .chain(
                closed
                    .into_iter()
                    .map(|profile| command(profile, "Saved", IconName::Database)),
            )
            .chain([
                Command::new(SHOW_CONNECTIONS, "Home")
                    .group("Saved")
                    .description("What is unfinished, and your connections")
                    .icon(IconName::House),
                Command::new(NEW_CONNECTION, "New connection\u{2026}")
                    .group("Saved")
                    .icon(IconName::Plus),
                Command::new(NEW_GROUP, "New group\u{2026}")
                    .group("Saved")
                    .description("Connections join it when dragged onto it")
                    .icon(IconName::Folder),
                Command::new(IMPORT_CONNECTIONS, "Import connections\u{2026}")
                    .group("Saved")
                    .description("From TablePlus, DBeaver, a URL list or an export")
                    .icon(IconName::Upload),
                Command::new(EXPORT_CONNECTIONS, "Export connections\u{2026}")
                    .group("Saved")
                    .description("Every saved connection, without passwords")
                    .icon(IconName::Download),
            ])
            .collect()
    }

    fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = id.strip_prefix(APPEARANCE_PREFIX) {
            if let Some(appearance) = Appearance::from_key(key) {
                app_settings::change(|settings| settings.pick_appearance(appearance), window, cx);
            }
        } else if id == SETTINGS {
            window.dispatch_action(Box::new(OpenSettings), cx);
        } else if id == TOGGLE_SIDEBAR {
            self.toggle_sidebar(window, cx);
        } else if id == LOCATE_TABLE {
            self.locate_front_table(window, cx);
        } else if id == CHECK_FOR_UPDATES {
            window.dispatch_action(Box::new(crate::platform::updater::CheckForUpdates), cx);
        } else if id == QUIT {
            window.dispatch_action(Box::new(crate::windows::app_menu::Quit), cx);
        } else if id == NEW_CONNECTION {
            cx.emit(ShellEvent::NewConnection(NewFrom::Picker));
        } else if id == NEW_GROUP {
            cx.emit(ShellEvent::NewGroup(None));
        } else if id == SHOW_CONNECTIONS {
            self.show_home(window, cx);
        } else if id == IMPORT_CONNECTIONS {
            cx.emit(ShellEvent::ImportConnections);
        } else if id == EXPORT_CONNECTIONS {
            cx.emit(ShellEvent::ExportConnections);
        } else if id == sides::CLOSE_SIDES {
            self.toggle_sides(window, cx);
        } else if let Some(id) = id.strip_prefix(sides::BESIDE_PREFIX) {
            self.show_beside(&ConnectionId(id.to_owned()), window, cx);
        } else if let Some(id) = id.strip_prefix(CONNECTION_PREFIX) {
            self.open_connection(&ConnectionId(id.to_owned()), window, cx);
        } else if let Some(workspace) = self.active_workspace().cloned() {
            // The rest are the front session's own (tabs, tables).
            self.show_session(cx);
            workspace.update(cx, |workspace, cx| {
                workspace.run_palette_command(id, window, cx);
            });
        }
    }
}

impl Shell {
    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_hidden() {
            self.show_sidebar(window, cx);
        } else {
            self.hide_sidebar(true, cx);
        }
    }

    /// Shows the sidebar, going back from Settings if that has its place.
    pub(super) fn show_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_settings(window, cx);
        self.hide_sidebar(false, cx);
    }

    fn focus_sidebar_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sidebar(window, cx);
        window.focus(&gpui::Focusable::focus_handle(&self.search, cx), cx);
    }

    fn restore_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_workspace().cloned() {
            Some(workspace) if self.shows_session() => {
                workspace.update(cx, |workspace, cx| workspace.focus(window, cx));
            }
            _ => window.focus(&self.focus_handle, cx),
        }
    }

    /// Whether the sidebar is hidden, by the user or by Settings.
    pub(super) fn sidebar_hidden(&self) -> bool {
        self.sidebar_hidden || matches!(self.page, Page::Settings(_))
    }
}

/// "PostgreSQL · `address`", how a connection describes itself.
fn summary(profile: &ConnectionProfile, address: String) -> String {
    format!("{} \u{b7} {address}", profile.type_label())
}

fn confirm_discard(
    title: &str,
    description: &str,
    on_confirm: impl FnOnce(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    confirm::confirm(
        PromptLevel::Warning,
        title,
        description,
        "Discard and close",
        on_confirm,
        window,
        cx,
    );
}

impl EventEmitter<ShellEvent> for Shell {}

impl Shell {
    /// With a page over the front session, `root` takes the session's own commands, as the title bar's buttons do.
    fn keep_session_commands(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(front) = self
            .active_workspace()
            .filter(|_| !self.shows_session())
            .map(|front| front.read(cx))
        else {
            return root;
        };
        let (queries, in_transaction) = (front.takes_queries(), front.transaction_open());
        root.key_context(PAGE_KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &OpenDiagram, window, cx| {
                this.on_front(Workspace::open_diagram, window, cx);
            }))
            .when(in_transaction, |this| {
                this.on_action(cx.listener(|this, _: &Commit, window, cx| {
                    this.on_front(Workspace::commit, window, cx);
                }))
                .on_action(cx.listener(|this, _: &Rollback, window, cx| {
                    this.on_front(Workspace::rollback, window, cx);
                }))
            })
            .when(queries, |this| {
                this.on_action(cx.listener(|this, _: &NewQueryTab, window, cx| {
                    this.on_front(Workspace::new_query_tab, window, cx);
                }))
                .on_action(cx.listener(|this, _: &OpenFile, window, cx| {
                    this.on_front(Workspace::open_file, window, cx);
                }))
                .on_action(cx.listener(|this, _: &OpenHistory, window, cx| {
                    this.on_front(Workspace::open_history, window, cx);
                }))
                .on_action(cx.listener(
                    |this, _: &ToggleAssistant, window, cx| {
                        this.toggle_assistant(window, cx);
                    },
                ))
            })
    }
}

impl Shell {
    /// Settings, or the sidebar beside the front page, `sliding` how much of it shows on its way.
    fn render_body(
        &self,
        sliding: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let c = cx.theme().colors;
        if let Some(settings) = self.render_settings(cx) {
            return settings.into_any_element();
        }
        let main = div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_title_bar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_tab_area(window, cx)),
            );
        if let Some(shown) = sliding {
            self.render_slide(shown, main, window, cx)
                .into_any_element()
        } else if self.sidebar_hidden {
            main.into_any_element()
        } else {
            ResizablePanelGroup::horizontal("shell")
                .initial_sizes(&self.sidebar_sizes)
                .on_resize(cx.listener(|this, sizes: &[f32], _, cx| {
                    this.sidebar_sizes = sizes.to_vec();
                    // The pages lay out by the room it leaves.
                    cx.notify();
                }))
                .child(
                    ResizablePanel::new()
                        .default_size(SIDEBAR_SIZE)
                        .min_size(12.)
                        .max_size(50.)
                        .child(
                            div()
                                .size_full()
                                .flex()
                                .flex_col()
                                .bg(c.panel)
                                .child(self.render_sidebar_title(cx))
                                .child(div().flex_1().min_h_0().child(self.render_sidebar(cx))),
                        ),
                )
                .child(ResizablePanel::new().child(main))
                .into_any_element()
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sliding = self.follow_slide(window);
        let c = cx.theme().colors;
        div()
            .id("shell")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .map(|this| self.keep_session_commands(this, cx))
            .on_action(cx.listener(|this, _: &OpenConnection, window, cx| {
                this.open_palette(window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusSidebarSearch, window, cx| {
                this.focus_sidebar_search(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| {
                this.open_everything(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextConnection, window, cx| {
                this.cycle(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevConnection, window, cx| {
                this.cycle(false, window, cx);
            }))
            .on_action(cx.listener(|_, _: &NewConnection, _, cx| {
                cx.emit(ShellEvent::NewConnection(NewFrom::Picker));
            }))
            .on_action(cx.listener(|this, _: &ReloadSchema, window, cx| {
                this.refresh_all(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowHome, window, cx| {
                this.show_home(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                this.toggle_sidebar(window, cx);
            }))
            .when(self.can_show_sides(), |this| {
                this.on_action(cx.listener(|this, _: &ToggleSides, window, cx| {
                    this.toggle_sides(window, cx);
                }))
            })
            .when(self.has_sides(), |this| {
                this.on_action(cx.listener(|this, _: &FocusOtherPane, window, cx| {
                    this.focus_other_side(window, cx);
                }))
            })
            .on_action(cx.listener(|this, _: &CloseConnection, window, cx| {
                if let Some(front) = this.front.clone() {
                    this.request_close(front.profile, window, cx);
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(c.background)
            .text_color(c.foreground)
            .font_family(cx.theme().font_family.clone())
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_body(sliding, window, cx)),
            )
    }
}
