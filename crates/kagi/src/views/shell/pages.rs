//! What the window shows in place of the front session's tabs: the home page, the connection form, a connection on its way or that failed, and Settings.

use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Div, Entity, Focusable, FontWeight, IntoElement, KeyDownEvent,
    Pixels, SharedString, Window, canvas, div, prelude::*, px,
};
use kagi_core::{
    ConnectionId, ConnectionProfile, DATABASE_TYPES, DatabaseType, UrlDraft, connection_steps,
    duration_text, opened_ago,
};
use ui::{prelude::*, theme::LabelColor};

use super::{NewFrom, Shell, ShellEvent, confirm_discard, nav::WorkspaceKey};
use crate::{
    assets::{profile_icon, type_icon},
    state::{app_settings, last_session},
    views::{
        bottom_bar::bottom_bar,
        connection_color,
        connection_dialog::ConnectionDialog,
        connection_form::wide,
        engine_picker::{available, type_tile},
        settings::{CloseSettings, Section, SettingsView},
        tool_bar::tool_bar,
    },
};

/// What fills the window beside the sidebar.
#[derive(Default)]
pub(super) enum Page {
    /// The front session's tabs; with no session, the home page.
    #[default]
    Session,
    /// The home page, over the front session.
    Home,
    /// A connection being made or edited.
    Form(Entity<ConnectionDialog>),
    /// A session on its way, or why it didn't open.
    Attempt(WorkspaceKey),
    /// The preferences.
    Settings(Entity<SettingsView>),
}

/// The first start's page.
const FIRST_WIDTH: Pixels = px(640.);
/// The home page's one column, two cards wide.
const HOME_WIDTH: f32 = 720.;
/// The least a card takes; a window too narrow for two gets one a row.
const CARD_MIN: f32 = 280.;
/// The home page's inset, both sides.
const HOME_INSET: f32 = 48.;
const HOME_SEARCH_WIDTH: f32 = 240.;
/// A coloured connection's card: its hue over the card, and stronger under the pointer.
const CARD_TINT: f32 = 0.14;
const CARD_TINT_HOVER: f32 = 0.22;
const ATTEMPT_WIDTH: Pixels = px(460.);
const LOGO: Pixels = px(28.);
/// The types offered at once on a first start, by name.
const FIRST_TYPES: [&str; 6] = [
    "PostgreSQL",
    "MySQL",
    "SQLite",
    "MongoDB",
    "Redis",
    "Apache Kafka",
];
const FIRST_COLUMNS: u16 = 3;

/// The saved connection `dialog` edits.
fn edited(dialog: &Entity<ConnectionDialog>, cx: &App) -> Option<ConnectionId> {
    dialog.read(cx).form()?.read(cx).edits().cloned()
}

fn has_changes(dialog: &Entity<ConnectionDialog>, cx: &App) -> bool {
    dialog
        .read(cx)
        .form()
        .is_some_and(|form| form.read(cx).has_changes(cx))
}

/// An address that parses as a connection URL opens the form filled in from it.
pub(super) fn new_url_input(window: &mut Window, cx: &mut Context<Shell>) -> Entity<TextInput> {
    let input = cx.new(|cx| {
        TextInput::new(window, cx)
            .placeholder("postgres://user@host/database")
            .prefix_icon(IconName::Link)
            .small()
    });
    cx.subscribe(&input, |this, input, event: &InputEvent, cx| match event {
        InputEvent::Submit(_) => {
            let text = input.read(cx).text().to_string();
            match UrlDraft::parse(&text) {
                Ok(url) => cx.emit(ShellEvent::NewConnection(NewFrom::Url(Box::new(url)))),
                Err(reason) => {
                    this.url_error = Some(reason);
                    cx.notify();
                }
            }
        }
        InputEvent::Change(_) => {
            this.url_error = None;
            cx.notify();
        }
        InputEvent::Focus | InputEvent::Blur => {}
    })
    .detach();
    input
}

/// Enter opens the first connection found.
pub(super) fn new_home_search(window: &mut Window, cx: &mut Context<Shell>) -> Entity<TextInput> {
    let input = cx.new(|cx| {
        TextInput::new(window, cx)
            .placeholder("Search connections")
            .prefix_icon(IconName::Search)
            .small()
    });
    cx.subscribe_in(
        &input,
        window,
        |this, _, event: &InputEvent, window, cx| match event {
            // Nothing typed names no connection.
            InputEvent::Submit(text) if text.trim().is_empty() => {}
            InputEvent::Submit(_) => {
                let sections = this.home_sections(cx);
                if let Some(id) = sections.first().and_then(|(_, ids)| ids.first()) {
                    this.open_connection(id, window, cx);
                }
            }
            InputEvent::Change(_) => cx.notify(),
            InputEvent::Focus | InputEvent::Blur => {}
        },
    )
    .detach();
    input
}

impl Shell {
    /// Whether the front session's tabs show.
    pub(super) fn shows_session(&self) -> bool {
        matches!(self.page, Page::Session) && self.active_workspace().is_some()
    }

    /// The session whose attempt shows.
    #[cfg(test)]
    pub(super) fn page_attempt(&self) -> Option<&WorkspaceKey> {
        match &self.page {
            Page::Attempt(key) => Some(key),
            _ => None,
        }
    }

    /// Goes back to the front session's tabs.
    pub(super) fn show_session(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.page, Page::Session) {
            self.go_to(Page::Session, cx);
        }
    }

    /// Shows `page`. A connection form left with something typed waits on the home page.
    pub(super) fn go_to(&mut self, page: Page, cx: &mut Context<Self>) {
        match page {
            Page::Home => self.over_home = true,
            Page::Session => self.over_home = false,
            Page::Form(_) | Page::Attempt(_) | Page::Settings(_) => {}
        }
        if let Page::Form(form) = std::mem::replace(&mut self.page, page)
            && has_changes(&form, cx)
        {
            self.left_forms.push(form);
        }
        cx.notify();
    }

    /// What closing the page shown goes back to: Home where it was opened from there, else the session.
    pub(super) fn page_under(&mut self) -> Page {
        if self.over_home && !matches!(self.page, Page::Home) {
            return Page::Home;
        }
        self.over_home = false;
        Page::Session
    }

    /// How many connection forms hold something not saved, the one shown included.
    pub(super) fn unsaved_forms(&self, cx: &App) -> usize {
        let shown = matches!(&self.page, Page::Form(form) if has_changes(form, cx));
        self.left_forms.len() + usize::from(shown)
    }

    /// Goes back to the form left on connection `id`, if there is one; whether there was.
    pub fn resume_form(
        &mut self,
        id: &ConnectionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let shown = match &self.page {
            Page::Form(form) => Some(form),
            _ => None,
        };
        let form = self
            .left_forms
            .iter()
            .chain(shown)
            .find(|form| edited(form, cx).as_ref() == Some(id))
            .cloned();
        match form {
            Some(form) => {
                self.show_form(form, window, cx);
                true
            }
            None => false,
        }
    }

    /// Saving the form of a connection deleted meanwhile would bring it back.
    pub(super) fn drop_forms_of_deleted(&mut self, cx: &mut Context<Self>) {
        let profiles = self.profiles.read(cx);
        let gone = |form: &Entity<ConnectionDialog>| {
            edited(form, cx).is_some_and(|id| profiles.get(&id).is_none())
        };
        self.left_forms.retain(|form| !gone(form));
        if matches!(&self.page, Page::Form(form) if gone(form)) {
            self.page = self.page_under();
        }
    }

    pub(super) fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.home_search
            .update(cx, |search, cx| search.set_text("", cx));
        self.go_to(Page::Home, cx);
        self.read_recent_work(cx);
        window.focus(&self.focus_handle, cx);
    }

    /// Shows the connection form, focused.
    pub fn show_form(
        &mut self,
        form: Entity<ConnectionDialog>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        form.update(cx, |form, cx| form.focus(window, cx));
        self.left_forms.retain(|left| *left != form);
        if matches!(&self.page, Page::Form(shown) if *shown == form) {
            return;
        }
        self.go_to(Page::Form(form), cx);
    }

    /// Closes the connection form, asking first where what was typed would be lost.
    pub fn give_up_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Page::Form(form) = &self.page else {
            return;
        };
        if !has_changes(form, cx) || !app_settings::confirm(cx).discard_form {
            self.leave_page(window, cx);
            return;
        }
        let (this, asked) = (cx.weak_entity(), form.clone());
        confirm_discard(
            "Close the connection form?",
            "It is not saved. Closing discards what you typed.",
            move |window, cx| {
                this.update(cx, |this, cx| {
                    if matches!(&this.page, Page::Form(form) if *form == asked) {
                        this.leave_page(window, cx);
                    }
                })
                .ok();
            },
            window,
            cx,
        );
    }

    /// Leaves the connection form, its connection saved.
    pub fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Form(_)) {
            self.leave_page(window, cx);
        }
    }

    /// Shows Settings, on `section` if one is given.
    pub fn show_settings(
        &mut self,
        section: Option<Section>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.page, Page::Settings(_)) {
            let settings = cx.new(|cx| SettingsView::new(window, cx));
            self.go_to(Page::Settings(settings), cx);
        }
        if let Page::Settings(view) = &self.page {
            let handle = view.focus_handle(cx);
            window.focus(&handle, cx);
            if let Some(section) = section {
                view.update(cx, |view, cx| view.show(section, cx));
            }
        }
        cx.notify();
    }

    /// Closes the page over the front session, or over the home page; whether there was one. A form not saved asks first.
    pub fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let closes = match &self.page {
            Page::Session => false,
            Page::Home => self.active_workspace().is_some(),
            Page::Form(_) => {
                self.give_up_form(window, cx);
                return true;
            }
            Page::Attempt(_) | Page::Settings(_) => true,
        };
        if closes {
            self.leave_page(window, cx);
        }
        closes
    }

    /// Shows the first saved connection on its way, or `why` it failed, for a snapshot.
    #[cfg(feature = "snapshot")]
    pub fn preview_attempt(
        &mut self,
        why: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.profiles.read(cx).list().first().map(|p| p.id.clone()) else {
            return;
        };
        self.start_connecting(&id, cx);
        match why {
            // Once the tree has said its item opened, as a real failure comes later.
            Some(why) => {
                let why = Some(why.to_owned());
                cx.defer_in(window, move |this, window, cx| {
                    this.connect_failed(&id, None, why, window, cx);
                });
            }
            None => self.connect_step_done(self.last_attempt, Duration::from_millis(48), cx),
        }
    }

    fn leave_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = self.page_under();
        self.restore_focus(window, cx);
        cx.notify();
    }

    /// The page in place of the tabs, if one shows.
    pub(super) fn render_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = match &self.page {
            Page::Session if self.active_workspace().is_some() => return None,
            Page::Session | Page::Home => self.render_home(window, cx),
            Page::Form(form) => self.render_form(form, window, cx),
            Page::Attempt(key) => self.render_attempt(key, window, cx),
            // In place of the whole window (see `render_settings`).
            Page::Settings(_) => return None,
        };
        // Over an empty bottom bar so the sidebar footer's divider still runs the full width.
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().child(page))
                .child(bottom_bar(cx))
                .into_any_element(),
        )
    }

    /// Settings, which fills the window, the sidebar's place too.
    pub(super) fn render_settings(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let Page::Settings(view) = &self.page else {
            return None;
        };
        Some(
            div()
                .size_full()
                .on_action(cx.listener(|this, _: &CloseSettings, window, cx| {
                    this.close_page(window, cx);
                }))
                .child(view.clone()),
        )
    }

    /// Goes back from Settings, if it shows.
    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Settings(_)) {
            self.leave_page(window, cx);
        }
    }

    fn render_form(
        &self,
        form: &Entity<ConnectionDialog>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = self.page_width(window);
        let width = form.update(cx, |form, cx| form.fit(page, cx));
        let title = form.read(cx).title(cx);
        let c = cx.theme().colors;
        let filling = form.read(cx).form().is_some();
        div()
            .id("connection-page")
            .debug_selector(|| "connection-page".into())
            .size_full()
            .flex()
            .flex_col()
            // After the form's own keys: Escape in a menu closes the menu.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    this.give_up_form(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(page_header(title, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .justify_center()
                    .items_center()
                    .p_4()
                    .child(
                        div()
                            .debug_selector(|| "connection-card".into())
                            .w_full()
                            .when_some(width, gpui::Styled::max_w)
                            .max_h_full()
                            .flex()
                            .flex_col()
                            .map(|this| {
                                if filling {
                                    // As tall as its fields, its buttons right under them.
                                    this.p_4()
                                        .radius(Radius::Xl, cx)
                                        .border_1()
                                        .border_color(c.border)
                                        .bg(c.card)
                                } else {
                                    this.h_full()
                                }
                            })
                            .child(form.clone()),
                    ),
            )
            .into_any_element()
    }

    fn render_home(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let content = if self.profiles.read(cx).list().is_empty() {
            div()
                .w_full()
                .max_w(FIRST_WIDTH)
                .child(self.render_first(cx))
        } else {
            self.render_connections(window, cx)
        };
        div()
            .id("home")
            .debug_selector(|| "home".into())
            .size_full()
            .overflow_y_scroll()
            .px_6()
            .py_8()
            .flex()
            .flex_col()
            .items_center()
            // In the middle; one taller than the page starts at its top and scrolls.
            .child(content.flex_none().my_auto())
            .into_any_element()
    }

    /// Nothing saved yet: a URL, a type, or another app's connections.
    fn render_first(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = cx.theme().colors;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(heading("Connect your first database"))
            .child(
                div()
                    .text_sm()
                    .text_color(c.muted_foreground)
                    .child("Paste its URL and press Enter, or pick a type."),
            )
            .children(self.render_left_forms(cx))
            .child(self.render_start(cx))
    }

    /// A URL box, the types picked most, every type, and another app's connections.
    fn render_start(&self, cx: &mut Context<Self>) -> Div {
        let tiles = FIRST_TYPES
            .iter()
            .filter_map(|name| DATABASE_TYPES.iter().find(|t| t.name == *name));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(Field::new(self.url.clone()).error(self.url_error))
            .child(
                div()
                    .grid()
                    .grid_cols(FIRST_COLUMNS)
                    .gap_2()
                    .children(tiles.map(|database| first_tile(database, cx))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("all-types")
                            .label(format!("All {} types", DATABASE_TYPES.len()))
                            .icon(IconName::LayoutGrid)
                            .outline()
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(ShellEvent::NewConnection(NewFrom::Picker));
                            })),
                    )
                    .child(
                        Button::new("first-import-connections")
                            .label("Import connections")
                            .icon(IconName::Upload)
                            .outline()
                            .tooltip("From another app, or a file Kagi exported")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(ShellEvent::ImportConnections);
                            })),
                    ),
            )
    }

    fn render_left_forms(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = self.left_forms.iter().filter_map(|left| {
            let form = left.read(cx).form()?.read(cx);
            let (icon, title) = (type_icon(form.database_type(), cx), form.title());
            let left = left.clone();
            let card = HomeCard {
                id: format!("home-form-{}", left.entity_id()).into(),
                icon,
                name: title,
                detail: "Not saved".into(),
                ..HomeCard::default()
            };
            Some(card.render(
                move |this, window, cx| this.show_form(left.clone(), window, cx),
                cx,
            ))
        });
        rows.collect()
    }

    /// Sessions with changes not saved, then forms left half filled.
    fn render_unfinished(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut unfinished: Vec<_> = self
            .sessions
            .iter()
            .filter_map(|open| {
                if !open.workspace.read(cx).has_pending_changes(cx) {
                    return None;
                }
                let key = open.key.clone();
                let profile = self.profile(&key.profile, cx)?;
                let card = HomeCard {
                    id: format!("home-changes-{}", key.scope()).into(),
                    icon: profile_icon(&profile, cx),
                    name: profile.name.clone().into(),
                    detail: "Changes not applied or committed".into(),
                    ..HomeCard::default()
                };
                Some(card.render(
                    move |this, window, cx| {
                        this.activate_session(&key.profile, key.database.as_deref(), window, cx);
                    },
                    cx,
                ))
            })
            .collect();
        unfinished.extend(self.render_left_forms(cx));
        unfinished
    }

    /// The connections the search finds by group, those in none last, the ones opened lately first in each.
    fn home_sections(&self, cx: &App) -> Vec<(SharedString, Vec<ConnectionId>)> {
        let search = self.home_search.read(cx).text();
        let opened = last_session::recent(cx);
        let saved = self.profiles.read(cx);
        let within = |group: Option<&str>| -> Vec<ConnectionId> {
            let mut found: Vec<_> = saved
                .list()
                .iter()
                .filter(|p| p.group.as_deref() == group && p.matches(search))
                .map(|p| p.id.clone())
                .collect();
            // The recent ones come newest first; the others keep their order after them.
            found.sort_by_key(|id| {
                let place = opened.iter().position(|recent| recent.id == *id);
                place.unwrap_or(usize::MAX)
            });
            found
        };
        let ungrouped = if saved.groups().is_empty() {
            ""
        } else {
            "No group"
        };
        saved
            .groups()
            .iter()
            .map(|name| (name.clone().into(), within(Some(name))))
            .chain([(ungrouped.into(), within(None))])
            .filter(|(_, ids)| !ids.is_empty())
            .collect()
    }

    /// Starting a new connection, then what was left unfinished, the saved ones by group and the queries run lately.
    fn render_connections(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let room = self.page_width(window) - wide(HOME_INSET);
        let columns = if room < wide(CARD_MIN) * 2. { 1 } else { 2 };
        let unfinished = self.render_unfinished(cx);
        let now = last_session::now();
        let opened = last_session::recent(cx);
        let ago = |id: &ConnectionId| {
            let recent = opened.iter().find(|recent| recent.id == *id)?;
            Some(opened_ago(now.saturating_sub(recent.opened_at)).into())
        };
        let groups: Vec<_> = self
            .home_sections(cx)
            .into_iter()
            .map(|(title, ids)| {
                let cards = ids
                    .into_iter()
                    .filter_map(|id| self.connection_card(id, &ago, cx))
                    .collect();
                home_group(title, cards, columns)
            })
            .collect();
        let section = |title: Div| div().flex().flex_col().gap_5().child(title);
        div()
            .w_full()
            .max_w(wide(HOME_WIDTH))
            .flex()
            .flex_col()
            .gap_10()
            .child(
                section(heading("New connection"))
                    .debug_selector(|| "home-start".into())
                    .child(self.render_start(cx)),
            )
            .when(!unfinished.is_empty(), |this| {
                let cards = home_group("".into(), unfinished, columns);
                this.child(section(heading("Not finished")).child(cards))
            })
            .child(section(self.render_home_search(cx)).child(self.render_found(groups, cx)))
            .children(self.render_recent_queries(cx))
    }

    /// The connections' heading with their search beside it; Escape empties it.
    fn render_home_search(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(heading("Connections"))
            .child(
                div()
                    .debug_selector(|| "home-search".into())
                    .w(wide(HOME_SEARCH_WIDTH))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        let searching = !this.home_search.read(cx).text().is_empty();
                        if event.keystroke.key == "escape" && searching {
                            this.home_search
                                .update(cx, |search, cx| search.set_text("", cx));
                            cx.notify();
                            cx.stop_propagation();
                        }
                    }))
                    .child(self.home_search.clone()),
            )
    }

    /// The `groups` the search leaves, as tall as all of them.
    fn render_found(&self, groups: Vec<Div>, cx: &App) -> Div {
        let searching = !self.home_search.read(cx).text().is_empty();
        let height = self.home_height.clone();
        div()
            .relative()
            .flex()
            .flex_col()
            .gap_5()
            .map(|this| {
                if searching {
                    this.min_h(height.get())
                } else {
                    let measure = canvas(
                        move |bounds, _, _| height.set(bounds.size.height),
                        |_, (), _, _| {},
                    );
                    this.child(measure.absolute().size_full())
                }
            })
            .when(groups.is_empty(), |this| {
                this.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().colors.muted_foreground)
                        .child("No connection matches."),
                )
            })
            .children(groups)
    }

    /// The room beside the sidebar, or what shows of it on its way.
    fn page_width(&self, window: &Window) -> Pixels {
        window.viewport_size().width * (1. - self.sidebar_share() * self.sidebar_shown())
    }

    fn connection_card(
        &self,
        id: ConnectionId,
        ago: &impl Fn(&ConnectionId) -> Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let profile = self.profiles.read(cx).get(&id)?;
        let card = HomeCard {
            id: format!("home-connection-{}", id.0).into(),
            icon: profile_icon(profile, cx),
            name: profile.name.clone().into(),
            detail: profile.endpoint().into(),
            kind: Some(profile.type_label().into()),
            when: ago(&id),
            is_open: self.servers.contains_key(&id),
            color: profile.color.map(connection_color::label),
        };
        Some(card.render(
            move |this, window, cx| this.open_connection(&id, window, cx),
            cx,
        ))
    }

    /// Brings connection `id` forward, or connects it.
    pub(super) fn open_connection(
        &mut self,
        id: &ConnectionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.activate_profile(id, window, cx) {
            self.request_connect(WorkspaceKey::primary(id.clone()), cx);
        }
    }

    fn render_attempt(
        &self,
        key: &WorkspaceKey,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(profile) = self.profile(&key.profile, cx) else {
            return self.render_home(window, cx);
        };
        let name = key.name(&profile);
        let failed = self.failed.get(key).cloned();
        if failed.is_none() && !self.connecting.contains_key(key) {
            return self.render_home(window, cx);
        }
        let title = if failed.is_some() {
            format!("Could not open {name}")
        } else {
            format!("Opening {name}")
        };
        let body = match failed {
            Some(why) => Self::render_failed(key, why, cx).into_any_element(),
            None => self.render_steps(key, &profile, cx).into_any_element(),
        };
        div()
            .debug_selector(|| "connecting-page".into())
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px_6()
            .child(
                div()
                    .w_full()
                    .max_w(ATTEMPT_WIDTH)
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(SvgImage::new(profile_icon(&profile, cx), LOGO).flex_none())
                            .child(heading(title)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_mono(cx)
                            .text_color(cx.theme().colors.muted_foreground)
                            .child(profile.endpoint()),
                    )
                    .child(body),
            )
            .into_any_element()
    }

    fn render_steps(
        &self,
        key: &WorkspaceKey,
        profile: &ConnectionProfile,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let done = self.connecting.get(key).map_or(&[][..], |it| &it.done);
        let steps = connection_steps(profile)
            .into_iter()
            .enumerate()
            .map(|(ix, label)| step(label.into(), Progress::of(ix, done), cx));
        let cancelled = key.clone();
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_3()
            .child(div().w_full().children(steps))
            .child(
                div().debug_selector(|| "cancel-connect".into()).child(
                    Button::new("cancel-connect")
                        .label("Cancel")
                        .outline()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.cancel_attempt(&cancelled, cx);
                            this.restore_focus(window, cx);
                        })),
                ),
            )
    }

    fn render_failed(
        key: &WorkspaceKey,
        why: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (again, edited) = (key.clone(), key.profile.clone());
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                Alert::new()
                    .destructive()
                    .icon(IconName::CircleX)
                    // The server's or driver's own words.
                    .child(div().font_mono(cx).child(why)),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("try-again")
                            .label("Try again")
                            .icon(IconName::RefreshCw)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.request_connect(again.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new("edit-failed")
                            .label("Edit connection")
                            .icon(IconName::Pencil)
                            .outline()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ShellEvent::EditConnection(edited.clone()));
                            })),
                    ),
            )
    }
}

#[derive(Clone, Copy)]
enum Progress {
    Waiting,
    Running,
    Done(Duration),
}

impl Progress {
    /// Where step `ix` stands once the first ones, `done`, ended.
    fn of(ix: usize, done: &[Duration]) -> Self {
        match done.get(ix) {
            Some(took) => Self::Done(*took),
            None if ix == done.len() => Self::Running,
            None => Self::Waiting,
        }
    }
}

fn step(label: SharedString, progress: Progress, cx: &App) -> impl IntoElement {
    let c = cx.theme().colors;
    let size = Size::Small;
    let (mark, took) = match progress {
        Progress::Waiting => (div().into_any_element(), None),
        Progress::Running => (Spinner::new().xsmall().into_any_element(), None),
        Progress::Done(took) => (
            Icon::new(IconName::Check)
                .xsmall()
                .color(c.primary)
                .into_any_element(),
            Some(duration_text(took)),
        ),
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .h(size.control_height())
        .border_b_1()
        .border_color(c.border_variant)
        .text_size(size.text_size())
        .when(!matches!(progress, Progress::Running), |this| {
            this.text_color(c.muted_foreground)
        })
        .child(div().w(px(16.)).flex().justify_center().child(mark))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .children(took)
}

fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

/// A page's own bar: what it is, and the button that closes it.
fn page_header(title: SharedString, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    tool_bar("page-header", cx)
        .justify_between()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div().debug_selector(|| "close-page".into()).child(
                Button::new("close-page")
                    .icon(IconName::WindowClose)
                    .ghost()
                    .tooltip("Close")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_page(window, cx);
                    })),
            ),
        )
}

fn first_tile(
    database: &'static DatabaseType,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    type_tile(database, false, Size::Small, cx).when(available(database), |this| {
        this.on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(ShellEvent::NewConnection(NewFrom::Type(database)));
        }))
    })
}

/// `cards` under their `title`, if it has one.
fn home_group(title: SharedString, cards: Vec<AnyElement>, columns: usize) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .when(!title.is_empty(), |this| {
            this.child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
        })
        .child(
            div()
                .grid()
                .grid_cols(u16::try_from(columns).unwrap_or(1))
                .gap_3()
                .children(cards),
        )
}

/// Something to open from the home page.
#[derive(Default)]
struct HomeCard {
    id: SharedString,
    icon: SharedString,
    name: SharedString,
    detail: SharedString,
    /// A connection's database type; its detail is then its address.
    kind: Option<SharedString>,
    when: Option<SharedString>,
    is_open: bool,
    /// The connection's own.
    color: Option<LabelColor>,
}

impl HomeCard {
    fn render(
        self,
        open: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let c = cx.theme().colors;
        let selector = format!("home-card-{}", self.name);
        let hue = self.color.map(|color| cx.theme().labels.get(color));
        let (fill, hovered, border) = match hue {
            Some(hue) => (
                c.card.blend(hue.opacity(CARD_TINT)),
                c.card.blend(hue.opacity(CARD_TINT_HOVER)),
                c.border.blend(hue.opacity(CARD_TINT_HOVER)),
            ),
            None => (c.card, c.element_hover, c.border),
        };
        div()
            .id(self.id)
            .debug_selector(move || selector)
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .radius(Radius::Xl, cx)
            .border_1()
            .border_color(border)
            .bg(fill)
            .cursor_pointer()
            .hover(|this| this.bg(hovered))
            .on_click(cx.listener(move |this, _, window, cx| open(this, window, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(SvgImage::new(self.icon, LOGO).flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(div().min_w_0().truncate().child(self.name))
                                    .when(self.is_open, |this| {
                                        this.child(
                                            div()
                                                .flex_none()
                                                .size(px(6.))
                                                .radius(Radius::Full, cx)
                                                .bg(cx.theme().labels.get(LabelColor::Green)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(c.muted_foreground)
                                    .when(self.kind.is_some(), |this| this.font_mono(cx))
                                    .child(self.detail),
                            ),
                    ),
            )
            .children(self.kind.map(|kind| {
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .text_color(c.muted_foreground)
                    .child(div().min_w_0().truncate().child(kind))
                    .children(self.when.map(|when| div().flex_none().child(when)))
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_first_type_is_one_the_picker_lists() {
        for name in FIRST_TYPES {
            assert!(DATABASE_TYPES.iter().any(|t| t.name == name), "{name}");
        }
    }
}
