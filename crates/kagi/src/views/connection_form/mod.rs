//! The connection form: create or edit a profile for one engine, test it, save it.

use gpui::{
    App, Context, Entity, EventEmitter, Focusable, PathPromptOptions, Pixels, SharedString,
    Subscription, Task, Window, prelude::*, px,
};
use std::time::{Duration, Instant};

use kagi_core::{
    CommitMode, ConnectionColor, ConnectionId, ConnectionProfile, DatabaseType, DraftErrors,
    DraftField, Engine, EngineForm, FormSection, Planner, ProfileDraft, SafeMode, TlsMode,
    UrlDraft, database_type_of, service_of, store_defaults, type_label,
};
use ui::prelude::*;

use self::{session::SessionInputs, ssh::SshInputs, tls::TlsInputs};

mod render;
mod route;
mod session;
mod snap_hint;
mod ssh;
mod tls;

const LABEL_WIDTH: f32 = 84.;
const PORT_WIDTH: f32 = 64.;
const PORT_LABEL_WIDTH: f32 = 40.;
/// Gap `Field` puts between a side label and its control.
const FIELD_LABEL_GAP: f32 = 16.;
/// A column's narrowest: two that don't fit side by side stack.
const COLUMN_MIN_WIDTH: f32 = 380.;
/// With every section shown, its widest: more is no use to a field.
const COLUMN_MAX_WIDTH: f32 = 560.;
const COLUMN_GAP: f32 = 24.;
/// What the page and the card keep around the columns.
const PAGE_INSET: f32 = 64.;

/// `design` pixels at the UI's size, as the text beside it grows with it.
pub(super) fn wide(design: f32) -> Pixels {
    px(design * ui::theme::ui_scale())
}

/// What the form asks its owner to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionFormEvent {
    /// The profile is valid; store it.
    Saved {
        /// The profile; an edited one keeps its id.
        profile: Box<ConnectionProfile>,
        /// A newly typed password; `None` keeps the saved one.
        password: Option<String>,
        /// A newly typed Schema Registry secret; `None` keeps the saved one.
        registry_secret: Option<String>,
    },
    /// The user gave up.
    Cancelled,
    /// Go back to choosing the engine.
    Back,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TestState {
    Idle,
    Running,
    Passed {
        version: Option<String>,
        took: Duration,
    },
    Failed(SharedString),
}

struct Inputs {
    url: Entity<TextInput>,
    name: Entity<TextInput>,
    group: Entity<TextInput>,
    host: Entity<TextInput>,
    port: Entity<TextInput>,
    database: Entity<TextInput>,
    username: Entity<TextInput>,
    password: Entity<TextInput>,
    region: Entity<TextInput>,
    nats_credentials: Entity<TextInput>,
    nats_domain: Entity<TextInput>,
    kafka_registry: Entity<TextInput>,
    kafka_registry_user: Entity<TextInput>,
    kafka_registry_secret: Entity<TextInput>,
}

/// A form for a new or existing connection profile.
#[allow(clippy::struct_excessive_bools)] // Independent switches of the form.
pub struct ConnectionForm {
    engine: Engine,
    /// The database type picked when it isn't the engine's own (`CockroachDB` over PostgreSQL).
    service: Option<&'static DatabaseType>,
    /// `None` for a new one.
    editing: Option<ConnectionId>,
    /// The fields as the form opened, to tell whether anything changed since.
    opened_as: Option<ProfileDraft>,
    /// Used by Test when the password field is left blank.
    saved_password: Option<String>,
    saved_registry_secret: Option<String>,
    inputs: Inputs,
    ssh: SshInputs,
    session: SessionInputs,
    use_ssh: bool,
    tls: TlsInputs,
    tls_mode: TlsMode,
    section: FormSection,
    /// Every section side by side instead of a tab each, where the page is wide enough.
    all_sections: bool,
    color: Option<ConnectionColor>,
    /// Until chosen (or saved), the color suggests it.
    safe_mode: Option<SafeMode>,
    commit: CommitMode,
    groups: Vec<String>,
    /// MongoDB: the host is a DNS seed list, so there is no port.
    srv: bool,
    /// Object storage: buckets are paths on the endpoint.
    path_style: bool,
    errors: DraftErrors,
    url_error: Option<SharedString>,
    test: TestState,
    /// The running test; replacing or dropping it cancels the old one.
    test_task: Option<Task<()>>,
    can_go_back: bool,
    snap: snap_hint::SnapPermissions,
    _subscriptions: Vec<Subscription>,
}

impl Inputs {
    fn new(engine: Engine, window: &mut Window, cx: &mut Context<ConnectionForm>) -> Self {
        // A broker's filters and a NATS server's subjects go a line each.
        let database = cx.new(|cx| {
            let input = TextInput::new(window, cx)
                .placeholder(EngineForm(engine).database_placeholder())
                .small();
            if EngineForm(engine).database_takes_lines() {
                input.multi_line(3)
            } else {
                input
            }
        });
        let mut input = |placeholder: &'static str| {
            cx.new(|cx| TextInput::new(window, cx).placeholder(placeholder).small())
        };
        let region = input("e.g. us-east-1");
        let nats_credentials = input("Optional .creds file");
        let nats_domain = input("JetStream's own, or e.g. hub");
        let kafka_registry = input("Optional, e.g. http://localhost:8081");
        let kafka_registry_user = input("Optional; the connection's user if blank");
        Self {
            url: input(EngineForm(engine).url_example()),
            name: input("Optional"),
            group: input("None"),
            host: input(""),
            port: input(""),
            database,
            username: input(""),
            password: cx.new(|cx| {
                TextInput::new(window, cx)
                    .placeholder(EngineForm(engine).password_placeholder())
                    .masked(true)
                    .revealable(true)
                    .small()
            }),
            region,
            nats_credentials,
            nats_domain,
            kafka_registry,
            kafka_registry_user,
            kafka_registry_secret: cx.new(|cx| {
                TextInput::new(window, cx)
                    .placeholder("With its own key")
                    .masked(true)
                    .small()
            }),
        }
    }
}

impl ConnectionForm {
    /// An empty form for `engine`. Call [`Self::focus`] once it is on screen.
    pub fn new(engine: Engine, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inputs = Inputs::new(engine, window, cx);

        let ssh = SshInputs::new(window, cx);
        let tls = TlsInputs::new(window, cx);
        let session = SessionInputs::new(window, cx);
        let all = [
            (&inputs.name, None),
            (&inputs.group, None),
            (&inputs.host, Some(DraftField::Host)),
            (&inputs.port, Some(DraftField::Port)),
            (&inputs.database, None),
            (&inputs.username, Some(DraftField::Username)),
            (&inputs.password, None),
            (&inputs.region, Some(DraftField::Region)),
            (&inputs.nats_credentials, None),
            (&inputs.nats_domain, Some(DraftField::NatsDomain)),
            (&inputs.kafka_registry, Some(DraftField::KafkaRegistry)),
        ];
        let mut subscriptions: Vec<Subscription> = all
            .into_iter()
            .chain(ssh.all())
            .chain(tls.all())
            .chain(session.all())
            .map(|(input, checked)| {
                cx.subscribe(input, move |this, _, event: &InputEvent, cx| match event {
                    InputEvent::Submit(_) => this.save(cx),
                    InputEvent::Change(_) => this.clear_feedback(checked, cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                })
            })
            .collect();
        // Enter in the URL box fills the form from it, not saves.
        subscriptions.push(cx.subscribe(
            &inputs.url,
            |this, _, event: &InputEvent, cx| match event {
                InputEvent::Submit(_) => this.apply_url(cx),
                InputEvent::Change(_) => {
                    this.url_error = None;
                    cx.notify();
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        ));

        let mut form = Self {
            engine,
            service: None,
            editing: None,
            opened_as: None,
            saved_password: None,
            saved_registry_secret: None,
            inputs,
            ssh,
            session,
            use_ssh: false,
            tls,
            tls_mode: TlsMode::default(),
            section: FormSection::Connection,
            all_sections: false,
            color: None,
            safe_mode: None,
            commit: CommitMode::Auto,
            groups: Vec::new(),
            srv: false,
            path_style: false,
            errors: DraftErrors::default(),
            url_error: None,
            test: TestState::Idle,
            test_task: None,
            can_go_back: false,
            snap: snap_hint::SnapPermissions::ask(cx),
            _subscriptions: subscriptions,
        };
        form.apply_engine_defaults(cx);
        form.opened_as = Some(form.draft(cx));
        form
    }

    /// A form filled in from `profile`; a blank password field keeps `saved_password`.
    pub fn edit(
        profile: &ConnectionProfile,
        saved_password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut form = Self::new(profile.engine, window, cx);
        form.service = service_of(profile.engine, profile.database_type.as_deref());
        let fill = |input: &Entity<TextInput>, text: Option<String>, cx: &mut Context<Self>| {
            if let Some(text) = text {
                input.update(cx, |input, cx| input.set_text(text, cx));
            }
        };
        fill(&form.inputs.name, Some(profile.name.clone()), cx);
        fill(&form.inputs.group, profile.group.clone(), cx);
        fill(&form.inputs.host, Some(profile.host.clone()), cx);
        fill(&form.inputs.port, profile.port.map(|p| p.to_string()), cx);
        fill(&form.inputs.database, profile.database.clone(), cx);
        fill(&form.inputs.username, profile.username.clone(), cx);
        fill(&form.inputs.password, saved_password.clone(), cx);
        form.color = profile.color;
        form.safe_mode = Some(profile.safe_mode);
        form.commit = profile.commit;
        form.srv = profile.srv;
        if let Some(store) = &profile.object_store {
            fill(&form.inputs.region, Some(store.region.clone()), cx);
            form.path_style = store.path_style;
        }
        if let Some(options) = &profile.mqtt {
            form.session.fill(options, cx);
        }
        if let Some(options) = &profile.nats {
            fill(
                &form.inputs.nats_credentials,
                options.credentials.clone(),
                cx,
            );
            fill(&form.inputs.nats_domain, options.domain.clone(), cx);
        }
        if let Some(options) = &profile.kafka {
            fill(
                &form.inputs.kafka_registry,
                options.schema_registry.clone(),
                cx,
            );
            fill(
                &form.inputs.kafka_registry_user,
                options.registry_user.clone(),
                cx,
            );
        }
        if let Some(tunnel) = &profile.ssh {
            form.ssh.fill(tunnel, cx);
            form.use_ssh = true;
        }
        form.tls.fill(&profile.tls, cx);
        form.tls_mode = profile.tls.mode;
        form.editing = Some(profile.id.clone());
        form.saved_password = saved_password;
        form.opened_as = Some(form.draft(cx));
        form
    }

    /// Whether leaving would lose edits to the profile or a newly typed password.
    pub fn has_changes(&self, cx: &App) -> bool {
        self.opened_as
            .as_ref()
            .is_some_and(|opened| *opened != self.draft(cx))
            || self.typed_password(cx).is_some()
            || self.typed_registry_secret(cx).is_some()
    }

    /// A new connection's form filled in from a connection URL, password included.
    pub fn from_url(url: &UrlDraft, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut form = Self::new(url.draft.engine, window, cx);
        form.fill_from(url, cx);
        form
    }

    fn fill_from(&mut self, url: &UrlDraft, cx: &mut Context<Self>) {
        self.srv = url.draft.srv;
        if url.draft.database_type.is_some() {
            self.service = service_of(self.engine, url.draft.database_type.as_deref());
        }
        let draft = &url.draft;
        for (input, text) in [
            (&self.inputs.host, &draft.host),
            (&self.inputs.port, &draft.port),
            (&self.inputs.database, &draft.database),
            (&self.inputs.username, &draft.username),
        ] {
            if !text.is_empty() {
                input.update(cx, |input, cx| input.set_text(text.clone(), cx));
            }
        }
        let tls = url.tls.over(self.tls.draft(self.tls_mode, cx));
        self.tls.fill(&tls, cx);
        self.tls_mode = tls.mode;
        if let Some(password) = &url.password {
            self.inputs
                .password
                .update(cx, |input, cx| input.set_text(password.clone(), cx));
        }
        self.clear_feedback(None, cx);
    }

    fn apply_url(&mut self, cx: &mut Context<Self>) {
        let text = self.inputs.url.read(cx).text().to_string();
        if text.trim().is_empty() {
            return;
        }
        self.url_error = match UrlDraft::parse(&text) {
            Ok(url) if url.draft.engine == self.engine => {
                self.fill_from(&url, cx);
                None
            }
            Ok(url) => Some(
                format!(
                    "That is a {} URL; change the type to use it.",
                    url.draft.engine.label()
                )
                .into(),
            ),
            Err(reason) => Some(reason.into()),
        };
        cx.notify();
    }

    /// Shows the section named `name` (`ssh`, `tls`), for the snapshots.
    #[cfg(feature = "snapshot")]
    pub fn show_section(&mut self, name: &str) {
        self.use_ssh |= name == "ssh";
        self.section = match name {
            "tls" => FormSection::Tls,
            "advanced" => FormSection::Advanced,
            "session" => FormSection::Session,
            _ => FormSection::Connection,
        };
    }

    /// Whether an SSH tunnel can lead to its server, set up beside the address.
    pub fn takes_ssh(&self) -> bool {
        EngineForm(self.engine).takes_ssh()
    }

    /// Shows every section at once if `page` has room for them, and says how wide the form then is at most.
    pub fn fit(&mut self, page: Pixels) -> Option<Pixels> {
        // The server, what it is reached through, then the rest.
        let columns = if self.takes_ssh() { 3. } else { 2. };
        self.all_sections = page >= wide((COLUMN_MIN_WIDTH + COLUMN_GAP) * columns + PAGE_INSET);
        self.all_sections.then(|| wide(COLUMN_MAX_WIDTH * columns))
    }

    /// Whether its file is on an SSH server, not on this machine.
    fn is_on_server(&self) -> bool {
        self.use_ssh && self.takes_ssh() && self.engine.is_file_based()
    }

    /// Whether this form edits an existing profile.
    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    /// The saved connection it edits.
    pub fn edits(&self) -> Option<&ConnectionId> {
        self.editing.as_ref()
    }

    /**
     * Focuses the first field. Call after the dialog has opened: opening a
     * dialog moves focus to it and remembers the previous focus to restore.
     */
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_input(&self.inputs.name, window, cx);
    }

    /// Offers "Back" in the footer, to the engine choice.
    #[must_use]
    pub fn with_back(mut self) -> Self {
        self.can_go_back = true;
        self
    }

    fn safe_mode(&self) -> SafeMode {
        self.safe_mode
            .unwrap_or_else(|| SafeMode::suggested_for(self.color))
    }

    /// Offers `groups` (the existing ones) to pick from.
    #[must_use]
    pub fn with_groups(mut self, groups: Vec<String>) -> Self {
        self.groups = groups;
        self
    }

    /// The database type this form is for: the one picked, or the engine's.
    pub fn database_type(&self) -> Option<&'static DatabaseType> {
        self.service.or_else(|| database_type_of(self.engine))
    }

    /// Whether its connections can hold changes for Commit (`CrateDB` and Doris can't).
    pub(super) fn takes_manual_commit(&self) -> bool {
        Planner::manual_commit_on(self.engine, self.service.map(|t| t.name))
    }

    /// The name of what it connects to: `CockroachDB`, `PostgreSQL`.
    pub(super) fn type_label(&self) -> &'static str {
        type_label(self.engine, self.service.map(|t| t.name))
    }

    /// The dialog title: "New PostgreSQL connection", "Edit …".
    pub fn title(&self) -> SharedString {
        let verb = if self.is_editing() { "Edit" } else { "New" };
        format!("{verb} {} connection", self.type_label()).into()
    }

    /// The form for `database`, a type the form's engine opens.
    #[must_use]
    pub fn for_type(mut self, database: &'static DatabaseType, cx: &mut Context<Self>) -> Self {
        self.service = (database_type_of(self.engine) != Some(database)).then_some(database);
        if let Some(port) = database.port {
            self.inputs
                .port
                .update(cx, |input, cx| input.set_text(port.to_string(), cx));
        }
        self.apply_store_defaults(cx);
        self.opened_as = Some(self.draft(cx));
        self
    }

    fn apply_store_defaults(&mut self, cx: &mut Context<Self>) {
        if self.engine != Engine::S3 {
            return;
        }
        let defaults = store_defaults(self.service.map(|t| t.name));
        self.inputs.host.update(cx, |input, cx| {
            input.set_text(defaults.endpoint, cx);
            input.set_placeholder(defaults.endpoint_placeholder, cx);
        });
        self.inputs
            .region
            .update(cx, |input, cx| input.set_text(defaults.region, cx));
        self.inputs.database.update(cx, |input, cx| {
            input.set_placeholder("Optional; every bucket the key can list", cx);
        });
        self.path_style = defaults.path_style;
    }

    fn apply_engine_defaults(&mut self, cx: &mut Context<Self>) {
        let engine = self.engine;
        let port = engine
            .default_port()
            .map_or_default(|port| port.to_string());
        self.inputs
            .port
            .update(cx, |input, cx| input.set_text(port, cx));

        let form = EngineForm(engine);
        let (host, username) = (form.host_placeholder(), form.user_placeholder());
        self.inputs
            .host
            .update(cx, |input, cx| input.set_placeholder(host, cx));
        self.inputs
            .username
            .update(cx, |input, cx| input.set_placeholder(username, cx));
        let password = form.password_placeholder();
        self.inputs
            .password
            .update(cx, |input, cx| input.set_placeholder(password, cx));
        let database = form.database_placeholder();
        self.inputs
            .database
            .update(cx, |input, cx| input.set_placeholder(database, cx));
        self.apply_store_defaults(cx);
    }

    fn draft(&self, cx: &App) -> ProfileDraft {
        let text = |input: &Entity<TextInput>| input.read(cx).text().to_string();
        ProfileDraft {
            group: text(&self.inputs.group),
            engine: self.engine,
            name: text(&self.inputs.name),
            host: text(&self.inputs.host),
            port: text(&self.inputs.port),
            database: text(&self.inputs.database),
            username: text(&self.inputs.username),
            color: self.color,
            safe_mode: self.safe_mode(),
            commit: if self.takes_manual_commit() {
                self.commit
            } else {
                CommitMode::Auto
            },
            srv: self.srv,
            ssh: self.use_ssh.then(|| self.ssh.draft(cx)),
            tls: self.tls.draft(self.tls_mode, cx),
            database_type: self.service.map(|t| t.name.to_owned()),
            region: text(&self.inputs.region),
            path_style: self.path_style,
            mqtt: self.session.draft(cx),
            nats_credentials: text(&self.inputs.nats_credentials),
            nats_domain: text(&self.inputs.nats_domain),
            kafka_registry: text(&self.inputs.kafka_registry),
            kafka_registry_user: text(&self.inputs.kafka_registry_user),
        }
    }

    fn build(&mut self, cx: &mut Context<Self>) -> Option<ConnectionProfile> {
        let id = self
            .editing
            .clone()
            .unwrap_or_else(|| ConnectionId(uuid::Uuid::new_v4().to_string()));
        match self.draft(cx).build(id) {
            Ok(profile) => {
                self.set_errors(DraftErrors::default(), cx);
                Some(profile)
            }
            Err(errors) => {
                if let Some(section) = errors.section() {
                    self.section = section;
                }
                self.set_errors(errors, cx);
                cx.notify();
                None
            }
        }
    }

    /**
     * The inputs outline themselves rather than their `Field`, so a row with a button or a
     * narrow box outlines just the box.
     */
    fn set_errors(&mut self, errors: DraftErrors, cx: &mut Context<Self>) {
        for field in DraftField::ALL {
            let invalid = errors.get(field).is_some();
            self.input_for(field)
                .update(cx, |input, cx| input.set_invalid(invalid, cx));
        }
        self.errors = errors;
    }

    fn input_for(&self, field: DraftField) -> Entity<TextInput> {
        match field {
            DraftField::Host => self.inputs.host.clone(),
            DraftField::Port => self.inputs.port.clone(),
            DraftField::Username => self.inputs.username.clone(),
            DraftField::SshHost => self.ssh.host.clone(),
            DraftField::SshPort => self.ssh.port.clone(),
            DraftField::SshJump => self.ssh.jump.clone(),
            DraftField::TlsClient => self.tls.key.clone(),
            DraftField::Region => self.inputs.region.clone(),
            DraftField::MqttClientId => self.session.client_id.clone(),
            DraftField::MqttKeepAlive => self.session.keep_alive.clone(),
            DraftField::WillTopic => self.session.will_topic.clone(),
            DraftField::NatsDomain => self.inputs.nats_domain.clone(),
            DraftField::KafkaRegistry => self.inputs.kafka_registry.clone(),
        }
    }

    fn focus_input(&self, input: &Entity<TextInput>, window: &mut Window, cx: &mut App) {
        let handle = input.read(cx).focus_handle(cx);
        handle.focus(window, cx);
    }

    /**
     * The password typed, not the saved one it opened with; file-based engines hide the
     * field, so theirs is ignored.
     */
    fn typed_password(&self, cx: &App) -> Option<String> {
        if self.engine.is_file_based() {
            return None;
        }
        Some(self.inputs.password.read(cx).text().to_string())
            .filter(|p| !p.is_empty() && Some(p) != self.saved_password.as_ref())
    }

    fn typed_registry_secret(&self, cx: &App) -> Option<String> {
        Some(
            self.inputs
                .kafka_registry_secret
                .read(cx)
                .text()
                .to_string(),
        )
        .filter(|s| !s.is_empty() && Some(s) != self.saved_registry_secret.as_ref())
    }

    /// Shows the saved Schema Registry secret masked; a blank field keeps it.
    #[must_use]
    pub fn with_registry_secret(self, secret: Option<String>, cx: &mut Context<Self>) -> Self {
        if let Some(secret) = &secret {
            self.inputs
                .kafka_registry_secret
                .update(cx, |input, cx| input.set_text(secret.clone(), cx));
        }
        Self {
            saved_registry_secret: secret,
            ..self
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.build(cx) {
            let password = self.typed_password(cx);
            let registry_secret = self.typed_registry_secret(cx);
            cx.emit(ConnectionFormEvent::Saved {
                profile: Box::new(profile),
                password,
                registry_secret,
            });
        }
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.build(cx) else {
            return;
        };
        let password = self
            .typed_password(cx)
            .or_else(|| self.saved_password.clone());
        let registry_secret = self
            .typed_registry_secret(cx)
            .or_else(|| self.saved_registry_secret.clone());
        self.test = TestState::Running;
        cx.notify();

        let connect = cx.background_executor().spawn(async move {
            let started = Instant::now();
            let mut session = kagi_drivers::connect_secrets(
                &profile,
                password.as_deref(),
                registry_secret.as_deref(),
            )?;
            let took = started.elapsed();
            Ok::<_, kagi_core::Error>((session.server_version(), took))
        });
        self.test_task = Some(cx.spawn(async move |this, cx| {
            let result = connect.await;
            this.update(cx, |this, cx| {
                this.test = match result {
                    Ok((version, took)) => TestState::Passed { version, took },
                    Err(error) => TestState::Failed(error.to_string().into()),
                };
                this.test_task = None;
                cx.notify();
            })
            .ok();
        }));
    }

    fn cancel_test(&mut self) {
        self.test_task = None;
        self.test = TestState::Idle;
    }

    /// Editing a field makes its own error and any test result stale; other fields keep theirs.
    fn clear_feedback(&mut self, edited: Option<DraftField>, cx: &mut Context<Self>) {
        let mut errors = self.errors.clone();
        if let Some(field) = edited {
            errors.clear(field);
        }
        if errors != self.errors || self.test != TestState::Idle {
            self.set_errors(errors, cx);
            self.cancel_test();
            cx.notify();
        }
    }

    /// Asks for a database file and puts its path in the file field.
    pub fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                this.inputs.host.update(cx, |input, cx| {
                    input.set_text(path.to_string_lossy().into_owned(), cx);
                });
                // `set_text` emits no change event, so clear stale feedback here.
                this.clear_feedback(Some(DraftField::Host), cx);
            })
            .ok();
        })
        .detach();
    }
}

impl EventEmitter<ConnectionFormEvent> for ConnectionForm {}

#[cfg(test)]
mod tests;
