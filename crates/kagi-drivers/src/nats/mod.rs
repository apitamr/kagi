/*!
 * NATS driver: a client of the server's text protocol over TCP or TLS (the
 * server greets in the clear and the connection turns TLS after).
 *
 * On connect it subscribes to the profile's "Subscribe to" subjects (its
 * database field, a line each; `>` when blank) and `link`'s thread buffers what
 * arrives. The catalog (`tables`) has a namespace per kind; only a bucket's
 * keys and a store's files are edited. A connection through an SSH tunnel is
 * opened again whole rather than reconnected, as its ssh may be gone too.
 *
 * The integration tests need a server and are ignored by default:
 *
 * ```sh
 * docker run -d --rm --name kagi-nats -p 54222:4222 nats:2.10 -js
 * KAGI_TEST_NATS=nats://127.0.0.1:54222 cargo test -p kagi-drivers nats -- --ignored
 * ```
 *
 * The sandbox (`make sandbox`) also runs a server taking only the `NKey`
 * its tests sign in with, `JetStream` in the domain `hub`, and one in
 * operator mode taking only `scripts/sandbox/nats/kagi.creds`:
 *
 * ```sh
 * KAGI_TEST_NATS_NKEY=nats://127.0.0.1:54223 KAGI_TEST_NATS_CREDS=nats://127.0.0.1:54224 \
 *   cargo test -p kagi-drivers nats -- --ignored
 * ```
 */

mod buffer;
mod command;
mod jetstream;
mod kv;
mod link;
mod nkeys;
mod objects;
mod proto;
mod streams;
mod tables;

use crate::{
    net::wire::lock,
    shared::held_rows::{self as rows, result},
};

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use kagi_core::{
    BrowseRequest, Canceller, Catalog, ConnectionProfile, Driver, EditTarget, Engine, Error,
    Namespace, QueryRequest, Result, ResultSet, RowChange, Session, TableStructure, Value,
};

use self::{
    command::{Command, Kv},
    jetstream::{JetStream, KV_PREFIX, OBJECT_PREFIX},
    link::{Dial, Link, Subscribed},
    proto::Connect,
    tables::{KV_NAMESPACE, OBJECTS_NAMESPACE, Place, STREAMS_NAMESPACE, SUBJECTS_NAMESPACE},
};

const ANSWER_WITHIN: Duration = Duration::from_secs(10);
/// The subject subscribed to when the profile names none.
const EVERYTHING: &str = ">";

/// Connects to NATS servers.
pub struct NatsDriver;

impl Driver for NatsDriver {
    fn engine(&self) -> Engine {
        Engine::Nats
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        Ok(Box::new(open(profile, password)?))
    }
}

fn open(profile: &ConnectionProfile, password: Option<&str>) -> Result<NatsSession> {
    let tls = crate::net::rustls_config::config(&profile.tls)?;
    let port = profile
        .effective_port()
        .ok_or_else(|| Error::Connection("Give the server's port".into()))?;
    let options = profile.nats.clone().unwrap_or_default();
    if let Some(problem) = options
        .domain
        .as_deref()
        .and_then(kagi_core::NatsOptions::domain_problem)
    {
        return Err(Error::Connection(problem.into()));
    }
    let user = profile.username.clone().filter(|user| !user.is_empty());
    let password = password.filter(|p| !p.is_empty()).map(str::to_owned);
    let (signer, user, password) = sign_in(options.credentials.as_deref(), user, password)?;
    let (pass, auth_token) = match &user {
        Some(_) => (password, None),
        None => (None, password),
    };
    let link = Link::open(Dial {
        host: profile.host.clone(),
        port,
        via: profile.via,
        tls,
        connect: Connect {
            verbose: false,
            pedantic: false,
            tls_required: false,
            name: format!("Kagi {}", env!("CARGO_PKG_VERSION")),
            lang: "rust",
            version: env!("CARGO_PKG_VERSION"),
            protocol: 1,
            headers: true,
            no_responders: true,
            echo: true,
            user,
            pass,
            auth_token,
            jwt: None,
            nkey: None,
            sig: None,
        },
        signer,
    })?;
    let mut session = NatsSession {
        link: Arc::new(link),
        recent: None,
        bucket_listed: None,
        stream_scanned: None,
        writes: Arc::new(AtomicU64::new(0)),
        api: jetstream::api_prefix(options.domain.as_deref()),
        read_only: false,
        cancelled: Arc::new(AtomicBool::new(false)),
    };
    let subjects = subscribe_to(profile.database.as_deref());
    session.subscribe_all(&subjects, None).map_err(|error| {
        Error::Connection(format!("Subscribing to {}: {error}", subjects.join(", ")))
    })?;
    Ok(session)
}

/// A credentials file's JWT and key; else a password with no user that is an `NKey` seed; else the user and password (a password alone a token).
fn sign_in(
    credentials: Option<&str>,
    user: Option<String>,
    password: Option<String>,
) -> Result<(Option<nkeys::Signer>, Option<String>, Option<String>)> {
    if let Some(path) = credentials {
        if user.is_some() || password.is_some() {
            return Err(Error::Connection(
                "Sign in with a credentials file or a user and password, not both: clear one"
                    .into(),
            ));
        }
        let path = crate::home_path(path);
        let text = std::fs::read_to_string(&path).map_err(|error| {
            Error::Connection(format!("The credentials file {}: {error}", path.display()))
        })?;
        return Ok((Some(nkeys::Signer::from_creds(&text)?), None, None));
    }
    match password {
        Some(seed) if user.is_none() && nkeys::is_seed(&seed) => {
            Ok((Some(nkeys::Signer::from_seed(&seed)?), None, None))
        }
        password => Ok((None, user, password)),
    }
}

/// The subjects "Subscribe to" names, a line each, `>` when blank.
fn subscribe_to(database: Option<&str>) -> Vec<String> {
    let subjects: Vec<String> = database
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|subject| !subject.is_empty())
        .map(str::to_owned)
        .collect();
    if subjects.is_empty() {
        vec![EVERYTHING.to_owned()]
    } else {
        subjects
    }
}

/// An open connection.
pub struct NatsSession {
    link: Arc<Link>,
    /// What an object store's page or count listed, for the other of the pair.
    recent: Option<crate::shared::object_browser::Recent>,
    /// The bucket last listed, kept while its stream is unchanged.
    bucket_listed: Option<Arc<kv::Listed>>,
    /// A filtered page's read of a stream, kept while the stream is unchanged.
    stream_scanned: Option<streams::Scanned>,
    /// Object store writes so far, so a listing kept from before one is known to be stale.
    writes: Arc<AtomicU64>,
    api: String,
    read_only: bool,
    /// Set by Stop, so a command gives up waiting for the server.
    cancelled: Arc<AtomicBool>,
}

impl NatsSession {
    fn cancelled(&self) -> impl Fn() -> bool + use<> {
        let cancelled = self.cancelled.clone();
        move || cancelled.load(Ordering::SeqCst)
    }

    fn with_js<T>(&self, work: impl FnOnce(&JetStream) -> Result<T>) -> Result<T> {
        let cancelled = self.cancelled();
        work(&JetStream {
            link: &self.link,
            cancelled: &cancelled,
            api: &self.api,
        })
    }

    fn refuse_if_read_only(&self, what: &str) -> Result<()> {
        if self.read_only {
            return Err(Error::Query(format!(
                "This connection is read-only: {what} is refused."
            )));
        }
        Ok(())
    }

    fn subscriptions(&self) -> std::sync::MutexGuard<'_, Vec<Subscribed>> {
        lock(&self.link.shared.subscriptions)
    }

    fn lock_buffer(&self) -> std::sync::MutexGuard<'_, buffer::Buffer> {
        lock(&self.link.shared.buffer)
    }

    /// Subscribes to each of `subjects` in one write, waiting until the server took them.
    fn subscribe_all(&mut self, subjects: &[String], queue: Option<&str>) -> Result<()> {
        let mut bytes = Vec::new();
        let mut sids = Vec::new();
        for subject in subjects {
            let sid = self.link.shared.sid();
            bytes.extend(proto::subscribe(subject, queue, sid));
            self.subscriptions().push(Subscribed {
                subject: subject.clone(),
                queue: queue.map(str::to_owned),
                sid,
            });
            sids.push(sid);
        }
        let cancelled = self.cancelled();
        if let Err(error) = self.link.write_flushed(&bytes, ANSWER_WITHIN, &cancelled) {
            self.subscriptions().retain(|s| !sids.contains(&s.sid));
            return Err(error);
        }
        Ok(())
    }

    fn subscribe(&mut self, subject: String, queue: Option<String>) -> Result<ResultSet> {
        self.subscribe_all(std::slice::from_ref(&subject), queue.as_deref())?;
        Ok(result(
            &["subject", "queue", "status"],
            vec![vec![
                Value::Text(subject),
                queue.map_or(Value::Null, Value::Text),
                Value::Text("subscribed".into()),
            ]],
        ))
    }

    fn unsubscribe(&mut self, subject: &str) -> Result<ResultSet> {
        let gone: Vec<u64> = self
            .subscriptions()
            .iter()
            .filter(|s| s.subject == subject)
            .map(|s| s.sid)
            .collect();
        if gone.is_empty() {
            return Err(Error::Query(format!("Not subscribed to {subject}")));
        }
        for sid in &gone {
            self.link.write(&proto::unsubscribe(*sid))?;
        }
        self.subscriptions().retain(|s| !gone.contains(&s.sid));
        Ok(result(
            &["subject", "status"],
            vec![vec![
                Value::Text(subject.to_owned()),
                Value::Text("unsubscribed".into()),
            ]],
        ))
    }

    fn fits(&self, payload: &[u8]) -> Result<()> {
        let max = lock(&self.link.shared.info).max_payload;
        if max > 0 && payload.len() as u64 > max.unsigned_abs() {
            return Err(Error::Query(format!(
                "The payload is {} bytes; the server takes up to {max}",
                payload.len()
            )));
        }
        Ok(())
    }

    fn publish(&mut self, subject: &str, payload: &[u8]) -> Result<ResultSet> {
        self.refuse_if_read_only("publishing")?;
        self.fits(payload)?;
        let cancelled = self.cancelled();
        self.link.write_flushed(
            &proto::publish(subject, None, None, payload),
            ANSWER_WITHIN,
            &cancelled,
        )?;
        Ok(result(
            &["subject", "size", "status"],
            vec![vec![
                Value::Text(subject.to_owned()),
                rows::int(payload.len() as u64),
                Value::Text("sent".into()),
            ]],
        ))
    }

    fn request(&mut self, subject: &str, payload: &[u8]) -> Result<ResultSet> {
        self.refuse_if_read_only("a request")?;
        self.fits(payload)?;
        let started = Instant::now();
        let replies = self.link.ask(subject, None, payload)?;
        let cancelled = self.cancelled();
        let reply = replies.next(ANSWER_WITHIN, &cancelled)?;
        if reply.status() == Some(503) {
            return Err(Error::Query(format!("No one answers {subject}")));
        }
        let took = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(result(
            &["subject", "size", "payload", "headers", "took_ms"],
            vec![vec![
                Value::Text(reply.subject),
                rows::int(reply.payload.len() as u64),
                rows::payload(&reply.payload),
                rows::headers(&reply.headers.map_or_default(|h| h.fields)),
                rows::int(took),
            ]],
        ))
    }

    fn run(&mut self, command: Command) -> Result<ResultSet> {
        match command {
            Command::Publish { subject, payload } => self.publish(&subject, &payload),
            Command::Request { subject, payload } => self.request(&subject, &payload),
            Command::Subscribe { subject, queue } => self.subscribe(subject, queue),
            Command::Unsubscribe { subject } => self.unsubscribe(&subject),
            Command::Subscriptions => Ok(result(
                &["subject", "queue"],
                self.subscriptions()
                    .iter()
                    .map(|s| {
                        vec![
                            Value::Text(s.subject.clone()),
                            s.queue.clone().map_or(Value::Null, Value::Text),
                        ]
                    })
                    .collect(),
            )),
            Command::Clear => {
                let mut buffer = self.lock_buffer();
                let cleared = buffer.len();
                buffer.clear();
                drop(buffer);
                self.link.shared.changed();
                Ok(ResultSet {
                    rows_affected: Some(cleared as u64),
                    ..ResultSet::default()
                })
            }
            Command::Streams => self.with_js(|js| {
                Ok(result(
                    &[
                        "stream",
                        "subjects",
                        "messages",
                        "bytes",
                        "first_seq",
                        "last_seq",
                        "consumers",
                        "storage",
                    ],
                    js.streams()?
                        .into_iter()
                        .map(|s| {
                            vec![
                                Value::Text(s.name),
                                Value::Text(s.subjects.join(", ")),
                                rows::int(s.messages),
                                rows::int(s.bytes),
                                rows::int(s.first_seq),
                                rows::int(s.last_seq),
                                rows::int(s.consumers),
                                Value::Text(s.storage),
                            ]
                        })
                        .collect(),
                ))
            }),
            Command::Stream {
                name,
                subject,
                last,
            } => self.with_js(|js| {
                let info = js.stream(&name)?;
                let start = info
                    .last_seq
                    .saturating_sub(streams::SCAN_CAP.max(last) as u64)
                    .saturating_add(1)
                    .max(info.first_seq);
                let mut stored = js.read(
                    &name,
                    jetstream::From::Seq(start),
                    subject.as_deref(),
                    streams::SCAN_CAP.max(last),
                )?;
                let keep = stored.len().saturating_sub(last);
                stored.drain(..keep);
                let def = Place::Stream(name).def();
                Ok(ResultSet {
                    columns: rows::columns(&def),
                    rows: stored.iter().rev().map(streams::row).collect(),
                    ..ResultSet::default()
                })
            }),
            Command::Kv(kv) => self.run_kv(kv),
            Command::Info => Ok(self.info()),
        }
    }

    fn run_kv(&mut self, command: Kv) -> Result<ResultSet> {
        if matches!(command, Kv::Put { .. } | Kv::Delete { .. }) {
            self.refuse_if_read_only("writing a key")?;
        }
        // A bucket's keys as its table lists them, kept for its pages.
        let listed = match &command {
            Kv::Keys { bucket } => Some(self.bucket_listed(bucket)?),
            _ => None,
        };
        self.with_js(|js| match command {
            Kv::Buckets => Ok(result(
                &["bucket", "keys", "bytes"],
                js.streams()?
                    .into_iter()
                    .filter_map(|s| {
                        let bucket = s.name.strip_prefix(KV_PREFIX)?.to_owned();
                        Some(vec![
                            Value::Text(bucket),
                            rows::int(s.subjects_count),
                            rows::int(s.bytes),
                        ])
                    })
                    .collect(),
            )),
            Kv::Keys { bucket } => {
                let Some(listed) = listed.clone() else {
                    return Err(Error::Query(format!("Bucket {bucket} wasn't read")));
                };
                Ok(ResultSet {
                    columns: rows::columns(&Place::Bucket(bucket).def()),
                    rows: listed.entries.iter().map(kv::Entry::row).collect(),
                    scan_cap: listed.capped.then_some(kv::KEY_CAP as u64),
                    ..ResultSet::default()
                })
            }
            Kv::Get { bucket, key } => {
                let def = Place::Bucket(bucket.clone()).def();
                Ok(ResultSet {
                    columns: rows::columns(&def),
                    rows: kv::get(js, &bucket, &key)?
                        .iter()
                        .map(kv::Entry::row)
                        .collect(),
                    ..ResultSet::default()
                })
            }
            Kv::History { bucket, key } => Ok(result(
                &["revision", "updated", "operation", "value"],
                kv::history(js, &bucket, &key)?
                    .iter()
                    .map(|s| {
                        vec![
                            rows::int(s.seq),
                            s.time.map_or(Value::Null, |at| Value::Text(rows::when(at))),
                            Value::Text(s.header("KV-Operation").unwrap_or("PUT").to_owned()),
                            rows::payload(&s.payload),
                        ]
                    })
                    .collect(),
            )),
            Kv::Put {
                bucket,
                key,
                value,
                create,
            } => {
                let ack = if create {
                    kv::create(js, &bucket, &key, &value)?
                } else {
                    kv::put(js, &bucket, &key, &value, None)?
                };
                Ok(written(
                    &key,
                    ack.seq,
                    if create { "created" } else { "put" },
                ))
            }
            Kv::Delete { bucket, key, purge } => {
                let ack = kv::delete(js, &bucket, &key, purge, None)?;
                Ok(written(
                    &key,
                    ack.seq,
                    if purge { "purged" } else { "deleted" },
                ))
            }
        })
    }

    /// `bucket`'s keys: those listed last while its stream stands where it did, else read again.
    fn bucket_listed(&mut self, bucket: &str) -> Result<Arc<kv::Listed>> {
        let kept = self.bucket_listed.clone();
        let listed = self.with_js(|js| {
            let mark = js.stream(&kv::stream_of(bucket))?.mark();
            if let Some(kept) = kept.filter(|k| k.bucket == bucket && k.mark == mark) {
                return Ok(kept);
            }
            let (entries, capped) = kv::entries(js, bucket, kv::KEY_CAP)?;
            Ok(Arc::new(kv::Listed {
                bucket: bucket.to_owned(),
                mark,
                entries,
                capped,
            }))
        })?;
        self.bucket_listed = Some(listed.clone());
        Ok(listed)
    }

    fn info(&self) -> ResultSet {
        let info = lock(&self.link.shared.info).clone();
        let row = |field: &str, value: String| vec![Value::Text(field.into()), Value::Text(value)];
        result(
            &["field", "value"],
            vec![
                row("server", info.server_name),
                row("id", info.server_id),
                row("version", info.version),
                row("max_payload", info.max_payload.to_string()),
                row("jetstream", info.jetstream.to_string()),
                row("headers", info.headers.to_string()),
                row("tls", info.tls_required.to_string()),
                row("auth_required", info.auth_required.to_string()),
            ],
        )
    }
}

impl Session for NatsSession {
    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(crate::FlagStop(self.cancelled.clone()))
    }

    fn files(&self) -> Option<Arc<dyn kagi_core::Files>> {
        Some(Arc::new(objects::NatsFiles {
            link: self.link.clone(),
            writes: self.writes.clone(),
            api: self.api.clone(),
        }))
    }

    fn arrivals(&self) -> Option<Arc<dyn kagi_core::Arrivals>> {
        Some(self.link.shared.clone())
    }

    fn catalog(&mut self) -> Result<Catalog> {
        self.link.alive()?;
        self.cancelled.store(false, Ordering::SeqCst);
        let mut namespaces = vec![Namespace {
            name: SUBJECTS_NAMESPACE.into(),
            tables: vec![Place::Messages.def(), Place::Subjects.def()],
            ..Namespace::default()
        }];
        let streams = self.with_js(|js| {
            Ok(if js.enabled()? {
                js.streams()?
            } else {
                Vec::new()
            })
        });
        // A reconnecting server still browses what arrived.
        let streams = match streams {
            Ok(streams) => streams,
            Err(Error::Query(_)) if self.link.check().is_err() => Vec::new(),
            Err(error) => return Err(error),
        };
        let mut groups = [
            (STREAMS_NAMESPACE, Vec::new()),
            (KV_NAMESPACE, Vec::new()),
            (OBJECTS_NAMESPACE, Vec::new()),
        ];
        for stream in streams {
            let place = if let Some(bucket) = stream.name.strip_prefix(KV_PREFIX) {
                Place::Bucket(bucket.to_owned())
            } else if let Some(store) = stream.name.strip_prefix(OBJECT_PREFIX) {
                Place::Store(store.to_owned())
            } else {
                Place::Stream(stream.name.clone())
            };
            let at = match place {
                Place::Bucket(_) => 1,
                Place::Store(_) => 2,
                _ => 0,
            };
            groups[at].1.push(place.def());
        }
        namespaces.extend(
            groups
                .into_iter()
                .filter(|(_, tables)| !tables.is_empty())
                .map(|(name, tables)| Namespace {
                    name: name.into(),
                    tables,
                    ..Namespace::default()
                }),
        );
        Ok(Catalog {
            namespaces,
            ..Catalog::default()
        })
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        Ok(Place::of(namespace, table)?.structure())
    }

    fn server_version(&mut self) -> Option<String> {
        let info = lock(&self.link.shared.info).clone();
        Some(format!(
            "nats-server {} ({})",
            info.version, info.server_name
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
        self.cancelled.store(false, Ordering::SeqCst);
        let place = Place::of(request.namespace.as_deref(), &request.table.name)?;
        let def = place.def();
        match &place {
            Place::Messages | Place::Subjects => {
                let buffer = self.lock_buffer();
                let mut set = match place {
                    Place::Messages => {
                        rows::page(&def, buffer.messages().rev(), message_row, request)?
                    }
                    _ => rows::page(&def, buffer.subjects().iter(), subject_row, request)?,
                };
                if buffer.dropped() > 0 && place == Place::Messages {
                    set.scan_cap = Some(buffer::MESSAGE_CAP as u64);
                }
                Ok(set)
            }
            Place::Stream(name) => {
                let mut scanned = self.stream_scanned.take();
                let page = self.with_js(|js| {
                    let info = js.stream(name)?;
                    streams::browse(js, &info, &def, request, &mut scanned)
                });
                self.stream_scanned = scanned;
                page
            }
            Place::Bucket(bucket) => {
                let listed = self.bucket_listed(bucket)?;
                let mut set = rows::page(&def, listed.entries.iter(), kv::Entry::row, request)?;
                set.scan_cap = listed.capped.then_some(kv::KEY_CAP as u64);
                Ok(set)
            }
            Place::Store(store) => {
                let mut recent = self.recent.take();
                let writes = self.writes.load(Ordering::SeqCst);
                let page = self.with_js(|js| {
                    let lister = objects::Store::new(js, store);
                    crate::shared::object_browser::browse(&lister, request, &mut recent, writes)
                });
                self.recent = recent;
                page
            }
        }
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        self.link.alive()?;
        let place = Place::of(request.namespace.as_deref(), &request.table.name)?;
        let def = place.def();
        match &place {
            Place::Messages if request.filters.iter().all(Vec::is_empty) => {
                Ok(self.lock_buffer().len() as u64)
            }
            Place::Messages => {
                let buffer = self.lock_buffer();
                rows::count(&def, buffer.messages(), message_row, request)
            }
            Place::Subjects => {
                let buffer = self.lock_buffer();
                rows::count(&def, buffer.subjects().iter(), subject_row, request)
            }
            Place::Stream(name) => {
                let mut scanned = self.stream_scanned.take();
                let count = self.with_js(|js| {
                    let info = js.stream(name)?;
                    streams::count(js, &info, &def, request, &mut scanned)
                });
                self.stream_scanned = scanned;
                count
            }
            Place::Bucket(bucket) => {
                let listed = self.bucket_listed(bucket)?;
                rows::count(&def, listed.entries.iter(), kv::Entry::row, request)
            }
            Place::Store(store) => {
                let mut recent = self.recent.take();
                let writes = self.writes.load(Ordering::SeqCst);
                let count = self.with_js(|js| {
                    let lister = objects::Store::new(js, store);
                    crate::shared::object_browser::count(&lister, request, &mut recent, writes)
                });
                self.recent = recent;
                count
            }
        }
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        self.cancelled.store(false, Ordering::SeqCst);
        match Place::of(target.namespace.as_deref(), &target.table)? {
            Place::Bucket(bucket) => {
                self.refuse_if_read_only("writing a key")?;
                self.with_js(|js| kv::apply(js, &bucket, changes))
            }
            Place::Store(store) => {
                self.refuse_if_read_only("deleting files")?;
                self.writes.fetch_add(1, Ordering::SeqCst);
                let stop = self.cancelled.clone();
                self.with_js(|js| {
                    let lister = objects::Store::new(js, &store);
                    crate::shared::object_browser::apply(&lister, changes, &stop)
                })
            }
            _ => Err(Error::Query(
                "Only a key-value bucket's keys and a store's files change here: publish a \
                 message with PUB in a query tab."
                    .into(),
            )),
        }
    }

    fn set_read_only(&mut self, read_only: bool) -> Result<()> {
        self.read_only = read_only;
        Ok(())
    }
}

fn message_row(m: &buffer::Message) -> Vec<Value> {
    vec![
        rows::int(m.seq),
        Value::Text(rows::when(m.received)),
        Value::Text(m.subject.clone()),
        m.reply.clone().map_or(Value::Null, Value::Text),
        rows::int(m.payload.len() as u64),
        rows::payload(&m.payload),
        rows::headers(&m.headers),
        Value::Text(m.matched.clone()),
    ]
}

fn subject_row((name, s): (&String, &buffer::Subject)) -> Vec<Value> {
    vec![
        Value::Text(name.clone()),
        rows::int(s.messages),
        Value::Text(rows::when(s.last)),
        rows::int(s.last_size as u64),
    ]
}

fn written(key: &str, revision: u64, status: &str) -> ResultSet {
    result(
        &["key", "revision", "status"],
        vec![vec![
            Value::Text(key.to_owned()),
            rows::int(revision),
            Value::Text(status.to_owned()),
        ]],
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn blank_subscribes_to_everything() {
        assert_eq!(subscribe_to(None), [">"]);
        assert_eq!(subscribe_to(Some(" a.b \n\n c.> ")), ["a.b", "c.>"]);
    }
}
