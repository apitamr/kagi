/*!
 * MQTT driver: its own client of the protocol (3.1.1 and 5.0, the newer
 * tried first), over TCP or TLS.
 *
 * It subscribes to the profile's "Subscribe to" filters (its database field,
 * a line each; `#` when blank, which leaves out `$SYS`), keeps what arrives
 * in a capped buffer (`link`), and browses it as two read-only tables
 * (`tables`). The query tab takes commands a line each (`command`).
 *
 * The integration tests need a broker and are ignored by default:
 *
 * ```sh
 * docker run -d --rm --name kagi-mqtt -p 51883:1883 eclipse-mosquitto:2 \
 *   mosquitto -c /mosquitto-no-auth.conf
 * KAGI_TEST_MQTT=mqtt://127.0.0.1:51883 cargo test -p kagi-drivers mqtt -- --ignored
 * ```
 *
 * With the sandbox's brokers running (`make sandbox`),
 * `KAGI_TEST_MQTT_SECURE=127.0.0.1` runs the login and TLS tests too, and
 * `KAGI_TEST_MQTT_SCRAM=mqtt://kagi:Kagi_sandbox_2026@127.0.0.1:51885`
 * the SCRAM ones against its EMQX.
 */

mod buffer;
mod command;
mod decode;
mod link;
mod packet;
mod series;
mod tables;

use std::{
    hash::{BuildHasher as _, Hasher as _},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use kagi_core::{
    BrowseRequest, Canceller, Catalog, Column, ConnectionProfile, Driver, EditTarget, Engine,
    EngineForm, Error, MqttAuth, MqttVersion, Namespace, QueryRequest, Result, ResultSet,
    RowChange, Session, TableStructure, Value,
};

use self::{
    command::Command,
    link::{Dial, Link, Subscribed, Wait},
    packet::{Connect, Publish, Version, Will},
    tables::Table,
};
use crate::net::{scram::Hash, wire::lock};

const ANSWER_WITHIN: Duration = Duration::from_secs(10);
const EVERYTHING: &str = "#";

/// Connects to MQTT brokers.
pub struct MqttDriver;

impl Driver for MqttDriver {
    fn engine(&self) -> Engine {
        Engine::Mqtt
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        let tls = crate::net::rustls_config::config(&profile.tls)?;
        let port = profile
            .port
            .or_else(|| EngineForm(Engine::Mqtt).port_for_tls(profile.tls.mode))
            .or_else(|| profile.effective_port())
            .ok_or_else(|| Error::Connection("Give the broker's port".into()))?;
        let options = profile.mqtt.clone().unwrap_or_default();
        fits(profile, &options, password)?;
        let (versions, scram) = sign_in(&options, password)?;
        let session_expiry = if options.keep_session {
            kagi_core::SESSION_KEPT_FOR
        } else {
            0
        };
        let link = Link::open(Dial {
            host: profile.host.clone(),
            port,
            via: profile.via,
            tls,
            connect: Connect {
                version: Version::V5,
                // A kept session is found again by its id.
                client_id: options.client_id.clone().unwrap_or_else(|| {
                    if options.keep_session {
                        kept_client_id(&profile.id.0)
                    } else {
                        client_id()
                    }
                }),
                keep_alive: options.keep_alive,
                username: profile.username.clone().filter(|user| !user.is_empty()),
                // With SCRAM only its proof goes, never the password.
                password: password.filter(|_| scram.is_none()).map(str::to_owned),
                session_expiry,
                will: options.will.map(|will| Will {
                    topic: will.topic,
                    payload: will.payload.into_bytes(),
                    qos: will.qos,
                    retain: will.retain,
                }),
                auth: None,
            },
            versions,
            shared_id: options.client_id.is_some() || options.keep_session,
            scram,
        })?;
        lock(&link.shared.buffer).protobuf = options.binary == kagi_core::MqttBinary::Protobuf;
        let mut session = MqttSession {
            link,
            host: profile.host.clone(),
            read_only: false,
            cancelled: Arc::new(AtomicBool::new(false)),
        };
        let filters = subscribe_to(profile.database.as_deref());
        let (_, refused) = session
            .subscribe(filters, 0)
            .map_err(|error| Error::Connection(format!("Subscribing failed: {error}")))?;
        // A filter left out would only show as messages that never come.
        if !refused.is_empty() {
            return Err(Error::Connection(format!(
                "The broker refused to subscribe to {}; change Subscribe to.",
                refused.join("; ")
            )));
        }
        Ok(Box::new(session))
    }
}

/// Refuses fields longer than MQTT's two-byte lengths carry, rather than cut them.
fn fits(
    profile: &ConnectionProfile,
    options: &kagi_core::MqttOptions,
    password: Option<&str>,
) -> Result<()> {
    let fields = [
        ("The client id", options.client_id.as_deref()),
        ("The user name", profile.username.as_deref()),
        ("The password", password),
        (
            "The will's topic",
            options.will.as_ref().map(|w| w.topic.as_str()),
        ),
        (
            "The will's payload",
            options.will.as_ref().map(|w| w.payload.as_str()),
        ),
    ];
    if let Some((what, _)) = fields
        .iter()
        .find(|(_, text)| text.is_some_and(|t| t.len() > kagi_core::MQTT_FIELD_MAX))
    {
        return Err(Error::Connection(format!(
            "{what} is longer than MQTT's 65,535 bytes"
        )));
    }
    Ok(())
}

/// The versions to try, and SCRAM's hash and password where it signs in by SCRAM.
fn sign_in(
    options: &kagi_core::MqttOptions,
    password: Option<&str>,
) -> Result<(MqttVersion, Option<(Hash, String)>)> {
    let scram = match options.auth {
        MqttAuth::Password => None,
        MqttAuth::ScramSha256 => Some(Hash::Sha256),
        MqttAuth::ScramSha512 => Some(Hash::Sha512),
    };
    // Enhanced authentication is 5.0's: Auto means 5.0 then.
    let versions = match (scram, options.version) {
        (Some(_), MqttVersion::V311) => {
            return Err(Error::Connection(
                "SCRAM signs in over MQTT 5.0 only: set Protocol to Auto or 5.0".into(),
            ));
        }
        (Some(_), _) => MqttVersion::V5,
        (None, version) => version,
    };
    let scram = match (scram, password) {
        (Some(hash), Some(password)) => Some((hash, password.to_owned())),
        (Some(_), None) => {
            return Err(Error::Connection(
                "SCRAM signs in with a password: enter one".into(),
            ));
        }
        (None, _) => None,
    };
    Ok((versions, scram))
}

/// A filter a line (a comma, a space, even a `;` may be part of a topic), `#` when blank.
fn subscribe_to(database: Option<&str>) -> Vec<String> {
    let filters: Vec<String> = database
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|filter| !filter.is_empty())
        .map(str::to_owned)
        .collect();
    if filters.is_empty() {
        vec![EVERYTHING.to_owned()]
    } else {
        filters
    }
}

/**
 * Random, so two windows never take each other's place (a broker drops the
 * older of two with one id).
 */
fn client_id() -> String {
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    format!("kagi-{:012x}", hasher.finish() & 0xFFFF_FFFF_FFFF)
}

/// The same for `profile` every time (FNV-1a), so a kept session is found again.
fn kept_client_id(profile: &str) -> String {
    let hash = profile
        .bytes()
        .fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
        });
    format!("kagi-{:012x}", hash & 0xFFFF_FFFF_FFFF)
}

/// An open connection.
pub struct MqttSession {
    link: Link,
    host: String,
    read_only: bool,
    /// Set by Stop, so a command gives up waiting for the broker.
    cancelled: Arc<AtomicBool>,
}

impl MqttSession {
    fn packet_id(&self) -> u16 {
        self.link.shared.packet_id()
    }

    fn subscriptions(&self) -> std::sync::MutexGuard<'_, Vec<Subscribed>> {
        lock(&self.link.shared.subscriptions)
    }

    fn send(&self, bytes: Vec<u8>, wait: Wait) -> Result<Vec<u8>> {
        let cancelled = self.cancelled.clone();
        self.link.send(bytes, wait, ANSWER_WITHIN, &move || {
            cancelled.load(Ordering::SeqCst)
        })
    }

    /// A row per filter saying what the broker granted, and the refusals on their own.
    fn subscribe(&mut self, filters: Vec<String>, qos: u8) -> Result<(ResultSet, Vec<String>)> {
        let id = self.packet_id();
        // One identifier for the packet's filters, as 5.0 gives it.
        let tag = self.link.tags.then(|| self.link.shared.tag());
        let bytes = packet::subscribe(self.link.version, id, &filters, qos, tag);
        let codes = self.send(bytes, Wait::SubAck(id))?;
        let granted = Granted::of(filters, &codes);
        for (filter, qos) in &granted.subscribed {
            let mut subscriptions = self.subscriptions();
            subscriptions.retain(|kept| kept.filter != *filter);
            subscriptions.push(Subscribed {
                filter: filter.clone(),
                qos: *qos,
                tag,
            });
        }
        if granted.subscribed.is_empty() {
            return Err(Error::Query(format!(
                "The broker refused {}",
                granted.refused.join("; ")
            )));
        }
        Ok((
            result(&["filter", "qos", "status"], granted.rows),
            granted.refused,
        ))
    }

    fn unsubscribe(&mut self, filters: Vec<String>) -> Result<ResultSet> {
        let id = self.packet_id();
        let bytes = packet::unsubscribe(self.link.version, id, &filters);
        // 3.1.1's acknowledgement has no codes: each went.
        let codes = self.send(bytes, Wait::UnsubAck(id))?;
        let mut rows = Vec::new();
        for (i, filter) in filters.into_iter().enumerate() {
            let code = codes.get(i).copied().unwrap_or(0);
            let status = if code >= 0x80 {
                format!("refused: {}", packet::subscribe_refusal(code))
            } else {
                self.subscriptions().retain(|kept| kept.filter != filter);
                let gone = if code == 0x11 {
                    "wasn't subscribed"
                } else {
                    "unsubscribed"
                };
                gone.to_owned()
            };
            rows.push(vec![Value::Text(filter), Value::Text(status)]);
        }
        Ok(result(&["filter", "status"], rows))
    }

    fn publish(&mut self, topic: &str, payload: &[u8], qos: u8, retain: bool) -> Result<ResultSet> {
        if self.read_only {
            return Err(Error::Query(
                "This connection is read-only: publishing is refused.".into(),
            ));
        }
        let id = (qos > 0).then(|| self.packet_id());
        let bytes = packet::publish(
            self.link.version,
            &Publish {
                topic,
                payload,
                qos,
                retain,
                id,
            },
        );
        let wait = match (qos, id) {
            (1, Some(id)) => Wait::PubAck(id),
            (2, Some(id)) => Wait::PubComp(id),
            _ => Wait::Nothing,
        };
        self.send(bytes, wait)?;
        let status = match (retain, payload.is_empty()) {
            (true, true) => "retained message cleared",
            (true, false) => "published and retained",
            _ if qos == 0 => "sent",
            _ => "published",
        };
        Ok(result(
            &["topic", "qos", "size", "status"],
            vec![vec![
                Value::Text(topic.to_owned()),
                Value::Int(i64::from(qos)),
                Value::Int(i64::try_from(payload.len()).unwrap_or(i64::MAX)),
                Value::Text(status.into()),
            ]],
        ))
    }

    fn run(&mut self, command: Command) -> Result<ResultSet> {
        match command {
            Command::Publish {
                topic,
                payload,
                qos,
                retain,
            } => self.publish(&topic, &payload, qos, retain),
            Command::Subscribe { filters, qos } => Ok(self.subscribe(filters, qos)?.0),
            Command::Unsubscribe { filters } => self.unsubscribe(filters),
            Command::Subscriptions => Ok(result(
                &["filter", "qos", "identifier"],
                self.subscriptions()
                    .iter()
                    .map(|s| {
                        vec![
                            Value::Text(s.filter.clone()),
                            Value::Int(i64::from(s.qos)),
                            s.tag.map_or(Value::Null, |tag| Value::Int(i64::from(tag))),
                        ]
                    })
                    .collect(),
            )),
            Command::Series { filter, path } => {
                series::series(&self.lock_buffer(), &filter, path.as_deref())
            }
            Command::Clear => {
                let mut buffer = self.lock_buffer();
                let cleared = buffer.len();
                buffer.clear();
                self.link.shared.changed();
                Ok(ResultSet {
                    rows_affected: Some(cleared as u64),
                    ..ResultSet::default()
                })
            }
        }
    }

    fn lock_buffer(&self) -> std::sync::MutexGuard<'_, buffer::Buffer> {
        lock(&self.link.shared.buffer)
    }
}

impl Session for MqttSession {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(crate::FlagStop(self.cancelled.clone()))
    }

    fn arrivals(&self) -> Option<Arc<dyn kagi_core::Arrivals>> {
        Some(self.link.shared.clone())
    }

    fn catalog(&mut self) -> Result<Catalog> {
        self.link.alive()?;
        Ok(Catalog {
            namespaces: vec![Namespace {
                name: self.host.clone(),
                tables: vec![Table::Messages.def(), Table::Topics.def()],
                ..Namespace::default()
            }],
            ..Catalog::default()
        })
    }

    fn structure(&mut self, _namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        Ok(Table::named(table)?.structure())
    }

    fn server_version(&mut self) -> Option<String> {
        // A broker reports no version: the protocol and who it took us as.
        Some(format!(
            "{} as {}",
            self.link.version.label(),
            self.link.client_id
        ))
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        self.cancelled.store(false, Ordering::SeqCst);
        let mut last = None;
        for line in kagi_core::command_line::lines(&request.text) {
            let command = command::parse(kagi_core::command_line::words(line)?)?;
            last = Some(self.run(command)?);
        }
        let mut set = last.ok_or_else(|| Error::Query(command::USAGE.into()))?;
        if let Some(limit) = request.row_limit
            && set.rows.len() > limit
        {
            set.rows.truncate(limit);
            set.truncated = true;
        }
        Ok(set)
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        self.link.alive()?;
        let table = Table::named(&request.table.name)?;
        let buffer = self.lock_buffer();
        let mut set = tables::browse(table, &buffer, request)?;
        // Messages dropped to keep the cap may have matched.
        if buffer.dropped() > 0 && matches!(table, Table::Messages) {
            set.scan_cap = Some(buffer::MESSAGE_CAP as u64);
        }
        Ok(set)
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        self.link.alive()?;
        tables::count(
            Table::named(&request.table.name)?,
            &self.lock_buffer(),
            request,
        )
    }

    fn apply(&mut self, _target: &EditTarget, _changes: &[RowChange]) -> Result<u64> {
        Err(Error::Query(
            "Messages received can't be changed: publish one with PUBLISH in a query tab.".into(),
        ))
    }

    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        self.read_only = read_only;
        Ok(())
    }
}

/// What SUBACK's codes say of the filters asked for.
struct Granted {
    rows: Vec<Vec<Value>>,
    subscribed: Vec<(String, u8)>,
    refused: Vec<String>,
}

impl Granted {
    fn of(filters: Vec<String>, codes: &[u8]) -> Self {
        let mut granted = Self {
            rows: Vec::new(),
            subscribed: Vec::new(),
            refused: Vec::new(),
        };
        for (i, filter) in filters.into_iter().enumerate() {
            // A code left out is a refusal: the broker didn't grant it.
            let code = codes.get(i).copied().unwrap_or(0x80);
            if code >= 0x80 {
                let why = packet::subscribe_refusal(code);
                granted.refused.push(format!("{filter}: {why}"));
                granted.rows.push(vec![
                    Value::Text(filter),
                    Value::Null,
                    Value::Text(format!("refused: {why}")),
                ]);
            } else {
                granted.rows.push(vec![
                    Value::Text(filter.clone()),
                    Value::Int(i64::from(code)),
                    Value::Text("subscribed".into()),
                ]);
                granted.subscribed.push((filter, code));
            }
        }
        granted
    }
}

fn result(columns: &[&str], rows: Vec<Vec<Value>>) -> ResultSet {
    ResultSet {
        columns: columns
            .iter()
            .map(|name| Column {
                name: (*name).into(),
                data_type: None,
            })
            .collect(),
        rows,
        ..ResultSet::default()
    }
}

#[cfg(test)]
mod tests;
