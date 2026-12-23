//! Filtering, paging and catalog reading that several drivers use.

#[cfg(any(
    feature = "redis",
    feature = "s3",
    feature = "mqtt",
    feature = "nats",
    feature = "rabbitmq",
    feature = "kafka"
))]
pub(crate) mod filter;
#[cfg(any(feature = "nats", feature = "rabbitmq", feature = "kafka"))]
pub(crate) mod held_rows;
#[cfg(any(
    feature = "postgres",
    feature = "mysql",
    feature = "duckdb",
    feature = "sqlite",
    feature = "turso"
))]
pub(crate) mod limit;
#[cfg(any(feature = "s3", feature = "nats"))]
pub(crate) mod object_browser;
#[cfg(any(feature = "sqlite", feature = "turso"))]
pub(crate) mod sqlite_catalog;
