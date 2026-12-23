//! The connection form's Session section, an MQTT broker's.

use gpui::{App, Context, Entity, IntoElement, SharedString, Window, div, prelude::*};
use kagi_core::{DraftField, MqttAuth, MqttBinary, MqttDraft, MqttOptions, MqttVersion};
use ui::prelude::*;

use super::ConnectionForm;

/// The Session section's inputs and choices.
pub(super) struct SessionInputs {
    pub client_id: Entity<TextInput>,
    pub keep_alive: Entity<TextInput>,
    pub will_topic: Entity<TextInput>,
    pub will_payload: Entity<TextInput>,
    pub version: MqttVersion,
    pub keep_session: bool,
    pub will: bool,
    pub will_qos: u8,
    pub will_retain: bool,
    pub auth: MqttAuth,
    pub binary: MqttBinary,
}

impl SessionInputs {
    /// The defaults.
    pub fn new(window: &mut Window, cx: &mut Context<ConnectionForm>) -> Self {
        let mut input = |placeholder: &'static str| {
            cx.new(|cx| TextInput::new(window, cx).placeholder(placeholder).small())
        };
        let defaults = MqttDraft::default();
        Self {
            client_id: input("Kagi's own each time (kagi-…)"),
            keep_alive: input("60 seconds"),
            will_topic: input("e.g. clients/kagi/online"),
            will_payload: input("e.g. offline"),
            version: defaults.version,
            keep_session: defaults.keep_session,
            will: defaults.will,
            will_qos: defaults.will_qos,
            will_retain: defaults.will_retain,
            auth: defaults.auth,
            binary: defaults.binary,
        }
    }

    /// Each input with the error it can have.
    pub fn all(&self) -> [(&Entity<TextInput>, Option<DraftField>); 4] {
        [
            (&self.client_id, Some(DraftField::MqttClientId)),
            (&self.keep_alive, Some(DraftField::MqttKeepAlive)),
            (&self.will_topic, Some(DraftField::WillTopic)),
            (&self.will_payload, None),
        ]
    }

    /// Fills the section from saved options.
    pub fn fill(&mut self, options: &MqttOptions, cx: &mut Context<ConnectionForm>) {
        let draft = MqttDraft::from(options);
        for (input, text) in [
            (&self.client_id, draft.client_id),
            (&self.keep_alive, draft.keep_alive),
            (&self.will_topic, draft.will_topic),
            (&self.will_payload, draft.will_payload),
        ] {
            input.update(cx, |input, cx| input.set_text(text, cx));
        }
        self.version = draft.version;
        self.keep_session = draft.keep_session;
        self.will = draft.will;
        self.will_qos = draft.will_qos;
        self.will_retain = draft.will_retain;
        self.auth = draft.auth;
        self.binary = draft.binary;
    }

    /// The fields as typed.
    pub fn draft(&self, cx: &App) -> MqttDraft {
        let text = |input: &Entity<TextInput>| input.read(cx).text().to_string();
        MqttDraft {
            client_id: text(&self.client_id),
            keep_alive: text(&self.keep_alive),
            version: self.version,
            keep_session: self.keep_session,
            will: self.will,
            will_topic: text(&self.will_topic),
            will_payload: text(&self.will_payload),
            will_qos: self.will_qos,
            will_retain: self.will_retain,
            auth: self.auth,
            binary: self.binary,
        }
    }
}

impl ConnectionForm {
    /// Client id, keep-alive, protocol and kept session, then the will.
    pub(super) fn render_session(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let session = &self.session;
        let version = Select::new("mqtt-version")
            .items(MqttVersion::ALL.map(|v| SelectItem::new(v.key(), v.label())))
            .value(Some(session.version.key()))
            .small()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                if let Some(version) = MqttVersion::from_key(value) {
                    this.session.version = version;
                    cx.notify();
                }
            }));
        let auth = Select::new("mqtt-auth")
            .items(MqttAuth::ALL.map(|a| SelectItem::new(a.key(), a.label())))
            .value(Some(session.auth.key()))
            .small()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                if let Some(auth) = MqttAuth::from_key(value) {
                    this.session.auth = auth;
                    cx.notify();
                }
            }));
        let binary = Select::new("mqtt-binary")
            .items(MqttBinary::ALL.map(|b| SelectItem::new(b.key(), b.label())))
            .value(Some(session.binary.key()))
            .small()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                if let Some(binary) = MqttBinary::from_key(value) {
                    this.session.binary = binary;
                    cx.notify();
                }
            }));
        let keep = Checkbox::new("mqtt-keep-session")
            .label("Keep the session while disconnected")
            .checked(session.keep_session)
            .on_change(cx.listener(|this, on: &bool, _, cx| {
                this.session.keep_session = *on;
                this.clear_feedback(Some(DraftField::MqttClientId), cx);
            }));
        let will = Checkbox::new("mqtt-will")
            .label("Send a last will")
            .checked(session.will)
            .on_change(cx.listener(|this, on: &bool, window, cx| {
                this.session.will = *on;
                this.clear_feedback(Some(DraftField::WillTopic), cx);
                if *on {
                    this.focus_input(&this.session.will_topic.clone(), window, cx);
                }
            }));
        let fields = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.field(
                "Client id",
                session.client_id.clone(),
                Some(DraftField::MqttClientId),
            ))
            .child(self.field(
                "Keep-alive",
                session.keep_alive.clone(),
                Some(DraftField::MqttKeepAlive),
            ))
            .child(self.field("Protocol", version, None))
            .child(self.field("Sign in", auth, None))
            .when(session.auth != MqttAuth::Password, |fields| {
                fields.child(Self::note(
                    "MQTT 5.0's enhanced authentication: only a proof of the password goes to \
                     the broker, which proves it knows the password too (EMQX's SCRAM \
                     authenticator, HiveMQ's).",
                    cx,
                ))
            })
            .child(self.field("Binary payloads", binary, None))
            .child(Self::note(
                "How `decoded` reads a binary payload whose message names no content type \
                 (every 3.1.1 one): one naming its own is read as that.",
                cx,
            ))
            .child(self.field("", keep, None))
            .child(Self::note(
                "The broker keeps your subscriptions and the QoS 1 and 2 messages you \
                 missed (for a week on MQTT 5.0; on 3.1.1, as long as it likes), and \
                 sends them when you connect again.",
                cx,
            ))
            .child(self.field("", will, None));
        if session.will {
            fields.child(self.render_will(cx))
        } else {
            fields
        }
    }

    fn render_will(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let session = &self.session;
        let qos = Select::new("mqtt-will-qos")
            .items(["0", "1", "2"].map(|n| SelectItem::new(n, n)))
            .value(Some(SharedString::from(session.will_qos.to_string())))
            .small()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                if let Ok(qos) = value.parse::<u8>() {
                    this.session.will_qos = qos;
                    cx.notify();
                }
            }));
        let retain = Checkbox::new("mqtt-will-retain")
            .label("Retain")
            .checked(session.will_retain)
            .on_change(cx.listener(|this, on: &bool, _, cx| {
                this.session.will_retain = *on;
                cx.notify();
            }));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.field(
                "Will topic",
                session.will_topic.clone(),
                Some(DraftField::WillTopic),
            ))
            .child(self.field("Will payload", session.will_payload.clone(), None))
            .child(self.field(
                "Will QoS",
                div().flex().items_center().gap_3().child(qos).child(retain),
                None,
            ))
    }
}
