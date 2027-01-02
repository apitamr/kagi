<p align="center">
  <img src="brand/icon/kagi.svg" width="112" height="112" alt="Kagi the corgi, the app's icon">
</p>

<h1 align="center">Kagi</h1>

<p align="center">
  A fast, lightweight database client for SQL, NoSQL, object storage and message brokers.<br>
  Native, built with Rust and <a href="https://www.gpui.rs">GPUI</a>, for macOS, Linux and Windows.
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="https://kagidb.com">Website</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<p align="center">
  <a href="https://kagidb.com/assets/kagi-film.mp4"><img src="docs/film/preview.webp" alt="Kagi in motion. Opens the full film."></a>
</p>

## Engines

| | |
| --- | --- |
| **Relational** | PostgreSQL, CockroachDB, CrateDB, MySQL, MariaDB, SingleStore, Apache Doris, SQL Server, SQLite, Turso (libSQL) |
| **Analytics** | DuckDB, ClickHouse, Trino, Presto |
| **Documents, keys and search** | MongoDB, Redis, Valkey, Elasticsearch, OpenSearch |
| **Object storage** | Amazon S3, Cloudflare R2, MinIO |
| **Messaging** | Kafka, Redpanda, RabbitMQ, NATS, MQTT |

## Features

- **Edit like a spreadsheet.** Changes wait until you review and apply them, in one transaction where the engine has them.
- **A real SQL editor.** Completion from your schema, checks as you type, query plans, snippets and Vim keys.
- **See the data.** Grid, JSON, charts, maps for spatial columns, and a diagram of the schema.
- **Ask an assistant.** A chat that knows your schema and writes queries, with your own AI key or a model on your computer. Off until you set it up.
- **Change the schema.** Edit columns, indexes and keys, and compare two schemas.
- **Move data.** Import and export files, dump and restore, and schedule backups.
- **Connect safely.** SSH tunnels, TLS, passwords in the system's keychain, and a safe mode for production.

## Screenshots

| Running a query | A schema's diagram | Home |
| --- | --- | --- |
| [![A query and its results](docs/screenshots/query-dark.png)](docs/screenshots/query-dark.png) | [![Tables and their foreign keys, drawn as a diagram](docs/screenshots/diagram-dark.png)](docs/screenshots/diagram-dark.png) | [![The home page, with saved connections as cards](docs/screenshots/connections-dark.png)](docs/screenshots/connections-dark.png) |

They show made-up sample data.

## Install

**macOS** (Apple silicon), with Homebrew or without:

```sh
brew install --cask apitamr/tap/kagi-db
curl -fsSL https://kagidb.com/install.sh | sh
```

**Windows:** run the `.msi` from the [latest release](https://github.com/apitamr/kagi/releases/latest). If Windows warns about it, click **More info**, then **Run anyway**.

**Linux:**

```sh
sudo snap install kagi                                                  # Ubuntu
curl -fsSL https://apitamr.github.io/kagi/arch/setup.sh | sh            # Arch and Omarchy
flatpak install --user https://apitamr.github.io/kagi/kagi.flatpakref   # any distribution
```

The [latest release](https://github.com/apitamr/kagi/releases/latest) also has a `.dmg`, a `.deb` and an AppImage. The [install guide](docs/guide/install.md) covers every package, the first start and updates.

## Privacy

Kagi has no telemetry, ads or account. It connects to the servers you add, and to GitHub to look for a new version. Only if you ask, it also fetches street maps from OpenStreetMap and MongoDB's backup tools from mongodb.org, and sends your questions, with your schema's names and your query, to the AI service you set up. Otherwise your connections and queries stay on your computer.

## Build from source

You need the latest stable Rust. On Linux, first install the system libraries with `sudo scripts/linux/deps.sh`.

```sh
make up           # run in release mode
make dev DEMO=1   # run in debug mode, with sample connections
make check        # format check, clippy and tests, as CI runs them
```

`make` lists every task.

## Documentation

- [Guide](docs/guide): installing and using Kagi, also at [kagidb.com/docs](https://kagidb.com/docs)
- [Architecture](docs/architecture.md): how the app is put together
- [Drivers](docs/drivers.md): each engine, and how to test against it
- [Components](crates/kagi-ui/README.md): the UI library
- [Packaging and releasing](docs/releasing.md)
- [Roadmap](ROADMAP.md)

## Contributing

Issues and pull requests are welcome: start with [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems privately, as [SECURITY.md](SECURITY.md) explains.

## License

[Apache 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option. The bundled font, icons and third-party software keep [their own licences](packaging/THIRD-PARTY-LICENSES.txt).

Kagi is Japanese for key. The app isn't affiliated with Kagi Search.
