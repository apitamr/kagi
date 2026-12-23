# Supported databases

What Kagi connects to, and what is different about each.

Browsing, filtering, exporting and the query editor work the same way everywhere, unless noted here.

## Relational

| Database | Good to know |
| --- | --- |
| PostgreSQL | Every database on the server opens from the sidebar |
| CockroachDB | Kagi writes its dumps itself, so you need no tools |
| CrateDB | No transactions: changes are saved one at a time. No dumps |
| MySQL, MariaDB | Structure changes can't be undone together |
| SingleStore | Primary and foreign keys can't be changed after a table is made |
| Apache Doris | Only tables with a unique key can be edited |
| SQL Server | Explain shows the plan without running the statement |
| SQLite | A file on your disk, or on a server over [SSH](ssh-and-tls.md#a-sqlite-file-on-a-server) |
| Turso | Its `libsql://` address and an auth token |

## Analytics

| Database | Good to know |
| --- | --- |
| DuckDB | A file on your disk |
| ClickHouse | Has no dump in Kagi |
| Trino, Presto | The connection's catalog is its database: `hive`, or `hive/sales` to name a schema too |

## Documents, keys and search

| Database | Good to know |
| --- | --- |
| MongoDB | Documents show as cards and edit as Extended JSON. Atlas addresses (`mongodb+srv://`) work |
| Redis, Valkey | Pick a key to see its items |
| Elasticsearch, OpenSearch | Sign in with a user, an API key, or an AWS region and access key |

## Object storage

Amazon S3, Cloudflare R2 and MinIO: give the endpoint, region, access key and secret key. Name a bucket if your key can't list them. For MinIO, turn on **Path-style**.

## Messaging

| Broker | Good to know |
| --- | --- |
| Kafka, Redpanda | Reading joins no consumer group, so nobody's offsets move. A Schema Registry decodes Avro, Protobuf and JSON Schema |
| RabbitMQ | Connects to the management API. Looking at a queue takes its messages and puts them back, marked redelivered |
| NATS | Streams, key-value buckets and object stores show where the server runs JetStream |
| MQTT | Version 3.1.1 or 5. Kagi keeps the last 10,000 messages it receives |

## Yours isn't listed

A service that speaks one of these protocols connects the same way. These have an entry of their own under **New connection**: Supabase, Neon, TimescaleDB, TiDB, Confluent Cloud, Amazon MSK and Aiven for Kafka.
