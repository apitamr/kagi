/*!
 * Dumping a database to a file and restoring one from it, through each
 * engine's own tools or statements. A password goes to the tool in its
 * environment variable or a private file, never on its command line,
 * which other users of the machine can read.
 */

use std::{net::SocketAddr, path::Path};

use crate::{ConnectionProfile, DumpWith, Engine, Error, Result, TlsMode};

mod mongo;
mod mongo_archive;
pub mod sqlite;
pub mod written;

pub use mongo::{AUTH_FALLBACK, DumpScope, ToolRefusal, auth_retry, restore_counts};

/// A dump or restore to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolTask {
    /// Which way the data goes.
    pub job: DumpJob,
    /// The database, or one of its collections.
    pub scope: DumpScope,
    /// Whether a restore drops each collection the file holds first.
    pub replace: bool,
}

impl ToolTask {
    /// Dumps `scope`.
    #[must_use]
    pub fn dump(scope: DumpScope) -> Self {
        Self {
            job: DumpJob::Dump,
            scope,
            replace: false,
        }
    }

    /// Restores the database, replacing what the file holds where `replace` says.
    #[must_use]
    pub fn restore(replace: bool) -> Self {
        Self {
            job: DumpJob::Restore,
            scope: DumpScope::Database,
            replace,
        }
    }
}

/// What a finished run says beyond its lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ToolReport {
    /// A MongoDB restore's documents restored and failed.
    pub restored: Option<(u64, u64)>,
}

impl Engine {
    /// Whether a restore can replace the collections it brings rather than add to them.
    #[must_use]
    pub const fn restore_replaces(self) -> bool {
        matches!(self, Self::Mongo)
    }
}

/**
 * What running `task` on `profile`'s database with the file at `path` runs.
 *
 * # Errors
 * As [`tool_run`]'s; [`Error::Query`] for a collection or a replacing restore an engine doesn't take.
 */
pub fn task_run(
    profile: &ConnectionProfile,
    password: Option<&str>,
    task: &ToolTask,
    path: &Path,
    via: Option<SocketAddr>,
    format: RestoreFormat,
) -> Result<ToolRun> {
    match (&task.scope, task.job) {
        (DumpScope::Collection(collection), DumpJob::Dump) => {
            mongo::collection_dump(profile, password, collection, path, via)
        }
        (DumpScope::Collection(_), DumpJob::Restore) => Err(Error::Query(
            "A collection's dump is restored as a database's is".into(),
        )),
        (DumpScope::Database, DumpJob::Restore) if task.replace => {
            mongo::replacing_restore(profile, password, path, via)
        }
        (DumpScope::Database, job) => tool_run(profile, password, job, path, via, format),
    }
}

/// Which way the data goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DumpJob {
    /// From the database to a file.
    Dump,
    /// From a file into the database.
    Restore,
}

/// What a PostgreSQL file to restore holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreFormat {
    /// `pg_dump`'s custom format, which `pg_restore` reads.
    Custom,
    /// SQL text, which `psql` runs.
    PlainSql,
}

/// What a dump or restore runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolRun {
    /// An external program.
    Program {
        /// Its name, looked up where client tools are installed.
        program: &'static str,
        /// Its arguments.
        args: Vec<String>,
        /// Its environment, the password among it.
        env: Vec<(String, String)>,
        /// A file fed to its standard input (`mysql < dump.sql`).
        stdin: Option<String>,
        /**
         * A config file's text, written to a private file for the run and
         * named by `--config=<file>` (MongoDB's tools read a password only so).
         */
        config: Option<String>,
    },
    /// Statements a session of the database runs itself.
    Statements(Vec<String>),
    /// A dump Kagi writes through a session ([`written`]): the schema, then each table's rows.
    Written {
        /// The query whose rows are the schema's statements.
        schema_sql: &'static str,
    },
    /// A dump restored through a session, a statement at a time ([`written::StatementReader`]).
    Replay,
}

/// Whether `profile`'s connection offers `job`: by its engine, but for a type nothing dumps (`CrateDB`).
#[must_use]
pub fn offers(profile: &ConnectionProfile, job: DumpJob) -> bool {
    if profile.database_type().map(|t| t.dump) == Some(DumpWith::Nothing) {
        return false;
    }
    match profile.engine {
        Engine::Postgres
        | Engine::Mysql
        | Engine::Mariadb
        | Engine::Duckdb
        | Engine::Turso
        | Engine::Mongo => true,
        Engine::Sqlite => matches!(job, DumpJob::Dump),
        Engine::Redis
        | Engine::Clickhouse
        | Engine::Trino
        | Engine::Elastic
        | Engine::Sqlserver
        | Engine::S3
        | Engine::Mqtt
        | Engine::Nats
        | Engine::Rabbitmq
        | Engine::Kafka => false,
    }
}

/// The file name a dump of `profile` is offered: its database (or its name) and the date.
#[must_use]
pub fn dump_file_name(profile: &ConnectionProfile, date: &str) -> String {
    let stem = profile
        .database
        .clone()
        .filter(|db| !db.is_empty())
        .unwrap_or_else(|| profile.name.clone());
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let extension = match profile.engine {
        Engine::Postgres if written_by_kagi(profile) => ".sql",
        Engine::Postgres => ".dump",
        Engine::Mysql | Engine::Mariadb | Engine::Turso => ".sql",
        Engine::Sqlite => ".db",
        Engine::Mongo => ".archive.gz",
        // DuckDB's is a folder of Parquet files; the others aren't dumped.
        Engine::Duckdb
        | Engine::Redis
        | Engine::Clickhouse
        | Engine::Trino
        | Engine::Elastic
        | Engine::Sqlserver
        | Engine::S3
        | Engine::Mqtt
        | Engine::Nats
        | Engine::Rabbitmq
        | Engine::Kafka => "",
    };
    format!("{stem}-{date}{extension}")
}

/**
 * What dumping `profile`'s database to `path` (or restoring it from there)
 * runs. `via` is where to dial instead of its host and port (an SSH
 * tunnel's end, while TLS still checks the server's own name).
 *
 * # Errors
 * [`Error::Query`] saying why the engine can't: no tools for it here, or a job it doesn't take.
 */
pub fn tool_run(
    profile: &ConnectionProfile,
    password: Option<&str>,
    job: DumpJob,
    path: &Path,
    via: Option<SocketAddr>,
    format: RestoreFormat,
) -> Result<ToolRun> {
    if written_by_kagi(profile) {
        return Ok(match job {
            DumpJob::Dump => ToolRun::Written {
                schema_sql: "SHOW CREATE ALL TABLES",
            },
            DumpJob::Restore => ToolRun::Replay,
        });
    }
    let file = path.to_string_lossy().into_owned();
    match (profile.engine, job) {
        (Engine::Postgres, _) => Ok(postgres(profile, password, job, &file, via, format)),
        /*
         * `--all-databases` would take Vitess's own `_vt` too, and Doris's
         * `__internal_schema`.
         */
        (Engine::Mysql, DumpJob::Dump)
            if (reaches(profile, crate::VITESS) || reaches(profile, crate::DORIS))
                && profile.database.as_deref().is_none_or(str::is_empty) =>
        {
            // The guard lets only those two through.
            let server = profile.database_type.as_deref().unwrap_or(crate::VITESS);
            Err(Error::Query(format!(
                "Dump one {server} database at a time: name it in the connection, or open it \
                 from the sidebar."
            )))
        }
        (Engine::Mysql | Engine::Mariadb, DumpJob::Restore)
            if profile.database.as_deref().is_none_or(str::is_empty) =>
        {
            Err(Error::Query(
                "Pick the database to restore into: open it from the sidebar, then restore there."
                    .into(),
            ))
        }
        (Engine::Mysql | Engine::Mariadb, _) => Ok(mysql(profile, password, job, &file, via)),
        (Engine::Sqlite, DumpJob::Dump) => Ok(ToolRun::Statements(vec![format!(
            "VACUUM INTO {}",
            literal(&file)
        )])),
        (Engine::Sqlite, DumpJob::Restore) => Err(Error::Query(
            "A SQLite copy is a database file itself: open it as a connection, or copy it over \
             this one while it is closed."
                .into(),
        )),
        // Turso's shell is its own tool: Kagi writes the dump instead.
        (Engine::Turso, DumpJob::Dump) => Ok(ToolRun::Written {
            schema_sql: sqlite::SCHEMA_SQL,
        }),
        (Engine::Turso, DumpJob::Restore) => Ok(ToolRun::Replay),
        (Engine::Duckdb, DumpJob::Dump) => Ok(ToolRun::Statements(vec![format!(
            "EXPORT DATABASE {} (FORMAT PARQUET)",
            literal(&file)
        )])),
        (Engine::Duckdb, DumpJob::Restore) => Ok(ToolRun::Statements(vec![format!(
            "IMPORT DATABASE {}",
            literal(&file)
        )])),
        (Engine::Mongo, _) => mongo::plan(profile, password, job, None, &file, via),
        (
            Engine::Redis
            | Engine::Clickhouse
            | Engine::Trino
            | Engine::Elastic
            | Engine::Sqlserver
            | Engine::S3
            | Engine::Mqtt
            | Engine::Nats
            | Engine::Rabbitmq
            | Engine::Kafka,
            _,
        ) => Err(Error::Query(format!(
            "Dumping {} isn't offered yet: use its own tools.",
            profile.engine.label()
        ))),
    }
}

/// How to install a missing `program`, for the message that says so.
#[must_use]
pub fn tool_hint(program: &str) -> &'static str {
    match program {
        "pg_dump" | "pg_restore" | "psql" => {
            "Install PostgreSQL's client tools (Homebrew: libpq or postgresql; Postgres.app)."
        }
        "mongodump" | "mongorestore" => {
            "Install MongoDB's database tools (Homebrew: brew install mongodb/brew/mongodb-database-tools), or run a Dump from the command palette and Kagi offers to download them; backups use them too."
        }
        _ => "Install MySQL's or MariaDB's client tools (Homebrew: mysql-client).",
    }
}

fn postgres(
    profile: &ConnectionProfile,
    password: Option<&str>,
    job: DumpJob,
    file: &str,
    via: Option<SocketAddr>,
    format: RestoreFormat,
) -> ToolRun {
    let name = profile
        .database
        .clone()
        .unwrap_or_else(|| "postgres".into());
    let mut args = vec!["--no-password".into()];
    // Through a tunnel, `hostaddr` dials its end while `host` stays the name TLS checks.
    let database = match (via, profile.socket()) {
        (Some(via), socket) => {
            let host = if socket.is_some() {
                "localhost"
            } else {
                profile.host.as_str()
            };
            format!(
                "host={} hostaddr={} port={} dbname={}",
                conninfo(host),
                via.ip(),
                via.port(),
                conninfo(&name)
            )
        }
        (None, Some(crate::UnixSocket::Folder { path, port })) => {
            args.extend(["--host".into(), path, "--port".into(), port.to_string()]);
            name
        }
        _ => {
            args.extend([
                "--host".into(),
                profile.host.clone(),
                "--port".into(),
                profile.effective_port().unwrap_or(5432).to_string(),
            ]);
            name
        }
    };
    if let Some(user) = &profile.username {
        args.extend(["--username".into(), user.clone()]);
    }
    let program = match (job, format) {
        (DumpJob::Dump, _) => {
            args.extend([
                "--format=custom".into(),
                "--verbose".into(),
                "--file".into(),
                file.to_owned(),
                "--dbname".into(),
                database,
            ]);
            "pg_dump"
        }
        (DumpJob::Restore, RestoreFormat::Custom) => {
            args.extend([
                "--verbose".into(),
                "--no-owner".into(),
                "--dbname".into(),
                database,
                file.to_owned(),
            ]);
            "pg_restore"
        }
        (DumpJob::Restore, RestoreFormat::PlainSql) => {
            args.extend([
                "--echo-errors".into(),
                "--set".into(),
                "ON_ERROR_STOP=1".into(),
                "--dbname".into(),
                database,
                "--file".into(),
                file.to_owned(),
            ]);
            "psql"
        }
    };
    let mut env = vec![
        ("PGAPPNAME".to_owned(), "kagi".to_owned()),
        ("PGCONNECT_TIMEOUT".to_owned(), "15".to_owned()),
        (
            "PGSSLMODE".to_owned(),
            pg_sslmode(profile.tls.mode).to_owned(),
        ),
    ];
    if let Some(password) = password {
        env.push(("PGPASSWORD".into(), password.into()));
    }
    for (name, path) in [
        ("PGSSLROOTCERT", &profile.tls.ca_file),
        ("PGSSLCERT", &profile.tls.client_cert),
        ("PGSSLKEY", &profile.tls.client_key),
    ] {
        if let Some(path) = path {
            env.push((name.into(), path.clone()));
        }
    }
    ToolRun::Program {
        program,
        args,
        env,
        stdin: None,
        config: None,
    }
}

fn pg_sslmode(mode: TlsMode) -> &'static str {
    match mode {
        TlsMode::Disable => "disable",
        TlsMode::Prefer => "prefer",
        TlsMode::Require => "require",
        TlsMode::VerifyCa => "verify-ca",
        TlsMode::VerifyFull => "verify-full",
    }
}

fn written_by_kagi(profile: &ConnectionProfile) -> bool {
    profile.database_type().map(|t| t.dump) == Some(DumpWith::ShowCreateAllTables)
}

fn reaches(profile: &ConnectionProfile, name: &str) -> bool {
    profile.database_type.as_deref() == Some(name)
}

fn mysql(
    profile: &ConnectionProfile,
    password: Option<&str>,
    job: DumpJob,
    file: &str,
    via: Option<SocketAddr>,
) -> ToolRun {
    let mut args = Vec::new();
    match (via, profile.socket()) {
        (Some(via), _) => args.extend([
            "--host".into(),
            via.ip().to_string(),
            "--port".into(),
            via.port().to_string(),
            "--protocol=TCP".into(),
        ]),
        (None, Some(socket)) => args.extend(["--socket".into(), socket.file()]),
        _ => args.extend([
            "--host".into(),
            profile.host.clone(),
            "--port".into(),
            profile.effective_port().unwrap_or(3306).to_string(),
            "--protocol=TCP".into(),
        ]),
    }
    if let Some(user) = &profile.username {
        args.extend(["--user".into(), user.clone()]);
    }
    args.extend(tls_args(profile, via.is_some()));
    let database = profile.database.clone().filter(|db| !db.is_empty());
    let (program, stdin) = match job {
        DumpJob::Dump => {
            args.push("--verbose".into());
            /*
             * SingleStore has no consistent snapshot to dump in; Doris
             * takes one with a savepoint it doesn't have, and has neither
             * routines nor triggers to read.
             */
            let doris = reaches(profile, crate::DORIS);
            if !reaches(profile, crate::SINGLESTORE) && !doris {
                args.push("--single-transaction".into());
            }
            if doris {
                args.push("--skip-triggers".into());
            } else {
                args.extend(["--routines".into(), "--triggers".into()]);
            }
            /*
             * Vitess refuses the `FLUSH TABLES` that reading the GTIDs
             * takes, and tablespaces need a privilege it doesn't give; Doris
             * has neither.
             */
            if reaches(profile, crate::VITESS) || doris {
                args.extend(["--set-gtid-purged=OFF".into(), "--no-tablespaces".into()]);
            }
            args.extend(["--result-file".into(), file.to_owned()]);
            match database {
                Some(database) => args.push(database),
                None => args.push("--all-databases".into()),
            }
            ("mysqldump", None)
        }
        DumpJob::Restore => {
            args.extend(database);
            ("mysql", Some(file.to_owned()))
        }
    };
    let env =
        password.map_or_default(|password| vec![("MYSQL_PWD".to_owned(), password.to_owned())]);
    ToolRun::Program {
        program,
        args,
        env,
        stdin,
        config: None,
    }
}

/**
 * Through a tunnel the certificate can't name the address dialled, so its
 * host isn't checked there (as the driver does).
 */
fn tls_args(profile: &ConnectionProfile, tunneled: bool) -> Vec<String> {
    let tls = &profile.tls;
    let mut args = Vec::new();
    let mode = match tls.mode {
        TlsMode::VerifyFull if tunneled => TlsMode::VerifyCa,
        mode => mode,
    };
    match (profile.engine, mode) {
        (Engine::Mariadb, TlsMode::Disable | TlsMode::Prefer) => {}
        (Engine::Mariadb, TlsMode::Require | TlsMode::VerifyCa) => args.push("--ssl".into()),
        (Engine::Mariadb, TlsMode::VerifyFull) => {
            args.extend(["--ssl".into(), "--ssl-verify-server-cert".into()]);
        }
        (_, mode) => args.push(format!(
            "--ssl-mode={}",
            match mode {
                TlsMode::Disable => "DISABLED",
                TlsMode::Prefer => "PREFERRED",
                TlsMode::Require => "REQUIRED",
                TlsMode::VerifyCa => "VERIFY_CA",
                TlsMode::VerifyFull => "VERIFY_IDENTITY",
            }
        )),
    }
    for (flag, path) in [
        ("--ssl-ca", &tls.ca_file),
        ("--ssl-cert", &tls.client_cert),
        ("--ssl-key", &tls.client_key),
    ] {
        if let Some(path) = path {
            args.push(format!("{flag}={path}"));
        }
    }
    args
}

/// `text` as a libpq connection string value.
fn conninfo(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

#[cfg(test)]
mod tests;
