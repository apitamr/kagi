//! Sample connections for demo mode (`KAGI_DEMO`, `make dev DEMO=1`).

use kagi_core::{ConnectionColor, ConnectionId, ConnectionProfile, Engine, Error, QueryRequest};

/// Shapes as PostGIS shows them, for the demo's `places.db` and the snapshots' seed.
pub const WORLD_ZONES: [&str; 2] = [
    "CREATE TABLE world_zones (id INTEGER PRIMARY KEY, name TEXT, area geometry)",
    "INSERT INTO world_zones (name, area) VALUES \
     ('Central, its route and stops', 'SRID=4326;GEOMETRYCOLLECTION(\
     POLYGON((106.80 -6.21,106.84 -6.21,106.84 -6.16,106.80 -6.16,106.80 -6.21),\
     (106.815 -6.19,106.825 -6.19,106.825 -6.18,106.815 -6.19)),\
     LINESTRING(106.8020 -6.2070,106.8227 -6.2008,106.8230 -6.1950,106.8272 -6.1754,106.8200 -6.1660),\
     POINT(106.8227 -6.2008),POINT(106.8230 -6.1950),POINT(106.8272 -6.1754))'), \
     ('Monas', 'SRID=4326;POINT(106.8272 -6.1754)'), \
     ('South', 'SRID=4326;POLYGON((106.78 -6.26,106.82 -6.26,106.82 -6.21,106.78 -6.21,106.78 -6.26))'), \
     ('Route 1', 'SRID=4326;LINESTRING(106.7990 -6.2440,106.8020 -6.2270,106.8227 -6.2008,106.8230 -6.1950,106.8272 -6.1754,106.8200 -6.1660,106.8135 -6.1376)'), \
     ('Blok M', 'SRID=4326;POINT(106.7990 -6.2440)'), \
     ('Kota', 'SRID=4326;POINT(106.8135 -6.1376)'), \
     ('Not placed yet', 'POINT EMPTY')",
];

/// Whether the app was started in demo mode.
pub fn enabled() -> bool {
    std::env::var_os("KAGI_DEMO").is_some()
}

fn profile(
    id: &str,
    name: &str,
    engine: Engine,
    host: &str,
    database: Option<&str>,
) -> ConnectionProfile {
    ConnectionProfile {
        group: None,
        id: ConnectionId(id.into()),
        name: name.into(),
        engine,
        host: host.into(),
        port: None,
        database: database.map(Into::into),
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

/// Made-up profiles of several engines; they don't connect (see [`places`]).
pub fn connections() -> Vec<ConnectionProfile> {
    vec![
        profile(
            "1",
            "orders (local)",
            Engine::Postgres,
            "localhost",
            Some("orders"),
        ),
        ConnectionProfile {
            color: Some(ConnectionColor::Red),
            safe_mode: kagi_core::SafeMode::Ask,
            ..profile(
                "2",
                "analytics production",
                Engine::Postgres,
                "10.0.4.12",
                Some("analytics"),
            )
        },
        profile(
            "3",
            "notes.db",
            Engine::Sqlite,
            "~/Documents/notes.db",
            None,
        ),
        ConnectionProfile {
            color: Some(ConnectionColor::Green),
            ..profile("4", "session cache", Engine::Redis, "localhost", Some("0"))
        },
        profile(
            "5",
            "events",
            Engine::Mongo,
            "mongo.internal",
            Some("events"),
        ),
    ]
}

/// A demo connection that really opens: a SQLite file written afresh at each start.
pub fn places() -> Result<ConnectionProfile, Error> {
    let path = std::env::temp_dir().join("kagi-demo-places.db");
    // A journal left by a run that crashed would roll back into the new file.
    std::fs::remove_file(path.with_extension("db-journal")).ok();
    std::fs::write(&path, b"").map_err(|error| Error::Storage(error.to_string()))?;
    let places = ConnectionProfile {
        color: Some(ConnectionColor::Blue),
        ..profile(
            "places",
            "places.db",
            Engine::Sqlite,
            &path.to_string_lossy(),
            None,
        )
    };
    let driver =
        kagi_drivers::driver_for(Engine::Sqlite).ok_or(Error::Unsupported(Engine::Sqlite))?;
    let mut session = driver.connect(&places, None)?;
    for sql in WORLD_ZONES {
        session.execute(&QueryRequest {
            text: sql.into(),
            row_limit: None,
        })?;
    }
    Ok(places)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_opens_with_its_shapes() {
        let places = places().expect("places.db");
        let driver = kagi_drivers::driver_for(Engine::Sqlite).expect("SQLite");
        let mut session = driver.connect(&places, None).expect("opens");
        let rows = session
            .execute(&QueryRequest {
                text: "SELECT count(*) FROM world_zones".into(),
                row_limit: None,
            })
            .expect("counted");
        assert_eq!(rows.rows[0][0], kagi_core::Value::Int(7));
        assert!(super::places().is_ok(), "written again over the last run's");
    }
}
