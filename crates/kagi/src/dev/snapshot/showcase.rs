//! The README's screenshots (`make screenshots`), dark, over the snapshots' shop grown ([`seed`]).

use std::path::Path;

use gpui::{AnyWindowHandle, Entity, HeadlessAppContext};
use kagi_core::{
    Appearance, ConnectionColor, ConnectionId, ConnectionProfile, Engine, QueryRequest,
};

use super::{
    Result, Step, headless, open_home, open_workspace, play, repaint, reset, seed, target_dir,
};
use crate::state::session::LiveSession;
use crate::views::workspace::Workspace;

type Opened = (AnyWindowHandle, Option<Entity<Workspace>>);

struct Shot {
    name: &'static str,
    open: fn(&mut HeadlessAppContext, &Path) -> Result<Opened>,
    steps: Vec<Step>,
}

fn shots() -> Vec<Shot> {
    use Step::{Key, Open, Type, Wait};
    let workspace = |cx: &mut HeadlessAppContext, database: &Path| {
        let (window, workspace) = open_team(cx, database)?;
        Ok((window, Some(workspace)))
    };
    vec![
        Shot {
            name: "table",
            open: workspace,
            steps: vec![Open("users"), Wait(100)],
        },
        Shot {
            name: "query",
            open: workspace,
            steps: vec![
                Type(
                    "SELECT u.country, count(*) AS orders, round(sum(o.total), 2) AS revenue, \
                     round(avg(o.total), 2) AS average FROM orders o JOIN users u ON u.id = o.user_id \
                     WHERE o.status = 'delivered' GROUP BY u.country ORDER BY revenue DESC",
                ),
                Key("escape"),
                Key("secondary-alt-l"),
                Key("secondary-enter"),
                Wait(200),
            ],
        },
        Shot {
            name: "diagram",
            open: workspace,
            steps: vec![Key("secondary-shift-d"), Wait(300)],
        },
        Shot {
            name: "connections",
            open: |cx, _| home(cx),
            steps: vec![],
        },
    ]
}

/// Renders every shot in the dark theme, then exits.
pub fn run() -> Result {
    let dir = tempfile::tempdir()?;
    let database = dir.path().join("shop.db");
    seed(&database)?;
    grow(&database)?;
    let out = target_dir().join("screenshots");
    std::fs::create_dir_all(&out)?;
    let mut cx = headless();
    for shot in shots() {
        reset(&mut cx, Appearance::Dark)?;
        let (window, workspace) = (shot.open)(&mut cx, &database)?;
        for step in &shot.steps {
            play(&mut cx, window, workspace.as_ref(), step)?;
            repaint(&mut cx, window)?;
        }
        let path = out.join(format!("{}-dark.png", shot.name));
        cx.capture_screenshot(window)?.save(&path)?;
        println!("{}", path.display());
        cx.update_window(window, |_, window, _| window.remove_window())?;
    }
    Ok(())
}

const FIRST: &str = "('Ava'),('Liam'),('Mia'),('Noah'),('Emma'),('Lucas'),('Sofia'),('Mateo'),\
    ('Yuki'),('Haruto'),('Amara'),('Kwame'),('Lea'),('Jonas'),('Ines'),('Rafael'),('Priya'),\
    ('Arjun'),('Chloe'),('Omar'),('Nora'),('Elias'),('Zara'),('Diego'),('Hana'),('Felix'),\
    ('Maya'),('Ivan'),('Laila'),('Tomas'),('Aiko'),('Samuel')";
const LAST: &str = "('Martin'),('Garcia'),('Muller'),('Rossi'),('Tanaka'),('Silva'),('Novak'),\
    ('Kowalski'),('Dubois'),('Jensen'),('Okafor'),('Haddad'),('Larsen'),('Moreau'),('Costa'),\
    ('Ivanova'),('Sato'),('Nguyen'),('Fischer'),('Ricci'),('Lopez'),('Berg'),('Kim'),('Patel'),\
    ('Mensah'),('Weber'),('Romero'),('Lindqvist'),('Hoang'),('Petrov'),('Alves'),('Wright')";
const CITIES: &str = "('Austin','United States',9,1.25),('Seattle','United States',8,1.3),\
    ('Berlin','Germany',8,1.1),('Munich','Germany',5,1.2),('Paris','France',7,1.05),\
    ('Lyon','France',3,0.95),('Tokyo','Japan',7,1.15),('Osaka','Japan',3,1.05),\
    ('Toronto','Canada',6,1.1),('Sao Paulo','Brazil',6,0.7),('Madrid','Spain',5,0.85),\
    ('Milan','Italy',4,0.9),('Rome','Italy',3,0.85),('Stockholm','Sweden',4,1.2),\
    ('Oslo','Norway',3,1.35),('Seoul','South Korea',5,1.0),('Lisbon','Portugal',3,0.8),\
    ('Jakarta','Indonesia',4,0.55),('Lagos','Nigeria',3,0.5),('Lima','Peru',3,0.6)";

/// Grows the sample database into a shop with a working amount of data.
pub(super) fn grow(database: &Path) -> Result {
    let profile = ConnectionProfile {
        host: database.to_string_lossy().into_owned(),
        ..profile("grow", "grow", Engine::Sqlite, "")
    };
    let driver = kagi_drivers::driver_for(Engine::Sqlite).ok_or("no SQLite driver")?;
    let mut session = driver.connect(&profile, None)?;
    let statements = people().into_iter().chain(catalog()).chain(orders());
    for sql in statements {
        session
            .execute(&QueryRequest {
                text: sql.clone(),
                row_limit: None,
            })
            .map_err(|error| format!("{error}: {sql}"))?;
    }
    Ok(())
}

fn people() -> Vec<String> {
    vec![
        // What the diagram would show twice, or nobody would ship.
        "DROP TABLE wishlist_wares".to_owned(),
        "DROP TABLE wares".to_owned(),
        "DROP TABLE world_events".to_owned(),
        "DROP VIEW paris".to_owned(),
        "CREATE TABLE first_names (n TEXT)".into(),
        format!("INSERT INTO first_names VALUES {FIRST}"),
        "CREATE TABLE last_names (n TEXT)".into(),
        format!("INSERT INTO last_names VALUES {LAST}"),
        "CREATE TABLE places (city TEXT, country TEXT, share INTEGER, factor REAL)".into(),
        format!("INSERT INTO places VALUES {CITIES}"),
        // Each city takes ids from its share of every hundred.
        "ALTER TABLE places ADD COLUMN upto INTEGER".into(),
        "UPDATE places SET upto = (SELECT sum(share) FROM places p WHERE p.rowid <= places.rowid)".into(),
        "ALTER TABLE users ADD COLUMN email TEXT".into(),
        "ALTER TABLE users ADD COLUMN country TEXT".into(),
        "ALTER TABLE users ADD COLUMN plan TEXT".into(),
        "ALTER TABLE users ADD COLUMN signed_up TEXT".into(),
        "ALTER TABLE users ADD COLUMN lifetime_value REAL".into(),
        "INSERT INTO users (name) WITH RECURSIVE n(i) AS (SELECT 1501 UNION ALL SELECT i + 1 FROM n \
         WHERE i < 24000) SELECT '' FROM n"
            .into(),
        "UPDATE users SET \
           name = (SELECT n FROM first_names WHERE rowid = users.id * 7 % 32 + 1) || ' ' || \
                  (SELECT n FROM last_names WHERE rowid = users.id * 13 % 32 + 1), \
           city = (SELECT city FROM places WHERE upto > users.id * 37 % 100 ORDER BY upto LIMIT 1), \
           country = (SELECT country FROM places WHERE upto > users.id * 37 % 100 ORDER BY upto LIMIT 1), \
           plan = CASE users.id % 7 WHEN 0 THEN 'business' WHEN 1 THEN 'pro' WHEN 2 THEN 'pro' \
                  ELSE 'free' END, \
           signed_up = date('2022-01-01', '+' || (users.id * 37 % 1360) || ' days'), \
           lifetime_value = round((users.id * 7919 % 250000) / 100.0, 2), \
           note = CASE WHEN users.id = 1 THEN note WHEN users.id % 11 = 0 THEN 'Prefers invoices by email' \
                  WHEN users.id % 17 = 0 THEN 'VIP: priority shipping' ELSE NULL END"
            .into(),
        "UPDATE users SET email = lower(replace(name, ' ', '.')) || id || '@' || \
         CASE id % 4 WHEN 0 THEN 'gmail.com' WHEN 1 THEN 'outlook.com' WHEN 2 THEN 'proton.me' \
         ELSE 'icloud.com' END"
            .into(),
        "DROP TABLE first_names".into(),
        "DROP TABLE last_names".into(),
    ]
}

fn catalog() -> Vec<String> {
    vec![
        "CREATE TABLE categories (id INTEGER PRIMARY KEY, name TEXT NOT NULL)".into(),
        "INSERT INTO categories (name) VALUES ('Coffee'),('Tea'),('Kitchen'),('Books'),('Audio'),\
         ('Outdoor'),('Stationery'),('Garden')"
            .into(),
        "CREATE TABLE products (id INTEGER PRIMARY KEY, name TEXT NOT NULL, \
         category_id INTEGER NOT NULL REFERENCES categories (id), \
         vendor_id INTEGER REFERENCES vendors (id), price REAL NOT NULL, stock INTEGER NOT NULL)"
            .into(),
        "INSERT INTO vendors (name) VALUES ('Northwind'),('Blue Harbor'),('Kumo Goods'),('Atlas & Co')"
            .into(),
        "INSERT INTO products (name, category_id, vendor_id, price, stock) WITH RECURSIVE n(i) AS \
         (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 400) SELECT \
         CASE i % 8 WHEN 0 THEN 'Roast' WHEN 1 THEN 'Sencha' WHEN 2 THEN 'Kettle' WHEN 3 THEN 'Notebook' \
         WHEN 4 THEN 'Headphones' WHEN 5 THEN 'Tent' WHEN 6 THEN 'Pen set' ELSE 'Planter' END || ' ' || i, \
         i % 8 + 1, i % 4 + 1, round(4 + (i * 131 % 19000) / 100.0, 2), i * 17 % 900 FROM n"
            .into(),
    ]
}

fn orders() -> Vec<String> {
    vec![
        "ALTER TABLE orders ADD COLUMN status TEXT".into(),
        "INSERT INTO orders (user_id, total, placed) WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL \
         SELECT i + 1 FROM n WHERE i < 90000) SELECT (i * 7919 % 24000) * (i * 104729 % 24000) / 24000 + 1, \
         round(6 + (i * 4231 % 42000) / 100.0, 2), date('2024-01-01', '+' || (i * 13 % 660) || ' days') FROM n"
            .into(),
        // Customers spend more in some places than others.
        "UPDATE orders SET total = round(total * (SELECT p.factor FROM users u JOIN places p \
         ON p.city = u.city WHERE u.id = orders.user_id), 2) WHERE id > 3"
            .into(),
        "DROP TABLE places".into(),
        "UPDATE orders SET status = CASE id % 20 WHEN 0 THEN 'refunded' WHEN 1 THEN 'cancelled' \
         WHEN 2 THEN 'pending' WHEN 3 THEN 'shipped' WHEN 4 THEN 'shipped' ELSE 'delivered' END"
            .into(),
        "CREATE TABLE order_items (order_id INTEGER NOT NULL REFERENCES orders (id) ON DELETE CASCADE, \
         product_id INTEGER NOT NULL REFERENCES products (id), quantity INTEGER NOT NULL, \
         unit_price REAL NOT NULL, PRIMARY KEY (order_id, product_id))"
            .into(),
        "INSERT OR IGNORE INTO order_items SELECT o.id, (o.id * k.k * 37) % 400 + 1, o.id * k.k % 3 + 1, \
         p.price FROM orders o JOIN (SELECT 1 AS k UNION ALL SELECT 2) k \
         JOIN products p ON p.id = (o.id * k.k * 37) % 400 + 1"
            .into(),
        "CREATE TABLE payments (id INTEGER PRIMARY KEY, \
         order_id INTEGER NOT NULL REFERENCES orders (id) ON DELETE CASCADE, method TEXT, amount REAL, paid_at TEXT)"
            .into(),
        "INSERT INTO payments (order_id, method, amount, paid_at) SELECT id, \
         CASE id % 4 WHEN 0 THEN 'card' WHEN 1 THEN 'paypal' WHEN 2 THEN 'card' ELSE 'bank transfer' END, \
         total, placed FROM orders WHERE status <> 'cancelled'"
            .into(),
        "CREATE TABLE shipments (id INTEGER PRIMARY KEY, \
         order_id INTEGER NOT NULL REFERENCES orders (id) ON DELETE CASCADE, \
         warehouse_id INTEGER REFERENCES warehouses (id), carrier TEXT, shipped_at TEXT, delivered_at TEXT)"
            .into(),
        "INSERT INTO warehouses (city, vendor_id) VALUES ('Rotterdam', 1), ('Leipzig', 2), ('Osaka', 3)"
            .into(),
        "INSERT INTO shipments (order_id, warehouse_id, carrier, shipped_at, delivered_at) SELECT id, \
         id % 3 + 1, CASE id % 3 WHEN 0 THEN 'DHL' WHEN 1 THEN 'UPS' ELSE 'PostNL' END, \
         date(placed, '+1 day'), CASE status WHEN 'delivered' THEN date(placed, '+4 days') END \
         FROM orders WHERE status IN ('shipped', 'delivered')"
            .into(),
        "CREATE TABLE reviews (id INTEGER PRIMARY KEY, \
         product_id INTEGER NOT NULL REFERENCES products (id), \
         user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE, rating INTEGER NOT NULL, body TEXT)"
            .into(),
        "INSERT INTO reviews (product_id, user_id, rating, body) WITH RECURSIVE n(i) AS (SELECT 1 \
         UNION ALL SELECT i + 1 FROM n WHERE i < 12000) SELECT i * 29 % 400 + 1, i * 7 % 24000 + 1, \
         i % 5 + 1, CASE i % 5 WHEN 4 THEN 'Exactly as described.' WHEN 3 THEN 'Good value.' \
         WHEN 0 THEN 'Arrived late.' END FROM n"
            .into(),
        "INSERT INTO wishlists (user_id, name) SELECT id, 'Gifts' FROM users WHERE id % 9 = 0".into(),
        "CREATE INDEX orders_user ON orders (user_id)".into(),
        "CREATE INDEX orders_placed ON orders (placed)".into(),
        "ANALYZE".into(),
    ]
}

/// A saved connection with nothing but its id, name, engine and host set.
pub(super) fn profile(id: &str, name: &str, engine: Engine, host: &str) -> ConnectionProfile {
    ConnectionProfile {
        group: None,
        id: ConnectionId(id.into()),
        name: name.into(),
        engine,
        host: host.into(),
        port: None,
        database: None,
        username: None,
        password: None,
        color: None,
        srv: false,
        ssh: None,
        tls: kagi_core::TlsOptions::default(),
        safe_mode: kagi_core::SafeMode::Off,
        commit: kagi_core::CommitMode::Auto,
        via: None,
        database_type: None,
        object_store: None,
        mqtt: None,
        nats: None,
        kafka: None,
    }
}

/// A saved connection's group, name, engine, host, port and database.
type Saved = (
    Option<&'static str>,
    &'static str,
    Engine,
    &'static str,
    Option<u16>,
    Option<&'static str>,
);

const TEAM: [Saved; 19] = [
    (
        Some("Production"),
        "shop",
        Engine::Postgres,
        "db.shop.internal",
        Some(5432),
        Some("shop"),
    ),
    (
        Some("Production"),
        "auth",
        Engine::Postgres,
        "auth.internal",
        Some(5432),
        Some("auth"),
    ),
    (
        Some("Production"),
        "billing",
        Engine::Mysql,
        "billing.internal",
        Some(3306),
        Some("billing"),
    ),
    (
        Some("Production"),
        "billing replica",
        Engine::Mysql,
        "billing-ro.internal",
        Some(3306),
        Some("billing"),
    ),
    (
        Some("Production"),
        "ledger",
        Engine::Postgres,
        "ledger.internal",
        Some(26257),
        Some("ledger"),
    ),
    (
        Some("Production"),
        "events",
        Engine::Mongo,
        "mongo.internal",
        Some(27017),
        Some("events"),
    ),
    (
        Some("Production"),
        "sessions",
        Engine::Redis,
        "cache.internal",
        Some(6379),
        Some("0"),
    ),
    (
        Some("Reporting"),
        "warehouse",
        Engine::Clickhouse,
        "ch.internal",
        Some(8123),
        Some("analytics"),
    ),
    (
        Some("Reporting"),
        "metrics",
        Engine::Clickhouse,
        "ch-metrics.internal",
        Some(8123),
        Some("metrics"),
    ),
    (
        Some("Reporting"),
        "reports",
        Engine::Sqlserver,
        "reports.internal",
        Some(1433),
        Some("reports"),
    ),
    (
        Some("Reporting"),
        "exports",
        Engine::S3,
        "https://s3.eu-west-1.amazonaws.com",
        None,
        None,
    ),
    (
        Some("Staging"),
        "shop staging",
        Engine::Postgres,
        "staging.internal",
        Some(5432),
        Some("shop"),
    ),
    (
        Some("Staging"),
        "cms",
        Engine::Mariadb,
        "staging.internal",
        Some(3306),
        Some("cms"),
    ),
    (
        Some("Staging"),
        "events staging",
        Engine::Mongo,
        "staging.internal",
        Some(27017),
        Some("events"),
    ),
    (
        Some("Staging"),
        "cache staging",
        Engine::Redis,
        "staging.internal",
        Some(6379),
        Some("0"),
    ),
    (
        None,
        "shop (local)",
        Engine::Postgres,
        "localhost",
        Some(5432),
        Some("shop"),
    ),
    (
        None,
        "notes.db",
        Engine::Sqlite,
        "~/Documents/notes.db",
        None,
        None,
    ),
    (
        None,
        "taxi trips",
        Engine::Duckdb,
        "~/data/trips.duckdb",
        None,
        None,
    ),
    (
        None,
        "media",
        Engine::S3,
        "http://localhost:9000",
        None,
        None,
    ),
];

fn team() -> Vec<ConnectionProfile> {
    (1..)
        .zip(TEAM)
        .map(|(id, (group, name, engine, host, port, database))| {
            let color = match group {
                Some("Production") => Some(ConnectionColor::Red),
                Some("Staging") => Some(ConnectionColor::Yellow),
                None if host == "localhost" => Some(ConnectionColor::Green),
                _ => None,
            };
            ConnectionProfile {
                group: group.map(Into::into),
                port,
                database: database.map(Into::into),
                username: port.map(|_| "app".into()),
                color,
                safe_mode: if group == Some("Production") {
                    kagi_core::SafeMode::Ask
                } else {
                    kagi_core::SafeMode::Off
                },
                database_type: (name == "ledger").then(|| "CockroachDB".into()),
                ..profile(&id.to_string(), name, engine, host)
            }
        })
        .collect()
}

fn open_team(
    cx: &mut HeadlessAppContext,
    database: &Path,
) -> Result<(AnyWindowHandle, Entity<Workspace>)> {
    let driver = kagi_drivers::driver_for(Engine::Sqlite).ok_or("no SQLite driver")?;
    let saved = team();
    let mut connected = Vec::new();
    for profile in &saved {
        let mut session = driver.connect(
            &ConnectionProfile {
                engine: Engine::Sqlite,
                host: database.to_string_lossy().into_owned(),
                ..profile.clone()
            },
            None,
        )?;
        let catalog = session.catalog()?;
        connected.push((profile.clone(), LiveSession::new(session), catalog, None));
    }
    let front = saved.first().ok_or("no connections")?.id.clone();
    open_workspace(cx, saved, connected, &front, true)
}

fn home(cx: &mut HeadlessAppContext) -> Result<Opened> {
    let saved = team();
    let mut session = kagi_core::LastSession::default();
    let now = crate::state::last_session::now();
    for (hours, profile) in (1..).zip(&saved) {
        session.opened(&profile.id, now - hours * 3 * 3600);
    }
    cx.update(|cx| crate::state::last_session::init_in_memory(session, cx));
    let window = open_home(cx, saved, false)?;
    Ok((window, None))
}
