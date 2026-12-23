use super::*;
use crate::{SafeMode, TlsOptions};

fn names(import: &ConnectionImport) -> Vec<&str> {
    import.connections.iter().map(|c| c.name.as_str()).collect()
}

const TABLEPLUS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
  <dict>
    <key>ConnectionName</key><string>shop</string>
    <key>Driver</key><string>PostgreSQL</string>
    <key>DatabaseHost</key><string>db.internal</string>
    <key>DatabasePort</key><string>6543</string>
    <key>DatabaseUser</key><string>app</string>
    <key>DatabaseName</key><string>shop</string>
    <key>isOverSSH</key><true/>
    <key>ServerAddress</key><string>bastion</string>
    <key>ServerPort</key><string>2222</string>
    <key>ServerUser</key><string>ops</string>
    <key>isUsePrivateKey</key><true/>
    <key>ServerPrivateKeyName</key><string>id_ed25519</string>
    <key>tLSMode</key><integer>2</integer>
  </dict>
  <dict>
    <key>ConnectionName</key><string>local</string>
    <key>Driver</key><string>MySQL</string>
    <key>DatabaseHost</key><string>127.0.0.1</string>
    <key>DatabasePort</key><string></string>
    <key>DatabaseUser</key><string>root</string>
    <key>isUseSocket</key><true/>
    <key>DatabaseSocket</key><string>/tmp/mysql.sock</string>
  </dict>
  <dict>
    <key>ConnectionName</key><string>notes</string>
    <key>Driver</key><string>SQLite</string>
    <key>DatabasePath</key><string>/data/notes.db</string>
  </dict>
  <dict>
    <key>ConnectionName</key><string>warehouse</string>
    <key>Driver</key><string>Snowflake</string>
  </dict>
  <dict>
    <key>ConnectionName</key><string>no host</string>
    <key>Driver</key><string>Redis</string>
  </dict>
</array>
</plist>"#;

#[test]
fn tableplus_connections_come_with_their_ssh_and_sockets() {
    let import = read_connections(TABLEPLUS.as_bytes()).unwrap();
    assert_eq!(import.source, ImportSource::TablePlus);
    assert_eq!(names(&import), ["shop", "local", "notes"]);
    let shop = &import.connections[0];
    assert_eq!(
        (
            shop.engine,
            shop.host.as_str(),
            shop.port,
            shop.username.as_deref()
        ),
        (Engine::Postgres, "db.internal", Some(6543), Some("app"))
    );
    let ssh = shop.ssh.as_ref().unwrap();
    assert_eq!(
        (
            ssh.host.as_str(),
            ssh.port,
            ssh.user.as_deref(),
            ssh.key_file.as_deref()
        ),
        (
            "bastion",
            Some(2222),
            Some("ops"),
            Some("~/.ssh/id_ed25519")
        )
    );
    assert_eq!(
        shop.id,
        ConnectionId(String::new()),
        "an id is given on saving"
    );
    let local = &import.connections[1];
    assert_eq!(
        (local.host.as_str(), local.port),
        ("/tmp/mysql.sock", Some(3306))
    );
    assert_eq!(import.connections[2].host, "/data/notes.db");
    assert_eq!(
        import.skipped,
        [
            ImportNote {
                name: "warehouse".into(),
                text: "Snowflake connections aren't supported yet".into()
            },
            ImportNote {
                name: "no host".into(),
                text: "Enter a host".into()
            }
        ]
    );
}

#[test]
fn a_binary_property_list_reads_the_same() {
    let value: plist::Value = plist::from_bytes(TABLEPLUS.as_bytes()).unwrap();
    let mut binary = Vec::new();
    value.to_writer_binary(&mut binary).unwrap();
    assert_eq!(
        names(&read_connections(&binary).unwrap()),
        ["shop", "local", "notes"]
    );
}

const DBEAVER: &str = r#"{
  "folders": {"Prod": {}},
  "connections": {
    "postgres-jdbc-1": {
      "provider": "postgresql", "driver": "postgres-jdbc", "name": "orders", "folder": "Prod",
      "configuration": {
        "host": "pg.example.com", "port": "5433", "database": "orders",
        "url": "jdbc:postgresql://pg.example.com:5433/orders", "user": "app",
        "handlers": {"ssh_tunnel": {"enabled": true, "properties": {"host": "jump", "port": 22, "keyPath": "/k/id"}}}
      }
    },
    "mariadb-1": {
      "provider": "mysql", "driver": "mariaDB", "name": "legacy",
      "configuration": {"host": "maria", "port": "3306", "url": "jdbc:mariadb://maria:3306/"}
    },
    "sqlite-1": {
      "provider": "generic", "driver": "sqlite_jdbc", "name": "cache",
      "configuration": {"url": "jdbc:sqlite:/tmp/cache.db"}
    },
    "oracle-1": {"provider": "oracle", "driver": "oracle_thin", "name": "erp", "configuration": {}}
  }
}"#;

#[test]
fn dbeaver_connections_fill_a_missing_user_and_say_so() {
    let import = read_connections(DBEAVER.as_bytes()).unwrap();
    assert_eq!(import.source, ImportSource::Dbeaver);
    assert_eq!(names(&import), ["orders", "legacy", "cache"]);
    let orders = &import.connections[0];
    assert_eq!(
        (
            orders.port,
            orders.group.as_deref(),
            orders.database.as_deref()
        ),
        (Some(5433), Some("Prod"), Some("orders"))
    );
    let ssh = orders.ssh.as_ref().unwrap();
    assert_eq!((ssh.host.as_str(), ssh.port), ("jump", Some(22)));
    let legacy = &import.connections[1];
    assert_eq!(
        (legacy.engine, legacy.username.as_deref()),
        (Engine::Mariadb, Some("root"))
    );
    assert_eq!(import.notes.len(), 1);
    assert!(
        import.notes[0].text.contains("set to root"),
        "{:?}",
        import.notes
    );
    assert_eq!(import.connections[2].host, "/tmp/cache.db");
    assert_eq!(import.skipped[0].name, "erp");
}

#[test]
fn urls_on_one_host_are_named_by_database_and_engine() {
    let text = "mysql://root@127.0.0.1:3306/shop\nmariadb://root@127.0.0.1:3307/shop\n\
                clickhouse://127.0.0.1:8123\ncockroachdb://root@127.0.0.1/shop\n\
                sqlite:///tmp/a.db\n";
    let import = read_connections(text.as_bytes()).unwrap();
    assert_eq!(
        names(&import),
        [
            "shop \u{b7} MySQL",
            "shop \u{b7} MariaDB",
            "127.0.0.1 \u{b7} ClickHouse",
            "shop \u{b7} CockroachDB",
            "a.db",
        ]
    );
}

#[test]
fn a_url_list_names_each_bad_line() {
    let text = "# staging\npostgres://app@db:5432/shop\n\nredis://cache:6379/0\nftp://nope\n";
    let import = read_connections(text.as_bytes()).unwrap();
    assert_eq!(import.source, ImportSource::Urls);
    assert_eq!(
        names(&import),
        ["shop \u{b7} PostgreSQL", "cache \u{b7} Redis"]
    );
    assert_eq!(import.skipped.len(), 1);
    assert_eq!(import.skipped[0].name, "Line 5");
    assert!(read_connections(b"\n# nothing\n").is_err());
    assert!(read_connections(&[0xff, 0xfe, 0x00]).is_err());
}

fn saved(name: &str, host: &str) -> ConnectionProfile {
    ConnectionProfile {
        id: ConnectionId(format!("id-{name}")),
        name: name.into(),
        engine: Engine::Postgres,
        host: host.into(),
        port: Some(5432),
        database: None,
        username: Some("app".into()),
        password: Some(crate::SecretRef("kagi/id".into())),
        color: None,
        safe_mode: SafeMode::Off,
        commit: crate::CommitMode::Auto,
        group: Some("Prod".into()),
        srv: false,
        ssh: None,
        tls: TlsOptions::default(),
        via: None,
        database_type: None,
        object_store: None,
        mqtt: None,
        nats: None,
        kafka: None,
    }
}

#[test]
fn an_export_leaves_passwords_out_and_reads_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("connections.toml");
    let keyed = crate::ConnectionProfile {
        kafka: Some(crate::KafkaOptions {
            schema_registry: Some("https://psrc.example".into()),
            registry_user: Some("SRKEY".into()),
            registry_secret: Some(crate::SecretRef("k:registry".into())),
        }),
        ..saved("stream", "db")
    };
    export_connections(&path, &[saved("shop", "db"), keyed]).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("keychain_entry"));
    assert!(
        String::from_utf8_lossy(&bytes).contains("SRKEY"),
        "the key itself stays"
    );
    let import = read_connections(&bytes).unwrap();
    assert_eq!(import.source, ImportSource::Kagi);
    let shop = &import.connections[0];
    assert_eq!(
        (shop.name.as_str(), shop.group.as_deref()),
        ("shop", Some("Prod"))
    );
    assert_eq!(
        (shop.password.clone(), shop.id.clone()),
        (None, ConnectionId(String::new()))
    );
}

#[test]
fn places_already_saved_or_repeated_are_left_out() {
    let text = "postgres://app@db:5432\npostgres://app@db:5432\npostgres://app@other:5432\n";
    let import = read_connections(text.as_bytes())
        .unwrap()
        .without_saved(&[saved("shop", "other")]);
    assert_eq!(names(&import), ["db \u{b7} PostgreSQL"]);
    let reasons: Vec<&str> = import.skipped.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        reasons,
        [
            "already saved as db \u{b7} PostgreSQL",
            "already saved as shop"
        ]
    );

    let tunnel = |user: &str| crate::SshTunnel {
        host: "bastion".into(),
        port: None,
        user: Some(user.into()),
        key_file: None,
        jump: None,
    };
    let through = |user: &str| ConnectionProfile {
        ssh: Some(tunnel(user)),
        ..saved(user, "db")
    };
    let import = ConnectionImport {
        connections: vec![through("dba")],
        ..ConnectionImport::new(ImportSource::Urls)
    }
    .without_saved(&[through("ops")]);
    assert_eq!(names(&import), ["dba"]);
}

#[test]
fn a_host_name_never_picks_the_engine() {
    let text = r#"{"connections": {
      "o": {"provider": "oracle", "driver": "oracle_thin", "name": "erp",
        "configuration": {"host": "redis-mirror", "url": "jdbc:oracle:thin:@//redis-mirror:1521/ORCL"}},
      "p": {"provider": "postgresql", "driver": "postgres-jdbc", "name": "broken",
        "configuration": {"port": "5432"}}
    }}"#;
    let import = read_connections(text.as_bytes()).unwrap();
    assert_eq!(names(&import), Vec::<&str>::new());
    let skipped: Vec<&str> = import.skipped.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(skipped, ["erp", "broken"]);
    assert_eq!(import.notes, [], "no note for one left out");
}

#[test]
fn tableplus_ports_may_be_numbers() {
    let text = TABLEPLUS
        .replace("<string>6543</string>", "<integer>6543</integer>")
        .replace("<string>2222</string>", "<integer>2222</integer>");
    let import = read_connections(text.as_bytes()).unwrap();
    let shop = &import.connections[0];
    assert_eq!(
        (shop.port, shop.ssh.as_ref().and_then(|s| s.port)),
        (Some(6543), Some(2222))
    );
}

#[test]
fn the_sandbox_s_connections_import_with_their_names_and_types() {
    let text = include_str!("../../../../../scripts/sandbox/connections.toml")
        .replace("@SANDBOX@", "/tmp/sandbox");
    let import = read_connections(text.as_bytes()).unwrap();
    assert_eq!(import.source, ImportSource::Kagi);
    assert!(import.skipped.is_empty(), "{:?}", import.skipped);
    let labels: Vec<(&str, &str)> = import
        .connections
        .iter()
        .map(|p| (p.name.as_str(), p.type_label()))
        .collect();
    for expected in [
        ("CockroachDB 25.2", "CockroachDB"),
        ("SQLite", "SQLite"),
        ("MinIO", "MinIO"),
    ] {
        assert!(labels.contains(&expected), "{labels:?}");
    }
    let minio = import
        .connections
        .iter()
        .find(|p| p.name == "MinIO")
        .unwrap();
    assert!(minio.object_store.as_ref().is_some_and(|s| s.path_style));
    assert!(
        import
            .connections
            .iter()
            .all(|p| p.group.as_deref() == Some("Sandbox"))
    );
    let all = import.connections.len();
    assert_eq!(
        import.without_saved(&[]).connections.len(),
        all,
        "no two are the same place"
    );
}

#[test]
fn libsql_connections_import_with_their_address() {
    let tableplus = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><array>
<dict><key>ConnectionName</key><string>notes</string><key>Driver</key><string>LibSQL</string>
<key>DatabaseHost</key><string>libsql://notes-acme.turso.io</string></dict>
<dict><key>ConnectionName</key><string>dev</string><key>Driver</key><string>LibSQL</string>
<key>DatabaseHost</key><string>http://127.0.0.1:8080</string></dict>
</array></plist>"#;
    let import = read_connections(tableplus.as_bytes()).unwrap();
    let notes = &import.connections[0];
    assert_eq!(notes.engine, Engine::Turso);
    assert_eq!(
        (notes.host.as_str(), notes.port, notes.tls.mode),
        ("notes-acme.turso.io", Some(443), crate::TlsMode::VerifyFull)
    );
    let dev = &import.connections[1];
    assert_eq!(
        (dev.host.as_str(), dev.port, dev.tls.mode),
        ("127.0.0.1", Some(8080), crate::TlsMode::Disable)
    );

    let dbeaver = r#"{"connections": {"libsql-1": {
      "provider": "generic", "driver": "libsql", "name": "shop",
      "configuration": {"url": "jdbc:dbeaver:libsql:https://shop-acme.turso.io"}
    }}}"#;
    let import = read_connections(dbeaver.as_bytes()).unwrap();
    let shop = &import.connections[0];
    assert_eq!(
        (shop.engine, shop.host.as_str(), shop.port),
        (Engine::Turso, "shop-acme.turso.io", Some(443))
    );
}
