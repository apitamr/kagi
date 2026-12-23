/*!
 * MongoDB's dumps and restores: `mongodump` to a gzipped archive and
 * `mongorestore` from one, the password in a private config file.
 */

use std::{fmt::Write as _, net::SocketAddr, path::Path};

use super::{DumpJob, ToolRun};
use crate::{ConnectionProfile, Error, Result, TlsMode};

/// What a MongoDB dump takes: its database, or one collection of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DumpScope {
    /// The whole database (every database where the profile names none).
    Database,
    /// One collection of the profile's database.
    Collection(String),
}

/// Why MongoDB's tool refused, from what it said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolRefusal {
    /// The sign-in was refused: another authentication database may take it ([`auth_retry`]).
    SignIn,
    /// A seed list's DNS record names an authentication database and the command line another.
    AuthSourceClash,
}

impl ToolRefusal {
    /// The refusal `message` (a tool's last words) says, if one.
    #[must_use]
    pub fn of(message: &str) -> Option<Self> {
        if message.contains("Cannot specify different authSource") {
            Some(Self::AuthSourceClash)
        } else if message.contains("Authentication failed") {
            Some(Self::SignIn)
        } else {
            None
        }
    }
}

/// The argument a refused sign-in is tried again with, as the driver tries `admin` second.
pub const AUTH_FALLBACK: &str = "--authenticationDatabase=admin";

/**
 * The arguments to run MongoDB's tool again with after `args` was refused
 * sign-in, and the authentication database they try: `admin` after the
 * connection's, the connection's after a seed list's. `None` once both were tried.
 */
#[must_use]
pub fn auth_retry(profile: &ConnectionProfile, args: &[String]) -> Option<(Vec<String>, String)> {
    let mut retried = args.to_vec();
    let named = args
        .iter()
        .enumerate()
        .find(|(_, a)| a.starts_with("--authenticationDatabase="));
    let database = match named {
        Some((_, arg)) if arg == AUTH_FALLBACK => return None,
        Some((at, _)) => {
            AUTH_FALLBACK.clone_into(retried.get_mut(at)?);
            "admin".to_owned()
        }
        None => {
            let database = profile.database.as_deref().filter(|db| !db.is_empty())?;
            let signs_in = args.iter().any(|a| a.starts_with("--username="));
            if !signs_in || database == "admin" {
                return None;
            }
            retried.push(format!("--authenticationDatabase={database}"));
            database.to_owned()
        }
    };
    Some((retried, database))
}

/**
 * What dumps one MongoDB collection of `profile`'s database to the gzipped archive at `path`.
 *
 * # Errors
 * [`Error::Query`] for an engine other than MongoDB, a profile naming no database, or as [`tool_run`]'s.
 */
pub(super) fn collection_dump(
    profile: &ConnectionProfile,
    password: Option<&str>,
    collection: &str,
    path: &Path,
    via: Option<SocketAddr>,
) -> Result<ToolRun> {
    if profile.engine != crate::Engine::Mongo {
        return Err(Error::Query(
            "Only a MongoDB collection is dumped on its own here".into(),
        ));
    }
    if profile.database.as_deref().is_none_or(str::is_empty) {
        return Err(Error::Query(
            "Open the collection's database to dump it on its own".into(),
        ));
    }
    plan(
        profile,
        password,
        DumpJob::Dump,
        Some(collection),
        &path.to_string_lossy(),
        via,
    )
}

/**
 * What restores the gzipped archive at `path`, dropping each collection it holds first.
 *
 * # Errors
 * [`Error::Query`] for an engine other than MongoDB, or as [`tool_run`]'s.
 */
pub(super) fn replacing_restore(
    profile: &ConnectionProfile,
    password: Option<&str>,
    path: &Path,
    via: Option<SocketAddr>,
) -> Result<ToolRun> {
    if profile.engine != crate::Engine::Mongo {
        return Err(Error::Query(
            "Only a MongoDB restore replaces collections here".into(),
        ));
    }
    let mut run = plan(
        profile,
        password,
        DumpJob::Restore,
        None,
        &path.to_string_lossy(),
        via,
    )?;
    if let ToolRun::Program { args, .. } = &mut run {
        args.push("--drop".into());
    }
    Ok(run)
}

/**
 * MongoDB's `mongodump` to a gzipped archive, or `mongorestore` from one.
 * The user signs in to the connection's database, as the driver does first
 * (the runner tries [`AUTH_FALLBACK`] next).
 *
 * # Errors
 * [`Error::Query`] for a client certificate and key in two files: the tools take them in one.
 */
pub(super) fn plan(
    profile: &ConnectionProfile,
    password: Option<&str>,
    job: DumpJob,
    collection: Option<&str>,
    file: &str,
    via: Option<SocketAddr>,
) -> Result<ToolRun> {
    let mut args = Vec::new();
    match via {
        Some(via) => args.extend([
            format!("--host={}", via.ip()),
            format!("--port={}", via.port()),
        ]),
        None if profile.srv => args.push(format!("--uri=mongodb+srv://{}/", profile.host)),
        None => args.extend([
            format!("--host={}", profile.host),
            format!("--port={}", profile.effective_port().unwrap_or(27017)),
        ]),
    }
    let database = profile.database.as_deref().filter(|db| !db.is_empty());
    if let Some(user) = profile.username.as_deref().filter(|u| !u.is_empty()) {
        args.push(format!("--username={user}"));
        /*
         * A seed list's DNS record names its authentication database
         * (Atlas's says admin), and the tools refuse a second one.
         */
        if via.is_some() || !profile.srv {
            args.push(format!(
                "--authenticationDatabase={}",
                database.unwrap_or("admin")
            ));
        }
    }
    let tls = &profile.tls;
    let has_cert = tls.client_cert.is_some();
    let on = match tls.mode {
        TlsMode::Disable => false,
        // MongoDB has no opportunistic TLS, as its driver keeps it.
        TlsMode::Prefer => has_cert,
        TlsMode::Require | TlsMode::VerifyCa | TlsMode::VerifyFull => true,
    };
    if on {
        args.push("--ssl".into());
        if matches!(tls.mode, TlsMode::Prefer | TlsMode::Require) {
            args.push("--sslAllowInvalidCertificates".into());
        } else if via.is_some() {
            // Through a tunnel it dials 127.0.0.1, which no certificate names.
            args.push("--sslAllowInvalidHostnames".into());
        }
        if let Some(ca) = &tls.ca_file {
            args.push(format!("--sslCAFile={ca}"));
        }
        match (&tls.client_cert, &tls.client_key) {
            (Some(cert), Some(key)) if cert == key => {
                args.push(format!("--sslPEMKeyFile={cert}"));
            }
            (Some(_), Some(_)) => {
                return Err(Error::Query(
                    "MongoDB's tools take the client certificate and its key in one file: \
                     give them as one PEM"
                        .into(),
                ));
            }
            _ => {}
        }
    }
    args.extend([format!("--archive={file}"), "--gzip".into()]);
    let program = match job {
        DumpJob::Dump => {
            args.extend(database.map(|db| format!("--db={db}")));
            args.extend(collection.map(|c| format!("--collection={c}")));
            "mongodump"
        }
        DumpJob::Restore => {
            if let Some(db) = database {
                let held = std::fs::File::open(file)
                    .map_err(|error| Error::Query(format!("Could not read {file}: {error}")))
                    .and_then(super::mongo_archive::archive_databases)?;
                args.extend(restore_namespaces(db, &held)?);
            }
            "mongorestore"
        }
    };
    let config = password.map(|password| format!("password: {}\n", yaml_quoted(password)));
    Ok(ToolRun::Program {
        program,
        args,
        env: Vec::new(),
        stdin: None,
        config,
    })
}

fn yaml_quoted(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for c in text.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            c if c.is_control() => {
                let _ = write!(quoted, "\\u{:04x}", u32::from(c));
            }
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/**
 * The arguments taking an archive of `held` databases into `target`: that
 * database's collections alone where it is among them, else the one database's renamed.
 */
fn restore_namespaces(target: &str, held: &[String]) -> Result<Vec<String>> {
    match held {
        [] => Err(Error::Query("The archive holds no collections".into())),
        _ if held.iter().any(|db| db == target) => Ok(vec![format!("--nsInclude={target}.*")]),
        [only] => Ok(vec![
            format!("--nsFrom={only}.*"),
            format!("--nsTo={target}.*"),
        ]),
        _ => Err(Error::Query(format!(
            "The archive holds the databases {}, none of them {target}: connect to the one \
             to restore",
            held.join(", ")
        ))),
    }
}

/// The documents restored and those that failed, from mongorestore's closing line.
#[must_use]
pub fn restore_counts(line: &str) -> Option<(u64, u64)> {
    let count_before = |marker: &str| -> Option<u64> {
        let before = line.get(..line.find(marker)?)?;
        before.split_whitespace().last()?.parse().ok()
    };
    Some((
        count_before(" document(s) restored successfully")?,
        count_before(" document(s) failed to restore")?,
    ))
}
