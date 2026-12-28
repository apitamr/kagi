// What the site says, kept apart from how it is drawn. Every claim here
// matches the app as its README and changelog describe it.

/** Every engine Kagi opens, with its logo in `assets/engines`. */
export const ENGINES: Array<[name: string, logo: string]> = [
  ["PostgreSQL", "postgres"],
  ["MySQL", "mysql"],
  ["MariaDB", "mariadb"],
  ["SQL Server", "sqlserver"],
  ["SQLite", "sqlite"],
  ["CockroachDB", "cockroachdb"],
  ["Turso", "turso"],
  ["SingleStore", "singlestore"],
  ["CrateDB", "cratedb"],
  ["Apache Doris", "doris"],
  ["DuckDB", "duckdb"],
  ["ClickHouse", "clickhouse"],
  ["Trino", "trino"],
  ["Presto", "presto"],
  ["MongoDB", "mongo"],
  ["Redis", "redis"],
  ["Valkey", "valkey"],
  ["Elasticsearch", "elasticsearch"],
  ["OpenSearch", "opensearch"],
  ["Amazon S3", "s3"],
  ["Cloudflare R2", "r2"],
  ["MinIO", "minio"],
  ["Kafka", "kafka"],
  ["Redpanda", "redpanda"],
  ["RabbitMQ", "rabbitmq"],
  ["NATS", "nats"],
  ["MQTT", "mqtt"],
]

/** The app filmed doing one thing, in `assets/clips`. */
export type ClipName =
  "ask" | "assistant" | "edit" | "diagram" | "map" | "messages"

/** The five things the home page shows it doing, a tab each. */
export const TABS: Array<{
  clip: ClipName
  title: string
  body: string
  /** What the clip shows, for those who can't see it. */
  alt: string
  /** Where to look when a phone crops it square. */
  focus: string
}> = [
  {
    clip: "ask",
    title: "Write",
    body: "The editor knows your tables and columns, so it finishes the line with you. Run it, and turn the rows into a chart.",
    alt: "A query typed with autocomplete, run, then its rows drawn as a bar chart.",
    focus: "72%",
  },
  {
    clip: "assistant",
    title: "Ask",
    body: "Ask in plain words, and an assistant that knows your schema writes the query. You run it. Bring your own AI key, or a model on your computer.",
    alt: "A question typed to the assistant, its query opened in a tab and run, and the rows that answer it.",
    focus: "100%",
  },
  {
    clip: "edit",
    title: "Change",
    body: "Type over a cell. Kagi lines the old value up with the new one, and waits for you to press Apply.",
    alt: "A city changed in a table's cell, then the change reviewed, old value beside new.",
    focus: "60%",
  },
  {
    clip: "diagram",
    title: "Understand",
    body: "One key draws the whole schema. Drag a table and its relations come along.",
    alt: "A schema's diagram opens, and a table is dragged with its relation lines following.",
    focus: "70%",
  },
  {
    clip: "messages",
    title: "Listen",
    body: "Step through a Kafka topic message by message, each payload opened as JSON beside it.",
    alt: "A Kafka topic's messages in a table, the picked one's JSON beside it.",
    focus: "75%",
  },
]

/** The rest of what ships, a line each, with its keys on a Mac. */
export const MORE: Array<{ name: string; body: string; keys?: string }> = [
  {
    name: "Find anything",
    body: "Tables, columns, tabs and commands in one box.",
    keys: "⌘P",
  },
  {
    name: "History",
    body: "Every query you ran, when, and how long it took.",
    keys: "⌘Y",
  },
  {
    name: "Vim keys",
    body: "Text objects, registers, macros and surround. One switch.",
  },
  { name: "Query plans", body: "Explain, drawn as a tree." },
  {
    name: "Compare",
    body: "Two schemas or two tables, and the SQL that makes them match.",
  },
  {
    name: "Structure",
    body: "Edit columns, indexes and keys. See the ALTER first.",
  },
  { name: "Import", body: "CSV and JSON files, and more." },
  {
    name: "Export",
    body: "CSV, JSON or INSERTs, from a selection or a whole table.",
    keys: "⇧⌘E",
  },
  { name: "Backups", body: "Dump, restore, and back up on a schedule." },
  {
    name: "SSH and TLS",
    body: "Your own keys and config, through jump hosts.",
  },
  {
    name: "Activity",
    body: "What the server is running now, and a way to stop it.",
  },
  { name: "Snippets", body: "Type sel or join and press Tab." },
  {
    name: "Your tabs, kept",
    body: "Unsaved typing included, next time you connect.",
  },
  { name: "Themes", body: "Two styles, light and dark, any font you like." },
  {
    name: "Moving in",
    body: "Reads your connections from TablePlus and DBeaver.",
  },
  {
    name: "Maps",
    body: "Rows with places in them, drawn beside the grid.",
  },
]

/** Everything Kagi ever contacts. `when` says what sets it off. */
export const CONTACTS: Array<{
  name: string
  what: string
  when: string
}> = [
  {
    name: "Your servers",
    what: "Your queries and edits, straight there or through your own SSH tunnel.",
    when: "When you connect",
  },
  {
    name: "GitHub",
    what: "Is there a new version? You can turn this off in Settings.",
    when: "At start, then every few hours",
  },
  {
    name: "OpenStreetMap",
    what: "Street tiles to go under your map.",
    when: "Only if you turn the street map on",
  },
  {
    name: "MongoDB",
    what: "Its own backup tools, checked against its signature.",
    when: "Only if you ask Kagi to download them",
  },
  {
    name: "Your AI service",
    what: "Your question, your schema's names and your query. Never rows.",
    when: "Only if you set one up and ask it",
  },
]

/** One row of a comparison with another client: what each side offers. */
export type Comparison = { topic: string; kagi: string; other: string }

/** The TablePlus alternative page: how the two compare, as TablePlus's
 *  pricing page put it when this was written. */
export const TABLEPLUS = {
  checked: "October 2026",
  source: "https://tableplus.com/pricing",
  rows: [
    {
      topic: "Price",
      kagi: "Free, for personal and commercial work alike",
      other: "$99 per device, once; a year of updates, then $59 to renew",
    },
    {
      topic: "Without paying",
      kagi: "Everything, with no limits",
      other: "2 tabs, 2 windows and 2 advanced filters open at a time",
    },
    {
      topic: "Account or license key",
      kagi: "None",
      other: "A license key per device",
    },
    {
      topic: "macOS",
      kagi: "Apple silicon",
      other: "Apple silicon and Intel",
    },
    { topic: "Windows", kagi: "Yes, x64", other: "Yes" },
    {
      topic: "Linux",
      kagi: "x86_64 and ARM64: AppImage, .deb, Flatpak, Snap; pacman on x86_64",
      other: "Yes",
    },
    { topic: "iPhone and iPad", kagi: "No", other: "Yes" },
  ] satisfies Array<Comparison>,
  /** What a move from TablePlus takes, a step each. */
  steps: [
    "Download Kagi DB and open it.",
    "Press + beside the sidebar's search, choose Import connections and pick TablePlus's Connections.plist, in ~/Library/Application Support/com.tinyapp.TablePlus/Data/ on a Mac.",
    "Check the list it reads: names, hosts, ports, users, databases, files, sockets and SSH tunnels with their keys. Save the ones you want.",
    "Connect, and type each password once: TablePlus keeps them in its own keychain entries, so Kagi asks, then keeps them in yours.",
  ],
  /** What the import leaves behind, said up front. */
  leftBehind: "Colors, groups and TLS settings stay in TablePlus.",
  /** Where Kagi goes further, as the page lists them. */
  extras: [
    {
      title: "Safe mode a click away",
      body: "Read-only, or ask before every change, set per connection from the title bar.",
    },
    {
      title: "Compare and sync",
      body: "Diff two schemas or two tables' rows, then copy the SQL that brings the target in line.",
    },
    {
      title: "Real Vim",
      body: "Text objects, registers, macros and surround in the query editor.",
    },
  ],
}

/** A page for one kind of database: what Kagi does with it, for people
 *  searching for a client for it. */
export type EnginePage = {
  /** Its path, after the `/`. */
  slug: string
  /** The search result's title. */
  seoTitle: string
  description: string
  /** Its logos, as `ENGINES` names them. */
  logos: Array<string>
  heading: string
  intro: string
  /** A tour clip that shows it, where one does. */
  clip?: { name: ClipName; alt: string }
  features: Array<{ title: string; body: string }>
}

export const ENGINE_PAGES: Array<EnginePage> = [
  {
    slug: "postgresql-client",
    seoTitle: "A fast PostgreSQL client for Mac, Windows and Linux: Kagi DB",
    description:
      "A free, native PostgreSQL client: edit rows like a spreadsheet, autocomplete from your schema, Explain as a tree, SSH tunnels, TLS and a safe mode.",
    logos: ["postgres"],
    heading: "A fast PostgreSQL client.",
    intro:
      "Browse and edit tables, write queries with the schema at hand, and keep production safe, in a native app that opens in a blink. Free on macOS, Windows and Linux.",
    clip: {
      name: "ask",
      alt: "A query typed with autocomplete, run, then its rows drawn as a chart.",
    },
    features: [
      {
        title: "Edit like a spreadsheet",
        body: "Type, paste or fill a range in any table with a primary key. Changes wait for review, then apply in one transaction.",
      },
      {
        title: "Autocomplete from your schema",
        body: "Tables, columns and every function the server has, read from pg_proc, with SQL checked as you type.",
      },
      {
        title: "Explain as a tree",
        body: "A statement's plan drawn step by step, with :name parameters asked for before a query runs.",
      },
      {
        title: "Every database on the server",
        body: "Its databases, schemas, functions, sequences and roles in the sidebar, each database in a session of its own.",
      },
      {
        title: "SSH tunnels and TLS",
        body: "Through jump hosts with your own keys, TLS modes as libpq names them, your CA and client certificates, or a Unix socket.",
      },
      {
        title: "Safe for production",
        body: "Read-only, or ask before every change. Commit by hand if you'd rather, and dump or restore with pg_dump and pg_restore.",
      },
    ],
  },
  {
    slug: "redis-gui",
    seoTitle: "A free Redis GUI for Mac, Windows and Linux: Kagi DB",
    description:
      "Kagi DB is a free, native Redis and Valkey GUI: browse and filter keys like rows, open a hash, list, set or stream as a table, and run commands a line each.",
    logos: ["redis", "valkey"],
    heading: "A Redis GUI that feels like a table.",
    intro:
      "Keys page, filter and edit like rows, and each value opens as rows of its own. Works with Redis and Valkey, over TLS or an SSH tunnel. Free on macOS, Windows and Linux.",
    features: [
      {
        title: "Keys as a table",
        body: "Every key with its type and TTL, a page at a time, filtered and edited in place.",
      },
      {
        title: "Values as rows",
        body: "A hash's fields, a list's items, a set's members or a stream's entries, a row each, linked from their key.",
      },
      {
        title: "Commands a line each",
        body: "The query tab runs Redis commands one line at a time, with each reply shown as rows.",
      },
      {
        title: "Every database",
        body: "db0, db1 and the rest in the sidebar, each a click away.",
      },
      {
        title: "TLS and tunnels",
        body: "TLS with your own certificates, or an SSH tunnel through jump hosts. RESP2 and RESP3 servers alike.",
      },
      {
        title: "Safe mode",
        body: "Set a connection read-only, or have it ask before every change.",
      },
    ],
  },
  {
    slug: "s3-browser",
    seoTitle: "A free S3, R2 and MinIO browser: Kagi DB",
    description:
      "Browse Amazon S3, Cloudflare R2 and MinIO like files: folders, previews, uploads and downloads with progress, deletes asked first. Free and native.",
    logos: ["s3", "r2", "minio"],
    heading: "Browse S3, R2 and MinIO like files.",
    intro:
      "Buckets as folders, files previewed beside the list, uploads and downloads with their progress. In the same app as your databases, free on macOS, Windows and Linux.",
    features: [
      {
        title: "Folders and a path bar",
        body: "Each bucket a tree of folders, opened with a double click, with a path bar to step back.",
      },
      {
        title: "Previews beside the list",
        body: "Text, images and more shown in a panel as you pick a file; others open in Quick Look on a Mac or in their own app.",
      },
      {
        title: "Uploads and downloads",
        body: "Files up, files and whole folders down, with their progress and a Stop button, asking before a big download or before replacing a file.",
      },
      {
        title: "Deletes asked first",
        body: "A file, a page of them or a whole folder, each confirmed before it goes.",
      },
      {
        title: "Any S3-compatible endpoint",
        body: "Amazon S3, Cloudflare R2 and MinIO, with your region and path-style addressing, keys kept in the system keychain.",
      },
      {
        title: "Read-only when it matters",
        body: "Safe mode refuses uploads, new folders and deletes on a connection you'd rather not touch.",
      },
    ],
  },
  {
    slug: "postgis-viewer",
    seoTitle: "A PostGIS viewer with a map, offline: Kagi DB",
    description:
      "PostGIS geometry on a map beside its rows: filter by an area you draw, import Shapefiles, GeoPackages, GeoJSON and KML, print the map. Free and native.",
    logos: ["postgres"],
    heading: "PostGIS, on a map beside its rows.",
    intro:
      "Open a table with a geometry column and see its shapes, offline over the world's land or on street tiles. Free on macOS, Windows and Linux.",
    clip: {
      name: "map",
      alt: "Rows shown as a map, then beside it: a row is picked, its route lights up, and the map zooms to it.",
    },
    features: [
      {
        title: "Grid, map or both",
        body: "Every row's shape drawn, the selected row's marked, and a shape picked on the map selects its row.",
      },
      {
        title: "Filter by an area",
        body: "Draw a box on the map and it becomes the column's filter, run by the database.",
      },
      {
        title: "Any common projection",
        body: "Longitude and latitude, Web Mercator, UTM zones, the British National Grid, Lambert-93 and more, drawn over the right place.",
      },
      {
        title: "Import shapes",
        body: "Shapefiles, GeoPackages, GeoJSON, KML and KMZ read into a table, heights and measures kept where the column takes them.",
      },
      {
        title: "Export and print",
        body: "Rows as GeoJSON, the map as an image, or a print layout with a legend, scale bar and north arrow as PDF or PNG.",
      },
      {
        title: "Shapes as text",
        body: "Geometry shows and edits as EWKT, with each cell's shape drawn in the value viewer.",
      },
    ],
  },
]
