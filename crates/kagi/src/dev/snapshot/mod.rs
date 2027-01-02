//! Offscreen PNGs of the real workspace, light and dark, for reviewing the look (`make snapshot`).

mod broker;
mod documents;
mod kafka_broker;
mod nats_server;
mod rabbitmq_server;
pub mod showcase;
mod storage;

use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc, time::Duration};

use gpui::{
    AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, Render, Window, point, px, size,
};
use kagi_core::{
    Appearance, Catalog, ConnectionColor, ConnectionId, ConnectionProfile, Databases, Engine,
    History, MemoryHistory, MemorySecrets, MemoryStore, Namespace, Profiles, QueryRequest, Role,
    Routine, RoutineKind, Run, Settings,
};
use ui::prelude::*;

use crate::state::{app_settings, session::LiveSession};
use crate::{
    assets, theme,
    views::{
        settings::{Section, SettingsView},
        shell::{Opened, Shell, ShellEvent},
        workspace::{Kept, Workspace},
    },
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The shell a scene shows, for the steps that act on it.
struct Shown(Entity<Shell>);

impl gpui::Global for Shown {}

struct ShownSettings(Entity<SettingsView>);

impl gpui::Global for ShownSettings {}

const SETTINGS_SIZE: (f32, f32) = (820., 640.);
const MAP_SWITCH: Step = Step::Click(632., 762.);
const SPLIT_SWITCH: Step = Step::Click(683., 762.);

enum Step {
    /// The front map's Print layout page, written as `map-page-<mode>.png` and `.pdf`.
    MapPage,
    Open(&'static str),
    /// Opens `<namespace>.<table>` from the schema.
    OpenIn(&'static str, &'static str),
    /// Follows a link to `<namespace>.<table>` where `<column> = <value>`.
    Follow(&'static str, &'static str, &'static str, &'static str),
    /// The database type named, on the section named (`tls`, `ssh`, else the connection).
    NewOfType(&'static str, &'static str),
    Type(&'static str),
    /// The first saved connection on its way, or why it failed.
    Attempt(Option<&'static str>),
    OpenSettings,
    /// A section of the Settings page.
    Show(Section),
    Key(&'static str),
    /// The keys a [`Shortcut`](crate::state::keymap::Shortcut) has here, by id.
    Shortcut(&'static str),
    Click(f32, f32),
    RightClick(f32, f32),
    DoubleClick(f32, f32),
    Import(&'static str),
    /// A file the core readers' tests use, by its path under `crates/kagi-core/src/geo`.
    ImportFixture(&'static str),
    /// A PostgreSQL profile with an SSH tunnel and TLS checks, on the section named.
    EditConnection(&'static str),
    NewConnection,
    ImportConnections(&'static str),
    Dump(crate::views::workspace::io::dump::Preview),
    /// A third of the way, or with its folder still being listed.
    DownloadPreview(bool),
    UpdateFound,
    UpdatePressed,
    /// The first start of a new version.
    Updated,
    Snippets,
    /// Opens the Compare tab and compares: a table's rows when named.
    Compare(Option<&'static str>),
    Wait(u64),
    Configure(fn(&mut Settings)),
    /// A question to the assistant and its answer.
    Assistant(&'static str, &'static str),
}

/// Opens users' Structure, adds a column and names it `age`.
fn structure_edit() -> Vec<Step> {
    use Step::{Click, Key, Open, Type, Wait};
    vec![
        Open("users"),
        Wait(50),
        Click(416., 762.),
        Wait(50),
        Click(642., 97.),
        Wait(50),
        Key("secondary-a"),
        Type("age"),
        Key("enter"),
        Wait(50),
    ]
}

/// Opens the made-up server's Users & roles and its first role's menu.
fn role_menu() -> Vec<Step> {
    use Step::{Click, RightClick, Wait};
    vec![Click(35., 408.), Wait(50), RightClick(96., 435.), Wait(50)]
}

/// Opens shop's tables in the sidebar and the first one's menu.
fn table_menu() -> Vec<Step> {
    use Step::{Click, RightClick, Wait};
    vec![Click(35., 196.), Wait(50), RightClick(96., 222.), Wait(50)]
}

const DBEAVER_SAMPLE: &str = r#"{"connections": {
  "pg": {"provider": "postgresql", "driver": "postgres-jdbc", "name": "orders", "folder": "Prod",
    "configuration": {"host": "pg.example.com", "port": "5432", "database": "orders", "user": "app"}},
  "maria": {"provider": "mysql", "driver": "mariaDB", "name": "legacy",
    "configuration": {"host": "maria.internal", "port": "3306"}},
  "lite": {"provider": "generic", "driver": "sqlite_jdbc", "name": "cache",
    "configuration": {"url": "jdbc:sqlite:/Users/me/cache.db"}},
  "erp": {"provider": "oracle", "driver": "oracle_thin", "name": "erp", "configuration": {}}
}}"#;

#[allow(clippy::too_many_lines)] // One entry per scene.
fn scenes() -> Vec<(&'static str, Vec<Step>)> {
    use crate::views::workspace::io::dump::Preview;
    use Step::{
        Assistant, Click, Compare, Configure, DoubleClick, DownloadPreview, Dump, EditConnection,
        Follow, Import, ImportConnections, Key, NewConnection, NewOfType, Open, OpenIn, RightClick,
        Shortcut, Show, Snippets, Type, UpdateFound, UpdatePressed, Updated, Wait,
    };
    vec![
        ("empty", vec![]),
        // The PostgreSQL sample opened down to its schema, under the "Old" group.
        (
            "sidebar-server",
            vec![Click(35., 381.), Wait(50), Click(51., 408.)],
        ),
        // Picked under a coloured connection: its stripe stays whole beside the pick.
        ("sidebar-picked", vec![Click(96., 275.), Wait(50)]),
        ("sidebar-heading", vec![Click(70., 146.), Wait(50)]),
        ("no-tabs", vec![Key("secondary-w")]),
        (
            "connections-beside",
            vec![
                Open("users"),
                Wait(50),
                Shortcut("split-connections"),
                Wait(50),
            ],
        ),
        // Not set up yet.
        ("assistant-off", vec![Shortcut("assistant"), Wait(50)]),
        (
            "assistant",
            vec![
                Configure(|settings| {
                    settings.assistant.url = "http://localhost:11434/v1".into();
                    settings.assistant.model = "qwen3".into();
                }),
                Type("SELECT * FROM orders"),
                Key("escape"),
                Shortcut("assistant"),
                Assistant(
                    "Which customers spent the most this year?",
                    "Join **orders** to `users` and add up the totals:\n\n\
                     ```sql\nSELECT u.name, sum(o.total) AS spent\nFROM orders o\n\
                     JOIN users u ON u.id = o.user_id\nWHERE o.created_at >= '2026-01-01'\n\
                     GROUP BY u.name\nORDER BY spent DESC -- the best first\nLIMIT 10;\n```\n\n\
                     Two things to know:\n\n\
                     1. `total` can be *null*, which `sum` skips.\n\
                     2. It counts cancelled orders. See [the docs](https://example.com).",
                ),
                Wait(50),
            ],
        ),
        // A query beside a table, focus in the table's pane.
        (
            "tabs-split",
            vec![
                Type("SELECT * FROM orders"),
                Key("escape"),
                Key("secondary-enter"),
                Wait(50),
                Open("users"),
                Wait(50),
                Shortcut("split-view"),
                Wait(50),
            ],
        ),
        (
            "query",
            vec![
                Type("SELECT * FROM orders"),
                Key("secondary-enter"),
                Wait(50),
            ],
        ),
        // A cell edited in the results, pending.
        (
            "query-edit",
            vec![
                Type("SELECT id, name, city FROM users"),
                Key("escape"),
                Key("secondary-enter"),
                Wait(50),
                DoubleClick(560., 385.),
                Wait(30),
                Key("secondary-a"),
                Type("Lisbon"),
                Key("enter"),
                Wait(30),
            ],
        ),
        // A query whose rows can't be edited says why in its bottom bar.
        (
            "query-read-only",
            vec![
                Type("SELECT name, city FROM users"),
                Key("escape"),
                Key("secondary-enter"),
                Wait(50),
            ],
        ),
        (
            "explain",
            vec![
                Type(
                    "SELECT u.name, o.id FROM users u JOIN orders o ON o.user_id = u.id \
                     WHERE u.city = 'Paris' ORDER BY o.id",
                ),
                Key("escape"),
                Key("secondary-shift-enter"),
                Wait(50),
            ],
        ),
        // The third statement fails: its tab in front, the rest skipped.
        (
            "script",
            vec![
                Type("SELECT id, name, city FROM users LIMIT 5;"),
                Key("escape"),
                Key("enter"),
                Type("UPDATE users SET note = 'seen' WHERE id = 1;"),
                Key("escape"),
                Key("enter"),
                Type("SELECT nope FROM missing;"),
                Key("escape"),
                Key("enter"),
                Type("SELECT 1"),
                Key("escape"),
                Key("secondary-alt-enter"),
                Wait(100),
            ],
        ),
        (
            "format",
            vec![
                Type(
                    "select u.name, count(o.id) as orders from users u left join orders o \
                     on o.user_id = u.id where u.city = 'Paris' group by u.name order by orders desc",
                ),
                Key("escape"),
                Key("secondary-alt-l"),
                Wait(50),
            ],
        ),
        // Left open: the title bar marks it and offers Commit and Rollback.
        (
            "transaction",
            vec![
                Type("BEGIN"),
                Key("secondary-enter"),
                Wait(50),
                Key("secondary-a"),
                Type("UPDATE users SET note = 'seen' WHERE id = 1"),
                Key("secondary-enter"),
                Wait(50),
            ],
        ),
        // A query with parameters asks for their values before it runs.
        (
            "params",
            vec![
                Type("SELECT * FROM users WHERE city = :city AND id > :min_id"),
                Key("escape"),
                Key("secondary-enter"),
                Wait(50),
                Type("Paris"),
            ],
        ),
        // A query saved under a name, then listed by it in the History tab.
        (
            "saved-query",
            vec![
                Type("SELECT * FROM users WHERE city = 'Paris'"),
                Key("escape"),
                Key("secondary-alt-s"),
                Type("Paris users"),
                Key("enter"),
                Wait(50),
                Shortcut("history"),
                Wait(50),
            ],
        ),
        // The value viewer beside a table, on a picture stored as bytes.
        (
            "values",
            vec![
                Open("world_logos"),
                Wait(50),
                Key("secondary-alt-v"),
                Click(581., 211.),
                Wait(50),
            ],
        ),
        // A JSON cell in the value viewer, its blocks folding by their chevrons.
        (
            "values-json",
            vec![
                Open("world_logos"),
                Wait(50),
                Key("secondary-alt-v"),
                Click(740., 211.),
                Wait(50),
                // Fold `"tags": [`.
                Click(845., 228.),
                Wait(50),
            ],
        ),
        (
            "table-json",
            vec![Open("world_logos"), Wait(50), Click(514., 763.), Wait(50)],
        ),
        // A page of documents as cards, the first one being edited.
        (
            "documents",
            vec![
                Open("users"),
                Wait(50),
                Click(514., 763.),
                Wait(50),
                Click(1180., 216.),
                Wait(50),
            ],
        ),
        // The Row panel's JSON: the row as one object, nested JSON kept.
        (
            "row-json",
            vec![
                Open("world_logos"),
                Wait(50),
                Key("secondary-alt-r"),
                Click(740., 211.),
                Wait(50),
                Click(1167., 180.),
                Wait(50),
            ],
        ),
        // A spatial cell's shape drawn above its text in the value viewer.
        (
            "values-shape",
            vec![
                Open("world_zones"),
                Wait(50),
                Key("secondary-alt-v"),
                Click(720., 212.),
                Wait(50),
            ],
        ),
        // A selected row's shape drawn over the rest.
        (
            "map-split",
            vec![
                Open("world_zones"),
                Wait(50),
                SPLIT_SWITCH,
                Wait(50),
                Click(557., 268.),
                Wait(50),
            ],
        ),
        (
            "map",
            vec![Open("world_zones"), Wait(50), MAP_SWITCH, Wait(50)],
        ),
        // Zoomed out: the land and borders around the shapes, offline.
        (
            "map-land",
            [Open("world_zones"), Wait(50), MAP_SWITCH, Wait(50)]
                .into_iter()
                .chain(std::iter::repeat_with(|| Click(346., 186.)).take(14))
                .chain([Wait(50)])
                .collect(),
        ),
        // Print layout's dialog over the map; and the page it lays out.
        (
            "map-layout",
            [Open("world_zones"), Wait(50), MAP_SWITCH, Wait(50)]
                .into_iter()
                .chain(std::iter::repeat_with(|| Click(346., 186.)).take(8))
                .chain([Wait(50), Step::MapPage, Key("secondary-alt-p"), Wait(50)])
                .collect(),
        ),
        // Shapes stored in metres (Web Mercator), drawn over the land.
        (
            "map-metres",
            [Open("world_plots"), Wait(50), MAP_SWITCH, Wait(50)]
                .into_iter()
                .chain(std::iter::repeat_with(|| Click(346., 186.)).take(10))
                .chain([Wait(50)])
                .collect(),
        ),
        (
            "row-view",
            vec![
                Open("users"),
                Wait(50),
                Key("secondary-alt-r"),
                Click(581., 211.),
                Wait(50),
            ],
        ),
        // Three ids selected: their sum and the rest in the bottom bar.
        (
            "selection-sum",
            vec![
                Open("users"),
                Wait(50),
                Click(420., 211.),
                Key("shift-down"),
                Key("shift-down"),
                Wait(50),
            ],
        ),
        // Typing a word: the snippets join the completions.
        ("snippets", vec![Snippets, Type("SELECT 1;\nrec"), Wait(50)]),
        // After `JOIN`: the joins the foreign keys make.
        ("join", vec![Type("SELECT * FROM users u JOIN o"), Wait(50)]),
        // Numbers in the results as a chart: dates make a line.
        (
            "chart",
            vec![
                Type("SELECT placed, total FROM orders"),
                Key("secondary-enter"),
                Wait(50),
                Click(1042., 763.),
                Wait(50),
            ],
        ),
        // Cmd+F in the results: the find bar keeps the matching rows.
        (
            "find",
            vec![
                Type("SELECT * FROM orders"),
                Key("secondary-enter"),
                Wait(50),
                Click(600., 545.),
                Key("secondary-f"),
                Type("10-02"),
                Wait(50),
            ],
        ),
        // Find in a table's page: the rows holding the text, it marked.
        (
            "find-page",
            vec![
                Open("users"),
                Wait(50),
                Click(600., 346.),
                Key("secondary-alt-f"),
                Type("oslo"),
                Wait(50),
            ],
        ),
        ("table", vec![Open("users"), Wait(50)]),
        (
            "table-sql-tall",
            vec![
                Configure(|settings| settings.query.table_sql_lines = Some(6)),
                Open("users"),
                Wait(50),
            ],
        ),
        (
            "table-sql-hidden",
            vec![
                Configure(|settings| settings.query.table_sql = false),
                Open("users"),
                Wait(50),
            ],
        ),
        // The editor's status bar under the page's SQL, covering none of it.
        (
            "table-vim",
            vec![
                Configure(|settings| settings.vim_mode = true),
                Open("users"),
                Wait(50),
            ],
        ),
        (
            "go-to-column",
            vec![
                Open("users"),
                Wait(50),
                Key("down"),
                Key("secondary-j"),
                Wait(20),
            ],
        ),
        // The front connection's safe mode, its menu open beside it.
        ("safe-mode-menu", vec![Click(396., 18.), Wait(50)]),
        // A name that is a column too: only tables match.
        (
            "sidebar-search",
            vec![Key("secondary-shift-f"), Type("name"), Wait(50)],
        ),
        ("update", vec![UpdateFound, Wait(30)]),
        ("updated", vec![Updated, Wait(30)]),
        // Its button pressed: the notes of every version since.
        (
            "updated-notes",
            vec![Updated, Wait(30), Click(911., 737.), Wait(30)],
        ),
        ("update-notes", vec![UpdateFound, UpdatePressed, Wait(30)]),
        ("table-edit", pending_edit()),
        (
            "review",
            [pending_edit(), review()].into_iter().flatten().collect(),
        ),
        // The same changes as the statements Apply runs.
        (
            "review-sql",
            [pending_edit(), review(), vec![Click(317., 216.), Wait(30)]]
                .into_iter()
                .flatten()
                .collect(),
        ),
        (
            "table-filter",
            vec![
                Open("users"),
                Wait(50),
                Key("secondary-f"),
                Type("3"),
                Key("enter"),
                Wait(50),
            ],
        ),
        // The column picker open, its search narrowing the columns.
        (
            "table-filter-column",
            vec![
                Open("users"),
                Wait(50),
                Key("secondary-f"),
                Click(432., 177.),
                Type("c"),
                Wait(50),
            ],
        ),
        // The second condition joins with AND, the third switched to OR.
        (
            "table-filter-rows",
            vec![
                Open("users"),
                Wait(50),
                Key("secondary-f"),
                Type("3"),
                Click(1046., 182.),
                Click(1046., 182.),
                Click(352., 244.),
                Wait(50),
            ],
        ),
        // A filter nothing matches: the grid keeps its lines.
        (
            "table-empty",
            vec![
                Open("users"),
                Wait(50),
                Key("secondary-f"),
                Type("999"),
                Key("enter"),
                Wait(50),
            ],
        ),
        // The Structure half of the Data | Structure switch.
        (
            "structure",
            vec![Open("users"), Wait(50), Click(416., 762.)],
        ),
        ("structure-edit", structure_edit()),
        // ...and Apply: the statements shown before they run.
        (
            "structure-review",
            structure_edit()
                .into_iter()
                .chain([Click(1153., 728.), Wait(50)])
                .collect(),
        ),
        // The Structure's indexes, and a foreign key with its action.
        (
            "structure-indexes",
            vec![
                Open("users"),
                Wait(50),
                Click(416., 762.),
                Wait(50),
                Click(428., 97.),
            ],
        ),
        (
            "structure-keys",
            vec![
                Open("orders"),
                Wait(50),
                Click(416., 762.),
                Wait(50),
                Click(524., 97.),
            ],
        ),
        ("view", vec![Open("paris"), Wait(50)]),
        // A foreign key column: an arrow in each cell leads to its row.
        ("relation", vec![Open("orders"), Wait(100)]),
        // ...and following the first one: users, filtered to that row.
        (
            "relation-followed",
            vec![Open("orders"), Wait(100), Click(625., 205.), Wait(100)],
        ),
        // Editing the long note of row 1: the larger editor.
        (
            "edit-long",
            vec![Open("users"), Wait(50), DoubleClick(933., 211.)],
        ),
        // ...with the text field's keys instead, the hint following the keymap.
        (
            "edit-long-custom",
            vec![
                Configure(|settings| {
                    settings
                        .keymap
                        .insert("save-cell".into(), "secondary-enter".into());
                    settings
                        .keymap
                        .insert("new-line-in-cell".into(), "enter".into());
                }),
                Open("users"),
                Wait(50),
                DoubleClick(933., 211.),
            ],
        ),
        // Editing a short value: the same larger box as a long one.
        (
            "edit",
            vec![Open("users"), Wait(50), DoubleClick(581., 211.)],
        ),
        // The `name` column's header menu.
        (
            "column-menu",
            vec![Open("users"), Wait(50), RightClick(581., 180.)],
        ),
        // A table's menu in the schema tree.
        ("tree-menu", vec![RightClick(88., 106.), Key("down")]),
        // A DELETE without WHERE asks before it runs.
        (
            "unbounded-write",
            vec![
                Type("DELETE FROM users"),
                Key("escape"),
                Key("secondary-enter"),
                Wait(50),
            ],
        ),
        // A view's menu in the sidebar, with Edit definition.
        (
            "view-menu",
            vec![Click(35., 222.), Wait(50), RightClick(96., 249.), Wait(50)],
        ),
        // ...and Edit definition: the view's CREATE in a query tab that saves it back.
        (
            "view-definition",
            vec![
                Click(35., 222.),
                Wait(50),
                RightClick(96., 249.),
                Wait(50),
                Click(194., 300.),
                Wait(100),
            ],
        ),
        // The made-up server's sessions in the Activity tab.
        (
            "activity",
            vec![
                Shortcut("next-connection"),
                Shortcut("next-connection"),
                Wait(50),
                Key("secondary-p"),
                Type("server activity"),
                Key("enter"),
                Wait(200),
            ],
        ),
        ("role-menu", role_menu()),
        // ...and Grant: on what, and which privileges.
        (
            "role-grant",
            role_menu()
                .into_iter()
                .chain([Click(158., 496.), Wait(80)])
                .collect(),
        ),
        ("table-menu", table_menu()),
        // New table: a name, its columns and the statement.
        (
            "new-table",
            table_menu()
                .into_iter()
                .chain([Click(174., 284.), Wait(50), Type("items"), Wait(50)])
                .collect(),
        ),
        // Drop table: the warning with the statement.
        (
            "drop-table",
            table_menu()
                .into_iter()
                .chain([Click(178., 340.), Wait(50)])
                .collect(),
        ),
        (
            "import",
            vec![
                Open("users"),
                Wait(50),
                Import(
                    "name,city,email\nAna,Rome,ana@example.com\n\"Bo, Jr\",Oslo,\nCy,,cy@example.com\n",
                ),
            ],
        ),
        (
            "import-shapefile",
            vec![
                Open("world_zones"),
                Wait(50),
                Step::ImportFixture("shapefile/fixtures/places.zip"),
            ],
        ),
        // A GeoPackage's first layer to import (none is named like the table).
        (
            "import-geopackage",
            vec![
                Open("world_zones"),
                Wait(50),
                Step::ImportFixture("geopackage/fixtures/transit.gpkg"),
            ],
        ),
        (
            "import-kml",
            vec![
                Open("world_zones"),
                Wait(50),
                Step::ImportFixture("kml/fixtures/earth.kml"),
            ],
        ),
        ("new-connection", vec![NewConnection]),
        // MySQL picked, then its form.
        ("connection-mysql", vec![NewConnection, Click(714., 161.)]),
        // Narrowed by a search across the shelves.
        ("new-connection-list", vec![NewConnection, Type("sql")]),
        ("connection-form", vec![EditConnection("connection")]),
        ("connection-minio", vec![NewOfType("MinIO", "connection")]),
        ("connection-trino", vec![NewOfType("Trino", "connection")]),
        (
            "connection-elastic",
            vec![NewOfType("Elasticsearch", "connection")],
        ),
        ("connection-mqtt", vec![NewOfType("MQTT", "connection")]),
        (
            "connection-mqtt-session",
            vec![NewOfType("MQTT", "session")],
        ),
        (
            "connection-minio-tls",
            vec![NewOfType("MinIO", "tls"), Wait(30)],
        ),
        (
            "connection-minio-ssh",
            vec![NewOfType("MinIO", "ssh"), Wait(30)],
        ),
        ("connection-turso", vec![NewOfType("Turso", "connection")]),
        ("connection-sqlite", vec![NewOfType("SQLite", "connection")]),
        ("connection-sqlite-ssh", vec![NewOfType("SQLite", "ssh")]),
        (
            "mqtt-messages",
            vec![OpenIn("127.0.0.1", "messages"), Wait(100)],
        ),
        (
            "mqtt-topics",
            vec![OpenIn("127.0.0.1", "topics"), Wait(100)],
        ),
        ("connection-nats", vec![NewOfType("NATS", "connection")]),
        (
            "nats-messages",
            vec![OpenIn("Subjects", "messages"), Wait(100)],
        ),
        ("nats-stream", vec![OpenIn("Streams", "ORDERS"), Wait(150)]),
        ("nats-kv", vec![OpenIn("Key-value", "config"), Wait(150)]),
        (
            "nats-objects",
            vec![OpenIn("Object stores", "assets"), Wait(150)],
        ),
        (
            "connection-rabbitmq",
            vec![NewOfType("RabbitMQ", "connection")],
        ),
        (
            "rabbitmq-queue",
            vec![OpenIn("Queues", "orders.created"), Wait(150)],
        ),
        (
            "rabbitmq-queues",
            vec![OpenIn("Overview", "queues"), Wait(150)],
        ),
        (
            "connection-kafka",
            vec![NewOfType("Apache Kafka", "connection")],
        ),
        ("kafka-topic", vec![OpenIn("Topics", "orders"), Wait(200)]),
        (
            "kafka-group",
            vec![OpenIn("Consumer groups", "billing-svc"), Wait(150)],
        ),
        (
            "bucket",
            vec![OpenIn(storage::BUCKET, "objects"), Wait(100)],
        ),
        // A file picked: its whole row tinted and outlined.
        (
            "bucket-select",
            vec![
                OpenIn(storage::BUCKET, "objects"),
                Wait(100),
                Click(336., 195.),
                Wait(30),
            ],
        ),
        // A file double-clicked: its bytes read and shown in the value panel.
        (
            "bucket-file-preview",
            vec![
                OpenIn(storage::BUCKET, "objects"),
                Wait(100),
                DoubleClick(336., 275.),
                Wait(400),
            ],
        ),
        // A file the panel can't show, picked: its card in the panel's place.
        (
            "bucket-file-card",
            vec![
                OpenIn(storage::BUCKET, "objects"),
                Wait(100),
                Click(336., 305.),
                Key("secondary-alt-v"),
                Wait(100),
            ],
        ),
        // A folder marked for deletion: the pending bar over the rows.
        (
            "bucket-delete",
            vec![
                OpenIn(storage::BUCKET, "objects"),
                Wait(100),
                Click(336., 195.),
                Click(443., 97.),
                Wait(30),
            ],
        ),
        // New folder: the key it makes, shown as typed.
        (
            "bucket-new-folder",
            vec![
                OpenIn(storage::BUCKET, "objects"),
                Wait(100),
                Click(826., 97.),
                Wait(30),
                Type("q3 drafts"),
                Wait(30),
            ],
        ),
        (
            "bucket-download",
            vec![
                OpenIn(storage::BUCKET, "objects"),
                Wait(100),
                DownloadPreview(false),
                Wait(50),
            ],
        ),
        (
            "bucket-download-listing",
            vec![
                OpenIn(storage::BUCKET, "objects"),
                Wait(100),
                DownloadPreview(true),
                Wait(50),
            ],
        ),
        (
            "bucket-folder",
            vec![
                Follow(storage::BUCKET, "objects", "folder", "reports/"),
                Wait(100),
            ],
        ),
        // A picture's own listing, its bytes in the value panel.
        (
            "bucket-preview",
            vec![
                Follow(storage::BUCKET, "objects", "folder", "images/kagi.png"),
                Wait(300),
                Click(1122., 185.),
                Key("secondary-alt-v"),
                Wait(50),
            ],
        ),
        // The sample's server isn't there, so connecting, then why not.
        (
            "connection-test",
            vec![EditConnection("connection"), Click(558., 710.), Wait(1500)],
        ),
        // The form reached from the picker: its Type row goes back there.
        ("connection-new", vec![NewConnection, Key("enter")]),
        ("connection-advanced", vec![EditConnection("advanced")]),
        ("connection-ssh", vec![EditConnection("ssh")]),
        // The form's widths grow with its text, here in the widest font.
        (
            "connection-ssh-large",
            vec![
                Configure(|settings| {
                    settings.ui_size = kagi_core::UiSize::Comfortable;
                    settings.ui_font = Some("JetBrains Mono".into());
                }),
                EditConnection("ssh"),
            ],
        ),
        // In the snap with saved passwords and SSH keys off: a line under each.
        ("connection-snap", vec![EditConnection("snap-connection")]),
        ("connection-snap-ssh", vec![EditConnection("snap-ssh")]),
        ("connection-tls", vec![EditConnection("tls")]),
        (
            "export",
            vec![Open("users"), Wait(50), Key("secondary-shift-e")],
        ),
        // The query history, with a favourite and a failed run.
        ("history", vec![Shortcut("history")]),
        // The title bar's menu of what is opened now and then.
        ("title-more", vec![Click(1063., 18.), Wait(50)]),
        ("palette", vec![Key("secondary-p")]),
        ("palette-search", vec![Key("secondary-p"), Type("us")]),
        // The palette that opens or switches connections.
        ("connections", vec![Key("secondary-shift-o")]),
        // A connection marked red in front: its sidebar row is marked.
        ("colored", vec![Shortcut("next-connection")]),
        ("diagram", vec![Key("secondary-shift-d"), Wait(200)]),
        // shop's schema against another open connection's.
        ("compare", vec![Compare(None), Wait(300)]),
        // users' rows against analytics': a changed, a removed and an added row.
        ("compare-rows", vec![Compare(Some("users")), Wait(300)]),
        // The target picker open: each session's schemas under its name.
        (
            "compare-target",
            vec![Compare(None), Wait(300), Click(780., 84.), Wait(100)],
        ),
        ("dump", vec![Dump(Preview::Dumping), Wait(300)]),
        // A MongoDB dump without its tools: the download offered, then under way.
        ("dump-missing", vec![Dump(Preview::Missing), Wait(300)]),
        ("dump-download", vec![Dump(Preview::Downloading), Wait(300)]),
        // Its look: smooth steps and the minimap.
        (
            "diagram-styled",
            vec![
                Key("secondary-shift-d"),
                Wait(200),
                Click(973., 100.),
                Click(859., 100.),
                Key("down"),
                Key("down"),
                Key("down"),
                Key("down"),
                Key("enter"),
                Wait(50),
            ],
        ),
        ("home-first", vec![]),
        ("home", vec![]),
        // On a big monitor: many connections, two, and the form.
        ("home-wide", vec![]),
        ("home-wide-few", vec![]),
        (
            "home-wide-search",
            vec![Click(1750., 422.), Type("work"), Wait(30)],
        ),
        ("home-wide-types", vec![NewConnection, Wait(30)]),
        ("home-wide-mqtt", vec![NewOfType("MQTT", "ssh"), Wait(30)]),
        (
            "home-wide-form",
            vec![NewOfType("PostgreSQL", "connection"), Wait(30)],
        ),
        ("home-update", vec![UpdateFound, Wait(30)]),
        // The home page in terminal themes: buttons' fills and text.
        ("home-themes", vec![Configure(github_themes)]),
        ("home-opening", vec![Step::Attempt(None), Wait(30)]),
        (
            "home-failed",
            vec![
                Step::Attempt(Some("connection refused (os error 61)")),
                Wait(30),
            ],
        ),
        ("home-settings", vec![Step::OpenSettings, Wait(30)]),
        // Importing DBeaver's connections: one left out, as it has no driver.
        ("home-import", vec![ImportConnections(DBEAVER_SAMPLE)]),
        // The first connection backed up daily, and its schedule open.
        ("home-backups", vec![]),
        ("settings", vec![]),
        (
            "settings-custom-size",
            vec![Configure(|settings| {
                settings.ui_size = kagi_core::UiSize::Custom;
                settings.ui_text_size = Some(12);
            })],
        ),
        ("settings-editor", vec![Show(Section::Editor)]),
        // The bundled font, then the monospace ones, then the others.
        (
            "settings-fonts",
            vec![
                Show(Section::Appearance),
                Wait(50),
                Click(658., 210.),
                Wait(100),
            ],
        ),
        ("settings-appearance", vec![Show(Section::Appearance)]),
        // The themes, the arrow keys' one previewed.
        (
            "settings-theme-picker",
            vec![
                Show(Section::Appearance),
                Wait(50),
                Click(680., 567.),
                Wait(100),
                Key("down"),
                Key("down"),
                Wait(100),
            ],
        ),
        // Found in every section, the shortcuts named.
        ("settings-search", vec![Type("diagram"), Wait(50)]),
        // Changed settings offer their default back.
        (
            "settings-reset",
            vec![
                Configure(|settings| {
                    settings.editor.font_size = 14;
                    settings.editor.soft_wrap = true;
                    settings.vim_mode = true;
                }),
                Show(Section::Editor),
            ],
        ),
        ("settings-data", vec![Show(Section::Data)]),
        ("settings-assistant-off", vec![Show(Section::Assistant)]),
        (
            "settings-assistant-other",
            vec![
                Configure(|settings| {
                    settings.assistant.url = "http://10.0.0.5:8000/v1".into();
                    settings.assistant.model = "maker/model".into();
                }),
                Show(Section::Assistant),
            ],
        ),
        // A service set up, its key typed in the last field and saved.
        (
            "settings-assistant",
            vec![
                Configure(|settings| {
                    settings.assistant.url = "https://openrouter.ai/api/v1".into();
                    settings.assistant.model = "maker/model".into();
                }),
                Show(Section::Assistant),
                Wait(50),
                Click(600., 235.),
                Type("ky123-not-a-real-key-of-any-service"),
                Key("enter"),
                Wait(50),
            ],
        ),
        ("settings-snippets", vec![Snippets, Show(Section::Snippets)]),
        // A snippet's dialog: its trigger, label and SQL.
        (
            "settings-snippet-edit",
            vec![
                Snippets,
                Show(Section::Snippets),
                Click(744., 209.),
                Wait(30),
            ],
        ),
        // Which warnings ask first: deleting asks no more.
        (
            "settings-warnings",
            vec![
                Configure(|settings| settings.confirm.delete_connection = false),
                Show(Section::Warnings),
            ],
        ),
        (
            "settings-keymap-search",
            vec![
                Show(Section::Keymap),
                Wait(50),
                Click(471., 169.),
                Type("save"),
                Wait(50),
            ],
        ),
        // "New query tab" given other keys, "Query history" none.
        (
            "settings-keymap",
            vec![
                Configure(|settings| {
                    settings
                        .keymap
                        .insert("new-query".into(), "secondary-shift-n".into());
                    settings.keymap.insert("history".into(), String::new());
                }),
                Show(Section::Keymap),
                Wait(50),
            ],
        ),
        ("settings-about", vec![Show(Section::About)]),
        (
            "comfortable",
            vec![
                Configure(|settings| {
                    settings.ui_size = kagi_core::UiSize::Comfortable;
                    settings.editor.font_size = 16;
                    settings.grid_density = kagi_core::GridDensity::Regular;
                }),
                Type("SELECT * FROM orders"),
                Key("secondary-enter"),
                Wait(50),
            ],
        ),
        (
            "compact",
            vec![
                Configure(|settings| settings.ui_size = kagi_core::UiSize::Compact),
                Type("SELECT * FROM orders"),
                Key("secondary-enter"),
                Wait(50),
            ],
        ),
        // Named themes: Solarized Light in light mode, Tokyo Night in dark.
        (
            "settings-themes",
            vec![Configure(named_themes), Show(Section::Appearance), Wait(50)],
        ),
        (
            "themes",
            vec![
                Configure(named_themes),
                Type("SELECT name, city FROM users -- by city"),
                Key("secondary-enter"),
                Wait(50),
            ],
        ),
        // The Dark theme's grid of previews, open.
        (
            "settings-theme-grid",
            vec![
                Configure(named_themes),
                Show(Section::Appearance),
                Wait(50),
                Click(701., 628.),
                Wait(50),
            ],
        ),
    ]
}

/// None for a first run; else the demo's, two in a group and the last two opened lately.
fn home_connections(name: &str, cx: &mut HeadlessAppContext) -> Vec<kagi_core::ConnectionProfile> {
    if matches!(
        name,
        "home"
            | "home-wide"
            | "home-wide-few"
            | "home-wide-search"
            | "home-wide-types"
            | "home-wide-mqtt"
            | "home-wide-form"
            | "home-themes"
            | "home-backups"
            | "home-opening"
            | "home-failed"
            | "home-settings"
            | "home-update"
    ) {
        let saved: Vec<_> = crate::dev::demo::connections()
            .into_iter()
            .take(if name == "home-wide-few" {
                2
            } else {
                usize::MAX
            })
            .enumerate()
            .map(|(ix, profile)| kagi_core::ConnectionProfile {
                group: (ix < 2 && name != "home-wide-few").then(|| "Work".to_owned()),
                ..profile
            })
            .collect();
        let mut session = kagi_core::LastSession::default();
        let now = crate::state::last_session::now();
        if let [.., older, latest] = saved.as_slice() {
            session.opened(&older.id, now - 26 * 3600);
            session.opened(&latest.id, now - 2 * 3600);
        }
        cx.update(|cx| crate::state::last_session::init_in_memory(session, cx));
        saved
    } else {
        Vec::new()
    }
}

/// A table tab with a cell edited and a row marked for deletion.
fn pending_edit() -> Vec<Step> {
    use Step::{Click, DoubleClick, Key, Open, Type, Wait};
    vec![
        Open("users"),
        Wait(50),
        DoubleClick(570., 218.),
        Wait(30),
        Key("secondary-a"),
        Type("Anna"),
        Key("enter"),
        Wait(30),
        Click(570., 321.),
        Click(521., 97.),
        Wait(30),
    ]
}

/// Review pressed on the pending bar.
fn review() -> Vec<Step> {
    vec![Step::Click(947., 181.), Step::Wait(50)]
}

fn github_themes(settings: &mut Settings) {
    settings.themes.light = Some("github-light".into());
    settings.themes.dark = Some("github-dark-dimmed".into());
}

fn named_themes(settings: &mut Settings) {
    settings.themes.light = Some("solarized-light".into());
    settings.themes.dark = Some("tokyo-night-default".into());
}

/// Renders the scenes named in `args` (all without any), then exits.
pub fn run(args: &[String]) -> Result {
    let dir = tempfile::tempdir()?;
    let database = dir.path().join("shop.db");
    seed(&database)?;
    let out_dir = target_dir().join("snapshots");
    std::fs::create_dir_all(&out_dir)?;
    let mut cx = headless();
    // `STYLE=console` renders that style, its files named after it.
    let style = std::env::var("STYLE")
        .ok()
        .and_then(|key| kagi_core::DesignStyle::from_key(&key))
        .unwrap_or_default();
    let suffix = match style {
        kagi_core::DesignStyle::Raised => "",
        kagi_core::DesignStyle::Console => "-console",
    };

    let wanted = |name: &str| args.is_empty() || args.iter().any(|a| a == name);
    for (name, steps) in scenes().into_iter().filter(|(name, _)| wanted(name)) {
        for (appearance, mode) in [(Appearance::Light, "light"), (Appearance::Dark, "dark")] {
            reset(&mut cx, appearance)?;
            cx.update(|cx| app_settings::update(|settings| settings.style = style, cx))?;
            let (window, workspace) = open_scene(&mut cx, name, &database)?;
            for step in &steps {
                play(&mut cx, window, workspace.as_ref(), step)?;
                repaint(&mut cx, window)?;
            }
            let image = cx.capture_screenshot(window)?;
            let path = out_dir.join(format!("{name}{suffix}-{mode}.png"));
            image.save(&path)?;
            println!("{}", path.display());
            cx.update_window(window, |_, window, _| window.remove_window())?;
        }
    }
    Ok(())
}

fn target_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target")
}

fn headless() -> HeadlessAppContext {
    let platform = gpui_platform::current_platform(true);
    let mut cx = HeadlessAppContext::with_platform(
        platform.text_system(),
        Arc::new(ui::Assets::chain(assets::Assets)),
        gpui_platform::current_headless_renderer,
    );
    cx.update(|cx| {
        ui::init(cx);
        app_settings::init_in_memory(Settings::default(), cx);
        theme::apply(cx);
        crate::views::workspace::init(cx);
        crate::views::shell::init(cx);
        // The user's keymap, as the app applies it (a scene may change it).
        crate::state::keymap::init(cx);
        cx.set_reduce_motion(true);
    });
    cx
}

/// A scene's clicks would otherwise carry over to the next.
fn reset(cx: &mut HeadlessAppContext, appearance: Appearance) -> Result {
    cx.update(|cx| {
        // No update found yet: one scene finds one.
        cx.set_global(crate::platform::updater::Updater::default());
        app_settings::update(
            |settings| {
                *settings = Settings {
                    appearance,
                    ..Settings::default()
                };
            },
            cx,
        )
    })?;
    Ok(())
}

fn repaint(cx: &mut HeadlessAppContext, window: AnyWindowHandle) -> Result {
    cx.update_window(window, |_, window, _| window.refresh())?;
    cx.run_until_parked();
    Ok(())
}

/// The workspace is also returned, for the steps that act on it.
fn open_scene(
    cx: &mut HeadlessAppContext,
    name: &str,
    database: &std::path::Path,
) -> Result<(AnyWindowHandle, Option<Entity<Workspace>>)> {
    if name.starts_with("home") {
        let saved = home_connections(name, cx);
        let first = saved.first().cloned();
        let window = open_home(cx, saved, name.starts_with("home-wide"))?;
        if name == "home-backups"
            && let Some(profile) = first
        {
            cx.update_window(window, |_, window, cx| {
                crate::views::backup_dialog::open(&profile, window, cx);
            })?;
            cx.run_until_parked();
        }
        return Ok((window, None));
    }
    if name.starts_with("settings") {
        let window = open_root(cx, SETTINGS_SIZE, |window, cx| {
            let settings = cx.new(|cx| SettingsView::new(window, cx));
            cx.set_global(ShownSettings(settings.clone()));
            settings
        })?;
        return Ok((window, None));
    }
    let (window, workspace) = if name.starts_with("bucket") {
        open_storage(cx)?
    } else if name.starts_with("mqtt") {
        open_broker(cx)?
    } else if name.starts_with("nats") {
        open_nats(cx)?
    } else if name.starts_with("rabbitmq") {
        open_rabbitmq(cx)?
    } else if name.starts_with("kafka") {
        open_kafka(cx)?
    } else if name.starts_with("documents") {
        documents::open(cx, database)?
    } else {
        open(cx, database)?
    };
    Ok((window, Some(workspace)))
}

fn saved_profiles(database: &std::path::Path) -> Vec<ConnectionProfile> {
    let host = database.to_string_lossy();
    let profile = |id: &str, name: &str| showcase::profile(id, name, Engine::Sqlite, &host);
    vec![
        profile("snapshot", "shop"),
        ConnectionProfile {
            color: Some(ConnectionColor::Red),
            safe_mode: kagi_core::SafeMode::Ask,
            ..profile("analytics", "analytics")
        },
        ConnectionProfile {
            color: Some(ConnectionColor::Green),
            group: Some("Old".into()),
            ..profile("archive", "archive")
        },
        ConnectionProfile {
            engine: Engine::Postgres,
            ..profile("warehouse", "warehouse")
        },
    ]
}

/// The file's session, with a few sessions to list in the Activity tab.
struct SampleServer(Box<dyn kagi_core::Session>);

impl kagi_core::Session for SampleServer {
    fn canceller(&self) -> std::sync::Arc<dyn kagi_core::Canceller> {
        self.0.canceller()
    }
    fn catalog(&mut self) -> kagi_core::Result<kagi_core::Catalog> {
        self.0.catalog()
    }
    fn structure(
        &mut self,
        namespace: Option<&str>,
        table: &str,
    ) -> kagi_core::Result<kagi_core::TableStructure> {
        self.0.structure(namespace, table)
    }
    fn execute(
        &mut self,
        request: &kagi_core::QueryRequest,
    ) -> kagi_core::Result<kagi_core::ResultSet> {
        self.0.execute(request)
    }
    fn browse(
        &mut self,
        request: &kagi_core::BrowseRequest,
    ) -> kagi_core::Result<kagi_core::ResultSet> {
        self.0.browse(request)
    }
    fn count(&mut self, request: &kagi_core::BrowseRequest) -> kagi_core::Result<u64> {
        self.0.count(request)
    }
    fn apply(
        &mut self,
        target: &kagi_core::EditTarget,
        changes: &[kagi_core::RowChange],
    ) -> kagi_core::Result<u64> {
        self.0.apply(target, changes)
    }
    fn server_version(&mut self) -> Option<String> {
        self.0.server_version()
    }
    fn definition(&mut self, object: &kagi_core::DbObject) -> kagi_core::Result<String> {
        self.0.definition(object)
    }
    fn set_read_only(&mut self, read_only: bool) -> kagi_core::Result<()> {
        self.0.set_read_only(read_only)
    }
    fn alter(&mut self, plan: &kagi_core::AlterPlan) -> kagi_core::Result<()> {
        self.0.alter(plan)
    }
    fn activity(&mut self) -> kagi_core::Result<Option<Vec<kagi_core::Activity>>> {
        let session = |id: &str, user: &str, client: &str, state: &str, secs: u64, query: &str| {
            kagi_core::Activity {
                id: id.into(),
                user: user.into(),
                database: "warehouse".into(),
                client: client.into(),
                phase: if state == "active" {
                    kagi_core::Phase::Running
                } else {
                    kagi_core::Phase::Idle
                },
                state: state.into(),
                running: Some(std::time::Duration::from_secs(secs)),
                query: query.into(),
                own: false,
            }
        };
        Ok(Some(vec![
            session(
                "4102",
                "etl",
                "10.0.4.31",
                "active",
                754,
                "UPDATE stock SET counted = now() WHERE city = 'Lyon'",
            ),
            session(
                "4188",
                "report",
                "10.0.4.52",
                "active",
                38,
                "SELECT city, sum(qty) FROM stock GROUP BY city ORDER BY 2 DESC",
            ),
            session(
                "4210",
                "app",
                "10.0.2.10",
                "idle in transaction",
                95,
                "SELECT * FROM orders WHERE id = 1882 FOR UPDATE",
            ),
            session("4233", "app", "10.0.2.11", "idle", 12, "COMMIT"),
            kagi_core::Activity {
                own: true,
                ..session(
                    "4250",
                    "admin",
                    "local",
                    "active",
                    0,
                    "SELECT pid, usename, state, query FROM pg_stat_activity",
                )
            },
        ]))
    }
}

/// A copy of `database` beside it, its schema and rows drifted.
fn drifted_copy(database: &std::path::Path, base: &ConnectionProfile) -> Result<String> {
    let copy = database.with_file_name("analytics.db");
    std::fs::copy(database, &copy)?;
    let host = copy.to_string_lossy().into_owned();
    let driver = kagi_drivers::driver_for(Engine::Sqlite).ok_or("no SQLite driver")?;
    let profile = ConnectionProfile {
        host: host.clone(),
        ..base.clone()
    };
    let mut session = driver.connect(&profile, None)?;
    for sql in [
        "ALTER TABLE users ADD COLUMN referrer TEXT",
        "DROP TABLE world_logos",
        "CREATE TABLE coupons (code TEXT PRIMARY KEY, percent INTEGER NOT NULL)",
        "CREATE INDEX users_by_city ON users (city)",
        "UPDATE users SET city = 'Quito' WHERE id = 1",
        "DELETE FROM users WHERE id = 2",
        "INSERT INTO users (id, name, city) VALUES (100000, 'Zoe', 'Lima')",
    ] {
        session.execute(&QueryRequest {
            text: sql.into(),
            row_limit: None,
        })?;
    }
    Ok(host)
}

/// "warehouse" stands for a PostgreSQL server, made up over the same file; nothing is run on it.
fn open(
    cx: &mut HeadlessAppContext,
    database: &std::path::Path,
) -> Result<(AnyWindowHandle, Entity<Workspace>)> {
    let saved = saved_profiles(database);
    let driver = kagi_drivers::driver_for(Engine::Sqlite).ok_or("no SQLite driver")?;
    let mut connected = Vec::new();
    for (ix, profile) in saved.iter().take(2).enumerate() {
        // "analytics" opens a copy a little apart, for the Compare tab to find something.
        let profile = if ix == 1 {
            &ConnectionProfile {
                host: drifted_copy(database, profile)?,
                ..profile.clone()
            }
        } else {
            profile
        };
        let mut session = driver.connect(profile, None)?;
        let catalog = session.catalog()?;
        connected.push((profile.clone(), LiveSession::new(session), catalog, None));
    }
    if let Some(server) = saved.get(3) {
        let mut session = driver.connect(
            &ConnectionProfile {
                engine: Engine::Sqlite,
                ..server.clone()
            },
            None,
        )?;
        let catalog = sample_server_catalog(session.catalog()?);
        let databases = Databases {
            current: "warehouse".into(),
            names: vec!["reporting".into(), "warehouse".into()],
        };
        connected.push((
            server.clone(),
            LiveSession::new(Box::new(SampleServer(session))),
            catalog,
            Some(databases),
        ));
    }
    let front = saved[0].id.clone();
    open_workspace(cx, saved, connected, &front, false)
}

fn open_storage(cx: &mut HeadlessAppContext) -> Result<(AnyWindowHandle, Entity<Workspace>)> {
    let profile = ConnectionProfile {
        database_type: Some("MinIO".into()),
        object_store: Some(kagi_core::ObjectStore {
            region: "us-east-1".into(),
            path_style: true,
        }),
        ..showcase::profile("storage", "MinIO sandbox", Engine::S3, &storage::serve()?)
    };
    let mut session = kagi_drivers::connect(&profile, None)?;
    let catalog = session.catalog()?;
    let front = profile.id.clone();
    let connected = vec![(profile.clone(), LiveSession::new(session), catalog, None)];
    open_workspace(cx, vec![profile], connected, &front, false)
}

fn open_broker(cx: &mut HeadlessAppContext) -> Result<(AnyWindowHandle, Entity<Workspace>)> {
    let address = broker::serve()?;
    let profile = ConnectionProfile {
        port: Some(address.port()),
        database: Some("factory/#".into()),
        ..kagi_core::ProfileDraft {
            host: address.ip().to_string(),
            port: address.port().to_string(),
            name: "plant-broker".into(),
            ..kagi_core::ProfileDraft::new(Engine::Mqtt)
        }
        .build(ConnectionId("broker".into()))
        .map_err(|errors| anyhow::anyhow!("{errors:?}"))?
    };
    let mut session = kagi_drivers::connect(&profile, None)?;
    // The readings come in on the reader's thread.
    std::thread::sleep(std::time::Duration::from_millis(200));
    let catalog = session.catalog()?;
    let front = profile.id.clone();
    let connected = vec![(profile.clone(), LiveSession::new(session), catalog, None)];
    open_workspace(cx, vec![profile], connected, &front, false)
}

fn open_nats(cx: &mut HeadlessAppContext) -> Result<(AnyWindowHandle, Entity<Workspace>)> {
    let address = nats_server::serve()?;
    let profile = kagi_core::ProfileDraft {
        host: address.ip().to_string(),
        port: address.port().to_string(),
        name: "edge-nats".into(),
        ..kagi_core::ProfileDraft::new(Engine::Nats)
    }
    .build(ConnectionId("nats".into()))
    .map_err(|errors| anyhow::anyhow!("{errors:?}"))?;
    let mut session = kagi_drivers::connect(&profile, None)?;
    // The messages come in on the reader's thread.
    std::thread::sleep(std::time::Duration::from_millis(200));
    let catalog = session.catalog()?;
    let front = profile.id.clone();
    let connected = vec![(profile.clone(), LiveSession::new(session), catalog, None)];
    open_workspace(cx, vec![profile], connected, &front, false)
}

fn open_rabbitmq(cx: &mut HeadlessAppContext) -> Result<(AnyWindowHandle, Entity<Workspace>)> {
    let address = rabbitmq_server::serve()?;
    let profile = kagi_core::ProfileDraft {
        host: address.ip().to_string(),
        port: address.port().to_string(),
        username: "ops".into(),
        name: "rabbit-prod".into(),
        ..kagi_core::ProfileDraft::new(Engine::Rabbitmq)
    }
    .build(ConnectionId("rabbitmq".into()))
    .map_err(|errors| anyhow::anyhow!("{errors:?}"))?;
    let mut session = kagi_drivers::connect(&profile, Some("made-up"))?;
    let catalog = session.catalog()?;
    let front = profile.id.clone();
    let connected = vec![(profile.clone(), LiveSession::new(session), catalog, None)];
    open_workspace(cx, vec![profile], connected, &front, false)
}

fn open_kafka(cx: &mut HeadlessAppContext) -> Result<(AnyWindowHandle, Entity<Workspace>)> {
    let address = kafka_broker::serve()?;
    let profile = kagi_core::ProfileDraft {
        host: address.ip().to_string(),
        port: address.port().to_string(),
        name: "orders-cluster".into(),
        ..kagi_core::ProfileDraft::new(Engine::Kafka)
    }
    .build(ConnectionId("kafka".into()))
    .map_err(|errors| anyhow::anyhow!("{errors:?}"))?;
    let mut session = kagi_drivers::connect(&profile, None)?;
    let catalog = session.catalog()?;
    let front = profile.id.clone();
    let connected = vec![(profile.clone(), LiveSession::new(session), catalog, None)];
    open_workspace(cx, vec![profile], connected, &front, false)
}

/// With `fold`, the connections not in front are closed in the sidebar.
fn open_workspace(
    cx: &mut HeadlessAppContext,
    saved: Vec<ConnectionProfile>,
    connected: Vec<(ConnectionProfile, LiveSession, Catalog, Option<Databases>)>,
    front: &ConnectionId,
    fold: bool,
) -> Result<(AnyWindowHandle, Entity<Workspace>)> {
    let front = front.clone();
    let profiles = Profiles::open(
        Box::new(MemoryStore::with(saved)),
        Box::new(MemorySecrets::default()),
    )?;
    let slot = Rc::new(RefCell::new(None));
    let keep = slot.clone();
    let window = cx.open_window(size(px(1200.), px(780.)), move |window, cx| {
        let profiles = cx.new(|_| profiles);
        let saved = profiles.clone();
        let shell = cx.new(|cx| {
            let mut shell = Shell::new(profiles, window, cx);
            for (profile, session, catalog, databases) in connected {
                let kept = Kept {
                    history: sample_history(profile.id == front),
                    ..Kept::in_memory()
                };
                let opened = Opened {
                    profile,
                    database: None,
                    session,
                    catalog,
                    databases,
                    kept,
                };
                let id = opened.profile.id.clone();
                shell.add(opened, window, cx);
                if fold && id != front {
                    shell.fold_connection(&id, cx);
                }
            }
            shell.activate_profile(&front, window, cx);
            *keep.borrow_mut() = shell.active_workspace().cloned();
            shell
        });
        cx.set_global(Shown(shell.clone()));
        // The title bar's safe mode menu saves the mode, as the app does.
        window
            .subscribe(&shell, cx, move |_, event: &ShellEvent, window, cx| {
                if let ShellEvent::SetSafeMode { id, mode } = event {
                    crate::state::connections::set_safe_mode(&saved, id, *mode, window, cx);
                }
            })
            .detach();
        cx.new(|cx| Root::new(shell, window, cx))
    })?;
    let workspace = slot
        .borrow_mut()
        .take()
        .ok_or("the window has no workspace")?;
    let window: AnyWindowHandle = window.into();
    // Two frames: the first loads icons and records layout, the second paints with them.
    cx.run_until_parked();
    cx.update_window(window, |_, window, _| window.refresh())?;
    cx.run_until_parked();
    Ok((window, workspace))
}

/// `catalog` dressed as a PostgreSQL database's.
fn sample_server_catalog(catalog: Catalog) -> Catalog {
    let tables = catalog
        .namespaces
        .into_iter()
        .flat_map(|ns| ns.tables)
        .collect();
    let routine = |name: &str, kind, arguments: &str| Routine {
        name: name.into(),
        kind,
        arguments: arguments.into(),
    };
    let role = |name: &str, can_login, superuser| Role {
        name: name.into(),
        can_login,
        superuser,
    };
    Catalog {
        namespaces: vec![Namespace {
            name: "public".into(),
            tables,
            routines: vec![
                routine("order_total", RoutineKind::Function, "order_id bigint"),
                routine("slugify", RoutineKind::Function, "value text"),
                routine("archive_orders", RoutineKind::Procedure, "before date"),
            ],
            sequences: vec!["orders_id_seq".into(), "users_id_seq".into()],
        }],
        roles: vec![
            role("postgres", true, true),
            role("app", true, false),
            role("readers", false, false),
        ],
        functions: Vec::new(),
    }
}

/// The window with nothing connected.
fn open_home(
    cx: &mut HeadlessAppContext,
    saved: Vec<ConnectionProfile>,
    big: bool,
) -> Result<AnyWindowHandle> {
    let size = if big { (2576., 1300.) } else { (1200., 780.) };
    let profiles = Profiles::open(
        Box::new(MemoryStore::with(saved)),
        Box::new(MemorySecrets::default()),
    )?;
    open_root(cx, size, move |window, cx| {
        let profiles = cx.new(|_| profiles);
        crate::state::backups::init_with(&profiles, backups_shown(&profiles, cx), cx);
        let shell = cx.new(|cx| Shell::new(profiles.clone(), window, cx));
        for profile in profiles.read(cx).list().to_vec() {
            let work = worked_on(&profile);
            shell.update(cx, |shell, cx| shell.set_recent_work(profile.id, work, cx));
        }
        cx.set_global(Shown(shell.clone()));
        shell
    })
}

/// Queries a PostgreSQL connection might have been left with.
fn worked_on(profile: &ConnectionProfile) -> Vec<kagi_core::HistoryItem> {
    if profile.engine != kagi_core::Engine::Postgres {
        return Vec::new();
    }
    let now = i64::try_from(crate::state::last_session::now()).unwrap_or_default();
    let runs = [
        ("SELECT status, count(*)\nFROM orders\nGROUP BY status", 26),
        (
            "SELECT * FROM orders WHERE total > 100 ORDER BY placed_at DESC LIMIT 50",
            3,
        ),
        ("UPDATE customers SET city = 'Oslo' WHERE id = 42", 2),
    ];
    (0..)
        .zip(runs)
        .map(|(id, (sql, hours))| kagi_core::HistoryItem {
            id,
            sql: sql.into(),
            at: now - hours * 3600,
            duration_ms: Some(12),
            rows: Some(3),
            error: None,
            favourite: false,
            name: None,
        })
        .collect()
}

fn open_root<V: Render>(
    cx: &mut HeadlessAppContext,
    (width, height): (f32, f32),
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Result<AnyWindowHandle> {
    let window = cx.open_window(size(px(width), px(height)), move |window, cx| {
        let view = build(window, cx);
        cx.new(|cx| Root::new(view, window, cx))
    })?;
    let window: AnyWindowHandle = window.into();
    cx.run_until_parked();
    cx.update_window(window, |_, window, _| window.refresh())?;
    cx.run_until_parked();
    Ok(window)
}

fn press(cx: &mut HeadlessAppContext, window: AnyWindowHandle, keys: &str) -> Result {
    let keystroke = Keystroke::parse_with_os(keys, cx.update(|cx| cx.platform_info().os))?;
    cx.update_window(window, |_, window, cx| {
        window.dispatch_keystroke(keystroke, cx)
    })?;
    Ok(())
}

#[allow(clippy::too_many_lines)] // One arm per step.
fn play(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    workspace: Option<&Entity<Workspace>>,
    step: &Step,
) -> Result {
    let workspace = || workspace.ok_or("this step needs a workspace");
    match step {
        Step::EditConnection(section) => {
            cx.update_window(window, |_, window, cx| {
                edit_connection(section, window, cx);
            })?;
        }
        Step::Attempt(why) => {
            cx.update_window(window, |_, window, cx| {
                let shell = cx.global::<Shown>().0.clone();
                shell.update(cx, |shell, cx| shell.preview_attempt(*why, window, cx));
            })?;
        }
        Step::Show(section) => {
            cx.update_window(window, |_, _, cx| {
                let settings = cx.global::<ShownSettings>().0.clone();
                settings.update(cx, |settings, cx| settings.show(*section, cx));
            })?;
        }
        Step::OpenSettings => {
            cx.update_window(window, |_, window, cx| {
                let shell = cx.global::<Shown>().0.clone();
                shell.update(cx, |shell, cx| shell.show_settings(None, window, cx));
            })?;
        }
        Step::Assistant(question, answer) => {
            let pane = workspace()?
                .read_with(cx, |workspace, _| workspace.assistant_pane())
                .ok_or("the assistant isn't open")?;
            pane.update(cx, |pane, cx| pane.preview(question, answer, cx));
        }
        Step::NewConnection => {
            cx.update_window(window, |_, window, cx| new_connection(window, cx))?;
        }
        Step::ImportConnections(text) => {
            cx.update_window(window, |_, window, cx| import_connections(text, window, cx))??;
        }
        Step::DownloadPreview(listing) => {
            cx.update_window(window, |_, window, cx| {
                crate::views::workspace::io::transfer::preview(*listing, window, cx);
            })?;
        }
        Step::Dump(look) => {
            cx.update_window(window, |_, window, cx| {
                crate::views::workspace::io::dump::preview(*look, window, cx);
            })?;
        }
        Step::UpdateFound => cx.update(crate::platform::updater::preview_offer),
        Step::Updated => cx.update(crate::platform::updater::preview_updated),
        Step::Snippets => cx.update(|cx| -> kagi_core::Result<()> {
            for (trigger, label, body) in [
                (
                    "big",
                    "Big orders",
                    "SELECT *\nFROM orders\nWHERE total > 100$0;",
                ),
                (
                    "recent",
                    "Recent users",
                    "SELECT name, city\nFROM users\nORDER BY id DESC$0;",
                ),
            ] {
                let snippet = kagi_core::SqlSnippet {
                    trigger: trigger.into(),
                    label: label.into(),
                    body: body.into(),
                };
                crate::state::snippets::save(snippet, cx)?;
            }
            Ok(())
        })?,
        Step::MapPage => {
            let workspace = workspace()?;
            let (picture, dark) = cx
                .update(|cx| {
                    let map = workspace.read(cx).front_map(cx)?;
                    Some((map.read(cx).picture(cx)?, cx.theme().mode.is_dark()))
                })
                .ok_or("no map drawn in front")?;
            let page = picture.layout(&ui::MapLayout {
                title: "World zones".into(),
                subject: Some("world_zones.area".into()),
                credit: Some(crate::views::workspace::LAND_CREDIT.into()),
                ..ui::MapLayout::default()
            });
            let out = target_dir().join("snapshots");
            let mode = if dark { "dark" } else { "light" };
            std::fs::write(out.join(format!("map-page-{mode}.png")), page.png(100.)?)?;
            std::fs::write(out.join(format!("map-page-{mode}.pdf")), page.pdf()?)?;
        }
        Step::UpdatePressed => {
            cx.update_window(window, |_, window, cx| {
                crate::platform::updater::preview_notes(window, cx);
            })?;
        }
        Step::Compare(table) => {
            let workspace = workspace()?;
            cx.update_window(window, |_, window, cx| {
                compare(workspace, *table, window, cx);
            })?;
        }
        Step::Import(csv) => {
            // Read as Import reads any file: from a file of its own.
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("people.csv");
            std::fs::write(&path, csv)?;
            preview_import(workspace()?, &path, window, cx)?;
        }
        Step::ImportFixture(file) => {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../kagi-core/src/geo")
                .join(file);
            preview_import(workspace()?, &path, window, cx)?;
        }
        Step::Open(table) => {
            let workspace = workspace()?;
            cx.update_window(window, |_, window, cx| {
                workspace.update(cx, |w, cx| w.open_table("main", table, window, cx));
            })?;
        }
        Step::OpenIn(namespace, table) => {
            let workspace = workspace()?;
            cx.update_window(window, |_, window, cx| {
                workspace.update(cx, |w, cx| w.open_table(namespace, table, window, cx));
            })?;
        }
        Step::Follow(namespace, table, column, value) => {
            let workspace = workspace()?;
            let link = kagi_core::RowLink {
                namespace: (*namespace).into(),
                table: (*table).into(),
                filters: vec![(
                    (*column).into(),
                    kagi_core::Filter::Compare(kagi_core::CompareOp::Eq, (*value).into()),
                )],
            };
            cx.update_window(window, |_, window, cx| {
                workspace.update(cx, |w, cx| w.open_link(&link, window, cx));
            })?;
        }
        Step::NewOfType(name, section) => {
            cx.update_window(window, |_, window, cx| {
                new_of_type(name, section, window, cx);
            })?;
        }
        Step::Type(text) => {
            for ch in text.chars() {
                let key = if ch == ' ' {
                    "space".into()
                } else {
                    ch.to_string()
                };
                press(cx, window, &key)?;
                cx.run_until_parked();
            }
        }
        Step::Key(key) => press(cx, window, key)?,
        Step::Shortcut(id) => {
            let keys = cx
                .update(|cx| crate::state::keymap::keys(id, cx))
                .ok_or("a shortcut with no keys")?;
            press(cx, window, &keys)?;
        }
        Step::Click(x, y) | Step::RightClick(x, y) | Step::DoubleClick(x, y) => {
            let button = if matches!(step, Step::RightClick(..)) {
                MouseButton::Right
            } else {
                MouseButton::Left
            };
            let presses = if matches!(step, Step::DoubleClick(..)) {
                2
            } else {
                1
            };
            let position = point(px(*x), px(*y));
            for click_count in 1..=presses {
                for event in [
                    /*
                     * An open menu decides whether a click fell outside it from
                     * the window's mouse position, so move there first.
                     */
                    PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: Modifiers::default(),
                    }),
                    PlatformInput::MouseDown(MouseDownEvent {
                        button,
                        position,
                        modifiers: Modifiers::default(),
                        click_count,
                        first_mouse: false,
                    }),
                    PlatformInput::MouseUp(MouseUpEvent {
                        button,
                        position,
                        modifiers: Modifiers::default(),
                        click_count,
                    }),
                ] {
                    cx.update_window(window, |_, window, cx| {
                        window.dispatch_event(event, cx);
                    })?;
                    cx.run_until_parked();
                }
            }
        }
        /*
         * Both clocks: the database runs on real threads, timers on the
         * headless scheduler's fake clock.
         */
        Step::Wait(ms) => {
            let duration = Duration::from_millis(*ms);
            std::thread::sleep(duration);
            cx.advance_clock(duration);
        }
        Step::Configure(change) => {
            cx.update(|cx| app_settings::update(change, cx))?;
        }
    }
    cx.run_until_parked();
    Ok(())
}

/// Compared once the workspace's update is over: its peers read the workspace.
fn compare(
    workspace: &Entity<Workspace>,
    table: Option<&str>,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    let tab = workspace.update(cx, |w, cx| w.preview_compare(window, cx));
    if let Some(tab) = tab {
        tab.update(cx, |tab, cx| tab.run(table, cx));
    }
}

fn import_connections(
    text: &str,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> kagi_core::Result<()> {
    let profiles = Profiles::open(
        Box::new(MemoryStore::default()),
        Box::new(MemorySecrets::default()),
    )?;
    let profiles = cx.new(|_| profiles);
    crate::state::connection_files::preview(&profiles, text.as_bytes(), window, cx);
    Ok(())
}

fn new_connection(window: &mut gpui::Window, cx: &mut gpui::App) {
    use crate::views::connection_dialog::ConnectionDialog;
    let dialog = cx.new(|cx| ConnectionDialog::choose_engine(Engine::Postgres, window, cx));
    show_form(dialog, window, cx);
}

fn show_form(
    form: Entity<crate::views::connection_dialog::ConnectionDialog>,
    window: &mut Window,
    cx: &mut App,
) {
    let shell = cx.global::<Shown>().0.clone();
    shell.update(cx, |shell, cx| shell.show_form(form, window, cx));
}

fn edit_connection(section: &str, window: &mut gpui::Window, cx: &mut gpui::App) {
    use crate::views::connection_form::ConnectionForm;
    let profile = ConnectionProfile {
        group: Some("Production".into()),
        id: ConnectionId("prod".into()),
        name: "orders (production)".into(),
        engine: Engine::Postgres,
        host: "db.internal".into(),
        port: Some(5432),
        database: Some("orders".into()),
        username: Some("app".into()),
        password: None,
        color: Some(ConnectionColor::Red),
        srv: false,
        ssh: Some(kagi_core::SshTunnel {
            host: "bastion.example.com".into(),
            port: Some(2222),
            user: Some("ops".into()),
            key_file: Some("~/.ssh/id_ed25519".into()),
            jump: Some("ops@edge.example.com".into()),
        }),
        tls: kagi_core::TlsOptions {
            mode: kagi_core::TlsMode::VerifyFull,
            ca_file: Some("~/certs/company-ca.pem".into()),
            client_cert: None,
            client_key: None,
        },
        safe_mode: kagi_core::SafeMode::Approve,
        commit: kagi_core::CommitMode::Auto,
        via: None,
        database_type: None,
        object_store: None,
        mqtt: None,
        nats: None,
        kafka: None,
    };
    let form = cx.new(|cx| {
        let groups = ["Local", "Production", "Staging"]
            .map(String::from)
            .to_vec();
        let mut form = ConnectionForm::edit(&profile, None, window, cx).with_groups(groups);
        // `snap-<section>`: as the snap shows it, its permissions off.
        let section = match section.strip_prefix("snap-") {
            Some(section) => {
                form.preview_snap_hints(cx);
                section
            }
            None => section,
        };
        form.show_section(section);
        form
    });
    let dialog =
        cx.new(|cx| crate::views::connection_dialog::ConnectionDialog::with_form(form, window, cx));
    show_form(dialog, window, cx);
}

fn new_of_type(name: &str, section: &str, window: &mut gpui::Window, cx: &mut gpui::App) {
    use crate::views::connection_form::ConnectionForm;
    let Some(kind) = kagi_core::DATABASE_TYPES.iter().find(|t| t.name == name) else {
        return;
    };
    let engine = kind.engine;
    let form = cx.new(|cx| {
        let mut form = ConnectionForm::new(engine, window, cx).for_type(kind, cx);
        form.show_section(section);
        form
    });
    let dialog =
        cx.new(|cx| crate::views::connection_dialog::ConnectionDialog::with_form(form, window, cx));
    show_form(dialog, window, cx);
}

fn sample_history(filled: bool) -> History {
    let (mut history, _) = History::open(Box::<MemoryHistory>::default());
    if !filled {
        return history;
    }
    // Hours before the scene's "now", so the day headings stay put.
    let now = crate::views::workspace::unix_now();
    let runs = [
        (
            "SELECT * FROM users WHERE city = 'Rome'",
            30 * 3600,
            Some(375),
            None,
        ),
        (
            "UPDATE orders SET total = 12.5 WHERE id = 2",
            26 * 3600,
            Some(1),
            None,
        ),
        (
            "SELECT count(*) FROM orderz",
            3600,
            None,
            Some("no such table: orderz"),
        ),
        (
            "SELECT name, city FROM users ORDER BY name LIMIT 50",
            600,
            Some(50),
            None,
        ),
    ];
    for (sql, ago, rows, error) in runs {
        let item = history
            .record(Run {
                sql: sql.into(),
                at: now - ago,
                duration_ms: Some(4),
                rows,
                error: error.map(Into::into),
            })
            .expect("a memory history saves");
        if sql.starts_with("UPDATE") {
            history.set_favourite(item.id, true).ok();
        }
    }
    history
}

/// A 48×48 PNG written by hand: stored deflate blocks need no compressor.
fn sample_png() -> Vec<u8> {
    const SIZE: u32 = 48;
    fn crc(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let sum = crc(&out[start..]);
        out.extend(sum.to_be_bytes());
    }
    let mut raw = Vec::new();
    for y in 0..SIZE {
        raw.push(0); // no filter
        for x in 0..SIZE {
            let (dx, dy) = (x as f32 - 23.5, y as f32 - 23.5);
            let inside = dx * dx + dy * dy < 20.0 * 20.0;
            raw.extend(if inside {
                [214, 132, 58]
            } else {
                [250, 240, 222]
            });
        }
    }
    // zlib: a header, stored blocks of at most 65,535 bytes, an Adler-32.
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (ix, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(ix + 1 == blocks.len()));
        let len = block.len() as u16;
        zlib.extend(len.to_le_bytes());
        zlib.extend((!len).to_le_bytes());
        zlib.extend(*block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(SIZE.to_be_bytes());
    header.extend(SIZE.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]); // 8-bit RGB
    chunk(&mut png, *b"IHDR", &header);
    chunk(&mut png, *b"IDAT", &zlib);
    chunk(&mut png, *b"IEND", &[]);
    png
}

fn seed(path: &std::path::Path) -> Result {
    std::fs::write(path, b"")?;
    let profile = showcase::profile("seed", "seed", Engine::Sqlite, &path.to_string_lossy());
    let driver = kagi_drivers::driver_for(Engine::Sqlite).ok_or("no SQLite driver")?;
    let mut session = driver.connect(&profile, None)?;
    for sql in [
        "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, city TEXT, note TEXT)",
        "INSERT INTO users (name, city, note) WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1500) \
         SELECT 'user ' || i, CASE i % 4 WHEN 0 THEN 'Rome' WHEN 1 THEN 'Paris' WHEN 2 THEN 'Oslo' ELSE 'Lima' END, \
         CASE WHEN i % 3 = 0 THEN NULL ELSE 'note ' || i END FROM n",
        "CREATE TABLE orders (id INTEGER PRIMARY KEY, \
         user_id INTEGER REFERENCES users (id) ON DELETE CASCADE, total REAL, \
         placed TEXT DEFAULT CURRENT_DATE)",
        "CREATE INDEX users_city ON users (city)",
        "INSERT INTO orders (user_id, total, placed) VALUES (1, 9.5, '2026-10-01'), (2, 12, '2026-10-02'), (5, 140.25, '2026-10-03')",
        "CREATE VIEW paris AS SELECT * FROM users WHERE city = 'Paris'",
        "UPDATE users SET note = 'Deliver after 6pm, gate code 4411; if nobody is home leave it with the neighbour at no. 12 and text the customer.' WHERE id = 1",
        // Named after `users` so the schema tree's first rows stay put.
        "CREATE TABLE vendors (id INTEGER PRIMARY KEY, name TEXT NOT NULL)",
        "CREATE TABLE warehouses (id INTEGER PRIMARY KEY, city TEXT, \
         vendor_id INTEGER NOT NULL REFERENCES vendors (id))",
        "CREATE TABLE wares (id INTEGER PRIMARY KEY, name TEXT, \
         vendor_id INTEGER NOT NULL REFERENCES vendors (id), \
         warehouse_id INTEGER REFERENCES warehouses (id))",
        "CREATE TABLE wishlists (id INTEGER PRIMARY KEY, \
         user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE, name TEXT)",
        "CREATE TABLE wishlist_wares (wishlist_id INTEGER REFERENCES wishlists (id), \
         ware_id INTEGER REFERENCES wares (id), PRIMARY KEY (wishlist_id, ware_id))",
        "CREATE TABLE world_events (id INTEGER PRIMARY KEY, at TEXT, kind TEXT)",
        "CREATE TABLE world_logos (id INTEGER PRIMARY KEY, logo BLOB, meta TEXT)",
        // Shapes in Web Mercator's metres, drawn converted over the land.
        "CREATE TABLE world_plots (id INTEGER PRIMARY KEY, name TEXT, plot geometry)",
        "INSERT INTO world_plots (name, plot) VALUES \
         ('Central', 'SRID=3857;POLYGON((11888922 -692651,11895601 -692651,\
         11895601 -685933,11888922 -685933,11888922 -692651))'), \
         ('Monas', 'SRID=3857;POINT(11891950 -688777)')",
    ]
    .into_iter()
    .chain(crate::dev::demo::WORLD_ZONES)
    {
        session.execute(&QueryRequest {
            text: sql.into(),
            row_limit: None,
        })?;
    }
    let png = kagi_core::Value::Bytes(sample_png());
    let hex = png.export_text().unwrap_or_default();
    let hex = hex.trim_start_matches("0x");
    session.execute(&QueryRequest {
        text: format!(
            "INSERT INTO world_logos (logo, meta) VALUES (X'{hex}', \
             '{{\"name\":\"corgi\",\"tags\":[\"dog\",\"logo\"],\"size\":{{\"w\":48,\"h\":48}}}}')"
        ),
        row_limit: None,
    })?;
    Ok(())
}

fn preview_import(
    workspace: &Entity<Workspace>,
    path: &std::path::Path,
    window: AnyWindowHandle,
    cx: &mut HeadlessAppContext,
) -> Result {
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |w, cx| w.preview_import(path, window, cx))
    })??;
    Ok(())
}

fn backups_shown(profiles: &Entity<Profiles>, cx: &App) -> kagi_core::BackupBook {
    use kagi_core::{BackupBook, BackupEvery, BackupRun, BackupSchedule, backup_file_name};
    let mut book = BackupBook::default();
    let now = jiff::Timestamp::now().as_second();
    for profile in profiles.read(cx).list() {
        book.set_schedule(
            &profile.id,
            Some(BackupSchedule {
                every: BackupEvery::Daily { at: 120 },
                folder: "/Backups/kagi".into(),
                keep: 7,
            }),
        );
        book.record(
            &profile.id,
            BackupRun {
                at: now - 2 * 86_400,
                file: backup_file_name(profile, "20261101-020000"),
                error: Some("pg_dump wasn't found: brew install libpq".into()),
            },
        );
        book.record(
            &profile.id,
            BackupRun {
                at: now - 3 * 3600,
                file: backup_file_name(profile, "20261103-020000"),
                error: None,
            },
        );
    }
    book
}
