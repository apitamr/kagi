//! The database types "New connection" offers, by category, each with its [`Engine`].

use crate::Engine;

/// A shelf of the database type chooser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DatabaseCategory {
    /// Row stores spoken to in SQL.
    Relational,
    /// Warehouses and query engines.
    Analytics,
    /// Embedded and file databases.
    Lightweight,
    /// Document, key-value and wide-column stores.
    DocumentKeyValue,
    /// Search engines.
    Search,
    /// Time-series stores.
    TimeSeries,
    /// Object stores speaking S3's API.
    ObjectStorage,
    /// Message brokers: what passes through them, not what they store.
    Messaging,
}

impl DatabaseCategory {
    /// Every category, in the order the chooser lists them.
    pub const ALL: [Self; 8] = [
        Self::Relational,
        Self::Analytics,
        Self::Lightweight,
        Self::DocumentKeyValue,
        Self::Search,
        Self::TimeSeries,
        Self::ObjectStorage,
        Self::Messaging,
    ];

    /// Its name in the chooser.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Relational => "Relational",
            Self::Analytics => "Analytics",
            Self::Lightweight => "Lightweight",
            Self::DocumentKeyValue => "Document & key-value",
            Self::Search => "Search",
            Self::TimeSeries => "Time series",
            Self::ObjectStorage => "Object storage",
            Self::Messaging => "Messaging",
        }
    }

    /// The database types on this shelf, in list order.
    pub fn types(self) -> impl Iterator<Item = &'static DatabaseType> {
        DATABASE_TYPES.iter().filter(move |t| t.category == self)
    }
}

/// A kind of database the chooser shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DatabaseType {
    /// Its name ("PostgreSQL").
    pub name: &'static str,
    /// Its shelf.
    pub category: DatabaseCategory,
    /// The name of its logo tile (`brand/engines/<logo>.svg`).
    pub logo: &'static str,
    /// The engine that connects to it.
    pub engine: Engine,
    /// The port it listens on by default, where that isn't its engine's.
    pub port: Option<u16>,
    /// What dumps it.
    pub dump: DumpWith,
}

/// What dumps a database type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DumpWith {
    /// Its engine's tools (`pg_dump`, `mysqldump`).
    Tools,
    /// A dump Kagi writes through a session, as the engine's tools can't read it (`CockroachDB`).
    ShowCreateAllTables,
    /// Nothing Kagi runs (`CrateDB`, which keeps its own snapshots).
    Nothing,
}

/// Logo tile for types without a logo of their own.
pub const GENERIC_LOGO: &str = "generic";

const fn ty(
    name: &'static str,
    category: DatabaseCategory,
    logo: &'static str,
    engine: Engine,
) -> DatabaseType {
    DatabaseType {
        name,
        category,
        logo,
        engine,
        port: None,
        dump: DumpWith::Tools,
    }
}

const fn on_port(database: DatabaseType, port: u16) -> DatabaseType {
    DatabaseType {
        port: Some(port),
        ..database
    }
}

const fn dumped_with(database: DatabaseType, dump: DumpWith) -> DatabaseType {
    DatabaseType { dump, ..database }
}

/// `CockroachDB`'s name, as a profile keeps it and its driver reports it.
pub const COCKROACH: &str = "CockroachDB";

/// `SingleStore`'s name, as a profile keeps it and the MySQL driver reports it.
pub const SINGLESTORE: &str = "SingleStore";

/// Apache Doris's name, as a profile keeps it and the MySQL driver reports it.
pub const DORIS: &str = "Apache Doris";
/// Presto, which Trino's driver opens.
pub const PRESTO: &str = "Presto";

/// `OpenSearch`'s name, as a profile keeps it and the Elasticsearch driver reports it.
pub const OPENSEARCH: &str = "OpenSearch";

/// `CrateDB`'s name, as a profile keeps it and the PostgreSQL driver reports it.
pub const CRATEDB: &str = "CrateDB";

/// Vitess's name, as the MySQL driver reports it; the chooser doesn't offer it.
pub const VITESS: &str = "Vitess";

use DatabaseCategory::{
    Analytics, DocumentKeyValue, Lightweight, Messaging, ObjectStorage, Relational, Search,
    TimeSeries,
};

/// Every type the chooser lists; services speaking an engine's protocol open with its driver.
pub const DATABASE_TYPES: &[DatabaseType] = &[
    ty("PostgreSQL", Relational, "postgres", Engine::Postgres),
    ty("MySQL", Relational, "mysql", Engine::Mysql),
    ty("MariaDB", Relational, "mariadb", Engine::Mariadb),
    ty("SQL Server", Relational, "sqlserver", Engine::Sqlserver),
    dumped_with(
        on_port(
            ty(COCKROACH, Relational, "cockroachdb", Engine::Postgres),
            26257,
        ),
        DumpWith::ShowCreateAllTables,
    ),
    ty("TiDB", Relational, "tidb", Engine::Mysql),
    ty(SINGLESTORE, Relational, "singlestore", Engine::Mysql),
    ty("Supabase", Relational, "supabase", Engine::Postgres),
    ty("Neon", Relational, "neon", Engine::Postgres),
    ty("ClickHouse", Analytics, "clickhouse", Engine::Clickhouse),
    ty("DuckDB", Analytics, "duckdb", Engine::Duckdb),
    ty("Trino", Analytics, "trino", Engine::Trino),
    ty(PRESTO, Analytics, "presto", Engine::Trino),
    on_port(ty(DORIS, Analytics, "doris", Engine::Mysql), 9030),
    ty("SQLite", Lightweight, "sqlite", Engine::Sqlite),
    ty("Turso", Lightweight, "turso", Engine::Turso),
    ty("MongoDB", DocumentKeyValue, "mongo", Engine::Mongo),
    ty("Redis", DocumentKeyValue, "redis", Engine::Redis),
    ty("Valkey", DocumentKeyValue, "valkey", Engine::Redis),
    ty("Elasticsearch", Search, "elasticsearch", Engine::Elastic),
    ty(OPENSEARCH, Search, "opensearch", Engine::Elastic),
    ty("TimescaleDB", TimeSeries, "timescale", Engine::Postgres),
    dumped_with(
        ty(CRATEDB, TimeSeries, "cratedb", Engine::Postgres),
        DumpWith::Nothing,
    ),
    ty("Amazon S3", ObjectStorage, "s3", Engine::S3),
    ty("Cloudflare R2", ObjectStorage, "r2", Engine::S3),
    ty("MinIO", ObjectStorage, "minio", Engine::S3),
    ty("MQTT", Messaging, "mqtt", Engine::Mqtt),
    ty("NATS", Messaging, "nats", Engine::Nats),
    ty("RabbitMQ", Messaging, "rabbitmq", Engine::Rabbitmq),
    ty("Apache Kafka", Messaging, "kafka", Engine::Kafka),
    ty("Redpanda", Messaging, "redpanda", Engine::Kafka),
    ty("Confluent Cloud", Messaging, "confluent", Engine::Kafka),
    ty("Amazon MSK", Messaging, "msk", Engine::Kafka),
    ty("Aiven for Kafka", Messaging, "aiven", Engine::Kafka),
];

/// The types whose name contains `query`, ignoring case; all of them for a blank one.
pub fn search_database_types(query: &str) -> impl Iterator<Item = &'static DatabaseType> {
    let query = query.trim().to_lowercase();
    DATABASE_TYPES
        .iter()
        .filter(move |t| t.name.to_lowercase().contains(&query))
}

/// The service a URL scheme of its own names (`cockroachdb://`).
#[must_use]
pub fn type_of_scheme(scheme: &str) -> Option<&'static DatabaseType> {
    let name = match scheme {
        "cockroachdb" | "cockroach" => COCKROACH,
        "singlestore" | "singlestoredb" => SINGLESTORE,
        "crate" | "cratedb" => CRATEDB,
        "doris" => DORIS,
        "presto" => PRESTO,
        "opensearch" => OPENSEARCH,
        "redpanda" => "Redpanda",
        _ => return None,
    };
    DATABASE_TYPES.iter().find(|t| t.name == name)
}

/// The type `name` names when `engine` opens it and it isn't the engine's own (`CockroachDB`).
#[must_use]
pub fn service_of(engine: Engine, name: Option<&str>) -> Option<&'static DatabaseType> {
    let own = database_type_of(engine);
    DATABASE_TYPES
        .iter()
        .find(|t| Some(t.name) == name && t.engine == engine && own.is_none_or(|own| own != *t))
}

/// What `engine` connects to when picked as type `name`: the service's name, else the engine's.
#[must_use]
pub fn type_label(engine: Engine, name: Option<&str>) -> &'static str {
    service_of(engine, name).map_or(engine.label(), |t| t.name)
}

/// The type listed for `engine`: its own, not a wire-compatible service.
#[must_use]
pub fn database_type_of(engine: Engine) -> Option<&'static DatabaseType> {
    let logo = match engine {
        Engine::Postgres => "postgres",
        Engine::Sqlite => "sqlite",
        Engine::Redis => "redis",
        Engine::Mongo => "mongo",
        Engine::Mysql => "mysql",
        Engine::Mariadb => "mariadb",
        Engine::Duckdb => "duckdb",
        Engine::Clickhouse => "clickhouse",
        Engine::Sqlserver => "sqlserver",
        Engine::S3 => "s3",
        Engine::Turso => "turso",
        Engine::Trino => "trino",
        Engine::Mqtt => "mqtt",
        Engine::Nats => "nats",
        Engine::Rabbitmq => "rabbitmq",
        Engine::Kafka => "kafka",
        Engine::Elastic => "elasticsearch",
    };
    DATABASE_TYPES.iter().find(|t| t.logo == logo)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn names_and_logos_of_own_tiles_are_unique() {
        let names: HashSet<_> = DATABASE_TYPES.iter().map(|t| t.name).collect();
        assert_eq!(names.len(), DATABASE_TYPES.len());
        let logos: Vec<_> = DATABASE_TYPES
            .iter()
            .map(|t| t.logo)
            .filter(|logo| *logo != GENERIC_LOGO)
            .collect();
        let unique: HashSet<_> = logos.iter().collect();
        assert_eq!(unique.len(), logos.len());
    }

    #[test]
    fn every_category_has_types_and_every_type_a_listed_category() {
        for category in DatabaseCategory::ALL {
            assert!(category.types().next().is_some(), "{category:?} is empty");
        }
        assert_eq!(
            DatabaseCategory::ALL
                .iter()
                .map(|c| c.types().count())
                .sum::<usize>(),
            DATABASE_TYPES.len()
        );
    }

    #[test]
    fn only_a_service_an_engine_opens_is_kept_as_its_type() {
        let name = |engine, name| service_of(engine, Some(name)).map(|t| t.name);
        assert_eq!(name(Engine::Postgres, "CockroachDB"), Some("CockroachDB"));
        assert_eq!(name(Engine::Postgres, "PostgreSQL"), None, "its own");
        assert_eq!(name(Engine::Mysql, "CockroachDB"), None, "another engine's");
        assert_eq!(name(Engine::Postgres, "Oracle"), None);
        assert_eq!(service_of(Engine::Postgres, None), None);

        let profile = |database_type: Option<&str>| {
            crate::ProfileDraft {
                host: "db".into(),
                port: "26257".into(),
                username: "root".into(),
                database_type: database_type.map(str::to_owned),
                ..crate::ProfileDraft::new(Engine::Postgres)
            }
            .build(crate::ConnectionId("c".into()))
            .expect("valid")
        };
        assert_eq!(profile(Some("CockroachDB")).type_label(), "CockroachDB");
        assert_eq!(profile(None).type_label(), "PostgreSQL");
        let nonsense = profile(Some("nonsense"));
        assert_eq!(nonsense.database_type, None, "not kept");
        assert_eq!(nonsense.type_label(), "PostgreSQL");
        assert_eq!(
            profile(Some("CockroachDB")).database_type().map(|t| t.logo),
            Some("cockroachdb")
        );
    }

    #[test]
    fn every_type_is_one_a_driver_opens() {
        let names: Vec<_> = DATABASE_TYPES.iter().map(|t| t.name).collect();
        assert_eq!(
            names,
            [
                "PostgreSQL",
                "MySQL",
                "MariaDB",
                "SQL Server",
                "CockroachDB",
                "TiDB",
                "SingleStore",
                "Supabase",
                "Neon",
                "ClickHouse",
                "DuckDB",
                "Trino",
                "Presto",
                "Apache Doris",
                "SQLite",
                "Turso",
                "MongoDB",
                "Redis",
                "Valkey",
                "Elasticsearch",
                "OpenSearch",
                "TimescaleDB",
                "CrateDB",
                "Amazon S3",
                "Cloudflare R2",
                "MinIO",
                "MQTT",
                "NATS",
                "RabbitMQ",
                "Apache Kafka",
                "Redpanda",
                "Confluent Cloud",
                "Amazon MSK",
                "Aiven for Kafka",
            ]
        );
        for engine in [
            Engine::Postgres,
            Engine::Mysql,
            Engine::Mariadb,
            Engine::Sqlite,
            Engine::Duckdb,
            Engine::Mongo,
            Engine::Redis,
            Engine::S3,
            Engine::Rabbitmq,
            Engine::Kafka,
        ] {
            assert_eq!(database_type_of(engine).unwrap().engine, engine);
        }
    }

    #[test]
    fn search_ignores_case_and_spaces_and_spans_categories() {
        let names = |q: &str| search_database_types(q).map(|t| t.name).collect::<Vec<_>>();
        assert_eq!(
            names("  sql "),
            ["PostgreSQL", "MySQL", "SQL Server", "SQLite"]
        );
        assert_eq!(names("APACHE"), ["Apache Doris", "Apache Kafka"]);
        assert_eq!(names("").len(), DATABASE_TYPES.len());
        assert_eq!(names("nothing like it"), Vec::<&str>::new());
    }
}
