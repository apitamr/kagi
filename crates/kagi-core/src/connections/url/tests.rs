use super::*;
use crate::{ConnectionId, TlsMode};

fn parse(text: &str) -> UrlDraft {
    UrlDraft::parse(text).unwrap()
}

#[test]
fn a_duckdb_url_is_a_file_path() {
    let url = parse("duckdb:///data/shop.duckdb");
    assert_eq!(url.draft.engine, Engine::Duckdb);
    assert_eq!(url.draft.host, "/data/shop.duckdb");
    assert_eq!(url.draft.port, "");
}

#[test]
fn mysql_and_mariadb_urls_take_their_default_port() {
    let url = parse("mysql://root:pw@db.local/shop");
    assert_eq!(url.draft.engine, Engine::Mysql);
    assert_eq!(
        (url.draft.port.as_str(), url.draft.database.as_str()),
        ("3306", "shop")
    );
    assert_eq!(url.password.as_deref(), Some("pw"));
    let url = parse("MariaDB://app@h:3307");
    assert_eq!(url.draft.engine, Engine::Mariadb);
    assert_eq!(url.draft.port, "3307");
}

#[test]
fn a_full_postgres_url_fills_every_field() {
    let url = parse("postgres://app:s3cret@db.local:6543/shop?sslmode=require");
    assert_eq!(url.draft.engine, Engine::Postgres);
    assert_eq!(url.draft.host, "db.local");
    assert_eq!(url.draft.port, "6543");
    assert_eq!(url.draft.database, "shop");
    assert_eq!(url.draft.username, "app");
    assert_eq!(url.draft.name, "", "named from the host when saved");
    assert_eq!(url.password.as_deref(), Some("s3cret"));
    assert_eq!(url.draft.tls.mode, TlsMode::Require);
    assert_eq!(parse("postgresql://h/x").draft.engine, Engine::Postgres);
    assert_eq!(parse("POSTGRES://h").draft.engine, Engine::Postgres);
}

#[test]
fn missing_parts_take_defaults() {
    let url = parse("postgres://localhost");
    assert_eq!(url.draft.port, "5432");
    assert_eq!(url.draft.database, "");
    assert_eq!(url.draft.username, "");
    assert_eq!(url.password, None);
    assert_eq!(parse("postgres:///shop").draft.host, "localhost");
    assert_eq!(parse("redis://cache").draft.port, "6379");
    assert_eq!(parse("mongodb://m").draft.port, "27017");
    assert_eq!(parse("postgres://u:@h").password, None, "an empty password");
}

#[test]
fn escapes_and_odd_characters_are_decoded() {
    let url = parse("postgres://us%40er:p%3Ass%2Fw%C3%B6rd@h/my%20db");
    assert_eq!(url.draft.username, "us@er");
    assert_eq!(url.password.as_deref(), Some("p:ss/wörd"));
    assert_eq!(url.draft.database, "my db");
    assert_eq!(parse("postgres://u:a@b@h").password.as_deref(), Some("a@b"));
}

#[test]
fn ipv6_hosts_keep_their_port() {
    let url = parse("postgres://[::1]:5433/db");
    assert_eq!(url.draft.host, "::1");
    assert_eq!(url.draft.port, "5433");
    assert_eq!(parse("redis://[fe80::1]").draft.port, "6379");
}

#[test]
fn redis_and_mongo() {
    let url = parse("redis://:pw@cache:6380/2");
    assert_eq!(url.draft.engine, Engine::Redis);
    assert_eq!(url.draft.database, "2");
    assert_eq!(url.draft.username, "");
    assert_eq!(url.password.as_deref(), Some("pw"));
    let tls = parse("rediss://cache").draft;
    assert_eq!(
        (tls.engine, tls.tls.mode),
        (Engine::Redis, TlsMode::Require)
    );
    assert_eq!(parse("redis://cache").draft.tls.mode, TlsMode::Prefer);
    let url = parse("mongodb://root:pw@m:27018/app?authSource=admin");
    assert_eq!(url.draft.engine, Engine::Mongo);
    assert_eq!(url.draft.database, "app");
}

#[test]
fn sqlite_urls_are_a_file_path() {
    for (text, path) in [
        ("sqlite:///data/shop.db", "/data/shop.db"),
        ("sqlite://shop.db", "shop.db"),
        ("sqlite:shop.db", "shop.db"),
        ("sqlite:///My%20Files/a.db?mode=ro", "/My Files/a.db"),
        ("file:///tmp/x.sqlite", "/tmp/x.sqlite"),
    ] {
        let url = parse(text);
        assert_eq!(url.draft.engine, Engine::Sqlite, "{text}");
        assert_eq!(url.draft.host, path, "{text}");
        assert_eq!(url.password, None);
    }
}

#[test]
fn a_mongodb_seed_list_has_no_port() {
    let url = parse("mongodb+srv://app:s%40cret@cluster0.ab1cd.mongodb.net/shop?retryWrites=true");
    assert_eq!(url.draft.engine, Engine::Mongo);
    assert!(url.draft.srv);
    assert_eq!(url.draft.host, "cluster0.ab1cd.mongodb.net");
    assert_eq!(url.draft.port, "", "the seed list brings the ports");
    assert_eq!(url.draft.database, "shop");
    assert_eq!(url.draft.username, "app");
    assert_eq!(url.password.as_deref(), Some("s@cret"));

    let profile = url.draft.build(ConnectionId("m".into())).unwrap();
    assert!(profile.srv);
    assert_eq!(profile.port, None);
    assert_eq!(profile.effective_port(), None);
    assert_eq!(profile.address(), "cluster0.ab1cd.mongodb.net/shop");
    assert!(!parse("mongodb://m").draft.srv);
}

#[test]
fn bad_urls_say_what_is_wrong() {
    for (text, error) in [
        ("", "Start with a scheme, e.g. postgres://"),
        ("localhost", "Start with a scheme, e.g. postgres://"),
        (
            "oracle://h",
            "Use a postgres://, cockroachdb://, mysql://, mariadb://, sqlserver://, clickhouse://, trino://, presto://, elasticsearch://, opensearch://, libsql://, redis://, mongodb://, mqtt://, nats:// (or tls://), rabbitmq://, kafka://, sqlite: or duckdb: URL",
        ),
        (
            "mongodb+srv://c.example.net:27017",
            "A mongodb+srv:// URL has no port: its servers are looked up",
        ),
        (
            "postgres:h",
            "Put // after the scheme, e.g. postgres://host",
        ),
        ("postgres://h:0", "The port must be 1-65535"),
        ("postgres://h:70000", "The port must be 1-65535"),
        ("postgres://h:x", "The port must be 1-65535"),
        ("postgres://[::1", "Close the IPv6 address with ]"),
        ("postgres://[::1]5432", "Put : before the port"),
        ("mongodb://a,b/db", "Use a URL with a single host"),
        ("postgres://u%zz@h", "The URL has a broken % escape"),
        ("postgres://u%f@h", "The URL has a broken % escape"),
        ("postgres://u%+1@h", "The URL has a broken % escape"),
        ("postgres://u%ff@h", "The URL has a broken % escape"),
        (
            "sqlite://",
            "Add the database file's path, e.g. sqlite:///data/shop.db",
        ),
    ] {
        assert_eq!(UrlDraft::parse(text), Err(error), "{text}");
    }
}

fn tls(text: &str) -> TlsOptions {
    let url = parse(text);
    assert_ne!(url.tls, UrlTls::default(), "{text}");
    url.draft.tls
}

#[test]
fn postgres_urls_carry_libpq_ssl_options() {
    let options = tls("postgres://h/db?application_name=x&sslmode=verify-full\
         &sslrootcert=~/certs/ca.pem&sslcert=%2Fc%20d%2Fme.crt&sslkey=me.key");
    assert_eq!(
        options,
        TlsOptions {
            mode: TlsMode::VerifyFull,
            ca_file: Some("~/certs/ca.pem".into()),
            client_cert: Some("/c d/me.crt".into()),
            client_key: Some("me.key".into()),
        }
    );
    for (mode, expected) in [
        ("disable", TlsMode::Disable),
        ("allow", TlsMode::Prefer),
        ("prefer", TlsMode::Prefer),
        ("REQUIRE", TlsMode::Require),
        ("verify-ca", TlsMode::VerifyCa),
    ] {
        assert_eq!(tls(&format!("postgres://h?sslmode={mode}")).mode, expected);
    }
    assert_eq!(
        parse("postgres://h?sslrootcert=system").tls.ca_file,
        None,
        "the system's authorities"
    );
    assert_eq!(
        parse("postgres://h/db#sslmode=disable").draft.database,
        "db"
    );
}

#[test]
fn options_without_tls_leave_it_alone() {
    for text in [
        "postgres://h/db",
        "postgres://h/db?",
        "postgres://h/db?connect_timeout=5&&",
        "mongodb://m/app?authSource=admin&retryWrites=true",
        "redis://cache?sslmode=require",
        "postgres://h?tls=true",
    ] {
        let url = parse(text);
        assert_eq!(url.tls, UrlTls::default(), "{text}");
        assert!(url.draft.tls.is_default(), "{text}");
    }
    assert_eq!(parse("rediss://cache").tls.mode, Some(TlsMode::Require));
    assert_eq!(
        parse("postgres://h/db?application_name=100%")
            .draft
            .database,
        "db",
        "options that aren't read aren't decoded"
    );
}

#[test]
fn mysql_urls_take_every_spelling_of_ssl_mode() {
    for (query, expected) in [
        ("ssl-mode=DISABLED", TlsMode::Disable),
        ("sslMode=preferred", TlsMode::Prefer),
        ("ssl_mode=REQUIRED", TlsMode::Require),
        ("ssl-mode=VERIFY_CA", TlsMode::VerifyCa),
        ("ssl-mode=VERIFY_IDENTITY", TlsMode::VerifyFull),
        ("sslMode=verify-full", TlsMode::VerifyFull),
        ("sslMode=trust", TlsMode::Require),
        ("tls=true", TlsMode::VerifyFull),
        ("tls=skip-verify", TlsMode::Require),
        ("tls=preferred", TlsMode::Prefer),
        ("tls=false", TlsMode::Disable),
        ("useSSL=true", TlsMode::Require),
        ("ssl=false", TlsMode::Disable),
    ] {
        assert_eq!(
            tls(&format!("mysql://h/shop?{query}")).mode,
            expected,
            "{query}"
        );
    }
    let options = tls("mariadb://h?ssl-ca=ca.pem&ssl-cert=me.crt&ssl-key=me.key");
    assert_eq!(options.mode, TlsMode::Prefer);
    assert_eq!(options.ca_file.as_deref(), Some("ca.pem"));
    assert_eq!(options.client_cert.as_deref(), Some("me.crt"));
    assert_eq!(options.client_key.as_deref(), Some("me.key"));
}

#[test]
fn mongo_tls_switches_add_up_in_any_order() {
    for (query, expected) in [
        ("tls=true", TlsMode::VerifyFull),
        ("ssl=TRUE", TlsMode::VerifyFull),
        ("tls=false", TlsMode::Disable),
        ("tls=false&tlsInsecure=true", TlsMode::Disable),
        ("tlsInsecure=true&tls=true", TlsMode::Require),
        (
            "tls=true&tlsAllowInvalidCertificates=true",
            TlsMode::Require,
        ),
        ("tlsAllowInvalidHostnames=true", TlsMode::VerifyCa),
        ("tls=true&tlsInsecure=false", TlsMode::VerifyFull),
    ] {
        assert_eq!(
            tls(&format!("mongodb://m/app?{query}")).mode,
            expected,
            "{query}"
        );
    }
    let options = tls("mongodb+srv://c.example.net/?tlsCAFile=ca.pem&tlsCertificateKeyFile=me.pem");
    assert_eq!(options.mode, TlsMode::Prefer, "the seed list's default");
    assert_eq!(options.ca_file.as_deref(), Some("ca.pem"));
    assert_eq!(options.client_cert.as_deref(), Some("me.pem"));
    assert_eq!(options.client_key.as_deref(), Some("me.pem"), "one file");
}

#[test]
fn rediss_with_a_query_stays_on_tls() {
    let url = parse("rediss://cache:6380/1?protocol=3");
    assert_eq!(url.draft.tls.mode, TlsMode::Require);
    assert_eq!(url.draft.database, "1");
    assert_eq!(url.tls.mode, Some(TlsMode::Require));
}

#[test]
fn bad_tls_options_say_what_is_wrong() {
    for (text, error) in [
        (
            "postgres://h?sslmode=on",
            "Use sslmode=disable, allow, prefer, require, verify-ca or verify-full",
        ),
        (
            "mysql://h?ssl-mode=yes",
            "Use ssl-mode=disabled, preferred, required, verify_ca or verify_identity",
        ),
        (
            "mysql://h?tls=custom",
            "Use tls=true, false, skip-verify or preferred",
        ),
        (
            "mongodb://m?tls=yes",
            "Use true or false for a TLS option, e.g. tls=true",
        ),
        ("postgres://h?sslcert=%zz", "The URL has a broken % escape"),
    ] {
        assert_eq!(UrlDraft::parse(text), Err(error), "{text}");
    }
}

#[test]
fn naming_only_files_names_no_mode() {
    let url = parse("postgres://h?sslrootcert=ca.pem");
    assert_eq!(
        url.tls,
        UrlTls {
            ca_file: Some("ca.pem".into()),
            ..UrlTls::default()
        }
    );
    let form = TlsOptions {
        mode: TlsMode::VerifyFull,
        client_cert: Some("me.crt".into()),
        ..TlsOptions::default()
    };
    assert_eq!(
        url.tls.over(form.clone()),
        TlsOptions {
            ca_file: Some("ca.pem".into()),
            ..form
        },
        "the form's mode and other files stay"
    );
    assert_eq!(
        parse("mongodb://m?tlsInsecure=false").tls,
        UrlTls::default()
    );
}

#[test]
fn sockets_come_in_each_engines_spelling() {
    let libpq = parse("postgres:///shop?host=/var/run/postgresql").draft;
    assert_eq!(libpq.host, "/var/run/postgresql");
    let encoded = parse("postgresql://app@%2Ftmp:5433/shop").draft;
    assert_eq!(
        (encoded.host.as_str(), encoded.port.as_str()),
        ("/tmp", "5433")
    );
    assert_eq!(
        parse("postgres:///shop?host=db.internal").draft.host,
        "db.internal"
    );
    let mysql = parse("mysql://root@localhost/shop?socket=%2Ftmp%2Fmysql.sock&ssl-mode=disabled");
    assert_eq!(mysql.draft.host, "/tmp/mysql.sock");
    let mariadb = parse("mariadb://root@localhost/shop?socket=/tmp/mysql.sock");
    assert_eq!(mariadb.draft.host, "/tmp/mysql.sock");
    assert_eq!(
        UrlDraft::parse("mysql://root@localhost/shop?socket=mysql.sock").map(|_| ()),
        Err("Give the socket as an absolute path, e.g. /tmp/mysql.sock")
    );
    assert_eq!(
        parse("redis://cache:6379/0?socket=/tmp/redis.sock")
            .draft
            .host,
        "cache"
    );
    assert_eq!(parse("postgres:///shop?host=").draft.host, "localhost");
    let named = parse("postgres://db%2Dmain/shop").draft;
    assert_eq!(named.host, "db%2Dmain", "only a socket folder is decoded");
}

#[test]
fn clickhouse_urls_take_its_http_port_and_secure() {
    let plain = parse("clickhouse://app:secret@ch.internal/analytics");
    assert_eq!(plain.draft.engine, Engine::Clickhouse);
    assert_eq!(
        (
            plain.draft.host.as_str(),
            plain.draft.port.as_str(),
            plain.draft.database.as_str()
        ),
        ("ch.internal", "8123", "analytics")
    );
    assert_eq!(plain.password.as_deref(), Some("secret"));
    assert_eq!(
        tls("clickhouse://ch:8443?secure=true").mode,
        TlsMode::Require
    );
    assert_eq!(parse("clickhouse://ch?secure=true").draft.port, "8443");
    assert_eq!(parse("clickhouse://ch:9443?secure=1").draft.port, "9443");
}

#[test]
fn sqlserver_urls_take_encrypt_and_trust() {
    let url = parse("sqlserver://sa:Secret_1@db.internal/shop");
    assert_eq!(url.draft.engine, Engine::Sqlserver);
    assert_eq!(
        (url.draft.port.as_str(), url.draft.username.as_str()),
        ("1433", "sa")
    );
    assert_eq!(tls("mssql://sa@h?encrypt=true").mode, TlsMode::VerifyFull);
    assert_eq!(
        tls("sqlserver://sa@h?encrypt=strict&trustServerCertificate=true").mode,
        TlsMode::Require
    );
    assert_eq!(tls("sqlserver://sa@h?encrypt=false").mode, TlsMode::Disable);
}

#[test]
fn a_cockroachdb_url_is_postgres_on_cockroach_s_port() {
    let url = UrlDraft::parse("cockroachdb://root@127.0.0.1/shop").unwrap();
    assert_eq!(url.draft.engine, Engine::Postgres);
    assert_eq!(url.draft.port, "26257");
    assert_eq!(url.draft.database_type.as_deref(), Some("CockroachDB"));
    let profile = url
        .draft
        .build(crate::ConnectionId("c".into()))
        .expect("valid");
    assert_eq!(profile.type_label(), "CockroachDB");

    let other = UrlDraft::parse("cockroach://root@db:26000/shop").unwrap();
    assert_eq!(other.draft.port, "26000");
    let plain = UrlDraft::parse("postgres://app@db/shop").unwrap();
    assert_eq!(plain.draft.database_type, None);
}

#[test]
fn a_doris_url_is_mysql_on_doris_s_port() {
    let url = UrlDraft::parse("doris://root@127.0.0.1/shop").unwrap();
    assert_eq!(url.draft.engine, Engine::Mysql);
    assert_eq!(url.draft.port, "9030");
    assert_eq!(url.draft.database_type.as_deref(), Some("Apache Doris"));
}

#[test]
fn a_cratedb_url_is_postgres_marked_as_cratedb() {
    let url = UrlDraft::parse("crate://crate@127.0.0.1:5432/doc").unwrap();
    assert_eq!(url.draft.engine, Engine::Postgres);
    assert_eq!(url.draft.port, "5432");
    assert_eq!(url.draft.database_type.as_deref(), Some("CrateDB"));
    assert_eq!(
        UrlDraft::parse("cratedb://crate@db/doc")
            .unwrap()
            .draft
            .database_type
            .as_deref(),
        Some("CrateDB")
    );
}

#[test]
fn a_singlestore_url_is_mysql_marked_as_singlestore() {
    let url = UrlDraft::parse("singlestore://root:pw@127.0.0.1:3307/shop").unwrap();
    assert_eq!(url.draft.engine, Engine::Mysql);
    assert_eq!(url.draft.port, "3307");
    assert_eq!(url.draft.database_type.as_deref(), Some("SingleStore"));
    assert_eq!(
        UrlDraft::parse("singlestoredb://root@db/shop")
            .unwrap()
            .draft
            .database_type
            .as_deref(),
        Some("SingleStore")
    );
}

#[test]
fn libsql_urls_are_https_with_their_token_unless_tls_is_off() {
    let turso = parse("libsql://shop-acme.turso.io?authToken=ey.J%2Ftoken");
    assert_eq!(turso.draft.engine, Engine::Turso);
    assert_eq!(turso.draft.host, "shop-acme.turso.io");
    assert_eq!(turso.draft.port, "443");
    assert_eq!(turso.draft.tls.mode, TlsMode::VerifyFull);
    assert_eq!(turso.password.as_deref(), Some("ey.J/token"));

    let local = parse("libsql://127.0.0.1?tls=0");
    assert_eq!(local.draft.port, "8080");
    assert_eq!(local.draft.tls.mode, TlsMode::Disable);
    assert_eq!(local.password, None);
    assert_eq!(parse("libsql://127.0.0.1:9000?tls=0").draft.port, "9000");

    let https = parse("https://shop-acme.turso.io?authToken=t");
    assert_eq!(https.draft.engine, Engine::Turso);
    assert_eq!(https.draft.port, "443");
    assert_eq!(https.draft.tls.mode, TlsMode::VerifyFull);
    assert_eq!(https.password.as_deref(), Some("t"));
    assert!(UrlDraft::parse("https://example.com/db").is_err());
}

#[test]
fn trino_and_presto_urls_open_trinos_driver() {
    let trino = UrlDraft::parse("trino://ana@warehouse:8080/hive").unwrap();
    assert_eq!(trino.draft.engine, Engine::Trino);
    assert_eq!(trino.draft.database, "hive");
    assert_eq!(trino.draft.database_type, None, "Trino's own");
    let presto = UrlDraft::parse("presto://ana@warehouse/hive").unwrap();
    assert_eq!(presto.draft.engine, Engine::Trino);
    assert_eq!(presto.draft.port, "8080", "Trino's port by default");
    assert_eq!(presto.draft.database_type.as_deref(), Some("Presto"));
    let secure = UrlDraft::parse("trino://ana@warehouse/hive?SSL=true").unwrap();
    assert_eq!(secure.draft.port, "8443", "its HTTPS port");
}

#[test]
fn mqtt_urls_open_a_broker_and_mqtts_checks_its_certificate() {
    let plain = UrlDraft::parse("mqtt://ana:pw@broker.local").unwrap();
    assert_eq!(plain.draft.engine, Engine::Mqtt);
    assert_eq!(plain.draft.port, "1883");
    assert_eq!(plain.draft.username, "ana");
    assert_eq!(plain.password.as_deref(), Some("pw"));
    assert_eq!(plain.tls.mode, None);
    let secure = UrlDraft::parse("mqtts://broker.local").unwrap();
    assert_eq!(secure.tls.mode, Some(TlsMode::VerifyFull));
    assert_eq!(secure.draft.port, "8883", "its TLS port");
    for topics in [
        "mqtt://broker/sensors/#",
        "mqtt://broker/#",
        "mqtt://broker/a",
    ] {
        assert!(UrlDraft::parse(topics).is_err(), "{topics}");
    }
    assert!(UrlDraft::parse("mqtt://broker/").is_ok());
}

#[test]
fn nats_urls_open_a_server_and_tls_checks_its_certificate() {
    let plain = UrlDraft::parse("nats://ana:pw@nats.local").unwrap();
    assert_eq!(plain.draft.engine, Engine::Nats);
    assert_eq!(plain.draft.port, "4222");
    assert_eq!(plain.draft.username, "ana");
    assert_eq!(plain.password.as_deref(), Some("pw"));
    assert_eq!(plain.tls.mode, None);
    let secure = UrlDraft::parse("tls://nats.local:4443").unwrap();
    assert_eq!(secure.draft.engine, Engine::Nats);
    assert_eq!(secure.tls.mode, Some(TlsMode::VerifyFull));
    assert_eq!(secure.draft.port, "4443");
    assert!(UrlDraft::parse("nats://nats.local/orders").is_err());
}

#[test]
fn rabbitmq_urls_name_the_management_api_and_a_virtual_host() {
    let plain = UrlDraft::parse("rabbitmq://guest:guest@rabbit.local/%2F").unwrap();
    assert_eq!(plain.draft.engine, Engine::Rabbitmq);
    assert_eq!(plain.draft.port, "15672");
    assert_eq!(plain.draft.database, "/", "the default virtual host");
    let secure = UrlDraft::parse("rabbitmqs://ops@rabbit.local/staging").unwrap();
    assert_eq!(secure.tls.mode, Some(TlsMode::VerifyFull));
    assert_eq!(secure.draft.port, "15671");
    assert_eq!(secure.draft.database, "staging");
}

#[test]
fn kafka_urls_name_a_bootstrap_broker_and_tls() {
    let plain = UrlDraft::parse("kafka://ana:pw@broker.local").unwrap();
    assert_eq!(plain.draft.engine, Engine::Kafka);
    assert_eq!(plain.draft.port, "9092");
    assert_eq!(plain.draft.username, "ana");
    let secure = UrlDraft::parse("kafkas://pkc-1.confluent.cloud:9092").unwrap();
    assert_eq!(secure.tls.mode, Some(TlsMode::VerifyFull));
    let redpanda = UrlDraft::parse("redpanda://rp:19092").unwrap();
    assert_eq!(redpanda.draft.port, "19092");
    assert_eq!(redpanda.draft.database_type.as_deref(), Some("Redpanda"));
}

#[test]
fn elasticsearch_and_opensearch_urls() {
    let url =
        UrlDraft::parse("elasticsearch://elastic:secret@es.internal:9243/logs-*?ssl=true").unwrap();
    assert_eq!(url.draft.engine, Engine::Elastic);
    assert_eq!(url.draft.host, "es.internal");
    assert_eq!(url.draft.port, "9243");
    assert_eq!(url.draft.username, "elastic");
    assert_eq!(url.draft.database, "logs-*");
    assert_eq!(url.password.as_deref(), Some("secret"));
    assert_eq!(url.tls.mode, Some(crate::TlsMode::Require));
    let url = UrlDraft::parse("opensearch://localhost").unwrap();
    assert_eq!(url.draft.engine, Engine::Elastic);
    assert_eq!(url.draft.database_type.as_deref(), Some(crate::OPENSEARCH));
}

#[test]
fn an_elastic_url_may_name_the_amazon_region_it_signs_for() {
    let url =
        UrlDraft::parse("opensearch://KEY:secret@search-x.es.amazonaws.com:443?region=eu-west-1")
            .unwrap();
    assert_eq!(url.draft.region, "eu-west-1");
    let profile = url.draft.build(ConnectionId("aws".into())).unwrap();
    assert_eq!(
        profile.object_store.map(|store| store.region).as_deref(),
        Some("eu-west-1")
    );
    let plain = UrlDraft::parse("elasticsearch://u:p@host:9200").unwrap();
    assert_eq!(
        plain
            .draft
            .build(ConnectionId("e".into()))
            .unwrap()
            .object_store,
        None
    );
}
