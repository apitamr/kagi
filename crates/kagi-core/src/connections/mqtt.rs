//! An MQTT broker connection's own settings: client id, keep-alive, version, kept session, will.

use serde::{Deserialize, Serialize};

/// How a connection to an MQTT broker introduces itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttOptions {
    /// The client id; `None` for one of Kagi's own each time (`kagi-…`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Seconds the broker may hear nothing before it drops the client.
    #[serde(default = "default_keep_alive")]
    pub keep_alive: u16,
    /// The protocol spoken.
    #[serde(default, skip_serializing_if = "MqttVersion::is_auto")]
    pub version: MqttVersion,
    /// Whether the broker keeps the session while disconnected ([`SESSION_KEPT_FOR`]); needs a client id.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_session: bool,
    /// What the broker publishes when the connection drops unannounced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub will: Option<MqttWill>,
    /// How the password signs in.
    #[serde(default, skip_serializing_if = "MqttAuth::is_password")]
    pub auth: MqttAuth,
    /// How a binary payload with no content type is read for `decoded`.
    #[serde(default, skip_serializing_if = "MqttBinary::is_guess")]
    pub binary: MqttBinary,
}

/// How binary payloads naming no content type (every 3.1.1 one) are read for `decoded`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MqttBinary {
    /// CBOR or MessagePack, where the whole payload reads as one of them.
    #[default]
    Guess,
    /// Protobuf, read without its schema: field numbers and their values.
    Protobuf,
}

impl MqttBinary {
    /// Every way, in the form's order.
    pub const ALL: [Self; 2] = [Self::Guess, Self::Protobuf];

    /// Its name in the form.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Guess => "CBOR or MessagePack",
            Self::Protobuf => "Protobuf",
        }
    }

    /// Its name in `connections.toml`, as a control carries it.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Guess => "guess",
            Self::Protobuf => "protobuf",
        }
    }

    /// The way whose [`Self::key`] is `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.key() == key)
    }

    #[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference.
    const fn is_guess(&self) -> bool {
        matches!(self, Self::Guess)
    }
}

/// How a broker connection's password signs in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MqttAuth {
    /// Sent in CONNECT, as every broker takes it (over TLS, it's safe).
    #[default]
    Password,
    /// MQTT 5.0's enhanced authentication with SCRAM-SHA-256: only a proof of the password is sent.
    ScramSha256,
    /// The same with SHA-512.
    ScramSha512,
}

impl MqttAuth {
    /// Every way, in the form's order.
    pub const ALL: [Self; 3] = [Self::Password, Self::ScramSha256, Self::ScramSha512];

    /// Its name in the form.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Password => "Password",
            Self::ScramSha256 => "SCRAM-SHA-256",
            Self::ScramSha512 => "SCRAM-SHA-512",
        }
    }

    /// Its name in `connections.toml`, as a control carries it.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::ScramSha256 => "scram-sha256",
            Self::ScramSha512 => "scram-sha512",
        }
    }

    /// The way whose [`Self::key`] is `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.key() == key)
    }

    #[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference.
    const fn is_password(&self) -> bool {
        matches!(self, Self::Password)
    }
}

impl Default for MqttOptions {
    fn default() -> Self {
        Self {
            client_id: None,
            keep_alive: DEFAULT_KEEP_ALIVE,
            version: MqttVersion::Auto,
            keep_session: false,
            will: None,
            auth: MqttAuth::Password,
            binary: MqttBinary::Guess,
        }
    }
}

/// The longest text MQTT carries in one field, in bytes: its length goes in two.
pub const MQTT_FIELD_MAX: usize = 65_535;

/// The keep-alive a connection starts with, in seconds.
pub const DEFAULT_KEEP_ALIVE: u16 = 60;
/// How long a 5.0 broker keeps a session between connections, in seconds: a week.
pub const SESSION_KEPT_FOR: u32 = 7 * 24 * 60 * 60;

const fn default_keep_alive() -> u16 {
    DEFAULT_KEEP_ALIVE
}

/// The MQTT protocol a connection speaks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MqttVersion {
    /// 5.0, else 3.1.1 when the broker doesn't speak 5.0.
    #[default]
    Auto,
    /// 5.0 only.
    V5,
    /// 3.1.1 only.
    V311,
}

impl MqttVersion {
    /// Every version, in the form's order.
    pub const ALL: [Self; 3] = [Self::Auto, Self::V5, Self::V311];

    /// Its name in the form.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::V5 => "5.0",
            Self::V311 => "3.1.1",
        }
    }

    /// Its name in `connections.toml`, as a control carries it.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::V5 => "v5",
            Self::V311 => "v311",
        }
    }

    /// The version whose [`Self::key`] is `key`.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.key() == key)
    }

    #[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference.
    const fn is_auto(&self) -> bool {
        matches!(self, Self::Auto)
    }
}

/// A last will: the message the broker publishes for a client gone without a goodbye.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttWill {
    /// The topic it goes to.
    pub topic: String,
    /// Its payload, as text.
    #[serde(default)]
    pub payload: String,
    /// Its QoS, 0 to 2.
    #[serde(default)]
    pub qos: u8,
    /// Whether the broker keeps it as the topic's retained message.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retain: bool,
}

/// The form's MQTT fields as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MqttDraft {
    /// The client id; blank for one of Kagi's own.
    pub client_id: String,
    /// The keep-alive in seconds; blank for [`DEFAULT_KEEP_ALIVE`].
    pub keep_alive: String,
    /// The protocol spoken.
    pub version: MqttVersion,
    /// See [`MqttOptions::keep_session`].
    pub keep_session: bool,
    /// Whether a will is sent.
    pub will: bool,
    /// The will's topic.
    pub will_topic: String,
    /// The will's payload.
    pub will_payload: String,
    /// The will's QoS.
    pub will_qos: u8,
    /// Whether the will is retained.
    pub will_retain: bool,
    /// How the password signs in.
    pub auth: MqttAuth,
    /// How binary payloads are read.
    pub binary: MqttBinary,
}

impl Default for MqttDraft {
    fn default() -> Self {
        Self::from(&MqttOptions::default())
    }
}

impl From<&MqttOptions> for MqttDraft {
    fn from(options: &MqttOptions) -> Self {
        let will = options.will.as_ref();
        Self {
            client_id: options.client_id.clone().unwrap_or_default(),
            // Blank for the default, as the form starts.
            keep_alive: if options.keep_alive == DEFAULT_KEEP_ALIVE {
                String::new()
            } else {
                options.keep_alive.to_string()
            },
            version: options.version,
            keep_session: options.keep_session,
            will: will.is_some(),
            will_topic: will.map_or_default(|w| w.topic.clone()),
            will_payload: will.map_or_default(|w| w.payload.clone()),
            will_qos: will.map_or(0, |w| w.qos),
            will_retain: will.is_some_and(|w| w.retain),
            auth: options.auth,
            binary: options.binary,
        }
    }
}

/// Why an [`MqttDraft`] can't become [`MqttOptions`], per field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MqttErrors {
    /// Problem with the client id.
    pub client_id: Option<&'static str>,
    /// Problem with the keep-alive.
    pub keep_alive: Option<&'static str>,
    /// Problem with the will's topic.
    pub will_topic: Option<&'static str>,
}

impl MqttDraft {
    /**
     * The options, or what is wrong with them.
     *
     * # Errors
     * A kept session without a client id, a bad keep-alive, a will's topic missing or wildcarded.
     */
    pub fn build(&self) -> Result<MqttOptions, MqttErrors> {
        let mut errors = MqttErrors::default();
        let client_id = crate::connections::draft::non_empty(&self.client_id);
        if self.keep_session && client_id.is_none() {
            errors.client_id = Some("A kept session needs a client id of its own");
        }
        if client_id
            .as_ref()
            .is_some_and(|id| id.len() > MQTT_FIELD_MAX)
        {
            errors.client_id = Some("At most 65,535 bytes");
        }
        let keep_alive = match self.keep_alive.trim() {
            "" => DEFAULT_KEEP_ALIVE,
            text => text.parse().unwrap_or_else(|_| {
                errors.keep_alive = Some("Use 0-65535 seconds (0: never ping)");
                DEFAULT_KEEP_ALIVE
            }),
        };
        let will = self.will.then(|| {
            let topic = self.will_topic.trim();
            if topic.is_empty() {
                errors.will_topic = Some("Enter the will's topic");
            } else if topic.contains(['+', '#']) {
                errors.will_topic = Some("A will's topic has no wildcards");
            } else if topic.len() > MQTT_FIELD_MAX || self.will_payload.len() > MQTT_FIELD_MAX {
                errors.will_topic = Some("A will's topic and payload are at most 65,535 bytes");
            }
            MqttWill {
                topic: topic.to_owned(),
                payload: self.will_payload.clone(),
                qos: self.will_qos.min(2),
                retain: self.will_retain,
            }
        });
        if errors != MqttErrors::default() {
            return Err(errors);
        }
        Ok(MqttOptions {
            client_id,
            keep_alive,
            version: self.version,
            keep_session: self.keep_session,
            will,
            auth: self.auth,
            binary: self.binary,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_draft_is_the_defaults() {
        assert_eq!(MqttDraft::default().build(), Ok(MqttOptions::default()));
        let draft = MqttDraft {
            keep_alive: " ".into(),
            ..MqttDraft::default()
        };
        assert_eq!(draft.build().unwrap().keep_alive, DEFAULT_KEEP_ALIVE);
    }

    #[test]
    fn a_kept_session_needs_a_client_id_and_a_will_a_topic() {
        let errors = MqttDraft {
            keep_session: true,
            keep_alive: "70000".into(),
            will: true,
            will_topic: "a/#".into(),
            ..MqttDraft::default()
        }
        .build()
        .unwrap_err();
        assert!(errors.client_id.is_some());
        assert!(errors.keep_alive.is_some());
        assert!(errors.will_topic.is_some());
        let options = MqttDraft {
            client_id: " plant-ops ".into(),
            keep_session: true,
            version: MqttVersion::V311,
            will: true,
            will_topic: "clients/plant-ops".into(),
            will_payload: "offline".into(),
            will_qos: 1,
            will_retain: true,
            ..MqttDraft::default()
        }
        .build()
        .unwrap();
        assert_eq!(options.client_id.as_deref(), Some("plant-ops"));
        assert_eq!(MqttDraft::from(&options).build(), Ok(options));
        let long = "x".repeat(MQTT_FIELD_MAX + 1);
        let errors = MqttDraft {
            client_id: long.clone(),
            will: true,
            will_topic: "w".into(),
            will_payload: long,
            ..MqttDraft::default()
        }
        .build()
        .unwrap_err();
        assert!(errors.client_id.is_some() && errors.will_topic.is_some());
    }

    #[test]
    fn scram_is_saved_by_its_key() {
        let options = MqttOptions {
            auth: MqttAuth::ScramSha512,
            ..MqttOptions::default()
        };
        let text = toml::to_string(&options).unwrap();
        assert!(text.contains("auth = \"scram-sha512\""), "{text}");
        assert_eq!(toml::from_str::<MqttOptions>(&text).unwrap(), options);
        assert_eq!(
            MqttAuth::from_key("scram-sha256"),
            Some(MqttAuth::ScramSha256)
        );
    }

    #[test]
    fn saved_options_leave_defaults_out() {
        let text = toml::to_string(&MqttOptions::default()).unwrap();
        assert_eq!(text.trim(), "keep_alive = 60");
        let read: MqttOptions = toml::from_str("").unwrap();
        assert_eq!(read, MqttOptions::default());
    }
}
