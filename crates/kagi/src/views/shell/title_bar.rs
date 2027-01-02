//! The workspace window's title bar: the front connection with its safe mode on the left; on the right Commit, Rollback, Update, Reload, the assistant, the "…" menu, then New query, Find and Settings.

use crate::state::keymap;
use gpui::{ClickEvent, Context, FontWeight, IntoElement, Pixels, Window, div, prelude::*, px};
use kagi_core::{ConnectionProfile, SafeMode};
use ui::{Badge, BadgeVariant, DropdownMenu, MenuItem, prelude::*};

use super::{
    Shell, ShellEvent,
    object_menu::on_shell,
    tabs::{front_button, title_button},
};
use crate::{
    assets::profile_icon,
    views::{settings::settings_button, workspace::Workspace},
};
use crate::{platform::updater, windows::window_options};

impl Shell {
    /// The sidebar's part of the title bar, on the sidebar's fill with no border, so the sidebar runs up to the window's top.
    pub(super) fn render_sidebar_title(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = cx.theme().colors;
        /*
         * A border in the sidebar's own fill keeps it as tall as the main
         * pane's part, so the search band and the tab strip line up.
         */
        div()
            .id("sidebar-title")
            .bg(c.panel)
            .border_b_1()
            .border_color(c.panel)
            .child(self.render_sidebar_buttons(cx))
    }

    pub(super) fn render_sidebar_buttons(&self, cx: &mut Context<Self>) -> TitleBar {
        TitleBar::new()
            .height(window_options::TITLE_BAR)
            .transparent()
            .controls(window_options::title_bar_controls(true))
            .pr_2()
            .when(!cfg!(target_os = "macos"), gpui::Styled::pl_2)
            .child(self.render_sidebar_actions(cx))
    }

    /// The main pane's part of the title bar (the whole window's while the sidebar is hidden).
    pub(super) fn render_title_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let front = self
            .front
            .as_ref()
            .and_then(|front| self.profile(&front.profile, cx));
        /*
         * Each control group occludes the bar: otherwise Windows takes a click on
         * it for the caption (the bar is a drag area), and everywhere a
         * double-click zooms the window and a press-and-move drags it.
         */
        let database = self.front_database(front.as_ref());
        let transaction = self.active_workspace().map_or_default(|workspace| {
            let workspace = workspace.read(cx);
            FrontTransaction {
                open: workspace.transaction_open(),
                manual: workspace.manual_commit(),
            }
        });
        let c = cx.theme().colors;
        let inset = self.slide_inset(window);
        let alone = self.sidebar_hidden() && inset.is_none();
        let bar = TitleBar::new()
            .height(window_options::TITLE_BAR)
            .transparent()
            .controls(if alone {
                ui::WindowControls::Auto
            } else {
                window_options::title_bar_controls(false)
            })
            .justify_between()
            .gap_2()
            .when(!alone, gpui::Styled::pl_2)
            .when_some(inset, gpui::Styled::pl)
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .when(alone, |start| {
                        start
                            .child(self.render_sidebar_actions(cx))
                            .child(div().h_4().mx_1().child(Separator::vertical()))
                    })
                    .child(connection_pill(front.as_ref(), database, transaction, cx))
                    .children(front.as_ref().map(|profile| safe_mode_menu(profile, cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(self.render_actions(cx))
                    .child(div().h_4().mx_1().child(Separator::vertical()))
                    .child(self.render_title_end(cx)),
            );
        div()
            .id("main-title")
            .bg(c.chrome)
            .border_b_1()
            .border_color(c.border)
            .child(bar)
    }

    fn render_sidebar_actions(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id("title-sidebar-actions")
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .child(
                Button::new("title-toggle-sidebar")
                    .icon(IconName::PanelLeft)
                    .ghost()
                    .xsmall()
                    .tooltip_keys(
                        if self.sidebar_hidden() {
                            "Show the sidebar"
                        } else {
                            "Hide the sidebar"
                        },
                        keymap::hint("toggle-sidebar", cx).unwrap_or_default(),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx))),
            )
            .child(
                div().debug_selector(|| "title-home".into()).child(
                    Button::new("title-home")
                        .icon(IconName::House)
                        .ghost()
                        .xsmall()
                        .tooltip_keys(
                            "Home: what is unfinished, and your connections",
                            keymap::hint("home", cx).unwrap_or_default(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.show_home(window, cx))),
                ),
            )
    }

    /// What acts on the front session, as icons: its transaction, Reload and the assistant, then a menu of the rest.
    fn render_actions(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let front = self.active_workspace().map(|workspace| workspace.read(cx));
        let queries = front.is_some_and(Workspace::takes_queries);
        let in_transaction = front.is_some_and(Workspace::transaction_open);
        div()
            .id("title-actions")
            .debug_selector(|| "title-actions".into())
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .when(in_transaction, |end| {
                end.child(
                    front_button(
                        "title-commit",
                        IconName::Check,
                        "Commit the open transaction",
                        "commit",
                        Workspace::commit,
                        cx,
                    )
                    .label("Commit"),
                )
                .child(
                    front_button(
                        "title-rollback",
                        IconName::Undo,
                        "Roll the open transaction back",
                        "rollback",
                        Workspace::rollback,
                        cx,
                    )
                    .label("Rollback"),
                )
                .child(div().h_4().mx_1().child(Separator::vertical()))
            })
            .children(updater::title_button(cx))
            .child(self.reload_button(cx))
            .child(
                title_button(
                    "title-assistant",
                    IconName::Sparkles,
                    "AI assistant",
                    "assistant",
                    cx,
                )
                .disabled(!queries)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_assistant(window, cx))),
            )
            .child(self.more_menu(cx))
    }

    /// What the front session opens now and then, by name, so the bar keeps to what is pressed all day.
    fn more_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let front = self.active_workspace().map(|workspace| workspace.read(cx));
        let open = front.is_some();
        let queries = front.is_some_and(Workspace::takes_queries);
        let can_split = front.is_some_and(Workspace::can_split);
        let split_label = front.map_or("Split the view", Workspace::split_label);
        let shell = cx.weak_entity();
        let item =
            |label: &'static str,
             icon: IconName,
             shortcut: &str,
             enabled: bool,
             action: fn(&mut Workspace, &mut Window, &mut Context<Workspace>)| {
                on_shell(label, icon, &shell, move |this, window, cx| {
                    this.on_front(action, window, cx);
                })
                .shortcut(keymap::hint(shortcut, cx).unwrap_or_default())
                .disabled(!enabled)
            };
        let trigger = Button::new("title-more")
            .icon(IconName::Ellipsis)
            .ghost()
            .xsmall()
            .tooltip("More: history, diagram, open a file, split")
            .disabled(!open);
        let menu = DropdownMenu::new("title-more-menu", trigger)
            .align(PopupAlign::End)
            .item(item(
                "History",
                IconName::Clock,
                "history",
                queries,
                Workspace::open_history,
            ))
            .item(item(
                "Diagram",
                IconName::Network,
                "diagram",
                open,
                Workspace::open_diagram,
            ))
            .item(item(
                "Open file\u{2026}",
                IconName::FolderOpen,
                "open-file",
                queries,
                Workspace::open_file,
            ))
            .item(item(
                split_label,
                IconName::Columns2,
                "split-view",
                can_split,
                Workspace::toggle_split,
            ));
        div().debug_selector(|| "title-more".into()).child(menu)
    }

    fn reload_button(&self, cx: &mut Context<Self>) -> Button {
        let front = self.active_workspace().map(|workspace| workspace.read(cx));
        let open = front.is_some();
        let table = front.is_some_and(Workspace::has_front_table);
        let loading = front.is_some_and(|workspace| {
            workspace.schema_loading() || workspace.front_table_loading(cx)
        });
        Button::new("title-reload")
            .icon(IconName::RefreshCw)
            .ghost()
            .xsmall()
            .disabled(!open)
            .loading(loading)
            .tooltip_keys(
                if table {
                    "Reload the table \u{b7} Shift-click refreshes everything"
                } else {
                    "Refresh the schema"
                },
                keymap::hint(
                    if table {
                        "reload-rows"
                    } else {
                        "reload-schema"
                    },
                    cx,
                )
                .unwrap_or_default(),
            )
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.reload_pressed(event.modifiers().shift, window, cx);
            }))
    }

    /// The bar's two main actions, then Settings: icons as the rest, so nothing on the bar is boxed.
    fn render_title_end(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let queries = self
            .active_workspace()
            .is_some_and(|workspace| workspace.read(cx).takes_queries());
        div()
            .id("title-end")
            .debug_selector(|| "title-end".into())
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .child(
                front_button(
                    "title-new-query",
                    IconName::Plus,
                    "New query tab",
                    "new-query",
                    Workspace::new_query_tab,
                    cx,
                )
                .disabled(!queries),
            )
            .child(
                title_button(
                    "title-find",
                    IconName::Search,
                    "Find tables, tabs, connections and commands",
                    "palette",
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_everything(window, cx))),
            )
            .child(settings_button(cx))
    }

    /// Refreshes the front session: its schema read again and its front table reloaded.
    pub(super) fn refresh_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(workspace) = self.active_workspace().cloned() {
            workspace.update(cx, |workspace, cx| workspace.refresh_all(window, cx));
        }
    }

    fn reload_pressed(&mut self, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.active_workspace().cloned() else {
            return;
        };
        let reloaded = !shift
            && workspace.update(cx, |workspace, cx| workspace.reload_front_table(window, cx));
        if !reloaded {
            self.refresh_all(window, cx);
        }
    }

    fn front_database(&self, front: Option<&ConnectionProfile>) -> Option<String> {
        self.front
            .as_ref()
            .and_then(|key| key.database.clone())
            .or_else(|| front.and_then(|profile| profile.database.clone()))
            .filter(|database| !database.is_empty())
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct FrontTransaction {
    open: bool,
    manual: bool,
}

const PILL_MAX_WIDTH: Pixels = px(360.);

fn connection_pill(
    profile: Option<&ConnectionProfile>,
    database: Option<String>,
    transaction: FrontTransaction,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let c = cx.theme().colors;
    let pill = div()
        .id("title-connection")
        .debug_selector(|| "title-connection".into())
        .occlude()
        .flex()
        .items_center()
        .gap_1()
        .min_w_0()
        .max_w(PILL_MAX_WIDTH)
        .h(Size::XSmall.control_height())
        .px_2()
        .radius(Radius::Md, cx)
        .text_xs()
        .cursor_pointer()
        .hover(|pill| pill.bg(c.ghost_hover))
        .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx)));
    let chevron = Icon::new(IconName::ChevronsUpDown)
        .xsmall()
        .color(c.muted_foreground);
    let Some(profile) = profile else {
        return pill
            .text_color(c.muted_foreground)
            .tooltip(Tooltip::with_keys(
                "Open a connection",
                keymap::hint("switch-connection", cx).unwrap_or_default(),
            ))
            .child(Icon::new(IconName::Database).xsmall())
            .child("No connection")
            .child(chevron);
    };
    pill.tooltip(Tooltip::with_keys(
        format!("{} \u{b7} switch connection", profile.endpoint()),
        keymap::hint("switch-connection", cx).unwrap_or_default(),
    ))
    .child(SvgImage::new(profile_icon(profile, cx), Size::XSmall.icon_size()).flex_none())
    .child(
        div()
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .text_color(c.foreground)
            .child(profile.name.clone()),
    )
    .children(database.map(|database| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .child(div().text_color(c.muted_foreground).child("/"))
            .child(div().text_color(c.foreground).child(database))
    }))
    .children(transaction_badge(transaction))
    .child(chevron)
}

fn transaction_badge(transaction: FrontTransaction) -> Option<Badge> {
    if transaction.open {
        Some(Badge::new("Uncommitted").icon(IconName::GitCommit))
    } else if transaction.manual {
        Some(
            Badge::new("Manual commit")
                .variant(BadgeVariant::Outline)
                .icon(IconName::GitCommit),
        )
    } else {
        None
    }
}

fn safe_mode_menu(profile: &ConnectionProfile, cx: &mut Context<Shell>) -> impl IntoElement {
    let current = profile.safe_mode;
    let label = match current {
        SafeMode::Off => None,
        SafeMode::Ask => Some("Asks first"),
        SafeMode::Approve => Some("Asks, then checks"),
        SafeMode::ReadOnly => Some("Read-only"),
    };
    let mut trigger = Button::new("title-safe-mode")
        .icon(if current == SafeMode::Off {
            IconName::LockOpen
        } else {
            IconName::Lock
        })
        .ghost()
        .xsmall()
        .tooltip(format!("Safe mode: {} \u{b7} change it", current.label()));
    if let Some(label) = label {
        trigger = trigger.label(label);
    }
    let shell = cx.weak_entity();
    let mut menu = DropdownMenu::new("title-safe-mode-menu", trigger).label("Safe mode");
    for mode in SafeMode::offered(current) {
        let (shell, id) = (shell.clone(), profile.id.clone());
        menu = menu.item(
            MenuItem::new(mode.label())
                .checked(mode == current)
                .disabled(mode == current)
                .on_select(move |_, cx| {
                    let id = id.clone();
                    shell
                        .update(cx, |_, cx| cx.emit(ShellEvent::SetSafeMode { id, mode }))
                        .ok();
                }),
        );
    }
    // The bar is a drag area: the menu takes its own clicks.
    div()
        .debug_selector(|| "title-safe-mode".into())
        .occlude()
        .child(menu)
}
