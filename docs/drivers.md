# Drivers

How Kagi talks to each engine, and what is unusual about each. The contract is `Driver` and `Session` in `crates/kagi-core/src/driver.rs`; the engines are folders in `crates/kagi-drivers/src/`, each behind a cargo feature.

- [Rules for every driver](#rules-for-every-driver)
- [Relational](#relational): PostgreSQL, CockroachDB, CrateDB, MySQL, SingleStore, Apache Doris, Vitess, SQL Server, SQLite, Turso
- [Analytics](#analytics): DuckDB, ClickHouse, Trino
- [Documents, keys and search](#documents-keys-and-search): MongoDB, Redis, Elasticsearch
- [Object storage](#object-storage): S3
- [Messaging](#messaging): MQTT, NATS, RabbitMQ, Kafka
- [Integration tests](#integration-tests)

## Rules for every driver

- **Calls block.** The app runs them on a background executor. A driver never depends on `gpui` or `ui`.
- **Connect through `kagi_drivers::connect`**, never a driver directly: it opens the SSH tunnel first. A driver dials `ConnectionProfile::via` when it is set, and still names `host` to TLS.
- **`Session::apply` is all or nothing**: one transaction, and every update or delete must hit exactly one row. An engine that can't promise that says so through `Engine::saves_whole`, and a failed save then reloads the page and says which changes stayed.
- **An error's first line is the server's message.** What it says about the row (PostgreSQL's detail) goes on a later line: the assistant sends the first alone (`FailedRun`).
- **Stop works.** `Session::canceller` is taken before the session's lock, so it reaches a running statement.
- **SQL built in core** quotes through `Dialect::quote` and passes values as parameters. Never call `quote_identifier` directly.
- **rustls drivers call `crate::rustls_ready` first**, which makes ring the default provider (SQL Server's client brings aws-lc in).
- **Shared pieces** are in `net/` (sockets, TLS, HTTP, SCRAM, Amazon's signatures), `shared/` (filters, paging, SQLite's catalog, the object browser) and `programs/` (ssh and the dump tools).
- **A server that turns out to be another type** (CockroachDB behind a `postgres://` URL) reports it through `Session::database_type`, and the profile keeps it in `ConnectionProfile::database_type`.

## Relational

### PostgreSQL

`postgres/`. `postgres::Server` tells the servers that speak its protocol apart.

- TLS goes through the operating system's library (`tls_connector`).
- Other databases of the server open as sessions of their own.
- PostGIS's `geometry` and `geography` are told by name, as their OIDs vary. They arrive as EWKB and show as EWKT, so they can be edited as text.
- Edits applied while a transaction is open go into it under a savepoint, and leave it open (`Session::apply_in_transaction`).

### CockroachDB

Through the PostgreSQL driver, as `Planner::Cockroach`. It differs in its catalog, DDL in transactions and sessions. Its dump is written by Kagi (`DumpWith::ShowCreateAllTables`), as `pg_dump` can't read it.

### CrateDB

Through the PostgreSQL driver, as `postgres::Server::Crate`, told by `version()`.

- **No transactions** (`has_transactions` is false). `apply` writes each change on its own, can be stopped between two, and puts the edits not yet written back on the reloaded page (`Error::PartlySaved`).
- A save is followed by `REFRESH TABLE`.
- Every parameter is declared as text (`prepare_typed`), as CrateDB types one by the cast around it.
- Structure changes are limited to adding, renaming and dropping columns: `REFUSALS` in `catalog/alter/cratedb.rs`.
- No dumps, databases, routines or sequences. Activity comes from `sys.jobs`.

### MySQL and MariaDB

`mysql/`, one driver for both. Databases are the catalog's namespaces. `mysql::Server` tells the servers apart that speak its protocol.

### SingleStore

`mysql::Server::Singlestore`, told by `@@version_comment`.

- No read-only mode, and its savepoints do nothing: a failed save inside an open transaction rolls it back.
- Views are dropped and made again instead of replaced. Columns are renamed with `CHANGE`. Primary and foreign keys can't be changed.
- Dumps run without `--single-transaction`.

### Apache Doris

`mysql::Server::Doris`, told by `@@version_comment`, on port 9030.

- **Its prepared statements break the client**, so `Binding::Inline` in `mysql/bind.rs` writes parameters into the SQL.
- `UNI` keys count as primary keys (`catalog::is_key`).
- Saves open with `BEGIN`, the only form it keeps: it commits each statement after `START TRANSACTION`. Manual commit is therefore off.
- No savepoints or read-only mode. Dumps leave out routines and triggers.

### Vitess

`mysql::Server::Vitess` (PlanetScale's server), reached by a `mysql://` URL and not listed in the picker. Databases are read one at a time, there is no Activity, and dumps leave GTIDs out.

### SQL Server

`sqlserver/`, on the async `tiberius` client, with a tokio runtime per session. Schemas are namespaces and other databases are sessions. Stop sends `KILL` from a second connection.

### SQLite

`sqlite/`. Opens existing files only, so a typo never makes an empty database.

A file **on an SSH server** (`ConnectionProfile::file_server`, `sqlite/remote/`) is read by that server's own `sqlite3`, with no tunnel and nothing copied:

- One shell stays open over `ssh -T` (`shell.rs`). Each answer ends with a mark on both of its outputs.
- `text.rs` checks what is sent (one finished statement, no line the shell could take for its own command) and reads `.mode quote` back.
- Stop sends SIGINT over a second ssh. That ends the shell, and the next call opens another.
- A save of more than `ONE_AT_A_TIME` changes goes at once through a shell of its own under `.bail on`.
- A query's columns are read first through a temporary view, so text holding a NUL comes back whole, as hex.
- Dumps are a `VACUUM INTO` on the server, streamed back (`copy.rs`).

### Turso

`turso/`, for libSQL servers: SQLite's SQL over the Hrana protocol's HTTP pipelines.

- A stream is named by a baton and kept alive while it holds a transaction (`hrana.rs`).
- Each request runs on a thread of its own, so Stop can give up waiting. It doesn't inside a transaction or a save's commit.
- The password is the bearer token. There is no user or database.
- The schema is read by the same code as SQLite's (`sqlite_catalog`).
- A save is one batch, each step waiting for the one before.
- Vector columns read as `[1,2.5,-3]` and are written through `vector32(?)`.
- Dumps are written through the session.

## Analytics

### DuckDB

`duckdb/`. A file like SQLite's, with PostgreSQL's SQL spellings (`Dialect::Duckdb`). It is the `duckdb` feature, on by default: `make dev NO_DUCKDB=1` leaves it out, and most of a clean build's time with it. It has no savepoints.

### ClickHouse

`clickhouse/`, over HTTP. Its primary key isn't unique, so the catalog reports none and pages are read-only. `apply` only inserts, as `FORMAT TabSeparated`.

### Trino and Presto

`trino/`, over its HTTP client protocol: a `POST /v1/statement`, then each `nextUri`. Stop is a `DELETE` of it.

- Presto is a second type whose headers are `X-Presto-…`.
- The profile's database is a catalog, or `catalog/schema`. Other catalogs are listed as databases.
- Values are written in as literals (`fill_placeholders`).
- There are no keys, so pages are read-only and `apply` only inserts.

## Documents, keys and search

### MongoDB

`mongo/`.

- The query tab takes commands as JSON. The first key names the command, so `serde_json` keeps key order.
- Columns are sampled fields. A page is editable when it shows `_id`.
- Documents are shown and edited as stored. `write::apply_documents` writes `$set` and `$unset`, and keeps a number in its field's numeric type.
- `mongodump` and `mongorestore` get the password in a private config file, removed afterwards. When sign-in is refused, they try `admin` as the driver does. Kagi can download MongoDB's own tools, checking both the checksum and the signature.

### Redis

`redis/`, also for Valkey. Two virtual tables make it browsable:

- `keys` is the key browser: paged, filtered and edited like a table.
- `items`, linked from a key's name, holds that key's fields, list items, members or entries, a row each.

The query tab runs one command a line. Databases `db0`… are the server's databases.

### Elasticsearch and OpenSearch

`elastic/`, over REST. `GET /` tells the two apart. Elasticsearch before 7 is refused.

- **Sign-in:** a user and password; a password with no user is an API key; a region makes it Amazon's, and requests are signed (`sign.rs`).
- **Catalog:** the profile's database is an index pattern. Indices are collections; aliases and data streams are views. Columns come from the mapping by dotted path.
- **Reading:** `query.rs` builds the search. Past an index's result window, `deep_page` scrolls the ids and then reads the page.
- **Writing:** `write.rs` keeps each document's source as raw JSON, as a number past `f64` must come back unchanged, and writes it whole under `if_seq_no` and its routing. It finds documents by an `ids` search, not `_mget`, as a routed one isn't where its id leads.
- **Stop** cancels tasks by `X-Opaque-Id`, and gives up on a server that stays silent.

## Object storage

### S3 and compatible services

`s3/`, for Amazon S3, Cloudflare R2 and MinIO. `rusty-s3` signs, `ureq` sends.

- The profile's host is the endpoint's URL, the user is the access key and the password is the secret.
- Each bucket is a namespace with one virtual `objects` table. A page is one folder.
- Rows can only be deleted (`RowEdits::DeleteOnly`). Deleting a folder takes everything under it, a page of keys at a time, after asking.
- There is no query tab (`Engine::has_queries` is false).
- Uploads and downloads go through `Session::files`, which runs without the session's lock.
- Tests and snapshots talk to a made-up endpoint, `crates/kagi/src/dev/fake_s3.rs`.

## Messaging

These engines show their catalog as folders of tables (`Engine::namespaces_are_folders`, MQTT aside). The Publish dialog fills itself from the columns the driver names in `TableDef::publish`, so the app never reads a broker's column names.

The MQTT, NATS and Kafka clients are written here, over the sockets of `net/wire.rs`. MQTT and NATS split theirs into a reader one thread owns and a writer any thread uses at once; the lock on TLS's state is never held across a socket write.

### MQTT

`mqtt/`. MQTT 5.0 is tried first, then 3.1.1.

- A thread per session (`link.rs`) keeps messages in a capped buffer, answers acknowledgements and pings, and reconnects by itself.
- The profile's database field is its subscriptions.
- There are two read-only virtual tables, `messages` and `topics`. Table tabs follow them live through `Session::arrivals`.
- `decode.rs` reads CBOR, MessagePack and schemaless Protobuf payloads into a `decoded` column.
- SCRAM sign-in uses 5.0's AUTH exchange, and checks the broker's signature.

### NATS

`nats/`.

- **Sign-in:** a user and password, a token (a password with no user), an NKey seed, or a `.creds` file read at connect.
- **Requests:** replies come to one inbox subscription and are routed by the subject's last token. A stream's pull has a subscription of its own, as pulled messages keep their subjects.
- **Streams** are read by an ephemeral consumer that acknowledges nothing.
- **Key-value buckets** are keyed by key and revision, so a write only lands on the revision that was read.
- **Object stores** use the object browser S3 uses. An upload keeps `IN_FLIGHT` chunks unacknowledged.

### RabbitMQ

`rabbitmq/`, through the management plugin's HTTP API, not AMQP.

- Virtual hosts are the server's databases.
- **Opening a queue peeks at it:** messages are taken and put back (`ack_requeue_true`). The table's toolbar says so (`TableDef::caution`), and a peek is capped at `PEEK_CAP`.
- Requests carry no `Accept` header, which would turn a 204 into a 406.
- The default exchange is shown and sent as `amq.default`.

### Kafka

`kafka/`, also for Redpanda, Confluent Cloud, Amazon MSK and Aiven. Messages are written and read by the `kafka-protocol` crate, without its `lz4` and `zstd` features, which build C: `records.rs` decompresses in pure Rust.

- The profile's host is a bootstrap broker. The others are dialled from the metadata when a request needs them.
- **SSH tunnels** are SOCKS proxies (`ssh -D`), so the SSH server resolves the brokers' names.
- **Sign-in** uses the strongest mechanism offered, and falls back to the next when one is refused. An AWS region makes it MSK's IAM.
- **Reading a topic never joins a group**, so no offsets move. A topic's table is its newest `WINDOW` messages.
- **Producing** picks a keyed message's partition as Kafka's own clients do.
- **Schema Registry** (`registry.rs`): Avro and Protobuf payloads are read into a `decoded` column beside the raw value. The registry's password is a second keychain entry, and is sent to an `https://` registry only.

## Integration tests

Unit tests need no server. The integration tests are `#[ignore]`d, and each reads its server's address from a variable:

```sh
make sandbox   # every engine in Docker, with sample data
KAGI_TEST_TRINO=trino://trino@127.0.0.1:58088/memory cargo test -p kagi-drivers trino -- --ignored
make sandbox-down
```

Each driver's test module says exactly what it needs. `scripts/ci/driver-servers.sh` starts the plain servers CI uses, and `.github/workflows/drivers.yml` holds the variables for them.

| Engine | Variable | Sandbox port |
| --- | --- | --- |
| PostgreSQL | `KAGI_TEST_POSTGRES` | 55432 |
| PostGIS | `KAGI_TEST_POSTGIS` | 55433 |
| CockroachDB | `KAGI_TEST_COCKROACH` | 56257 |
| CrateDB | `KAGI_TEST_CRATE` | 55440 |
| MySQL, MariaDB | `KAGI_TEST_MYSQL`, `KAGI_TEST_MARIADB` | 53306, 53307 |
| SingleStore, Vitess | `KAGI_TEST_SINGLESTORE`, `KAGI_TEST_VITESS` | not in the sandbox |
| Apache Doris | `KAGI_TEST_DORIS` | 59030 |
| SQL Server | `KAGI_TEST_SQLSERVER` | 51433 |
| SQLite over SSH | `KAGI_TEST_SQLITE_SSH`, `KAGI_TEST_SQLITE_SSH_KEY` | 52222 |
| Turso | `KAGI_TEST_TURSO` | 58080 |
| ClickHouse | `KAGI_TEST_CLICKHOUSE` | 58123 |
| Trino | `KAGI_TEST_TRINO` | 58088 |
| MongoDB | `KAGI_TEST_MONGO` | 57017 |
| Redis | `KAGI_TEST_REDIS` | 56379 |
| Elasticsearch, OpenSearch | `KAGI_TEST_ELASTIC` | 59200, 59201 |
| MinIO | `KAGI_TEST_S3` | 59000 |
| MQTT | `KAGI_TEST_MQTT` | 51883 |
| MQTT with a user, or TLS | `KAGI_TEST_MQTT_SECURE` | 51884, 58883 |
| MQTT with SCRAM (EMQX) | `KAGI_TEST_MQTT_SCRAM` | 51885 |
| NATS | `KAGI_TEST_NATS` | 54222 |
| NATS with an NKey, credentials, TLS | `KAGI_TEST_NATS_NKEY`, `KAGI_TEST_NATS_CREDS`, `KAGI_TEST_NATS_TLS` | 54223, 54224, 54225 |
| RabbitMQ | `KAGI_TEST_RABBITMQ`, `KAGI_TEST_RABBITMQ_TLS` | 55672, 55671 |
| Kafka (Redpanda) | `KAGI_TEST_KAFKA` | 59092 |
| Kafka with SCRAM, TLS | `KAGI_TEST_KAFKA_SASL`, `KAGI_TEST_KAFKA_TLS` | 59093, 59094 |
| Schema Registry | `KAGI_TEST_KAFKA_REGISTRY` | 58081 |

The TLS tests also read `KAGI_TEST_TLS_CA`: the sandbox's certificate, `target/sandbox/mqtt-tls/ca.crt`. Every key and password in `scripts/sandbox/` was made for the sandbox and opens nothing else.
