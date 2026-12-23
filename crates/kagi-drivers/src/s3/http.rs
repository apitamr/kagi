/*!
 * Talking to an S3 endpoint: each request is a URL rusty-s3 signs (so no
 * headers need signing), sent with ureq. A refusal is an XML `<Error>` with
 * its `<Code>` and `<Message>`.
 */

use std::{
    borrow::Cow,
    io::{self, Read, Write},
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use kagi_core::{ConnectionProfile, Error, Result, checks_certificate};
use rusty_s3::{
    Bucket, Credentials, Method, S3Action, UrlStyle,
    actions::{
        AbortMultipartUpload, CompleteMultipartUpload, CreateMultipartUpload, DeleteObjects,
        DeleteObjectsResponse, GetObject, ListObjectsV2, ObjectIdentifier, PutObject, UploadPart,
        list_objects_v2::ListObjectsV2Response,
    },
};
use ureq::{
    Agent, Body, SendBody,
    http::Response,
    tls::TlsConfig,
    unversioned::{
        resolver::DefaultResolver,
        transport::{ConnectProxyConnector, Connector as _, RustlsConnector},
    },
};
use url::Url;

use super::watch::{Moved, Sockets, Watched};
use crate::net::ureq_tls::{Through, client_config, tls_config};
use crate::shared::object_browser::{Listing, Object};

/**
 * For a listing's page or a preview; a transfer's body is kept by its watcher
 * instead.
 */
const BODY_TIMEOUT: Duration = Duration::from_secs(120);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);
/**
 * Long enough for a slow answer, short enough that one seen in a log is soon
 * useless.
 */
const SIGNED_FOR: Duration = Duration::from_secs(300);
const MAX_LISTING: u64 = 16 * 1024 * 1024;
const STREAM_CHUNK: usize = 64 * 1024;
/// How many times a request is sent before its failure is the caller's.
pub(super) const ATTEMPTS: u32 = 3;

/**
 * Whether `error` is its connection's rather than the store's answer, so the
 * request may go again.
 */
pub(super) fn goes_again(error: &Error) -> bool {
    matches!(error, Error::Connection(_) | Error::Lost(_))
}

/**
 * Runs `send` again while it fails on its connection, [`ATTEMPTS`] times
 * in all, unless `cancel` is set; `before` runs before each try.
 */
pub(super) fn retried<T>(
    cancel: &AtomicBool,
    mut before: impl FnMut(),
    mut send: impl FnMut() -> Result<T>,
) -> Result<T> {
    let mut attempt = 1;
    loop {
        before();
        match send() {
            Err(error)
                if attempt < ATTEMPTS && goes_again(&error) && !cancel.load(Ordering::Relaxed) =>
            {
                attempt += 1;
            }
            done => return done,
        }
    }
}

/**
 * What a transfer's request is sent under: its Cancel, and its watcher's
 * clock.
 */
#[derive(Clone, Copy)]
pub(super) struct Under<'a> {
    pub cancel: &'a AtomicBool,
    pub moved: &'a Moved,
}

/// Keys a listing asks for at a time: the most S3 sends.
pub(super) const PAGE_KEYS: usize = 1000;

/// An endpoint and the credentials its requests are signed with.
pub(super) struct Client {
    agent: Agent,
    /**
     * Makes a transfer's own agent: no limit on a body's time, which its
     * watcher keeps instead.
     */
    config: ureq::config::Config,
    /// An SSH tunnel's end, every request dialling it.
    via: Option<SocketAddr>,
    endpoint: Url,
    region: String,
    style: UrlStyle,
    /// `None`: anonymous requests, for public buckets.
    credentials: Option<Credentials>,
    /**
     * Writes sent so far, so a listing kept from before one is known to be
     * stale; shared with the transfers' clients.
     */
    writes: Arc<AtomicU64>,
}

/**
 * How a bucket joins `endpoint`: as a path when the profile says so, and
 * always under an IP address (`bucket.10.0.0.5` is no host).
 */
pub(super) fn style_for(endpoint: &Url, path_style: bool) -> UrlStyle {
    let by_address = matches!(
        endpoint.host(),
        Some(url::Host::Ipv4(_) | url::Host::Ipv6(_))
    );
    if path_style || by_address {
        UrlStyle::Path
    } else {
        UrlStyle::VirtualHost
    }
}

impl Client {
    /**
     * The endpoint `profile` names, signing with its user as the access key
     * and `secret`.
     *
     * # Errors
     * [`Error::Connection`] for an endpoint that isn't a bare `http(s)` URL.
     */
    pub fn new(profile: &ConnectionProfile, secret: Option<&str>) -> Result<Self> {
        let host = profile.host.trim();
        let endpoint = kagi_core::endpoint_host(host)
            .and_then(|_| Url::parse(host).ok())
            .ok_or_else(|| {
                // Not repeated: a user and secret may be in it.
                Error::Connection(
                    "The endpoint must be an http:// or https:// URL with no path or user in it"
                        .into(),
                )
            })?;
        let store = profile.object_store.as_ref();
        let region = store
            .map(|store| store.region.trim().to_owned())
            .filter(|region| !region.is_empty())
            .unwrap_or_else(|| "us-east-1".to_owned());
        let style = style_for(&endpoint, store.is_some_and(|store| store.path_style));
        let key = profile
            .username
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty());
        let secret = secret.filter(|secret| !secret.is_empty());
        let credentials = match (key, secret) {
            (Some(key), Some(secret)) => Some(Credentials::new(key, secret)),
            // Signed with nothing, S3 would only say the signature is off.
            (Some(key), None) => {
                return Err(Error::Connection(format!(
                    "The access key {key} has no secret key: edit the connection and enter it"
                )));
            }
            (None, _) => None,
        };
        crate::rustls_ready();
        let tls = if endpoint.scheme() == "https" {
            tls_config(&profile.tls, checks_certificate(&profile.tls))?
        } else {
            // Plain HTTP: the TLS files, unused, aren't read.
            TlsConfig::default()
        };
        let config = |body: Option<Duration>| {
            client_config(tls.clone())
                // A server that stops answering, before its body.
                .timeout_recv_response(Some(ANSWER_TIMEOUT))
                .timeout_recv_body(body)
                .build()
        };
        /*
         * A listing's or a preview's body is small: a server that stalls in
         * it is given up. A transfer's may take hours; its watcher stops it.
         */
        let (requests, transfers) = (config(Some(BODY_TIMEOUT)), config(None));
        Ok(Self {
            agent: agent(&requests, profile.via, &Sockets::default()),
            config: transfers,
            via: profile.via,
            endpoint,
            region,
            style,
            credentials,
            writes: Arc::default(),
        })
    }

    /**
     * A client of its own for a transfer, its connections kept in the
     * [`Sockets`] returned so they can be closed under it.
     */
    pub fn for_transfer(&self) -> (Self, Sockets) {
        let sockets = Sockets::default();
        let client = Self {
            agent: agent(&self.config, self.via, &sockets),
            config: self.config.clone(),
            via: self.via,
            endpoint: self.endpoint.clone(),
            region: self.region.clone(),
            style: self.style,
            credentials: self.credentials.clone(),
            writes: self.writes.clone(),
        };
        (client, sockets)
    }

    /// How many writes this client has sent (see `writes`).
    pub fn writes(&self) -> u64 {
        self.writes.load(Ordering::Relaxed)
    }

    /**
     * Counts a write as it starts and again as it ends, so a listing taken
     * meanwhile is stale too.
     */
    fn writing(&self) -> Writing<'_> {
        self.writes.fetch_add(1, Ordering::Relaxed);
        Writing(&self.writes)
    }

    /// Where it is, for messages: the endpoint without a trailing `/`.
    pub fn place(&self) -> &str {
        self.endpoint.as_str().trim_end_matches('/')
    }

    /**
     * The buckets the credentials can see, by name.
     *
     * # Errors
     * [`Error::Connection`] when the endpoint can't be reached,
     * [`Error::Query`] when it refuses.
     */
    pub fn buckets(&self) -> Result<Vec<String>> {
        let url = match &self.credentials {
            Some(credentials) => rusty_s3::signing::sign(
                &jiff::Timestamp::now(),
                Method::Get,
                self.endpoint.clone(),
                credentials.key(),
                credentials.secret(),
                credentials.token(),
                &self.region,
                SIGNED_FOR.as_secs(),
                std::iter::empty(),
                std::iter::empty(),
            ),
            None => self.endpoint.clone(),
        };
        let body = self.get(&url, MAX_LISTING, false)?.0;
        Ok(bucket_names(&String::from_utf8_lossy(&body)))
    }

    /**
     * The objects under `prefix` in `bucket`, and with `delimiter` the folders
     * right under it; at most `cap` of the two together.
     *
     * # Errors
     * As for [`Self::buckets`].
     */
    pub fn list(&self, bucket: &str, prefix: &str, delimiter: bool, cap: usize) -> Result<Listing> {
        let mut listing = Listing::default();
        let more = self.pages(
            bucket,
            prefix,
            delimiter,
            cap.clamp(1, PAGE_KEYS),
            None,
            &mut |folders, objects, _| {
                listing.folders.extend(folders);
                listing.objects.extend(objects);
                Ok(listing.folders.len() + listing.objects.len() < cap)
            },
        )?;
        listing.capped = more || listing.folders.len() + listing.objects.len() > cap;
        listing.folders.truncate(cap);
        listing
            .objects
            .truncate(cap.saturating_sub(listing.folders.len()));
        Ok(listing)
    }

    /**
     * Lists `prefix` a page of up to `page_keys` keys at a time, handing each
     * to `on_page` (and whether it is the last) until it returns `false`;
     * whether keys were left unlisted.
     *
     * # Errors
     * As for [`Self::buckets`], or `on_page`'s.
     */
    pub fn pages(
        &self,
        bucket: &str,
        prefix: &str,
        delimiter: bool,
        page_keys: usize,
        under: Option<Under<'_>>,
        on_page: &mut dyn FnMut(Vec<String>, Vec<Object>, bool) -> Result<bool>,
    ) -> Result<bool> {
        let bucket = self.bucket(bucket)?;
        let never = AtomicBool::new(false);
        let mut token: Option<String> = None;
        loop {
            let mut action = ListObjectsV2::new(&bucket, self.credentials.as_ref());
            action.with_max_keys(page_keys.clamp(1, PAGE_KEYS));
            if !prefix.is_empty() {
                action.with_prefix(prefix);
            }
            if delimiter {
                action.with_delimiter("/");
            }
            if let Some(token) = &token {
                action.with_continuation_token(token.clone());
            }
            let url = action.sign(SIGNED_FOR);
            // A page asked again is the same page: safe to send twice.
            let body = retried(
                under.map_or(&never, |under| under.cancel),
                || under.iter().for_each(|under| under.moved.touch()),
                || self.get(&url, MAX_LISTING, false),
            )?
            .0;
            let page: ListObjectsV2Response =
                ListObjectsV2::parse_response(&plus_as_space(&String::from_utf8_lossy(&body)))
                    .map_err(|error| {
                        Error::Query(format!(
                            "{} sent a listing that can't be read: {error}",
                            self.place()
                        ))
                    })?;
            let folders = page.common_prefixes.into_iter().map(|p| p.prefix).collect();
            let objects = page
                .contents
                .into_iter()
                .map(|object| Object {
                    key: object.key,
                    size: object.size,
                    modified: object.last_modified,
                })
                .collect();
            let last = page.next_continuation_token.is_none();
            let wanted = on_page(folders, objects, last)?;
            match page.next_continuation_token {
                Some(next) if wanted => token = Some(next),
                next => return Ok(next.is_some()),
            }
        }
    }

    /**
     * The first `limit` bytes of object `key` (a range, so a bigger one is
     * cut, not refused) and its content type.
     *
     * # Errors
     * As for [`Self::buckets`].
     */
    pub fn object(&self, bucket: &str, key: &str, limit: u64) -> Result<(Vec<u8>, Option<String>)> {
        let bucket = self.bucket(bucket)?;
        let url = GetObject::new(&bucket, self.credentials.as_ref(), key).sign(SIGNED_FOR);
        self.get(&url, limit, true)
    }

    fn bucket(&self, name: &str) -> Result<Bucket> {
        Bucket::new(
            self.endpoint.clone(),
            self.style,
            name.to_owned(),
            self.region.clone(),
        )
        .map_err(|error| Error::Query(format!("{name} can't be a bucket here: {error}")))
    }

    fn get(&self, url: &Url, limit: u64, range: bool) -> Result<(Vec<u8>, Option<String>)> {
        let mut request = self.agent.get(url.as_str());
        if range {
            // Not signed: a presigned URL signs the host alone.
            request = request.header("Range", format!("bytes=0-{}", limit.saturating_sub(1)));
        }
        let response = request.call().map_err(|error| self.unreachable(&error))?;
        self.answer(response, limit)
    }

    /**
     * Writes object `key` to `out` as it arrives, calling `progress` with the
     * bytes so far; the bytes written.
     *
     * # Errors
     * As for [`Self::buckets`]; [`Error::Cancelled`] when stopped;
     * [`Error::Query`] when `out` can't be written.
     */
    pub fn stream(
        &self,
        bucket: &str,
        key: &str,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64),
        cancel: &AtomicBool,
    ) -> Result<u64> {
        let bucket = self.bucket(bucket)?;
        let url = GetObject::new(&bucket, self.credentials.as_ref(), key).sign(SIGNED_FOR);
        let mut response = self
            .agent
            .get(url.as_str())
            .call()
            .map_err(|error| self.unreachable(&error))?;
        if !response.status().is_success() {
            return self.answer(response, MAX_LISTING).map(|_| 0);
        }
        let mut reader = response.body_mut().as_reader();
        let mut chunk = vec![0; STREAM_CHUNK];
        let mut done = 0;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let read = reader.read(&mut chunk).map_err(|error| {
                Error::Connection(format!("Could not read from {}: {error}", self.place()))
            })?;
            let Some(bytes) = chunk.get(..read).filter(|bytes| !bytes.is_empty()) else {
                return Ok(done);
            };
            out.write_all(bytes)
                .map_err(|error| Error::Query(format!("Could not write the file: {error}")))?;
            done += read as u64;
            progress(done);
        }
    }

    /**
     * Puts `body` as object `key` of `bucket`, in one request.
     *
     * # Errors
     * As for [`Self::stream`].
     */
    pub fn put(&self, bucket: &str, key: &str, body: Outgoing<'_>) -> Result<()> {
        let _writing = self.writing();
        let bucket = self.bucket(bucket)?;
        let url = PutObject::new(&bucket, self.credentials.as_ref(), key).sign(SIGNED_FOR);
        self.send_counted(&url, body).map(drop)
    }

    /**
     * Puts an empty object `key` unless one is there (`If-None-Match: *`, so
     * S3 itself refuses a race).
     *
     * # Errors
     * [`Error::Query`] when it is there already; else as for
     * [`Self::buckets`].
     */
    pub fn put_new_empty(&self, bucket: &str, key: &str) -> Result<()> {
        let _writing = self.writing();
        let bucket = self.bucket(bucket)?;
        let url = PutObject::new(&bucket, self.credentials.as_ref(), key).sign(SIGNED_FOR);
        let response = self
            .agent
            .put(url.as_str())
            // Not signed: a presigned URL signs the host alone.
            .header("If-None-Match", "*")
            .send_empty()
            .map_err(|error| self.unreachable(&error))?;
        // 412: there already, made since it was looked for.
        if response.status().as_u16() == 412 {
            return Err(Error::Query(format!("{key} is there already")));
        }
        self.answer(response, MAX_LISTING).map(drop)
    }

    /**
     * Starts a multipart upload of object `key`; returns its id.
     *
     * # Errors
     * As for [`Self::buckets`].
     */
    pub fn start_upload(&self, bucket: &str, key: &str) -> Result<String> {
        let bucket = self.bucket(bucket)?;
        let url =
            CreateMultipartUpload::new(&bucket, self.credentials.as_ref(), key).sign(SIGNED_FOR);
        let response = self
            .agent
            .post(url.as_str())
            .send_empty()
            .map_err(|error| self.unreachable(&error))?;
        let (body, _) = self.answer(response, MAX_LISTING)?;
        let started = CreateMultipartUpload::parse_response(&String::from_utf8_lossy(&body))
            .map_err(|error| {
                Error::Query(format!(
                    "{} answered an upload unreadably: {error}",
                    self.place()
                ))
            })?;
        Ok(started.upload_id().to_owned())
    }

    /**
     * Sends `body` as part `number` (from 1) of upload `id`; the part's
     * `ETag`.
     *
     * # Errors
     * As for [`Self::stream`].
     */
    pub fn upload_part(
        &self,
        bucket: &str,
        key: &str,
        id: &str,
        number: u16,
        body: Outgoing<'_>,
    ) -> Result<String> {
        let bucket = self.bucket(bucket)?;
        let url =
            UploadPart::new(&bucket, self.credentials.as_ref(), key, number, id).sign(SIGNED_FOR);
        let etag = self.send_counted(&url, body)?;
        etag.ok_or_else(|| Error::Query(format!("{} sent no ETag for a part", self.place())))
    }

    /**
     * Joins upload `id`'s parts, by their `etags` in order, into object `key`.
     *
     * # Errors
     * As for [`Self::buckets`].
     */
    pub fn finish_upload(&self, bucket: &str, key: &str, id: &str, etags: &[String]) -> Result<()> {
        let _writing = self.writing();
        let bucket = self.bucket(bucket)?;
        let action = CompleteMultipartUpload::new(
            &bucket,
            self.credentials.as_ref(),
            key,
            id,
            etags.iter().map(String::as_str),
        );
        let url = action.sign(SIGNED_FOR);
        let response = self
            .agent
            .post(url.as_str())
            .send(action.body())
            .map_err(|error| self.unreachable(&error))?;
        // S3 may refuse in a 200 answer's body, after waiting to join them.
        let (body, _) = self.answer(response, MAX_LISTING)?;
        let body = String::from_utf8_lossy(&body);
        if body.contains("<Error>") {
            return Err(Error::Query(refusal(200, &body)));
        }
        Ok(())
    }

    /**
     * Gives up upload `id`, so its parts don't linger (and cost).
     *
     * # Errors
     * As for [`Self::buckets`].
     */
    pub fn abort_upload(&self, bucket: &str, key: &str, id: &str) -> Result<()> {
        let bucket = self.bucket(bucket)?;
        let url =
            AbortMultipartUpload::new(&bucket, self.credentials.as_ref(), key, id).sign(SIGNED_FOR);
        let response = self
            .agent
            .delete(url.as_str())
            .call()
            .map_err(|error| self.unreachable(&error))?;
        self.answer(response, MAX_LISTING).map(drop)
    }

    fn send_counted(&self, url: &Url, body: Outgoing<'_>) -> Result<Option<String>> {
        let Outgoing {
            from,
            size,
            progress,
            cancel,
        } = body;
        // Asked before it goes: once sent, the server has it.
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let mut counted = Counted {
            inner: from.take(size),
            sent: 0,
            progress,
            cancel,
        };
        let response = self
            .agent
            .put(url.as_str())
            // S3 takes no chunked bodies: the length is said up front.
            .header("Content-Length", size.to_string())
            .send(SendBody::from_reader(&mut counted))
            .map_err(|error| {
                // A cancel stops the body mid-way, which fails the request.
                if cancel.load(Ordering::Relaxed) {
                    Error::Cancelled
                } else {
                    self.unreachable(&error)
                }
            })?;
        let etag = response
            .headers()
            .get("etag")
            .and_then(|etag| etag.to_str().ok())
            .map(str::to_owned);
        self.answer(response, MAX_LISTING)?;
        Ok(etag)
    }

    /**
     * Deletes `keys` of `bucket` (at most a thousand, S3's batch) in one
     * request; ones already gone are as good.
     *
     * # Errors
     * As for [`Self::buckets`]; when S3 kept some, the first one's reason.
     */
    pub fn delete(&self, bucket: &str, keys: &[String]) -> Result<()> {
        let _writing = self.writing();
        if keys.is_empty() {
            return Ok(());
        }
        let bucket = self.bucket(bucket)?;
        let objects: Vec<ObjectIdentifier> =
            keys.iter().cloned().map(ObjectIdentifier::new).collect();
        let mut action = DeleteObjects::new(&bucket, self.credentials.as_ref(), objects.iter());
        // Only the keys it couldn't delete come back.
        action.set_quiet(true);
        let url = action.sign(SIGNED_FOR);
        let (body, md5) = action.body_with_md5();
        let response = self
            .agent
            .post(url.as_str())
            // Not signed: a presigned URL signs the host alone.
            .header("Content-MD5", md5)
            .send(body)
            .map_err(|error| self.unreachable(&error))?;
        let (answer, _) = self.answer(response, MAX_LISTING)?;
        let answer =
            DeleteObjectsResponse::parse(&String::from_utf8_lossy(&answer)).map_err(|error| {
                Error::Query(format!(
                    "{} answered a delete unreadably: {error}",
                    self.place()
                ))
            })?;
        match answer.errors.first() {
            Some(kept) => Err(Error::Query(format!(
                "{} wasn't deleted: {} ({})",
                kept.key, kept.message, kept.code
            ))),
            None => Ok(()),
        }
    }

    fn unreachable(&self, error: &ureq::Error) -> Error {
        Error::Connection(format!("Could not reach {}: {error}", self.place()))
    }

    fn answer(
        &self,
        mut response: Response<Body>,
        limit: u64,
    ) -> Result<(Vec<u8>, Option<String>)> {
        let status = response.status();
        let kind = response
            .headers()
            .get("content-type")
            .and_then(|kind| kind.to_str().ok())
            .map(str::to_owned);
        let body = response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|error| {
                Error::Connection(format!("Could not read from {}: {error}", self.place()))
            })?;
        if !status.is_success() {
            return Err(Error::Query(refusal(
                status.as_u16(),
                &String::from_utf8_lossy(&body),
            )));
        }
        Ok((body, kind))
    }
}

/**
 * What S3 said when it refused: its `<Error>`'s message and code, else the
 * HTTP status alone.
 */
pub(super) fn refusal(status: u16, body: &str) -> String {
    // The two that mean the connection's keys, said as what to check.
    match tag(body, "Code").as_deref() {
        Some(code @ "SignatureDoesNotMatch") => {
            return format!(
                "The secret key doesn't match the access key: check it in the connection ({code})"
            );
        }
        Some(code @ ("InvalidAccessKeyId" | "InvalidClientTokenId")) => {
            return format!("The access key isn't known here: check it in the connection ({code})");
        }
        Some(code @ "AuthorizationHeaderMalformed") => {
            if let Some(region) = expected_region(body) {
                return format!(
                    "This server's region is {region}: set it as the Region in the connection ({code})"
                );
            }
        }
        _ => {}
    }
    match (tag(body, "Message"), tag(body, "Code")) {
        (Some(message), Some(code)) => format!("{message} ({code})"),
        (None, Some(code)) => format!("S3 refused the request: {code}"),
        (Some(message), None) => message,
        (None, None) => format!("S3 refused the request (HTTP {status})"),
    }
}

/**
 * The region a refusal for signing with the wrong one asks for: Amazon
 * names it in `<Region>`, `MinIO` only in its message, "expecting 'x'".
 */
fn expected_region(body: &str) -> Option<String> {
    let named = tag(body, "Region").or_else(|| {
        let message = tag(body, "Message")?;
        let (_, after) = message.split_once("expecting '")?;
        Some(after.split_once('\'')?.0.to_owned())
    })?;
    // Shown as what to type: nothing that isn't a region's name.
    let plain = named
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    (plain && !named.is_empty()).then_some(named)
}

/**
 * A URL-encoded listing with each `+` in a key written `%20`: S3 encodes
 * a space so (and a `+` as `%2B`), which rusty-s3's decoding misses.
 * Continuation tokens, base64 with `+` of their own, stay as they are.
 */
pub(super) fn plus_as_space(xml: &str) -> Cow<'_, str> {
    if !xml.contains('+') || !xml.contains("<EncodingType>url</EncodingType>") {
        return Cow::Borrowed(xml);
    }
    let mut out = String::with_capacity(xml.len());
    let mut in_key = false;
    for piece in xml.split_inclusive('>') {
        let (text, tag) = piece.split_at(piece.find('<').unwrap_or(piece.len()));
        if in_key {
            out.push_str(&text.replace('+', "%20"));
        } else {
            out.push_str(text);
        }
        out.push_str(tag);
        in_key = matches!(tag, "<Key>" | "<Prefix>");
    }
    Cow::Owned(out)
}

/// The bucket names of a `ListAllMyBucketsResult`.
pub(super) fn bucket_names(xml: &str) -> Vec<String> {
    xml.split("<Bucket>")
        .skip(1)
        .filter_map(|bucket| tag(bucket, "Name"))
        .collect()
}

fn tag(xml: &str, name: &str) -> Option<String> {
    let start = xml.find(&format!("<{name}>"))? + name.len() + 2;
    let end = start + xml.get(start..)?.find(&format!("</{name}>"))?;
    Some(unescape(xml.get(start..end)?))
}

/**
 * Numbered entities too (`&#39;`, `&#x27;`, as `MinIO` writes a quote); any
 * other is left as it is.
 */
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        let (before, entity) = rest.split_at(at);
        out.push_str(before);
        let read = entity.find(';').and_then(|end| {
            let name = entity.get(1..end)?;
            let character = match name {
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "amp" => '&',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((character, end + 1))
        });
        if let Some((character, length)) = read {
            out.push(character);
            rest = entity.get(length..).unwrap_or_default();
        } else {
            out.push('&');
            rest = entity.get(1..).unwrap_or_default();
        }
    }
    out.push_str(rest);
    out
}

/**
 * What a request sends: `size` bytes from `from`, counted through `progress`,
 * stopped when `cancel` is set.
 */
pub(super) struct Outgoing<'a> {
    pub from: &'a mut dyn Read,
    pub size: u64,
    pub progress: &'a mut dyn FnMut(u64),
    pub cancel: &'a AtomicBool,
}

struct Counted<'a, R> {
    inner: R,
    sent: u64,
    progress: &'a mut dyn FnMut(u64),
    cancel: &'a AtomicBool,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        let read = self.inner.read(buf)?;
        self.sent += read as u64;
        (self.progress)(self.sent);
        Ok(read)
    }
}

fn agent(config: &ureq::config::Config, via: Option<SocketAddr>, sockets: &Sockets) -> Agent {
    let connector = ConnectProxyConnector::default()
        .chain(Watched(sockets.clone()))
        .chain(RustlsConnector::default());
    match via {
        /*
         * Through an SSH tunnel: its end dialled, the URL's host kept for
         * the signature and the certificate.
         */
        Some(via) => Agent::with_parts(config.clone(), connector, Through(via)),
        None => Agent::with_parts(config.clone(), connector, DefaultResolver::default()),
    }
}

struct Writing<'a>(&'a AtomicU64);

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}
