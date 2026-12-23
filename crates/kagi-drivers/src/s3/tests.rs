/*!
 * Reading S3's answers without a server, and integration tests against
 * the endpoint `KAGI_TEST_S3` names (see the module docs).
 */

use std::time::Duration;

use kagi_core::{
    BrowseRequest, CompareOp, ConnectionId, ConnectionProfile, Driver, Error, Filter, ObjectStore,
    Session, TlsOptions, Value,
};
use rusty_s3::{
    Bucket, Credentials, S3Action, UrlStyle,
    actions::{CreateBucket, PutObject},
};

use super::{
    S3Driver,
    http::{bucket_names, plus_as_space, refusal, style_for},
    objects,
};

#[test]
fn refusals_say_what_s3_said() {
    let denied = "<?xml version=\"1.0\"?><Error><Code>AccessDenied</Code>\
                  <Message>Access &amp; denied</Message></Error>";
    assert_eq!(refusal(403, denied), "Access & denied (AccessDenied)");
    assert_eq!(
        refusal(404, "<Error><Code>NoSuchBucket</Code></Error>"),
        "S3 refused the request: NoSuchBucket"
    );
    assert_eq!(
        refusal(502, "<html>Bad gateway</html>"),
        "S3 refused the request (HTTP 502)"
    );
    assert_eq!(refusal(400, ""), "S3 refused the request (HTTP 400)");
    let wrong = "<Error><Code>SignatureDoesNotMatch</Code><Message>The request signature \
                 we calculated does not match</Message></Error>";
    assert!(refusal(403, wrong).starts_with("The secret key doesn't match the access key"));
    let quoted = "<Error><Message>&#39;a&#x27; &lt; &b; &#zz; &amp;lt; &</Message></Error>";
    assert_eq!(refusal(400, quoted), "'a' < &b; &#zz; &lt; &");
    let unknown = "<Error><Code>InvalidAccessKeyId</Code></Error>";
    assert!(refusal(403, unknown).starts_with("The access key isn't known here"));
}

#[test]
fn an_access_key_without_its_secret_says_so_before_sending() {
    let profile = profile_at("http://127.0.0.1:9", Some("kagi"));
    for secret in [None, Some("")] {
        let refused = super::http::Client::new(&profile, secret).err();
        assert!(
            matches!(&refused, Some(Error::Connection(m)) if m.contains("has no secret key")),
            "{refused:?}"
        );
    }
    assert!(super::http::Client::new(&profile_at("http://127.0.0.1:9", None), None).is_ok());
}

#[test]
fn a_bucket_is_a_path_under_an_ip_address_whatever_the_profile_says() {
    let style = |endpoint: &str, path_style| style_for(&endpoint.parse().unwrap(), path_style);
    for endpoint in ["http://10.0.0.5:9000", "https://[::1]:9000"] {
        assert!(matches!(style(endpoint, false), UrlStyle::Path));
        let bucket = Bucket::new(
            endpoint.parse().unwrap(),
            style(endpoint, false),
            "dev-gps-histories-paths-v2",
            "us-east-1",
        );
        assert!(bucket.is_ok(), "{endpoint}");
    }
    let named = "https://s3.us-east-1.amazonaws.com";
    assert!(matches!(style(named, false), UrlStyle::VirtualHost));
    assert!(matches!(style(named, true), UrlStyle::Path));
}

#[test]
fn a_wrong_region_says_which_one_to_set() {
    let said = "This server's region is id-center-1: set it as the Region in the connection \
                (AuthorizationHeaderMalformed)";
    // MinIO's, as it arrives; then Amazon's, which names it in a tag.
    let minio = "<Error><Code>AuthorizationHeaderMalformed</Code><Message>The authorization \
                 header is malformed; the region is wrong; expecting &#39;id-center-1&#39;.\
                 </Message></Error>";
    assert_eq!(refusal(400, minio), said);
    let amazon = "<Error><Code>AuthorizationHeaderMalformed</Code><Message>The region \
                  'us-east-1' is wrong; expecting 'id-center-1'</Message>\
                  <Region>id-center-1</Region></Error>";
    assert_eq!(refusal(400, amazon), said);
    for message in ["The header is missing a part", "expecting '<b>x</b>'"] {
        let other = format!(
            "<Error><Code>AuthorizationHeaderMalformed</Code><Message>{message}</Message></Error>"
        );
        assert_eq!(
            refusal(400, &other),
            format!("{message} (AuthorizationHeaderMalformed)")
        );
    }
}

#[test]
fn spaces_in_listed_keys_are_read_back() {
    let xml = "<ListBucketResult><EncodingType>url</EncodingType>\
               <Contents><Key>caf%C3%A9+%26+co/a%2Bb.txt</Key></Contents>\
               <CommonPrefixes><Prefix>my+photos/</Prefix></CommonPrefixes>\
               <NextContinuationToken>ab+c/d=</NextContinuationToken></ListBucketResult>";
    assert_eq!(
        plus_as_space(xml),
        "<ListBucketResult><EncodingType>url</EncodingType>\
         <Contents><Key>caf%C3%A9%20%26%20co/a%2Bb.txt</Key></Contents>\
         <CommonPrefixes><Prefix>my%20photos/</Prefix></CommonPrefixes>\
         <NextContinuationToken>ab+c/d=</NextContinuationToken></ListBucketResult>"
    );
    assert_eq!(plus_as_space(""), "");
    let encoded = "<EncodingType>url</EncodingType><Key>a+b";
    assert_eq!(
        plus_as_space(encoded),
        "<EncodingType>url</EncodingType><Key>a%20b",
        "cut short"
    );
    assert_eq!(
        plus_as_space("<Key>a+b.csv</Key>"),
        "<Key>a+b.csv</Key>",
        "not encoded: a + is a +"
    );
}

#[test]
fn bucket_names_are_read_from_the_list() {
    let xml = "<ListAllMyBucketsResult><Owner><ID>x</ID><Name>owner</Name></Owner>\
               <Buckets><Bucket><Name>photos</Name><CreationDate>2026</CreationDate></Bucket>\
               <Bucket><Name>logs.2026</Name></Bucket></Buckets></ListAllMyBucketsResult>";
    assert_eq!(bucket_names(xml), ["photos", "logs.2026"]);
    assert_eq!(
        bucket_names("<ListAllMyBucketsResult/>"),
        Vec::<String>::new()
    );
    assert_eq!(bucket_names("not xml"), Vec::<String>::new());
}

#[test]
fn a_bad_endpoint_fails_before_sending() {
    for endpoint in [
        "localhost:9000",
        "https://example.com/s3",
        "https://kagi:secret@example.com",
    ] {
        let error = S3Driver
            .connect(&profile_at(endpoint, None), None)
            .err()
            .unwrap();
        assert!(matches!(error, Error::Connection(_)), "{endpoint}: {error}");
        assert!(!error.to_string().contains("secret"), "{error}");
    }
}

/// A profile for `endpoint`, signing with `key` when given.
pub(super) fn profile_at(endpoint: &str, key: Option<&str>) -> ConnectionProfile {
    ConnectionProfile {
        id: ConnectionId("s3".into()),
        name: "s3".into(),
        engine: kagi_core::Engine::S3,
        host: endpoint.into(),
        port: None,
        database: None,
        username: key.map(str::to_owned),
        password: None,
        color: None,
        safe_mode: kagi_core::SafeMode::Off,
        commit: kagi_core::CommitMode::Auto,
        group: None,
        srv: false,
        ssh: None,
        tls: TlsOptions::default(),
        database_type: None,
        mqtt: None,
        nats: None,
        kafka: None,
        object_store: Some(ObjectStore {
            region: "us-east-1".into(),
            path_style: true,
        }),
        via: None,
    }
}

/**
 * The endpoint `KAGI_TEST_S3` names (`http://key:secret@host:port`), its
 * key and its secret.
 */
fn server() -> (String, String, String) {
    server_from("KAGI_TEST_S3")
}

/// The endpoint the variable `name` names, as [`server`] reads it.
pub(super) fn server_from(name: &str) -> (String, String, String) {
    let url = std::env::var(name).unwrap_or_else(|_| panic!("set {name} to run this test"));
    let (scheme, rest) = url.split_once("://").expect("a URL");
    let (user, host) = rest.rsplit_once('@').expect("key:secret@ in the URL");
    let (key, secret) = user.split_once(':').expect("key:secret");
    (format!("{scheme}://{host}"), key.into(), secret.into())
}

fn seeded(bucket: &str) -> (Box<dyn Session>, ConnectionProfile, String) {
    let (endpoint, key, secret) = server();
    let store = Bucket::new(
        endpoint.parse().unwrap(),
        UrlStyle::Path,
        bucket.to_owned(),
        "us-east-1",
    )
    .unwrap();
    let credentials = Credentials::new(&key, &secret);
    let agent = ureq::Agent::new_with_defaults();
    let hour = Duration::from_secs(3600);
    // Already there from an earlier run is as good.
    let _ = agent
        .put(CreateBucket::new(&store, &credentials).sign(hour).as_str())
        .send_empty();
    for (path, body) in [
        ("README.md", &b"# hello"[..]),
        ("2026/cat.png", &b"\x89PNG\r\n\x1a\n"[..]),
        ("2026/trips/rome.txt", &b"ciao"[..]),
        ("caf\u{e9} & co/menu.txt", &b"espresso"[..]),
    ] {
        agent
            .put(
                PutObject::new(&store, Some(&credentials), path)
                    .sign(hour)
                    .as_str(),
            )
            .send(body)
            .unwrap();
    }
    let profile = profile_at(&endpoint, Some(&key));
    let session = S3Driver.connect(&profile, Some(&secret)).unwrap();
    (session, profile, bucket.to_owned())
}

fn request(bucket: &str, filters: Vec<(&str, Filter)>) -> BrowseRequest {
    BrowseRequest {
        namespace: Some(bucket.into()),
        table: objects::table(),
        sort: Vec::new(),
        filters: if filters.is_empty() {
            Vec::new()
        } else {
            vec![
                filters
                    .into_iter()
                    .map(|(column, filter)| (column.to_owned(), filter))
                    .collect(),
            ]
        },
        offset: 0,
        limit: 100,
    }
}

fn names(session: &mut dyn Session, request: &BrowseRequest) -> Vec<String> {
    session
        .browse(request)
        .unwrap()
        .rows
        .into_iter()
        .map(|row| row[0].cell_text().unwrap().into_owned())
        .collect()
}

#[test]
#[ignore = "needs an S3 endpoint: set KAGI_TEST_S3"]
fn browses_a_bucket_folder_by_folder() {
    let (mut session, _, bucket) = seeded("kagi-test-browse");
    let catalog = session.catalog().unwrap();
    assert!(catalog.namespaces.iter().any(|ns| ns.name == bucket));

    let top = request(&bucket, Vec::new());
    assert_eq!(
        names(session.as_mut(), &top),
        ["2026/", "caf\u{e9} & co/", "README.md"]
    );
    assert_eq!(session.count(&top).unwrap(), 3);
    let eq = |value: &str| Filter::Compare(CompareOp::Eq, value.into());
    assert_eq!(
        names(
            session.as_mut(),
            &request(&bucket, vec![("folder", eq("2026/"))])
        ),
        ["trips/", "cat.png"]
    );
    assert_eq!(
        names(
            session.as_mut(),
            &request(&bucket, vec![("folder", eq("caf\u{e9} & co/"))])
        ),
        ["menu.txt"]
    );

    let file = session
        .browse(&request(&bucket, vec![("folder", eq("2026/cat.png"))]))
        .unwrap();
    let content = file
        .columns
        .iter()
        .position(|c| c.name == "content")
        .unwrap();
    assert_eq!(
        file.rows[0][content],
        Value::Bytes(b"\x89PNG\r\n\x1a\n".to_vec())
    );

    let under = request(&bucket, vec![("path", Filter::StartsWith("2026/".into()))]);
    assert_eq!(names(session.as_mut(), &under), ["cat.png", "rome.txt"]);
}

#[test]
#[ignore = "needs an S3 endpoint: set KAGI_TEST_S3"]
fn a_profile_s_bucket_is_the_only_one_and_bad_keys_are_refused() {
    let (_, mut profile, bucket) = seeded("kagi-test-one");
    let (_, _, secret) = server();
    profile.database = Some(bucket.clone());
    let mut session = S3Driver.connect(&profile, Some(&secret)).unwrap();
    let names: Vec<_> = session
        .catalog()
        .unwrap()
        .namespaces
        .into_iter()
        .map(|ns| ns.name)
        .collect();
    assert_eq!(names, std::slice::from_ref(&bucket));
    let other = session.browse(&request("kagi-test-browse", Vec::new()));
    assert!(other.is_err(), "another bucket than the profile's");
    assert!(
        session
            .execute(&kagi_core::QueryRequest::quiet("x"))
            .is_err()
    );

    profile.database = Some("kagi-test-missing".into());
    let missing = S3Driver.connect(&profile, Some(&secret)).err().unwrap();
    assert!(matches!(missing, Error::Connection(_)), "{missing}");

    profile.database = None;
    let wrong = S3Driver.connect(&profile, Some("wrong")).err().unwrap();
    assert!(
        matches!(&wrong, Error::Connection(message) if !message.contains("wrong")),
        "{wrong}"
    );
}

#[test]
#[ignore = "needs an S3 endpoint: set KAGI_TEST_S3"]
fn deletes_a_file_and_a_folder_with_all_in_it() {
    let (mut session, _, bucket) = seeded("kagi-test-delete");
    let delete = |path: &str| kagi_core::RowChange::Delete {
        key: vec![kagi_core::ColumnValue {
            column: "path".into(),
            data_type: "text".into(),
            value: Some(path.into()),
            binary: false,
        }],
    };
    let target = kagi_core::EditTarget {
        namespace: Some(bucket.clone()),
        table: objects::TABLE.into(),
        columns: objects::table().columns,
    };
    let deleted = session
        .apply(&target, &[delete("README.md"), delete("2026/")])
        .unwrap();
    assert_eq!(deleted, 2);
    let top = request(&bucket, Vec::new());
    assert_eq!(names(session.as_mut(), &top), ["caf\u{e9} & co/"]);
}

#[test]
#[ignore = "needs an S3 endpoint: set KAGI_TEST_S3"]
fn downloads_a_file_and_a_folder_and_stops_when_asked() {
    use std::sync::atomic::AtomicBool;
    let (session, _, bucket) = seeded("kagi-test-download");
    let files = session.files().expect("object storage has files");
    let dir = tempfile::tempdir().unwrap();
    let item = |path: &str, to: &str| kagi_core::Download {
        path: path.into(),
        to: dir.path().join(to),
        replace: false,
    };
    let never = AtomicBool::new(false);
    let mut seen = Vec::new();
    let moved = files
        .download(
            &bucket,
            &[item("2026/cat.png", "cat.png"), item("2026/", "2026")],
            &mut |t| seen.push(t),
            &never,
            &|_| true,
        )
        .unwrap();
    assert_eq!(
        std::fs::read(dir.path().join("cat.png")).unwrap(),
        b"\x89PNG\r\n\x1a\n"
    );
    assert_eq!(
        std::fs::read(dir.path().join("2026/trips/rome.txt")).unwrap(),
        b"ciao"
    );
    assert_eq!((moved.files, moved.total_files), (3, 3));
    assert_eq!(moved.bytes, moved.total_bytes);
    assert!(
        seen.first()
            .is_some_and(|t| t.listing && t.total_files == 1 && t.bytes == 0),
        "the file counted first, the folder still to list: {seen:?}"
    );
    assert!(
        seen.iter()
            .find(|t| !t.listing)
            .is_some_and(|t| t.total_files == 3 && t.total_bytes == 20),
        "the totals whole once the folder is listed: {seen:?}"
    );

    let clash = tempfile::tempdir().unwrap();
    let into = |path: &str, to: &str| kagi_core::Download {
        path: path.into(),
        to: clash.path().join(to),
        replace: false,
    };
    let error = files
        .download(
            &bucket,
            &[into("2026/", "2026"), into("2026/trips/", "2026/trips")],
            &mut |_| {},
            &never,
            &|_| true,
        )
        .unwrap_err();
    assert!(error.to_string().contains("would be saved as"), "{error}");
    assert!(clash.path().join("2026/cat.png").exists(), "kept");

    let stop = AtomicBool::new(true);
    let error = files
        .download(
            &bucket,
            &[item("README.md", "stopped.md")],
            &mut |_| {},
            &stop,
            &|_| true,
        )
        .unwrap_err();
    assert!(matches!(error, Error::Cancelled), "{error}");
    assert!(!dir.path().join("stopped.md").exists(), "no half file");
    assert!(
        files
            .download(
                &bucket,
                &[item("missing.txt", "m.txt")],
                &mut |_| {},
                &never,
                &|_| true
            )
            .is_err()
    );
}

#[test]
#[ignore = "needs an S3 endpoint: set KAGI_TEST_S3"]
fn uploads_small_and_big_files_and_stops_when_asked() {
    use std::sync::atomic::AtomicBool;
    let (mut session, _, bucket) = seeded("kagi-test-upload");
    let files = session.files().expect("object storage has files");
    let dir = tempfile::tempdir().unwrap();
    let small = dir.path().join("note.txt");
    std::fs::write(&small, b"hello").unwrap();
    // Five parts: more than are sent at once, so a worker takes a second.
    let big = dir.path().join("big.bin");
    let bytes: Vec<u8> = (0..70 * 1024 * 1024).map(|n| (n % 251) as u8).collect();
    std::fs::write(&big, &bytes).unwrap();
    let item = |from: &std::path::Path, key: &str| kagi_core::Upload {
        from: from.to_path_buf(),
        key: key.into(),
    };
    let never = AtomicBool::new(false);
    let mut seen = Vec::new();
    let moved = files
        .upload(
            &bucket,
            &[item(&small, "up/note.txt"), item(&big, "up/big.bin")],
            &mut |t| seen.push(t),
            &never,
        )
        .unwrap();
    assert_eq!((moved.files, moved.bytes), (2, 5 + bytes.len() as u64));
    assert!(seen.first().is_some_and(|t| t.total_bytes == moved.bytes));
    assert!(
        seen.windows(2).all(|w| w[0].bytes <= w[1].bytes),
        "never back"
    );

    let eq = |value: &str| Filter::Compare(CompareOp::Eq, value.into());
    assert_eq!(
        names(
            session.as_mut(),
            &request(&bucket, vec![("folder", eq("up/"))])
        ),
        ["big.bin", "note.txt"]
    );
    assert_eq!(
        files
            .existing(&bucket, &["up/note.txt".into(), "up/new.txt".into()])
            .unwrap(),
        ["up/note.txt"]
    );
    let back = dir.path().join("back.bin");
    files
        .download(
            &bucket,
            &[kagi_core::Download {
                path: "up/big.bin".into(),
                to: back.clone(),
                replace: false,
            }],
            &mut |_| {},
            &never,
            &|_| true,
        )
        .unwrap();
    assert!(std::fs::read(&back).unwrap() == bytes, "the parts in order");

    let stop = AtomicBool::new(true);
    let error = files
        .upload(&bucket, &[item(&big, "up/stopped.bin")], &mut |_| {}, &stop)
        .unwrap_err();
    assert!(matches!(error, Error::Cancelled), "{error}");
    let stop = AtomicBool::new(false);
    let error = files
        .upload(
            &bucket,
            &[item(&big, "up/halfway.bin")],
            &mut |t| {
                if t.bytes > 20 * 1024 * 1024 {
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            },
            &stop,
        )
        .unwrap_err();
    assert!(matches!(error, Error::Cancelled), "{error}");
    assert_eq!(
        names(
            session.as_mut(),
            &request(&bucket, vec![("folder", eq("up/"))])
        ),
        ["big.bin", "note.txt"],
        "nothing kept of it"
    );
    let missing = files.upload(
        &bucket,
        &[item(&dir.path().join("nope"), "up/nope")],
        &mut |_| {},
        &never,
    );
    assert!(missing.is_err());
}

#[test]
#[ignore = "needs an S3 endpoint: set KAGI_TEST_S3"]
fn makes_a_folder_once() {
    let (mut session, _, bucket) = seeded("kagi-test-folder");
    let files = session.files().expect("object storage has files");
    let key = kagi_core::new_folder_key("2026/", "new").unwrap();
    let target = kagi_core::EditTarget {
        namespace: Some(bucket.clone()),
        table: objects::TABLE.into(),
        columns: objects::table().columns,
    };
    let delete = |key: &str| kagi_core::RowChange::Delete {
        key: vec![kagi_core::ColumnValue {
            column: "path".into(),
            data_type: "text".into(),
            value: Some(key.into()),
            binary: false,
        }],
    };
    // A run that failed before its end left it.
    session.apply(&target, &[delete(&key)]).unwrap();
    files.make_folder(&bucket, &key).unwrap();
    let eq = |value: &str| Filter::Compare(CompareOp::Eq, value.into());
    assert_eq!(
        names(
            session.as_mut(),
            &request(&bucket, vec![("folder", eq("2026/"))])
        ),
        ["new/", "trips/", "cat.png"]
    );
    assert_eq!(
        names(
            session.as_mut(),
            &request(&bucket, vec![("folder", eq("2026/new/"))])
        ),
        Vec::<String>::new(),
        "an empty folder: its marker isn't listed"
    );
    assert!(files.make_folder(&bucket, &key).is_err(), "there already");
    assert!(
        files.make_folder(&bucket, "2026/").is_err(),
        "holds objects"
    );
    // A Stop that came after the last save ended isn't the next one's.
    session.canceller().cancel().unwrap();
    session.apply(&target, &[delete(&key)]).unwrap();
    assert!(files.make_folder(&bucket, &key).is_ok(), "it went");
    session.apply(&target, &[delete(&key)]).unwrap();
}

/**
 * `KAGI_TEST_S3_TLS` names the endpoint as `KAGI_TEST_S3` does,
 * `KAGI_TEST_S3_CA` the CA that signed it (see the module docs).
 */
#[test]
#[ignore = "needs an HTTPS S3 endpoint: set KAGI_TEST_S3_TLS and KAGI_TEST_S3_CA"]
fn a_self_signed_endpoint_connects_with_its_ca_or_unchecked() {
    let (endpoint, key, secret) = server_from("KAGI_TEST_S3_TLS");
    let secret = secret.as_str();
    let ca = std::env::var("KAGI_TEST_S3_CA").expect("set KAGI_TEST_S3_CA");
    let with = |tls: TlsOptions| ConnectionProfile {
        tls,
        ..profile_at(&endpoint, Some(&key))
    };
    let refused = S3Driver
        .connect(&with(TlsOptions::default()), Some(secret))
        .err()
        .expect("an unknown authority is refused");
    assert!(matches!(refused, Error::Connection(_)), "{refused}");
    let trusted = TlsOptions {
        ca_file: Some(ca),
        ..TlsOptions::default()
    };
    S3Driver.connect(&with(trusted), Some(secret)).unwrap();
    let unchecked = TlsOptions {
        mode: kagi_core::TlsMode::Require,
        ..TlsOptions::default()
    };
    S3Driver.connect(&with(unchecked), Some(secret)).unwrap();
}

#[test]
fn a_tunnel_s_end_is_dialled_and_the_endpoint_s_host_kept() {
    use std::{
        io::{BufRead as _, BufReader, Write as _},
        net::TcpListener,
        sync::mpsc,
    };
    // The tunnel's end: it answers the bucket list, telling what it heard.
    let end = TcpListener::bind("127.0.0.1:0").unwrap();
    let via = end.local_addr().unwrap();
    let (heard, hearing) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((stream, _)) = end.accept() else {
            return;
        };
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        let mut host = None;
        while reader.read_line(&mut line).unwrap_or(0) > 2 {
            if let Some(value) = line.strip_prefix("host: ").or(line.strip_prefix("Host: ")) {
                host = Some(value.trim().to_owned());
            }
            line.clear();
        }
        let body = "<ListAllMyBucketsResult><Buckets><Bucket><Name>photos</Name>\
                    </Bucket></Buckets></ListAllMyBucketsResult>";
        let mut stream = stream;
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = heard.send(host);
    });
    // A name nothing resolves: only the tunnel's end reaches it.
    let profile = ConnectionProfile {
        via: Some(via),
        ..profile_at("http://minio.invalid:9000", None)
    };
    let mut session = S3Driver.connect(&profile, None).unwrap();
    assert_eq!(
        hearing.recv().unwrap().as_deref(),
        Some("minio.invalid:9000"),
        "the URL's host, for the signature and TLS"
    );
    let names: Vec<_> = session
        .catalog()
        .unwrap()
        .namespaces
        .into_iter()
        .map(|ns| ns.name)
        .collect();
    assert_eq!(
        names,
        ["photos"],
        "listed when connecting, kept for the catalog"
    );
}

#[test]
fn cancel_stops_a_download_the_server_stalls_and_leaves_no_file() {
    use std::{
        io::{BufRead as _, BufReader, Write as _},
        net::TcpListener,
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };
    /*
     * An endpoint that lists one object, then sends ten of its thousand
     * bytes and goes quiet.
     */
    let endpoint = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = endpoint.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in endpoint.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap_or(0);
            let listing = line.contains("list-type");
            let mut header = String::new();
            while reader.read_line(&mut header).unwrap_or(0) > 2 {
                header.clear();
            }
            let mut stream = stream;
            if listing {
                let body = r#"<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Contents><Key>big.bin</Key><LastModified>2026-10-23T00:00:00.000Z</LastModified><ETag>"0"</ETag><Size>1000</Size></Contents></ListBucketResult>"#;
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            } else {
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n0123456789"
                );
                let _ = stream.flush();
                // Kept open, never another byte.
                held.push(stream);
            }
        }
    });
    // Its own client, not a session: connecting would list the buckets.
    let profile = profile_at(&format!("http://{address}"), None);
    let client = std::sync::Arc::new(super::http::Client::new(&profile, None).unwrap());
    let files: &dyn kagi_core::Files = &super::files::S3Files::new(client);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big.bin");
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let outcome = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(500));
            cancel.store(true, Ordering::Relaxed);
        });
        files.download(
            "bucket",
            &[kagi_core::Download {
                path: "big.bin".into(),
                to: file.clone(),
                replace: false,
            }],
            &mut |_| {},
            &cancel,
            &|_| true,
        )
    });
    assert!(matches!(outcome, Err(Error::Cancelled)), "{outcome:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "at once, not when the server gives up"
    );
    assert!(!file.exists(), "no half file");
}

/**
 * Through a real SSH tunnel: `KAGI_TEST_S3_SSH`, `KAGI_TEST_S3_SSH_KEY` and
 * `KAGI_TEST_S3_BEHIND` (see the module docs).
 */
#[cfg(unix)]
#[test]
#[ignore = "needs an SSH server before an S3 endpoint: set KAGI_TEST_S3_SSH, KAGI_TEST_S3_SSH_KEY and KAGI_TEST_S3_BEHIND"]
fn browses_and_moves_files_through_an_ssh_tunnel() {
    use std::{os::unix::fs::PermissionsExt as _, sync::atomic::AtomicBool};

    let (_, _, bucket) = seeded("kagi-test-ssh");
    let server = std::env::var("KAGI_TEST_S3_SSH").expect("KAGI_TEST_S3_SSH");
    let (user, address) = server.split_once('@').expect("user@host:port");
    let (host, port) = address.rsplit_once(':').expect("host:port");
    let (endpoint, key, secret) = server_from("KAGI_TEST_S3_BEHIND");
    let mut profile = profile_at(&endpoint, Some(&key));
    profile.database = Some(bucket.clone());
    profile.ssh = Some(kagi_core::SshTunnel {
        host: host.into(),
        port: Some(port.parse().expect("a port")),
        user: Some(user.into()),
        key_file: Some(std::env::var("KAGI_TEST_S3_SSH_KEY").expect("KAGI_TEST_S3_SSH_KEY")),
        jump: None,
    });
    /*
     * The system's ssh, kept off the user's config and known hosts: its
     * own, the server's key pinned once seen.
     */
    let dir = tempfile::tempdir().unwrap();
    let ssh = dir.path().join("ssh");
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &ssh,
        format!(
            "#!/bin/sh\nexec ssh -F /dev/null -o UserKnownHostsFile='{}' -o LogLevel=ERROR \"$@\"\n",
            known.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut session =
        crate::connect_with(&ssh.to_string_lossy(), &profile, Some(&secret), None, || {}).unwrap();
    let eq = |value: &str| Filter::Compare(CompareOp::Eq, value.into());
    assert_eq!(
        names(
            session.as_mut(),
            &request(&bucket, vec![("folder", eq("2026/"))])
        ),
        ["trips/", "cat.png"]
    );
    let files = session.files().expect("object storage has files");
    // Its own text each run, so one left by an earlier run can't pass.
    let text = format!("through ssh {:?}", std::time::SystemTime::now());
    let up = dir.path().join("up.txt");
    std::fs::write(&up, &text).unwrap();
    let never = AtomicBool::new(false);
    files
        .upload(
            &bucket,
            &[kagi_core::Upload {
                from: up,
                key: "tunnel/up.txt".into(),
            }],
            &mut |_| {},
            &never,
        )
        .unwrap();
    let back = dir.path().join("back.txt");
    files
        .download(
            &bucket,
            &[kagi_core::Download {
                path: "tunnel/up.txt".into(),
                to: back.clone(),
                replace: false,
            }],
            &mut |_| {},
            &never,
            &|_| true,
        )
        .unwrap();
    assert_eq!(std::fs::read_to_string(&back).unwrap(), text);
}

fn many() -> (Box<dyn Session>, String) {
    let (session, _, bucket) = seeded("kagi-test-pages");
    let (endpoint, key, secret) = server();
    let store = Bucket::new(
        endpoint.parse().unwrap(),
        UrlStyle::Path,
        bucket.clone(),
        "us-east-1",
    )
    .unwrap();
    let credentials = Credentials::new(&key, &secret);
    let agent = ureq::Agent::new_with_defaults();
    for n in 0..1001 {
        let url = PutObject::new(&store, Some(&credentials), &format!("many/{n:04}.txt"))
            .sign(Duration::from_secs(3600));
        agent.put(url.as_str()).send(&b"x"[..]).unwrap();
    }
    (session, bucket)
}

#[test]
#[ignore = "needs an S3 endpoint: set KAGI_TEST_S3"]
fn a_folder_of_two_pages_downloads_as_it_is_listed() {
    use std::sync::atomic::AtomicBool;
    let (session, bucket) = many();
    let files = session.files().expect("object storage has files");
    let dir = tempfile::tempdir().unwrap();
    let mut seen = Vec::new();
    let moved = files
        .download(
            &bucket,
            &[kagi_core::Download {
                path: "many/".into(),
                to: dir.path().join("many"),
                replace: false,
            }],
            &mut |t| seen.push(t),
            &AtomicBool::new(false),
            &|_| true,
        )
        .unwrap();
    assert_eq!(
        (moved.files, moved.total_files, moved.listing),
        (1001, 1001, false)
    );
    assert!(
        seen.iter()
            .any(|t| t.listing && t.total_files == 1000 && t.files > 0),
        "the first page's files fetched while the folder is listed"
    );
    assert!(
        seen.iter().all(|t| t.listing || t.total_files == 1001),
        "the totals final only once listed"
    );
    assert_eq!(
        std::fs::read_dir(dir.path().join("many")).unwrap().count(),
        1001
    );
}

#[test]
#[ignore = "needs an S3 endpoint: set KAGI_TEST_S3"]
fn a_big_folder_asks_once_before_fetching_more() {
    use std::sync::atomic::AtomicBool;
    let (_, bucket) = many();
    let (endpoint, key, secret) = server();
    let dir = tempfile::tempdir().unwrap();
    let client = std::sync::Arc::new(
        super::http::Client::new(&profile_at(&endpoint, Some(&key)), Some(&secret)).unwrap(),
    );
    let asking = super::files::S3Files::asking_past(
        client,
        kagi_core::Limit {
            files: 500,
            bytes: u64::MAX,
        },
    );
    for go_on in [false, true] {
        let to = dir.path().join(format!("asked-{go_on}"));
        let asked = std::cell::Cell::new(0);
        let outcome = kagi_core::Files::download(
            &asking,
            &bucket,
            &[kagi_core::Download {
                path: "many/".into(),
                to: to.clone(),
                replace: false,
            }],
            &mut |_| {},
            &AtomicBool::new(false),
            &|found| {
                asked.set(asked.get() + 1);
                assert!(found.listing && found.total_files == 1000, "{found:?}");
                go_on
            },
        );
        assert_eq!(asked.get(), 1, "once");
        if go_on {
            assert_eq!(outcome.unwrap().files, 1001);
        } else {
            assert!(matches!(outcome, Err(Error::Cancelled)), "{outcome:?}");
            assert!(!to.exists(), "asked before a file was fetched");
        }
    }
}

#[test]
#[ignore = "needs an S3 endpoint: set KAGI_TEST_S3"]
fn many_files_picked_are_found_with_their_folder_s_listing() {
    use std::sync::atomic::AtomicBool;
    let (session, bucket) = many();
    let files = session.files().expect("object storage has files");
    let dir = tempfile::tempdir().unwrap();
    let picked = dir.path().join("picked");
    std::fs::create_dir(&picked).unwrap();
    let pick = |n: usize| kagi_core::Download {
        path: format!("many/{n:04}.txt"),
        to: picked.join(format!("{n}.txt")),
        replace: false,
    };
    let items: Vec<_> = (0..25).map(pick).collect();
    let moved = files
        .download(
            &bucket,
            &items,
            &mut |_| {},
            &AtomicBool::new(false),
            &|_| true,
        )
        .unwrap();
    assert_eq!(moved.files, 25);
    let mut gone: Vec<_> = (0..25)
        .map(|n| kagi_core::Download {
            replace: true,
            ..pick(n)
        })
        .collect();
    gone.push(kagi_core::Download {
        path: "many/none.txt".into(),
        to: picked.join("none.txt"),
        replace: false,
    });
    let error = files
        .download(
            &bucket,
            &gone,
            &mut |_| {},
            &AtomicBool::new(false),
            &|_| true,
        )
        .unwrap_err();
    assert!(
        error.to_string().contains("many/none.txt is gone"),
        "{error}"
    );
}

/**
 * A made-up endpoint that drops the first `GET` and `PUT` half way and answers
 * the next whole; how many of each it saw.
 */
fn flaky() -> (String, std::sync::Arc<std::sync::Mutex<(u32, u32)>>) {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    let endpoint = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = endpoint.local_addr().unwrap();
    let seen: std::sync::Arc<std::sync::Mutex<(u32, u32)>> = std::sync::Arc::default();
    let tally = seen.clone();
    std::thread::spawn(move || {
        for stream in endpoint.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap_or(0);
            let mut length = 0;
            let mut header = String::new();
            while reader.read_line(&mut header).unwrap_or(0) > 2 {
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
                header.clear();
            }
            let mut stream = stream;
            if line.contains("list-type") {
                let body = r#"<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Contents><Key>big.bin</Key><LastModified>2026-10-23T00:00:00.000Z</LastModified><ETag>"0"</ETag><Size>1000</Size></Contents></ListBucketResult>"#;
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            } else if line.starts_with("GET") {
                let first = {
                    let mut seen = tally.lock().unwrap();
                    seen.0 += 1;
                    seen.0 == 1
                };
                let body = if first {
                    "x".repeat(10)
                } else {
                    "x".repeat(1000)
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n{body}"
                );
            } else {
                let first = {
                    let mut seen = tally.lock().unwrap();
                    seen.1 += 1;
                    seen.1 == 1
                };
                if first {
                    let _ =
                        std::io::copy(&mut (&mut reader).take(length / 2), &mut std::io::sink());
                    continue;
                }
                let _ = std::io::copy(&mut (&mut reader).take(length), &mut std::io::sink());
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nETag: \"1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        }
    });
    (format!("http://{address}"), seen)
}

#[test]
fn a_dropped_download_or_upload_goes_again_whole() {
    use std::sync::atomic::AtomicBool;
    let (endpoint, seen) = flaky();
    let client =
        std::sync::Arc::new(super::http::Client::new(&profile_at(&endpoint, None), None).unwrap());
    let files: &dyn kagi_core::Files = &super::files::S3Files::new(client);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big.bin");
    let never = AtomicBool::new(false);
    let moved = files
        .download(
            "bucket",
            &[kagi_core::Download {
                path: "big.bin".into(),
                to: file.clone(),
                replace: false,
            }],
            &mut |_| {},
            &never,
            &|_| true,
        )
        .unwrap();
    assert_eq!((moved.files, moved.bytes), (1, 1000));
    assert_eq!(
        std::fs::read(&file).unwrap().len(),
        1000,
        "whole, from the start"
    );

    let up = dir.path().join("up.txt");
    std::fs::write(&up, vec![b'y'; 4096]).unwrap();
    files
        .upload(
            "bucket",
            &[kagi_core::Upload {
                from: up,
                key: "up.txt".into(),
            }],
            &mut |_| {},
            &never,
        )
        .unwrap();
    assert_eq!(*seen.lock().unwrap(), (2, 2), "each sent again once");
}
