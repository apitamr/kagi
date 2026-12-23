//! Sockets, TLS, sign-in and HTTP pieces the server drivers share.

#[cfg(any(feature = "elastic", feature = "kafka"))]
pub(crate) mod aws;
#[cfg(any(feature = "elastic", feature = "rabbitmq", feature = "kafka"))]
pub(crate) mod percent;
#[cfg(any(
    feature = "mqtt",
    feature = "nats",
    feature = "rabbitmq",
    feature = "kafka",
    feature = "elastic"
))]
pub(crate) mod rustls_config;
#[cfg(any(feature = "mqtt", feature = "kafka"))]
pub(crate) mod scram;
#[cfg(any(
    feature = "clickhouse",
    feature = "s3",
    feature = "turso",
    feature = "trino",
    feature = "rabbitmq",
    feature = "kafka",
    feature = "elastic"
))]
pub(crate) mod ureq_tls;
#[cfg(any(feature = "mqtt", feature = "nats", feature = "kafka"))]
pub(crate) mod wire;
