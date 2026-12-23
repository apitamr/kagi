//! How the connection form draws; what each engine shows comes from [`EngineForm`].

use gpui::{
    AnyElement, App, Context, Div, Entity, FontWeight, IntoElement, Render, SharedString, Window,
    div, prelude::*,
};
use kagi_core::{
    Address, CommitMode, DraftField, EngineForm, FormSection, SYSTEM_APPROVAL, SafeMode, TlsMode,
    duration_text,
};
use ui::{Select, SelectItem, prelude::*, theme::LabelColor};

use super::{
    COLUMN_GAP, COLUMN_MIN_WIDTH, ConnectionForm, ConnectionFormEvent, FIELD_LABEL_GAP,
    LABEL_WIDTH, PORT_LABEL_WIDTH, PORT_WIDTH, TestState, wide,
};
use crate::{
    assets::type_icon,
    views::{connection_color, connection_dialog::FORM_WIDTH},
};

/// A server's usual fields, one a row.
const TABBED_MIN_HEIGHT: f32 = 380.;

impl ConnectionForm {
    /// A labelled row around `control` showing the error of `checked`.
    pub(super) fn field(
        &self,
        label: &'static str,
        control: impl IntoElement,
        checked: Option<DraftField>,
    ) -> Field {
        let form = EngineForm(self.engine);
        Field::new(control)
            .label(label)
            .required(checked.is_some_and(|field| form.required(field)))
            .label_width(wide(LABEL_WIDTH))
            // The inputs outline themselves; see `set_errors`.
            .no_outline()
            .error(checked.and_then(|field| self.errors.get(field)))
    }

    fn render_host_and_port(&self) -> AnyElement {
        if self.srv {
            return self
                .field("Host", self.inputs.host.clone(), Some(DraftField::Host))
                .into_any_element();
        }
        self.host_and_port(
            "Host",
            (&self.inputs.host, self.errors.host),
            (&self.inputs.port, self.errors.port),
            true,
        )
        .into_any_element()
    }

    /// A server's address on one row, each box with what is wrong with it.
    pub(super) fn host_and_port(
        &self,
        label: &'static str,
        host: (&Entity<TextInput>, Option<&'static str>),
        port: (&Entity<TextInput>, Option<&'static str>),
        needs_port: bool,
    ) -> Field {
        let host = Field::new(host.0.clone()).no_outline().error(host.1);
        let port = Field::new(port.0.clone())
            .label("Port")
            .required(needs_port)
            .label_width(wide(PORT_LABEL_WIDTH))
            .no_outline()
            .error(port.1);
        let port_width = PORT_LABEL_WIDTH + FIELD_LABEL_GAP + PORT_WIDTH;
        self.field(
            label,
            div()
                .flex()
                .items_start()
                .gap_3()
                .child(div().flex_1().min_w_0().child(host))
                .child(div().flex_none().w(wide(port_width)).child(port)),
            None,
        )
        .required(true)
    }

    fn render_srv(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Checkbox::new("srv")
            .label("DNS seed list (mongodb+srv)")
            .checked(self.srv)
            .on_change(cx.listener(|this, srv: &bool, _, cx| {
                this.srv = *srv;
                this.clear_feedback(Some(DraftField::Port), cx);
                cx.notify();
            }))
    }

    fn render_path_style(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Checkbox::new("path-style")
            .label("Path-style: endpoint/bucket/key (MinIO)")
            .checked(self.path_style)
            .on_change(cx.listener(|this, on: &bool, _, cx| {
                this.path_style = *on;
                this.clear_feedback(None, cx);
                cx.notify();
            }))
    }

    fn render_url(&self, cx: &mut Context<Self>) -> impl IntoElement {
        InputGroup::new(&self.inputs.url).trailing_button(
            Button::new("apply-url")
                .icon(IconName::Link)
                .outline()
                .tooltip("Fill in the fields from the URL")
                .on_click(cx.listener(|this, _, _, cx| this.apply_url(cx))),
        )
    }

    fn render_type(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let size = Size::Small;
        div()
            .flex()
            .items_center()
            .gap(size.gap())
            .h(size.control_height())
            .child(SvgImage::new(type_icon(self.database_type(), cx), size.icon_size()).flex_none())
            .child(
                div()
                    .flex_1()
                    .text_size(size.text_size())
                    .child(self.type_label()),
            )
            .when(self.can_go_back, |this| {
                this.child(
                    Button::new("change-type")
                        .icon(IconName::Pencil)
                        .ghost()
                        .xsmall()
                        .tooltip("Change the database type")
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(ConnectionFormEvent::Back);
                        })),
                )
            })
    }

    fn render_color(&self, cx: &mut Context<Self>) -> impl IntoElement {
        LabelSwatches::new("color")
            .value(self.color.map(connection_color::label))
            .on_change(cx.listener(|this, label: &Option<_>, _, cx| {
                this.color = label.map(connection_color::from_label);
                cx.notify();
            }))
    }

    fn render_safe_mode(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Select::new("safe-mode")
            .items(
                SafeMode::offered(self.safe_mode())
                    .into_iter()
                    .map(|mode| SelectItem::new(mode.key(), mode.label())),
            )
            .value(Some(self.safe_mode().key()))
            .small()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                if let Some(mode) = SafeMode::from_key(value) {
                    this.safe_mode = Some(mode);
                    cx.notify();
                }
            }))
    }

    fn render_commit(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Select::new("commit-mode")
            .items(CommitMode::ALL.map(|mode| SelectItem::new(mode.key(), mode.label())))
            .value(Some(self.commit.key()))
            .small()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                if let Some(mode) = CommitMode::from_key(value) {
                    this.commit = mode;
                    cx.notify();
                }
            }))
    }

    /// `text` under a field's box, lined up with the box.
    pub(super) fn note(text: &'static str, cx: &App) -> Div {
        div()
            .pl(wide(LABEL_WIDTH + FIELD_LABEL_GAP))
            .text_xs()
            .text_color(cx.theme().colors.muted_foreground)
            .child(text)
    }

    fn render_group(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let typed = self.inputs.group.read(cx).text().trim().to_owned();
        let others: Vec<String> = self
            .groups
            .iter()
            .filter(|group| **group != typed)
            .cloned()
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(self.inputs.group.clone())
            .when(!others.is_empty(), |this| {
                this.child(div().flex().flex_wrap().gap_1().children(
                    others.into_iter().enumerate().map(|(ix, group)| {
                        Button::new(("group", ix))
                            .label(group.clone())
                            .icon(IconName::Folder)
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.inputs.group.update(cx, |input, cx| {
                                    input.set_text(group.clone(), cx);
                                });
                                cx.notify();
                            }))
                    }),
                ))
            })
    }

    fn render_file_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        InputGroup::new(&self.inputs.host).trailing_button(
            Button::new("browse")
                .label("Browse\u{2026}")
                .outline()
                .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
        )
    }

    fn render_test_result(&self) -> Option<impl IntoElement> {
        let alert = match &self.test {
            TestState::Idle => return None,
            TestState::Running => Alert::new()
                .icon(IconName::Loader)
                .title("Connecting\u{2026}"),
            TestState::Passed { version, took } => {
                let server = match version {
                    Some(version) => format!("{} {version}", self.type_label()),
                    None => self.type_label().to_owned(),
                };
                Alert::new()
                    .icon(IconName::CircleCheck)
                    .icon_color(LabelColor::Green)
                    .title("Connected")
                    .description(format!("{server} \u{b7} {}", duration_text(*took)))
            }
            TestState::Failed(message) => Alert::new()
                .destructive()
                .icon(IconName::CircleX)
                .title("Could not connect")
                .description(message.clone()),
        };
        Some(alert)
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div().flex().gap_2().child(
                    Button::new("test")
                        .label("Test connection")
                        .outline()
                        .xsmall()
                        .loading(self.test == TestState::Running)
                        .on_click(cx.listener(|this, _, _, cx| this.test(cx))),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("cancel")
                            .label("Cancel")
                            .ghost()
                            .xsmall()
                            .keys(kagi_core::keymap::label("escape"))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(ConnectionFormEvent::Cancelled);
                            })),
                    )
                    .child(
                        Button::new("save")
                            .label(if self.is_editing() {
                                "Save"
                            } else {
                                "Save & Connect"
                            })
                            .xsmall()
                            .keys(kagi_core::keymap::label("enter"))
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
    }

    fn render_connection(&self, cx: &mut Context<Self>) -> Div {
        let form = EngineForm(self.engine);
        let inputs = &self.inputs;
        let fields = div()
            .flex()
            .flex_col()
            .gap_3()
            .when(form.takes_url(), |fields| {
                fields.child(
                    self.field("URL", self.render_url(cx), None)
                        .error(self.url_error.clone()),
                )
            })
            .child(self.field("Name", inputs.name.clone(), None))
            .child(self.field("Type", self.render_type(cx), None))
            .child(self.field("Color", self.render_color(cx), None))
            .child(self.field("Group", self.render_group(cx), None));
        let fields = match form.address() {
            Address::File => {
                // One on an SSH server isn't this machine's to browse.
                let file = if self.is_on_server() {
                    inputs.host.clone().into_any_element()
                } else {
                    self.render_file_picker(cx).into_any_element()
                };
                return fields.child(self.field("File", file, Some(DraftField::Host)));
            }
            Address::Server { seed_list } => fields
                .child(self.render_host_and_port())
                .when(seed_list, |fields| {
                    fields.child(self.field("", self.render_srv(cx), None))
                })
                .when(form.asks_aws_region(), |fields| {
                    fields.child(self.field(
                        "AWS region",
                        inputs.region.clone(),
                        Some(DraftField::Region),
                    ))
                }),
            Address::Endpoint => fields
                .child(self.field("Endpoint", inputs.host.clone(), Some(DraftField::Host)))
                .child(self.field("Region", inputs.region.clone(), Some(DraftField::Region)))
                .child(self.field("", self.render_path_style(cx), None)),
        };
        // A libSQL server takes only a token: its address is the database.
        let asks = form.asks_user_and_database();
        fields
            .when(asks, |fields| {
                fields.child(self.field(
                    form.user_label(),
                    inputs.username.clone(),
                    Some(DraftField::Username),
                ))
            })
            .child(self.field(form.password_label(), inputs.password.clone(), None))
            .when(form.asks_nats_options(), |fields| {
                fields
                    .child(self.field(
                        "Credentials",
                        self.render_pem_picker(
                            &inputs.nats_credentials,
                            "browse-nats-credentials",
                            cx,
                        ),
                        None,
                    ))
                    .child(self.field(
                        "Domain",
                        inputs.nats_domain.clone(),
                        Some(DraftField::NatsDomain),
                    ))
            })
            .when(form.asks_schema_registry(), |fields| {
                fields
                    .child(self.field(
                        "Registry",
                        inputs.kafka_registry.clone(),
                        Some(DraftField::KafkaRegistry),
                    ))
                    .child(self.field("Registry key", inputs.kafka_registry_user.clone(), None))
                    .child(self.field("Key secret", inputs.kafka_registry_secret.clone(), None))
            })
            .children(self.snap_hint(
                kagi_drivers::snap::PASSWORDS,
                "Passwords can't be saved",
                "saved passwords",
                cx,
            ))
            .when(asks, |fields| {
                fields.child(self.field(form.database_label(), inputs.database.clone(), None))
            })
    }
}

impl ConnectionForm {
    fn render_advanced(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.field("Safe mode", self.render_safe_mode(cx), None))
            .child(Self::note(safe_mode_note(self.safe_mode()), cx))
            .when(self.takes_manual_commit(), |advanced| {
                advanced
                    .child(self.field("Commit", self.render_commit(cx), None))
                    .child(Self::note(commit_note(self.commit), cx))
            })
    }

    /// Every section at once: `server`'s fields, how it is reached, then the rest.
    fn render_all(&self, server: Div, cx: &mut Context<Self>) -> Div {
        let form = EngineForm(self.engine);
        let (here, over_ssh) = form.column_titles();
        let reached = [
            form.takes_ssh().then(|| {
                column(
                    over_ssh,
                    Some(self.render_ssh_switch(cx)),
                    self.render_ssh(cx),
                )
            }),
            form.has(FormSection::Tls)
                .then(|| column(FormSection::Tls.label(), None, self.render_tls(cx))),
        ];
        let rest = [
            form.has(FormSection::Session).then(|| {
                let label = FormSection::Session.label();
                column(label, None, self.render_session(cx))
            }),
            Some(column(
                FormSection::Advanced.label(),
                None,
                self.render_advanced(cx),
            )),
        ];
        let stack = |parts: Vec<Div>| {
            (!parts.is_empty()).then(|| {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .children(parts)
            })
        };
        div()
            .debug_selector(|| "all-sections".into())
            .flex()
            .gap(wide(COLUMN_GAP))
            .children(stack(vec![column(here, None, server)]))
            .children(stack(reached.into_iter().flatten().collect()))
            .children(stack(rest.into_iter().flatten().collect()))
    }
}

impl Render for ConnectionForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = EngineForm(self.engine);

        let fields = self.render_connection(cx);

        let sections = form.sections();
        let all = self.all_sections;
        let switch = (sections.len() > 1 && !all).then(|| {
            /*
             * Whether a tunnel or a TLS check is on shows from any section,
             * as a dot, so the tabs stay short.
             */
            let label = |section: FormSection| -> SharedString {
                let on = match section {
                    FormSection::Tls => {
                        form.shown_tls(self.tls_mode) != form.shown_tls(TlsMode::default())
                    }
                    FormSection::Session => self.session.will || self.session.keep_session,
                    FormSection::Connection | FormSection::Advanced => false,
                };
                if on {
                    format!("{} \u{2022}", section.label()).into()
                } else {
                    section.label().into()
                }
            };
            Tabs::new("form-section")
                .tabs(sections.iter().map(|s| label(*s)))
                .selected(
                    sections
                        .iter()
                        .position(|s| *s == self.section)
                        .unwrap_or(0),
                )
                .small()
                .on_change(cx.listener(move |this, ix: &usize, _, cx| {
                    this.section = sections
                        .get(*ix)
                        .copied()
                        .unwrap_or(FormSection::Connection);
                    cx.notify();
                }))
        });
        let (here, over_ssh) = form.column_titles();
        let beside = form.takes_ssh() && self.section == FormSection::Connection;
        let body = match self.section {
            _ if all => self.render_all(fields, cx).into_any_element(),
            FormSection::Tls if form.has(FormSection::Tls) => {
                self.render_tls(cx).into_any_element()
            }
            FormSection::Session if form.has(FormSection::Session) => {
                self.render_session(cx).into_any_element()
            }
            FormSection::Advanced => self.render_advanced(cx).into_any_element(),
            _ if beside => div()
                .flex()
                .flex_wrap()
                .gap_x_6()
                .gap_y_4()
                .child(side(column(here, None, fields)))
                .child(
                    side(column(
                        over_ssh,
                        Some(self.render_ssh_switch(cx)),
                        self.render_ssh(cx),
                    ))
                    .debug_selector(|| "ssh-column".into()),
                )
                .into_any_element(),
            _ => fields.into_any_element(),
        };
        let fields = div()
            .flex()
            .flex_col()
            .gap_4()
            // One column keeps its own width in the form's two.
            .when(!beside && !all, |this| this.max_w(wide(FORM_WIDTH)))
            // As tall in every tab, so the tabs stay put in a form centred on the page.
            .when(switch.is_some(), |this| this.min_h(wide(TABBED_MIN_HEIGHT)))
            .child(body);
        div()
            .id("connection-form")
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .min_h_0()
            .children(self.render_route(cx))
            .children(switch)
            .child(
                div()
                    .id("connection-form-fields")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(fields),
            )
            // Outside what scrolls, so an answer always shows.
            .children(self.render_test_result())
            .child(self.render_footer(cx))
    }
}

/// `column` beside another, under it where the two don't fit.
fn side(column: Div) -> Div {
    column.flex_1().min_w(wide(COLUMN_MIN_WIDTH))
}

/// One part of the form: what it sets up, with its switch if it has one, then its fields.
fn column(title: &'static str, switch: Option<Switch>, fields: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .children(switch),
        )
        .child(fields)
}

fn safe_mode_note(mode: SafeMode) -> &'static str {
    match mode {
        SafeMode::Off => "Statements, edits and imports run as they are.",
        SafeMode::Ask => {
            "Anything that changes data or the schema runs once you agree; \
             reading never asks. A red connection starts here."
        }
        SafeMode::Approve if cfg!(windows) => {
            "Asks before changes, then Windows Hello: a click alone doesn't run them."
        }
        SafeMode::Approve if SYSTEM_APPROVAL => {
            "Asks before changes, then Touch ID or your password: a click alone doesn't run them."
        }
        SafeMode::Approve => {
            "Asks before changes. The system can't check it's you here, so it only asks."
        }
        SafeMode::ReadOnly => "Anything that changes data or the schema is refused.",
    }
}

fn commit_note(mode: CommitMode) -> &'static str {
    match mode {
        CommitMode::Auto => {
            "Each statement and save commits as it runs, unless you begin a transaction."
        }
        CommitMode::Manual => {
            "A change opens a transaction; nothing is committed until you Commit, \
             and Rollback undoes it all."
        }
    }
}
