/*!
 * MongoDB driver, on the official `mongodb` crate's blocking API.
 *
 * Login is to the profile's database, as in a `mongodb://…/db` URL, then to `admin` if that one
 * refuses. Prefer keeps the connection's TLS default, as MongoDB has no opportunistic TLS, and
 * verify-ca checks the host name too. Through an SSH tunnel a certificate is checked against the
 * tunnel's address, so use require there.
 *
 * The integration tests need servers; throwaway ones in Docker: a plain
 * one, one with a root user (in `admin`), and a one-member replica set
 * for transactions.
 *
 * ```text
 * docker run -d --rm --name m1 -p 27019:27017 mongo:7.0
 * docker run -d --rm --name m2 -p 27020:27017 \
 *     -e MONGO_INITDB_ROOT_USERNAME=root -e MONGO_INITDB_ROOT_PASSWORD=secret mongo:7.0
 * docker run -d --rm --name m3 -p 27021:27017 mongo:7.0 --replSet rs0
 * KAGI_TEST_MONGO="mongodb://localhost:27019" \
 * KAGI_TEST_MONGO_AUTH="mongodb://root:secret@localhost:27020" \
 * KAGI_TEST_MONGO_RS="mongodb://localhost:27021" \
 *     cargo test -p kagi-drivers mongo -- --ignored
 * ```
 *
 * Dumping and restoring runs MongoDB's own tools; without them installed,
 * `scripts/sandbox/mongo-tools` runs the mongo image's:
 *
 * ```text
 * PATH="$PWD/scripts/sandbox/mongo-tools:$PATH" \
 * KAGI_TEST_MONGO_DUMP="mongodb://root:secret@localhost:27020" \
 *     cargo test -p kagi-drivers mongo::tests::a_dump -- --ignored
 * ```
 */

mod activity;
mod cancel;
mod query;
mod values;
mod write;

use std::{io::Write as _, sync::Arc, time::Duration};

use bson::{Bson, Document, doc};
use kagi_core::{
    BrowseRequest, Canceller, Catalog, ColumnDef, ConnectionProfile, DocumentChange, Driver,
    EditTarget, Engine, Error, IndexDef, Namespace, QueryRequest, Result, ResultSet, RowChange,
    Session, StructureColumn, TableDef, TableKind, TableStructure, TlsMode,
};
use mongodb::{
    options::{ClientOptions, Credential, ServerAddress, Tls, TlsOptions as MongoTls},
    sync::{Client, Database},
};

use tempfile::NamedTempFile;

const SERVER_TIMEOUT: Duration = Duration::from_secs(10);
const SYSTEM_DATABASES: [&str; 3] = ["admin", "local", "config"];
const CURSOR_COMMANDS: [&str; 4] = ["find", "aggregate", "listcollections", "listindexes"];
const WRITE_COMMANDS: [&str; 3] = ["insert", "update", "delete"];
const SCHEMA_COMMANDS: [&str; 8] = [
    "create",
    "drop",
    "dropdatabase",
    "renamecollection",
    "createindexes",
    "dropindexes",
    "collmod",
    "createview",
];
const SAMPLED_COLLECTIONS: usize = 200;
const SAMPLED_DOCUMENTS: i64 = 20;

/// Connects to MongoDB servers.
pub struct MongoDriver;

impl Driver for MongoDriver {
    fn engine(&self) -> Engine {
        Engine::Mongo
    }

    fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
    ) -> Result<Box<dyn Session>> {
        crate::rustls_ready();
        let mut options = if profile.srv && profile.via.is_none() {
            // A seed list: the driver looks its servers up in DNS.
            ClientOptions::parse(format!("mongodb+srv://{}/", profile.host))
                .run()
                .map_err(|error| connection_error(profile, &error))?
        } else {
            let (host, port) = match profile.via {
                Some(via) => (via.ip().to_string(), via.port()),
                None => (
                    profile.host.clone(),
                    profile.effective_port().unwrap_or(27017),
                ),
            };
            let mut options = ClientOptions::default();
            options.hosts = vec![ServerAddress::Tcp {
                host,
                port: Some(port),
            }];
            options
        };
        options.app_name = Some("kagi".into());
        options.connect_timeout = Some(SERVER_TIMEOUT);
        options.server_selection_timeout = Some(SERVER_TIMEOUT);
        if profile.via.is_some() {
            /*
             * Through a tunnel there is one server to reach: don't follow a
             * replica set's other members, which the tunnel doesn't reach.
             */
            options.direct_connection = Some(true);
        }
        let (tls, identity) = tls(profile)?;
        if let Some(tls) = tls {
            options.tls = Some(tls);
        }
        let database = profile.database.clone().filter(|db| !db.is_empty());
        /*
         * As in a `mongodb://…/db` URL, a user logs in to the connection's
         * database; a seed list's DNS record may name another (Atlas:
         * admin). Most users live in admin, which is tried next.
         */
        let named_source = options
            .credential
            .as_ref()
            .and_then(|credential| credential.source.clone());
        let sources: Vec<Option<String>> = match (&profile.username, named_source) {
            (None, _) => vec![None],
            (Some(_), Some(source)) => vec![Some(source)],
            (Some(_), None) => match &database {
                Some(db) if db != "admin" => vec![Some(db.clone()), Some("admin".into())],
                _ => vec![Some("admin".into())],
            },
        };
        let mut failure = None;
        for source in sources {
            if let Some(user) = &profile.username {
                options.credential = Some(
                    Credential::builder()
                        .username(user.clone())
                        .password(password.map(str::to_owned))
                        .source(source)
                        .build(),
                );
            }
            match reach(options.clone()) {
                Ok(client) => {
                    return Ok(Box::new(MongoSession {
                        client,
                        database,
                        running: cancel::Running::default(),
                        _identity: identity,
                    }));
                }
                // Only a refused login is worth trying elsewhere.
                Err(error) if is_auth_error(&error) => failure = Some(error),
                Err(error) => return Err(connection_error(profile, &error)),
            }
        }
        Err(failure.map_or_else(
            || Error::Connection(format!("{}: could not connect", profile.address())),
            |error| connection_error(profile, &error),
        ))
    }
}

/// The client connects lazily, so a bad host or password fails here, not on the first query.
fn reach(options: ClientOptions) -> mongodb::error::Result<Client> {
    let client = Client::with_options(options)?;
    client
        .database("admin")
        .run_command(doc! { "ping": 1 })
        .run()?;
    Ok(client)
}

fn is_auth_error(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Authentication { .. }
    ) || matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Command(command) if command.code == 18
    )
}

/**
 * The TLS options (`None` keeps the driver's default) and the file joining the client certificate
 * with its key, as MongoDB reads both from one file; it goes when the session does.
 */
fn tls(profile: &ConnectionProfile) -> Result<(Option<Tls>, Option<NamedTempFile>)> {
    let options = &profile.tls;
    let ca = options.ca_file.as_ref().map(|path| crate::home_path(path));
    let (identity, joined) = match (&options.client_cert, &options.client_key) {
        (Some(cert), Some(key)) if cert == key => (Some(crate::home_path(cert)), None),
        (Some(cert), Some(key)) => {
            let file = join_pem(&crate::home_path(cert), &crate::home_path(key))?;
            (Some(file.path().to_path_buf()), Some(file))
        }
        _ => (None, None),
    };
    let enabled = |invalid_certificates: bool| {
        let mut tls = MongoTls::default();
        tls.allow_invalid_certificates = Some(invalid_certificates);
        tls.ca_file_path.clone_from(&ca);
        tls.cert_key_file_path.clone_from(&identity);
        Tls::Enabled(tls)
    };
    let tls = match options.mode {
        TlsMode::Disable => Some(Tls::Disabled),
        /*
         * MongoDB has no opportunistic TLS: keep the default, unless a
         * client certificate asks for TLS.
         */
        TlsMode::Prefer if identity.is_none() => None,
        TlsMode::Prefer | TlsMode::Require => Some(enabled(true)),
        /*
         * rustls can't check the authority without the name: verify-ca is
         * as strict as verify-full here.
         */
        TlsMode::VerifyCa | TlsMode::VerifyFull => Some(enabled(false)),
    };
    Ok((tls, joined))
}

fn join_pem(cert: &std::path::Path, key: &std::path::Path) -> Result<NamedTempFile> {
    let read = |path: &std::path::Path, what: &str| {
        std::fs::read(path).map_err(|error| {
            Error::Connection(format!(
                "Could not read the client {what} {}: {error}",
                path.display()
            ))
        })
    };
    let (cert, key) = (read(cert, "certificate")?, read(key, "key")?);
    let mut file = tempfile::Builder::new()
        .prefix("kagi-client-")
        .suffix(".pem")
        .tempfile()
        .map_err(|error| {
            Error::Connection(format!("No room for the client certificate: {error}"))
        })?;
    for part in [&cert, &b"\n"[..], &key] {
        file.write_all(part).map_err(|error| {
            Error::Connection(format!("Could not write the client certificate: {error}"))
        })?;
    }
    Ok(file)
}

/// An open connection.
pub struct MongoSession {
    client: Client,
    /// The profile's database: the only one listed, and where commands run.
    database: Option<String>,
    running: cancel::Running,
    /// The client certificate joined with its key, while connected.
    _identity: Option<NamedTempFile>,
}

impl MongoSession {
    fn database_names(&self) -> Result<Vec<String>> {
        if let Some(database) = &self.database {
            return Ok(vec![database.clone()]);
        }
        let mut names = self
            .client
            .list_database_names()
            .run()
            .map_err(query_error)?;
        names.retain(|name| !SYSTEM_DATABASES.contains(&name.as_str()));
        names.sort();
        Ok(names)
    }

    fn collections(&self, database: &str) -> Result<Vec<TableDef>> {
        let mut tables: Vec<TableDef> = self
            .client
            .database(database)
            .list_collections()
            .run()
            .map_err(query_error)?
            .filter_map(std::result::Result::ok)
            .filter(|spec| !spec.name.starts_with("system."))
            .map(|spec| TableDef {
                kind: match spec.collection_type {
                    mongodb::results::CollectionType::View => TableKind::View,
                    _ => TableKind::Collection,
                },
                name: spec.name,
                columns: Vec::new(),
                publish: None,
                caution: None,
            })
            .collect();
        tables.sort_by(|a, b| a.name.cmp(&b.name));
        /*
         * The first collections get their fields from a sample, for
         * autocomplete and steady columns; a huge database would wait on
         * every one.
         */
        for table in tables.iter_mut().take(SAMPLED_COLLECTIONS) {
            table.columns = self.sampled_fields(database, &table.name);
        }
        for table in &mut tables {
            if table.columns.is_empty() {
                table.columns = vec![field("_id", &Bson::Null)];
            }
        }
        Ok(tables)
    }

    /// Empty if they can't be read (a view over a dropped collection): a sample is no reason to fail.
    fn sampled_fields(&self, database: &str, collection: &str) -> Vec<ColumnDef> {
        let Ok(cursor) = self
            .client
            .database(database)
            .collection::<Document>(collection)
            .find(Document::new())
            .limit(SAMPLED_DOCUMENTS)
            .run()
        else {
            return Vec::new();
        };
        let mut columns: Vec<ColumnDef> = Vec::new();
        for document in cursor.flatten() {
            for (name, value) in &document {
                if !columns.iter().any(|c| &c.name == name) {
                    columns.push(field(name, value));
                }
            }
        }
        if let Some(id) = columns.iter().position(|c| c.name == "_id") {
            let id = columns.remove(id);
            columns.insert(0, id);
        }
        columns
    }

    fn command_database(&self, command: &mut Document) -> Result<Database> {
        let named = match command.remove("$db") {
            Some(Bson::String(name)) => Some(name),
            Some(_) => return Err(Error::Query("\"$db\" must name a database".into())),
            None => None,
        };
        let name = named.or_else(|| self.database.clone()).ok_or_else(|| {
            Error::Query(
                "Name the database: set one on the connection, or add \"$db\": \"name\" \
                 to the command"
                    .into(),
            )
        })?;
        Ok(self.client.database(&name))
    }
}

fn field(name: &str, value: &Bson) -> ColumnDef {
    ColumnDef {
        name: name.to_owned(),
        data_type: if matches!(value, Bson::Null) && name == "_id" {
            "objectId".into()
        } else {
            type_name(value).into()
        },
        nullable: name != "_id",
        primary_key: name == "_id",
    }
}

impl Session for MongoSession {
    fn activity(&mut self) -> Result<Option<Vec<kagi_core::Activity>>> {
        activity::read(&self.client).map(Some)
    }

    fn kill(&mut self, id: &str, kill: kagi_core::Kill) -> Result<()> {
        activity::kill(&self.client, id, kill)
    }

    fn canceller(&self) -> Arc<dyn Canceller> {
        Arc::new(cancel::MongoCanceller {
            client: self.client.clone(),
            running: self.running.clone(),
        })
    }

    fn server_version(&mut self) -> Option<String> {
        let info = self
            .client
            .database("admin")
            .run_command(doc! { "buildInfo": 1 })
            .run()
            .ok()?;
        info.get_str("version").ok().map(str::to_owned)
    }

    fn catalog(&mut self) -> Result<Catalog> {
        let namespaces = self
            .database_names()?
            .into_iter()
            .map(|name| {
                Ok(Namespace {
                    tables: self.collections(&name)?,
                    name,
                    ..Namespace::default()
                })
            })
            .collect::<Result<_>>()?;
        Ok(Catalog {
            namespaces,
            ..Catalog::default()
        })
    }

    fn structure(&mut self, namespace: Option<&str>, table: &str) -> Result<TableStructure> {
        let database = namespace
            .map(str::to_owned)
            .or_else(|| self.database.clone())
            .unwrap_or_else(|| "test".into());
        let collection = self
            .client
            .database(&database)
            .collection::<Document>(table);
        // The fields of one document, for a sense of the shape.
        let sample = collection
            .find_one(Document::new())
            .run()
            .map_err(query_error)?
            .unwrap_or_default();
        let columns = sample
            .iter()
            .map(|(name, value)| StructureColumn {
                name: name.clone(),
                data_type: type_name(value).into(),
                nullable: name != "_id",
                primary_key: name == "_id",
                default: None,
            })
            .collect();
        let indexes = collection
            .list_indexes()
            .run()
            .map_err(query_error)?
            .filter_map(std::result::Result::ok)
            .map(|index| {
                let name = index
                    .options
                    .as_ref()
                    .and_then(|options| options.name.clone())
                    .unwrap_or_default();
                let columns = index
                    .keys
                    .iter()
                    .map(|(field, order)| match order {
                        Bson::Int32(1) | Bson::Int64(1) | Bson::Double(1.0) => field.clone(),
                        Bson::Int32(-1) | Bson::Int64(-1) | Bson::Double(-1.0) => {
                            format!("{field} DESC")
                        }
                        other => format!("{field} ({})", other.to_string().trim_matches('"')),
                    })
                    .collect();
                IndexDef {
                    primary: name == "_id_",
                    unique: name == "_id_"
                        || index
                            .options
                            .as_ref()
                            .and_then(|options| options.unique)
                            .unwrap_or(false),
                    name,
                    columns,
                }
            })
            .collect();
        Ok(TableStructure {
            columns,
            indexes,
            foreign_keys: Vec::new(),
        })
    }

    fn execute(&mut self, request: &QueryRequest) -> Result<ResultSet> {
        let mut command = values::command(&request.text).map_err(Error::Query)?;
        let database = self.command_database(&mut command)?;
        let name = command
            .keys()
            .next()
            .map_or_default(|key| key.to_lowercase());
        // Named, so Stop can find it.
        let (tag, _running) = self.running.start();
        if !command.contains_key("comment") {
            command.insert("comment", tag);
        }
        if CURSOR_COMMANDS.contains(&name.as_str()) {
            if name == "aggregate" && !command.contains_key("cursor") {
                command.insert("cursor", Document::new());
            }
            let cursor = database
                .run_cursor_command(command)
                .run()
                .map_err(query_error)?;
            let limit = request.row_limit.unwrap_or(usize::MAX);
            let mut documents = Vec::new();
            let mut truncated = false;
            for document in cursor {
                if documents.len() == limit {
                    truncated = true;
                    break;
                }
                documents.push(document.map_err(query_error)?);
            }
            return Ok(values::result(&documents, truncated, &[]));
        }
        let reply = database.run_command(command).run().map_err(query_error)?;
        // A write's reply is "ok" even when a document failed: say so.
        if let Some(problem) = write_problem(&reply) {
            return Err(Error::Query(problem));
        }
        if WRITE_COMMANDS.contains(&name.as_str()) {
            return Ok(ResultSet {
                rows_affected: count_of(reply.get("n")),
                ..ResultSet::default()
            });
        }
        if name == "findandmodify" {
            let found = match reply.get("value") {
                Some(Bson::Document(document)) => vec![document.clone()],
                _ => Vec::new(),
            };
            return Ok(values::result(&found, false, &[]));
        }
        if SCHEMA_COMMANDS.contains(&name.as_str()) {
            // No rows: the app reads the schema again.
            return Ok(ResultSet::default());
        }
        Ok(values::result(&[reply], false, &[]))
    }

    fn browse(&mut self, request: &BrowseRequest) -> Result<ResultSet> {
        let collection = self.browsed(request);
        let limit = request.limit;
        let mut documents = Vec::with_capacity(limit);
        let (tag, _running) = self.running.start();
        let cursor = collection
            .find(query::filter(&request.filters))
            .comment(Bson::String(tag))
            .sort(query::sort(&request.sort))
            .skip(u64::try_from(request.offset).unwrap_or(u64::MAX))
            // One more than a page tells whether another follows.
            .limit(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX))
            .run()
            .map_err(query_error)?;
        for document in cursor {
            documents.push(document.map_err(query_error)?);
        }
        let truncated = documents.len() > limit;
        documents.truncate(limit);
        /*
         * The collection's known fields keep the columns (and their filter
         * boxes) steady, even on a page with none of them.
         */
        let known: Vec<String> = request
            .table
            .columns
            .iter()
            .map(|c| c.name.clone())
            .collect();
        Ok(values::result(&documents, truncated, &known))
    }

    fn count(&mut self, request: &BrowseRequest) -> Result<u64> {
        let (tag, _running) = self.running.start();
        self.browsed(request)
            .count_documents(query::filter(&request.filters))
            .comment(Bson::String(tag))
            .run()
            .map_err(query_error)
    }

    fn apply(&mut self, target: &EditTarget, changes: &[RowChange]) -> Result<u64> {
        write::apply(&self.client, &self.database_for(target), target, changes)
    }

    fn apply_documents(&mut self, target: &EditTarget, changes: &[DocumentChange]) -> Result<u64> {
        write::apply_documents(&self.client, &self.database_for(target), target, changes)
    }
}

impl MongoSession {
    fn database_for(&self, target: &EditTarget) -> String {
        target
            .namespace
            .clone()
            .or_else(|| self.database.clone())
            .unwrap_or_else(|| "test".into())
    }

    fn browsed(&self, request: &BrowseRequest) -> mongodb::sync::Collection<Document> {
        let database = request
            .namespace
            .clone()
            .or_else(|| self.database.clone())
            .unwrap_or_else(|| "test".into());
        self.client
            .database(&database)
            .collection::<Document>(&request.table.name)
    }
}

fn count_of(value: Option<&Bson>) -> Option<u64> {
    match value {
        Some(Bson::Int32(n)) => u64::try_from(*n).ok(),
        Some(Bson::Int64(n)) => u64::try_from(*n).ok(),
        _ => None,
    }
}

fn write_problem(reply: &Document) -> Option<String> {
    if let Ok(errors) = reply.get_array("writeErrors")
        && let Some(Bson::Document(first)) = errors.first()
    {
        let message = first.get_str("errmsg").unwrap_or("a document was refused");
        return Some(match errors.len() {
            1 => message.to_owned(),
            n => format!("{message} (and {} more)", n - 1),
        });
    }
    reply.get_document("writeConcernError").ok().map(|error| {
        error
            .get_str("errmsg")
            .unwrap_or("write concern failed")
            .to_owned()
    })
}

fn type_name(value: &Bson) -> &'static str {
    match value {
        Bson::Double(_) => "double",
        Bson::String(_) => "string",
        Bson::Document(_) => "object",
        Bson::Array(_) => "array",
        Bson::Binary(_) => "binData",
        Bson::ObjectId(_) => "objectId",
        Bson::Boolean(_) => "bool",
        Bson::DateTime(_) => "date",
        Bson::Null => "null",
        Bson::Int32(_) => "int",
        Bson::Int64(_) => "long",
        Bson::Decimal128(_) => "decimal",
        _ => "other",
    }
}

/// A connection failure, naming where it went; never the password.
fn connection_error(profile: &ConnectionProfile, error: &mongodb::error::Error) -> Error {
    Error::Connection(format!("{}: {}", profile.address(), reason(error)))
}

fn query_error(error: mongodb::error::Error) -> Error {
    Error::Query(reason(&error))
}

fn reason(error: &mongodb::error::Error) -> String {
    match error.kind.as_ref() {
        mongodb::error::ErrorKind::Command(command) => command.message.clone(),
        _ => error.to_string(),
    }
}

#[cfg(test)]
mod tests;
