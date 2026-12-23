/*!
 * S3-compatible object storage driver (Amazon S3, Cloudflare R2, `MinIO`):
 * requests signed by `rusty-s3` and sent with `ureq`.
 *
 * Through an SSH tunnel every request dials its local end (`Through`) while
 * its URL keeps the endpoint's host, which the signature and the certificate
 * check need.
 *
 * The integration tests need a server and are ignored by default
 * (`make sandbox` runs `MinIO` on 59000 with a `sandbox` bucket):
 *
 * ```sh
 * docker run -d --rm --name kagi-minio -p 59000:9000 \
 *     -e MINIO_ROOT_USER=kagi -e MINIO_ROOT_PASSWORD=Kagi_sandbox_2026 \
 *     minio/minio server /data
 * KAGI_TEST_S3=http://kagi:Kagi_sandbox_2026@127.0.0.1:59000 \
 *     cargo test -p kagi-drivers s3 -- --ignored
 * ```
 *
 * Over HTTPS with a self-signed certificate, a `MinIO` given one (a
 * certificate for `127.0.0.1` signed by `ca.crt`, as `public.crt` and
 * `private.key`):
 *
 * ```sh
 * docker run -d --rm -p 59443:9000 -e MINIO_SCHEME=https \
 *     -e MINIO_ROOT_USER=kagi -e MINIO_ROOT_PASSWORD=Kagi_sandbox_2026 \
 *     -v $PWD/public.crt:/certs/public.crt:ro -v $PWD/private.key:/certs/private.key:ro \
 *     bitnamilegacy/minio:2025.7.23-debian-12-r5
 * KAGI_TEST_S3_TLS=https://kagi:Kagi_sandbox_2026@127.0.0.1:59443 KAGI_TEST_S3_CA=$PWD/ca.crt \
 *     cargo test -p kagi-drivers s3::tests::a_self_signed -- --ignored
 * ```
 *
 * Through an SSH tunnel, the sandbox's SSH server (`make sandbox` starts
 * it on 52222 and writes its key) reaching `MinIO` by its name there:
 *
 * ```sh
 * KAGI_TEST_S3=http://kagi:Kagi_sandbox_2026@127.0.0.1:59000 \
 *     KAGI_TEST_S3_SSH=kagi@127.0.0.1:52222 KAGI_TEST_S3_SSH_KEY=$PWD/target/sandbox/ssh/id_ed25519 \
 *     KAGI_TEST_S3_BEHIND=http://kagi:Kagi_sandbox_2026@minio:9000 \
 *     cargo test -p kagi-drivers s3::tests::browses_and_moves -- --ignored
 * ```
 *
 * What sending parts at once gains on a slow link, through the sandbox's
 * Toxiproxy in front of `MinIO` (the benchmark slows it for the run):
 *
 * ```sh
 * KAGI_TEST_S3_SLOW=http://kagi:Kagi_sandbox_2026@127.0.0.1:59100 \
 *     KAGI_TEST_TOXIPROXY=http://127.0.0.1:58474 \
 *     cargo test -p kagi-drivers parts_at_once_beat -- --ignored --nocapture
 * ```
 */

mod files;
mod http;
#[cfg(test)]
mod tests;
mod watch;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use kagi_core::{
    BrowseRequest, Canceller, Catalog, ConnectionProfile, Driver, EditTarget, Engine, Error, Files,
    Namespace, QueryRequest, Result, ResultSet, RowChange, Session, TableStructure,
};

use crate::shared::object_browser::{self as objects, Lister, Listing};

use self::http::Client;

/// Opens object storage sessions.
pub struct S3Driver;

impl Driver for S3Driver {
    fn engine(&self) -> Engine {
        Engine::S3
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        let mut session = S3Session {
            client: Arc::new(Client::new(profile, password)?),
            bucket: profile
                .database
                .as_deref()
                .map(str::trim)
                .filter(|bucket| !bucket.is_empty())
                .map(str::to_owned),
            listed: None,
            recent: None,
            stop: Arc::default(),
        };
        /*
         * Nothing is sent until asked: ask now, so a wrong endpoint, key or
         * bucket says so. A refusal means the store can't be used either.
         */
        let buckets = session.buckets().map_err(|error| match error {
            Error::Query(message) => Error::Connection(message),
            other => other,
        })?;
        session.listed = Some(buckets);
        Ok(Box::new(session))
    }
}

/**
 * A connection to an endpoint: stateless HTTP, so only what each request is
 * signed with.
 */
pub struct S3Session {
    /**
     * Shared with its [`files::S3Files`], which moves files without the
     * session's lock.
     */
    client: Arc<Client>,
    /// The bucket the profile names; `None` lists every bucket.
    bucket: Option<String>,
    /**
     * The buckets connecting listed, so the first catalog doesn't list them
     * again.
     */
    listed: Option<Vec<String>>,
    /// The last browse's or count's listing, for the other of the pair.
    recent: Option<objects::Recent>,
    /// Set by its canceller to stop a delete between pages of keys.
    stop: Arc<AtomicBool>,
}

impl S3Session {
    fn buckets(&self) -> Result<Vec<String>> {
        match &self.bucket {
            Some(bucket) => {
                self.client.list(bucket, "", true, 1)?;
                Ok(vec![bucket.clone()])
            }
            None => self.client.buckets(),
        }
    }

    fn bucket_of<'a>(&'a self, namespace: Option<&'a str>, table: &str) -> Result<Bucket<'a>> {
        if table != objects::TABLE {
            return Err(Error::Query(format!("A bucket has no table {table}")));
        }
        let name = match (namespace.filter(|name| !name.is_empty()), &self.bucket) {
            // The profile's bucket is the only one it opens.
            (Some(name), Some(own)) if name != own => {
                return Err(Error::Query(format!("This connection opens {own} only")));
            }
            (Some(name), _) => name,
            (None, Some(own)) => own.as_str(),
            (None, None) => return Err(Error::Query("Pick a bucket".into())),
        };
        Ok(Bucket {
            client: &self.client,
            name,
        })
    }
}

struct Bucket<'a> {
    client: &'a Client,
    name: &'a str,
}

impl Lister for Bucket<'_> {
    fn list(&self, prefix: &str, delimiter: bool, cap: usize) -> Result<Listing> {
        self.client.list(self.name, prefix, delimiter, cap)
    }

    fn object(&self, key: &str, limit: u64) -> Result<(Vec<u8>, Option<String>)> {
        self.client.object(self.name, key, limit)
    }

    fn delete(&self, keys: &[String]) -> Result<()> {
        self.client.delete(self.name, keys)
    }
}

impl Session for S3Session {
    fn canceller(&self) -> Arc<dyn Canceller> {
        /*
         * A save (a long folder delete) stops before its next page of
         * keys; a request already sent is short and ends.
         */
        Arc::new(crate::FlagStop(self.stop.clone()))
    }

    fn files(&self) -> Option<Arc<dyn Files>> {
        Some(Arc::new(files::S3Files::new(self.client.clone())))
    }

    fn catalog(&mut self) -> Result<Catalog> {
        Ok(Catalog {
            namespaces: match self.listed.take() {
                Some(buckets) => buckets,
                None => self.buckets()?,
            }
            .into_iter()
            .map(|name| Namespace {
                name,
                tables: vec![objects::table()],
                ..Namespace::default()
            })
            .collect(),
            ..Catalog::default()
        })
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        self.bucket_of(namespace, table)?;
        Ok(objects::structure())
    }

    fn execute(&mut self, _request: &QueryRequest) -> Result<ResultSet> {
        Err(Error::Query(
            "Object storage takes no statements: open a bucket's objects to browse it.".into(),
        ))
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let mut recent = self.recent.take();
        let bucket = self.bucket_of(request.namespace.as_deref(), &request.table.name)?;
        let page = objects::browse(&bucket, request, &mut recent, self.client.writes());
        self.recent = recent;
        page
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let mut recent = self.recent.take();
        let bucket = self.bucket_of(request.namespace.as_deref(), &request.table.name)?;
        let count = objects::count(&bucket, request, &mut recent, self.client.writes());
        self.recent = recent;
        count
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        let bucket = self.bucket_of(target.namespace.as_deref(), &target.table)?;
        /*
         * A Stop left over from a save that ended as it was pressed is not
         * this one's; one pressed as this starts is lost, and Stop again
         * (still shown) stops it.
         */
        self.stop.store(false, Ordering::Relaxed);
        objects::apply(&bucket, changes, &self.stop)
    }
}
