//! Against a server: see the module docs. Each test works on an index of its own, dropped first.

use std::{
    fmt::Write as _,
    time::{Duration, Instant},
};

use kagi_core::{
    Browse, CompareOp, ConnectionId, ConnectionProfile, Direction, DocumentChange, Driver,
    EditTarget, Error, Filter, QueryRequest, RowChange, Session, TableDef, TableKind, UrlDraft,
    Value,
};

use super::ElasticDriver;

fn profile() -> (ConnectionProfile, Option<String>) {
    let url = std::env::var("KAGI_TEST_ELASTIC").expect("KAGI_TEST_ELASTIC names the server");
    let draft = UrlDraft::parse(&url).expect("an elasticsearch:// URL");
    let profile = draft
        .draft
        .build(ConnectionId("elastic".into()))
        .expect("a complete URL");
    (profile, draft.password)
}

fn session() -> Box<dyn Session> {
    let (profile, password) = profile();
    ElasticDriver
        .connect(&profile, password.as_deref())
        .unwrap()
}

fn run(session: &mut Box<dyn Session>, text: &str) -> kagi_core::ResultSet {
    session
        .execute(&QueryRequest {
            text: text.into(),
            row_limit: None,
        })
        .unwrap()
}

fn seeded(session: &mut Box<dyn Session>, name: &str) -> TableDef {
    session
        .execute(&QueryRequest {
            text: format!("DELETE /{name}"),
            row_limit: None,
        })
        .ok();
    run(
        session,
        &format!(
            r#"PUT /{name}
{{"mappings": {{"properties": {{
  "customer": {{"type": "text", "fields": {{"keyword": {{"type": "keyword"}}}}}},
  "status": {{"type": "keyword"}},
  "total": {{"type": "double"}},
  "items": {{"type": "integer"}},
  "paid": {{"type": "boolean"}},
  "address": {{"properties": {{"city": {{"type": "keyword"}}}}}},
  "lines": {{"type": "nested", "properties": {{"sku": {{"type": "keyword"}}}}}}
}}}}}}"#
        ),
    );
    run(
        session,
        &format!(
            r#"POST /{name}/_bulk?refresh=true
{{"index":{{"_id":"1"}}}}
{{"customer":"Ann Lee","status":"paid","total":10.5,"items":1,"paid":true,"address":{{"city":"Bandung"}},"lines":[{{"sku":"a"}}]}}
{{"index":{{"_id":"2"}}}}
{{"customer":"Budi Santoso","status":"open","total":20,"items":2,"paid":false,"address":{{"city":"Jakarta"}}}}
{{"index":{{"_id":"3"}}}}
{{"customer":"Citra","status":"open","total":30,"items":3,"paid":false,"unmapped":"x"}}"#
        ),
    );
    let catalog = session.catalog().unwrap();
    catalog
        .table("indices", name)
        .expect("the index is listed")
        .clone()
}

fn target(table: &TableDef) -> EditTarget {
    EditTarget {
        namespace: None,
        table: table.name.clone(),
        columns: table.columns.clone(),
    }
}

fn column<'a>(result: &'a kagi_core::ResultSet, row: usize, name: &str) -> &'a Value {
    let at = result.columns.iter().position(|c| c.name == name).unwrap();
    &result.rows[row][at]
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn connects_and_lists_columns_from_the_mapping() {
    let mut session = session();
    assert!(session.server_version().is_some());
    let table = seeded(&mut session, "kagi_catalog");
    assert_eq!(table.kind, TableKind::Collection);
    let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names[0], "_id");
    assert!(table.columns[0].primary_key);
    assert!(names.contains(&"address.city"));
    assert!(names.contains(&"lines"));
    let structure = session.structure(None, "kagi_catalog").unwrap();
    assert_eq!(structure.columns.len(), table.columns.len());
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn a_wrong_password_is_refused() {
    let (mut profile, password) = profile();
    if password.is_none() {
        return;
    }
    profile.username = Some("nobody".into());
    let error = ElasticDriver
        .connect(&profile, Some("wrong"))
        .err()
        .unwrap();
    assert!(matches!(error, Error::Connection(_)), "{error}");
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn pages_sort_and_filter_on_the_server() {
    let mut session = session();
    let table = seeded(&mut session, "kagi_browse");
    let sorted = Browse {
        sort: vec![("customer".into(), Direction::Descending)],
        ..Browse::default()
    };
    let request = sorted.request(None, &table, 2);
    let page = session.browse(&request).unwrap();
    assert_eq!(page.rows.len(), 2);
    assert!(page.truncated);
    assert_eq!(column(&page, 0, "_id"), &Value::Text("3".into()));
    assert_eq!(
        column(&page, 1, "address.city"),
        &Value::Text("Jakarta".into())
    );
    assert_eq!(page.documents.as_ref().map(Vec::len), Some(2));
    assert!(
        page.columns.iter().any(|c| c.name == "unmapped"),
        "fields the mapping lacks show too"
    );

    let matching = |filter: (&str, Filter)| Browse {
        filters: vec![vec![(filter.0.to_owned(), filter.1)]],
        ..Browse::default()
    };
    let version = session.server_version().unwrap_or_default();
    let mut count = |name: &str, filter: Filter| {
        let browse = matching((name, filter));
        session.count(&browse.request(None, &table, 10)).unwrap()
    };
    assert_eq!(count("customer", Filter::Contains("LEE".into())), 1);
    assert_eq!(count("customer", Filter::StartsWith("budi".into())), 1);
    assert_eq!(count("customer", Filter::NotContains("lee".into())), 2);
    // Keywords match case as it is before 7.10.
    let old_server = version.starts_with("7.") && version.as_bytes().get(3) == Some(&b'.');
    if !old_server {
        assert_eq!(count("customer", Filter::EndsWith("TRA".into())), 1);
        assert_eq!(count("status", Filter::Contains("PAI".into())), 1);
    }
    assert_eq!(
        count("status", Filter::Compare(CompareOp::Eq, "open".into())),
        2
    );
    assert_eq!(
        count("total", Filter::Compare(CompareOp::Gt, "15".into())),
        2
    );
    assert_eq!(count("items", Filter::Between("1".into(), "2".into())), 2);
    assert_eq!(count("address.city", Filter::IsNull), 1);
    assert_eq!(count("paid", Filter::IsTrue), 1);
    assert_eq!(count("_id", Filter::Compare(CompareOp::Eq, "2".into())), 1);
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn a_page_past_the_result_window_is_reached() {
    let mut session = session();
    let name = "kagi_deep";
    session
        .execute(&QueryRequest {
            text: format!("DELETE /{name}"),
            row_limit: None,
        })
        .ok();
    run(
        &mut session,
        &format!(
            r#"PUT /{name}
{{"settings": {{"number_of_shards": 1}}, "mappings": {{"properties": {{"n": {{"type": "long"}}}}}}}}"#
        ),
    );
    let mut bulk = format!("POST /{name}/_bulk?refresh=true\n");
    for n in 0..10_060 {
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{n}\"}}}}\n{{\"n\":{n}}}").unwrap();
    }
    run(&mut session, &bulk);
    let table = session
        .catalog()
        .unwrap()
        .table("indices", name)
        .unwrap()
        .clone();
    let sorted = Browse {
        sort: vec![("n".into(), Direction::Ascending)],
        page: 200,
        ..Browse::default()
    };
    let page = session.browse(&sorted.request(None, &table, 50)).unwrap();
    assert_eq!(column(&page, 0, "n"), &Value::Int(10_000));
    assert_eq!(page.rows.len(), 50);
    assert!(page.truncated);
    let last = Browse {
        page: 201,
        ..sorted
    };
    let page = session.browse(&last.request(None, &table, 50)).unwrap();
    assert_eq!(page.rows.len(), 10);
    assert!(!page.truncated);
    assert_eq!(column(&page, 9, "n"), &Value::Int(10_059));
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn grid_edits_save_and_keep_what_isnt_shown() {
    let mut session = session();
    let table = seeded(&mut session, "kagi_rows");
    let value = |column: &str, text: Option<&str>| kagi_core::ColumnValue {
        column: column.into(),
        data_type: String::new(),
        value: text.map(str::to_owned),
        binary: false,
    };
    let changes = [
        RowChange::Update {
            key: vec![value("_id", Some("1"))],
            set: vec![
                value("total", Some("99.5")),
                value("address.city", Some("Solo")),
            ],
        },
        RowChange::Delete {
            key: vec![value("_id", Some("2"))],
        },
        RowChange::Insert {
            values: vec![value("_id", Some("9")), value("items", Some("4"))],
        },
    ];
    assert_eq!(session.apply(&target(&table), &changes).unwrap(), 3);
    let page = session
        .browse(&Browse::default().request(None, &table, 10))
        .unwrap();
    assert_eq!(page.rows.len(), 3);
    let doc = run(&mut session, "GET /kagi_rows/_doc/1");
    let source = column(&doc, 0, "_source").clone();
    let Value::Text(source) = source else {
        panic!("a source");
    };
    assert!(source.contains("99.5"), "{source}");
    assert!(source.contains("Solo"), "{source}");
    assert!(source.contains("Ann Lee"), "the rest stays: {source}");
    assert!(source.contains("\"sku\""), "the rest stays: {source}");
    let new = run(&mut session, "GET /kagi_rows/_doc/9");
    assert!(matches!(column(&new, 0, "_source"), Value::Text(s) if s.contains(":4")));
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn a_document_gone_stops_the_save_before_any_write() {
    let mut session = session();
    let table = seeded(&mut session, "kagi_stale");
    let key = |id: &str| {
        vec![kagi_core::ColumnValue {
            column: "_id".into(),
            data_type: String::new(),
            value: Some(id.to_owned()),
            binary: false,
        }]
    };
    let changes = [
        RowChange::Delete { key: key("1") },
        RowChange::Delete { key: key("nope") },
    ];
    let error = session.apply(&target(&table), &changes).unwrap_err();
    assert!(error.to_string().contains("Nothing was saved"), "{error}");
    let count = session
        .count(&Browse::default().request(None, &table, 10))
        .unwrap();
    assert_eq!(count, 3);
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn a_refused_document_keeps_what_was_saved_before_it_only() {
    let mut session = session();
    let table = seeded(&mut session, "kagi_partly");
    let value = |column: &str, text: &str| kagi_core::ColumnValue {
        column: column.into(),
        data_type: String::new(),
        value: Some(text.to_owned()),
        binary: false,
    };
    let insert = |id: &str, items: &str| RowChange::Insert {
        values: vec![value("_id", id), value("items", items)],
    };
    let changes = [
        insert("a", "1"),
        insert("b", "not a number"),
        insert("c", "3"),
    ];
    let error = session.apply(&target(&table), &changes).unwrap_err();
    let Error::PartlySaved { done: 1, message } = error else {
        panic!("one saved: {error}");
    };
    assert!(message.contains("saved"), "{message}");
    let found = run(&mut session, "GET /kagi_partly/_doc/a");
    assert_eq!(column(&found, 0, "found"), &Value::Bool(true));
    let taken_out = run(&mut session, "GET /kagi_partly/_doc/c");
    assert_eq!(column(&taken_out, 0, "found"), &Value::Bool(false));
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn documents_edited_as_json_save() {
    let mut session = session();
    let table = seeded(&mut session, "kagi_documents");
    let changes = [
        DocumentChange::Update {
            id: "\"1\"".into(),
            set: vec![("status".into(), "\"refunded\"".into())],
            unset: vec!["paid".into()],
        },
        DocumentChange::Insert {
            document: r#"{"_id":"new","status":"open"}"#.into(),
        },
        DocumentChange::Delete { id: "\"3\"".into() },
    ];
    assert_eq!(
        session.apply_documents(&target(&table), &changes).unwrap(),
        3
    );
    let doc = run(&mut session, "GET /kagi_documents/_doc/1");
    let Value::Text(source) = column(&doc, 0, "_source").clone() else {
        panic!("a source");
    };
    assert!(source.contains("refunded"), "{source}");
    assert!(!source.contains("paid\":"), "{source}");
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn typed_requests_show_as_rows() {
    let mut session = session();
    seeded(&mut session, "kagi_typed");
    let hits = run(
        &mut session,
        "GET /kagi_typed/_search\n{\"query\": {\"match\": {\"customer\": \"ann\"}}}",
    );
    assert_eq!(hits.rows.len(), 1);
    assert!(hits.columns.iter().any(|c| c.name == "_score"));
    let buckets = run(
        &mut session,
        r#"POST /kagi_typed/_search
{"size": 0, "aggs": {"by": {"terms": {"field": "status"},
  "aggs": {"sum": {"sum": {"field": "total"}}}}}}"#,
    );
    assert_eq!(buckets.rows.len(), 2);
    assert_eq!(column(&buckets, 0, "key"), &Value::Text("open".into()));
    assert_eq!(column(&buckets, 0, "sum"), &Value::Float(50.0));
    let indices = run(&mut session, "GET _cat/indices/kagi_typed");
    assert_eq!(
        column(&indices, 0, "index"),
        &Value::Text("kagi_typed".into())
    );
    let two = run(
        &mut session,
        "GET /kagi_typed/_count\n\nGET /kagi_typed/_doc/2",
    );
    assert!(
        two.columns.iter().any(|c| c.name == "_source"),
        "the last one's"
    );
    let exists = run(&mut session, "HEAD /kagi_typed");
    assert_eq!(column(&exists, 0, "status"), &Value::Int(200));
    let error = session
        .execute(&QueryRequest {
            text: "GET /kagi_no_such_index/_search".into(),
            row_limit: None,
        })
        .unwrap_err();
    assert!(error.to_string().contains("no such index"), "{error}");
    let error = session
        .execute(&QueryRequest {
            text: "POST /kagi_typed/_bulk\n{\"index\":{}}\n{\"items\":\"nope\"}".into(),
            row_limit: None,
        })
        .unwrap_err();
    assert!(error.to_string().contains("1 of 1 items failed"), "{error}");
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn aliases_are_views() {
    let mut session = session();
    seeded(&mut session, "kagi_aliased");
    run(
        &mut session,
        r#"POST /_aliases
{"actions": [{"add": {"index": "kagi_aliased", "alias": "kagi_alias"}}]}"#,
    );
    let view = session
        .catalog()
        .unwrap()
        .table("indices", "kagi_alias")
        .unwrap()
        .clone();
    assert_eq!(view.kind, TableKind::View);
    assert!(view.columns.iter().any(|c| c.name == "_index"));
    let page = session
        .browse(&Browse::default().request(None, &view, 10))
        .unwrap();
    assert_eq!(
        column(&page, 0, "_index"),
        &Value::Text("kagi_aliased".into())
    );
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn activity_lists_tasks_and_refuses_a_session() {
    let mut session = session();
    let list = session.activity().unwrap().unwrap();
    assert!(list.iter().all(|task| !task.state.contains("tasks/lists")));
    assert!(session.kill("nope:1", kagi_core::Kill::Session).is_err());
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn stop_ends_a_running_search() {
    let mut session = session();
    let name = "kagi_stop";
    session
        .execute(&QueryRequest {
            text: format!("DELETE /{name}"),
            row_limit: None,
        })
        .ok();
    let mut bulk = format!("POST /{name}/_bulk?refresh=true\n");
    for n in 0..20_000 {
        writeln!(bulk, "{{\"index\":{{}}}}\n{{\"n\":{n}}}").unwrap();
    }
    run(&mut session, &bulk);
    let canceller = session.canceller();
    let started = Instant::now();
    let search = std::thread::spawn(move || {
        session.execute(&QueryRequest {
            text: format!(
                r#"POST /{name}/_search
{{"query": {{"script_score": {{"query": {{"match_all": {{}}}}, "script": {{
  "source": "double s = 0; for (int i = 0; i < 400000; i++) {{ s += Math.sqrt(i + doc['n'].value) }} return s > 0 ? 1 : 2"
}}}}}}}}"#
            ),
            row_limit: None,
        })
    });
    // Until the server has it: a cancel before that finds nothing.
    std::thread::sleep(Duration::from_secs(1));
    canceller.cancel().unwrap();
    let answer = search.join().unwrap();
    println!("stopped in {:?}: {answer:?}", started.elapsed());
    assert!(answer.is_err());
}

fn cell(column: &str, text: Option<&str>) -> kagi_core::ColumnValue {
    kagi_core::ColumnValue {
        column: column.into(),
        data_type: String::new(),
        value: text.map(str::to_owned),
        binary: false,
    }
}

fn dropped(session: &mut Box<dyn Session>, name: &str) {
    session
        .execute(&QueryRequest {
            text: format!("DELETE /{name}"),
            row_limit: None,
        })
        .ok();
}

fn table_of(session: &mut Box<dyn Session>, name: &str) -> TableDef {
    session
        .catalog()
        .unwrap()
        .table("indices", name)
        .unwrap()
        .clone()
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn routed_documents_are_paged_edited_and_deleted_where_they_are() {
    let mut session = session();
    let name = "kagi_routed";
    dropped(&mut session, name);
    run(
        &mut session,
        &format!(
            r#"PUT /{name}
{{"settings": {{"number_of_shards": 4, "index.max_result_window": 5}},
  "mappings": {{"properties": {{"n": {{"type": "long"}}, "tag": {{"type": "keyword"}}}}}}}}"#
        ),
    );
    // All on the shard of their routing, most not on their ids' own.
    let mut bulk = format!("POST /{name}/_bulk?refresh=true\n");
    for n in 0..16 {
        writeln!(
            bulk,
            "{{\"index\":{{\"_id\":\"{n}\",\"routing\":\"tenant\"}}}}\n{{\"n\":{n},\"tag\":\"old\"}}"
        )
        .unwrap();
    }
    run(&mut session, &bulk);
    let table = table_of(&mut session, name);

    let sorted = Browse {
        sort: vec![("n".into(), Direction::Ascending)],
        page: 3,
        ..Browse::default()
    };
    let page = session.browse(&sorted.request(None, &table, 4)).unwrap();
    assert_eq!(page.rows.len(), 4, "past the index's own window");
    assert_eq!(column(&page, 0, "n"), &Value::Int(12));
    assert_eq!(column(&page, 0, "tag"), &Value::Text("old".into()));
    assert!(!page.truncated);

    let edits: Vec<RowChange> = (0..15)
        .map(|n| RowChange::Update {
            key: vec![cell("_id", Some(&n.to_string()))],
            set: vec![cell("tag", Some("new"))],
        })
        .chain([RowChange::Delete {
            key: vec![cell("_id", Some("15"))],
        }])
        .collect();
    assert_eq!(session.apply(&target(&table), &edits).unwrap(), 16);
    let all = Browse::default().request(None, &table, 4);
    assert_eq!(session.count(&all).unwrap(), 15, "none written twice");
    let filtered = Browse {
        filters: vec![vec![(
            "tag".into(),
            Filter::Compare(CompareOp::Eq, "new".into()),
        )]],
        ..Browse::default()
    };
    let changed = filtered.request(None, &table, 4);
    assert_eq!(session.count(&changed).unwrap(), 15);
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn a_save_leaves_what_it_didnt_touch_digit_for_digit() {
    let mut session = session();
    let name = "kagi_digits";
    dropped(&mut session, name);
    run(
        &mut session,
        &format!(
            r#"PUT /{name}
{{"mappings": {{"properties": {{"n": {{"type": "long"}}, "big": {{"type": "keyword"}}}}}}}}"#
        ),
    );
    run(
        &mut session,
        &format!(
            "PUT /{name}/_doc/1?refresh=true\n{{\"n\": [1, 2], \"big\": 123456789012345678901234567890}}"
        ),
    );
    let table = table_of(&mut session, name);
    let edit = RowChange::Update {
        key: vec![cell("_id", Some("1"))],
        set: vec![cell("n", Some("[1,2,3]"))],
    };
    session.apply(&target(&table), &[edit]).unwrap();
    let count = run(
        &mut session,
        &format!(
            r#"GET /{name}/_count
{{"query": {{"term": {{"big": "123456789012345678901234567890"}}}}}}"#
        ),
    );
    assert_eq!(column(&count, 0, "count"), &Value::Int(1));
    let list = run(
        &mut session,
        &format!(
            r#"GET /{name}/_count
{{"query": {{"term": {{"n": 3}}}}}}"#
        ),
    );
    assert_eq!(
        column(&list, 0, "count"),
        &Value::Int(1),
        "a list stays one"
    );
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn an_alias_sorts_by_a_field_only_some_of_its_indices_have() {
    let mut session = session();
    for name in ["kagi_part_a", "kagi_part_b"] {
        dropped(&mut session, name);
    }
    run(
        &mut session,
        r#"PUT /kagi_part_a
{"mappings": {"properties": {"n": {"type": "long"}}}}

PUT /kagi_part_b
{"mappings": {"properties": {"other": {"type": "keyword"}}}}

PUT /kagi_part_a/_doc/1?refresh=true
{"n": 1}

PUT /kagi_part_b/_doc/1?refresh=true
{"other": "x"}

POST /_aliases
{"actions": [{"add": {"index": "kagi_part_*", "alias": "kagi_parts"}}]}"#,
    );
    let view = table_of(&mut session, "kagi_parts");
    let sorted = Browse {
        sort: vec![("n".into(), Direction::Ascending)],
        ..Browse::default()
    };
    let page = session.browse(&sorted.request(None, &view, 10)).unwrap();
    assert_eq!(page.rows.len(), 2);
    assert_eq!(column(&page, 0, "n"), &Value::Int(1));
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn a_listing_pattern_may_have_spaces() {
    let (mut profile, password) = profile();
    profile.database = Some("kagi_part_a, kagi_part_b".into());
    let mut session = ElasticDriver
        .connect(&profile, password.as_deref())
        .unwrap();
    let catalog = session.catalog();
    assert!(catalog.is_ok(), "{catalog:?}");
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn a_failed_request_says_those_before_it_ran() {
    let mut session = session();
    dropped(&mut session, "kagi_first");
    let error = session
        .execute(&QueryRequest {
            text: "PUT /kagi_first\n\nGET /kagi_no_such_index/_search".into(),
            row_limit: None,
        })
        .unwrap_err()
        .to_string();
    assert!(error.contains("Request 2 of 2"), "{error}");
    assert!(error.contains("no such index"), "{error}");
}

#[test]
#[ignore = "needs a server: see the module docs"]
fn a_refusal_without_an_error_key_isnt_shown_as_rows() {
    let mut session = session();
    seeded(&mut session, "kagi_refused");
    let missing = run(&mut session, "GET /kagi_refused/_doc/nope");
    assert_eq!(column(&missing, 0, "found"), &Value::Bool(false));
    let error = session
        .execute(&QueryRequest {
            text: "PUT /_search\n{}".into(),
            row_limit: None,
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("Incorrect HTTP method"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "needs a server and SSH: set KAGI_TEST_ELASTIC_SSH (user@host:port), KAGI_TEST_ELASTIC_SSH_KEY and KAGI_TEST_ELASTIC_BEHIND (the URL as the SSH server sees it)"]
fn reaches_a_server_through_an_ssh_tunnel() {
    use std::os::unix::fs::PermissionsExt;

    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let server = var("KAGI_TEST_ELASTIC_SSH");
    let (user, address) = server.split_once('@').expect("user@host:port");
    let (host, port) = address.rsplit_once(':').expect("host:port");
    let behind = UrlDraft::parse(&var("KAGI_TEST_ELASTIC_BEHIND")).expect("a URL");
    let mut profile = behind
        .draft
        .build(ConnectionId("tunnel".into()))
        .expect("a complete URL");
    profile.ssh = Some(kagi_core::SshTunnel {
        host: host.into(),
        port: Some(port.parse().expect("a port")),
        user: Some(user.into()),
        key_file: Some(var("KAGI_TEST_ELASTIC_SSH_KEY")),
        jump: None,
    });
    // The system's ssh, kept off the user's config and known hosts.
    let dir = tempfile::tempdir().unwrap();
    let ssh = dir.path().join("ssh");
    let known = dir.path().join("known_hosts");
    std::fs::write(
        &ssh,
        format!(
            "#!/bin/sh\nexec ssh -F /dev/null -o UserKnownHostsFile='{}' -o StrictHostKeyChecking=accept-new -o LogLevel=ERROR \"$@\"\n",
            known.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut session = crate::connect_with(
        &ssh.to_string_lossy(),
        &profile,
        behind.password.as_deref(),
        None,
        || {},
    )
    .unwrap();
    assert!(session.server_version().is_some());
    let table = seeded(&mut session, "kagi_tunnelled");
    let edit = RowChange::Update {
        key: vec![cell("_id", Some("1"))],
        set: vec![cell("status", Some("tunnelled"))],
    };
    assert_eq!(session.apply(&target(&table), &[edit]).unwrap(), 1);
    assert_eq!(
        session
            .count(&Browse::default().request(None, &table, 10))
            .unwrap(),
        3
    );
}

/// Answers `answer` for a request's first line, each request's text sent to the channel.
fn fake_server(
    answer: impl Fn(&str) -> String + Send + Sync + 'static,
) -> (std::net::SocketAddr, std::sync::mpsc::Receiver<String>) {
    use std::{
        io::{Read as _, Write as _},
        net::TcpListener,
        sync::Arc,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (seen, requests) = std::sync::mpsc::channel();
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (mut stream, seen, answer) = (stream.unwrap(), seen.clone(), answer.clone());
            std::thread::spawn(move || {
                let mut request = Vec::new();
                let mut chunk = [0; 4096];
                while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => return,
                        Ok(read) => request.extend_from_slice(&chunk[..read]),
                    }
                }
                let text = String::from_utf8_lossy(&request).into_owned();
                let line = text.lines().next().unwrap_or_default().to_owned();
                seen.send(text).ok();
                let body = answer(&line);
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .ok();
            });
        }
    });
    (address, requests)
}

const ABOUT: &str = r#"{"version": {"number": "8.15.0"}}"#;

fn fake_profile(address: std::net::SocketAddr) -> ConnectionProfile {
    let url = format!("elasticsearch://{address}?ssl=false");
    let draft = UrlDraft::parse(&url).unwrap();
    draft.draft.build(ConnectionId("fake".into())).unwrap()
}

#[test]
fn stop_between_requests_leaves_the_rest_unsent() {
    use std::sync::{Arc, Mutex};
    let stopper: Arc<Mutex<Option<Arc<dyn kagi_core::Canceller>>>> = Arc::default();
    let pressed = stopper.clone();
    let (address, requests) = fake_server(move |line| {
        if line.starts_with("GET /first") {
            let canceller = pressed.lock().unwrap().clone().unwrap();
            canceller.cancel().unwrap();
        }
        if line.starts_with("GET / ") {
            ABOUT.to_owned()
        } else {
            "{}".to_owned()
        }
    });
    let mut session = ElasticDriver.connect(&fake_profile(address), None).unwrap();
    *stopper.lock().unwrap() = Some(session.canceller());
    let outcome = session.execute(&QueryRequest {
        text: "GET /first\n\nGET /second".into(),
        row_limit: None,
    });
    assert!(matches!(outcome, Err(Error::Cancelled)), "{outcome:?}");
    let seen: Vec<String> = requests.try_iter().collect();
    assert!(seen.iter().any(|text| text.starts_with("GET /first")));
    assert!(!seen.iter().any(|text| text.starts_with("GET /second")));
}

#[test]
fn a_region_signs_each_request_instead_of_sending_the_password() {
    let (address, requests) = fake_server(|_| ABOUT.to_owned());
    let mut profile = fake_profile(address);
    profile.username = Some("AKIDEXAMPLE".into());
    profile.object_store = Some(kagi_core::ObjectStore {
        region: "eu-west-1".into(),
        path_style: false,
    });
    ElasticDriver.connect(&profile, Some("secret")).unwrap();
    let text = requests.try_iter().next().unwrap().to_ascii_lowercase();
    assert!(
        text.contains("authorization: aws4-hmac-sha256 credential=akidexample/"),
        "{text}"
    );
    assert!(text.contains("/eu-west-1/es/aws4_request"), "{text}");
    assert!(text.contains("x-amz-date: "), "{text}");
    assert!(text.contains("x-amz-content-sha256: "), "{text}");
    assert!(!text.contains("basic "), "{text}");

    let refused = ElasticDriver.connect(&profile, None).err().unwrap();
    assert!(refused.to_string().contains("access key"), "{refused}");
}

#[test]
fn an_old_elasticsearch_is_refused_and_one_before_7_10_matches_by_case() {
    let (address, _requests) = fake_server(|_| r#"{"version": {"number": "6.8.23"}}"#.to_owned());
    let refused = ElasticDriver
        .connect(&fake_profile(address), None)
        .err()
        .unwrap();
    assert!(refused.to_string().contains("6.8.23"), "{refused}");
    let (address, _requests) = fake_server(|_| r#"{"version": {"number": "7.9.3"}}"#.to_owned());
    assert!(ElasticDriver.connect(&fake_profile(address), None).is_ok());
}

#[test]
#[ignore = "needs a server over HTTPS whose certificate doesn't name its address: set KAGI_TEST_ELASTIC, KAGI_TEST_ELASTIC_CA (its CA) and KAGI_TEST_ELASTIC_OTHER_CA (another)"]
fn verify_ca_checks_the_chain_and_not_the_name() {
    use kagi_core::TlsMode;

    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let (mut profile, password) = profile();
    profile.tls.ca_file = Some(var("KAGI_TEST_ELASTIC_CA"));
    // Dialled as through a tunnel, under a name no certificate holds.
    let address = format!("{}:{}", profile.host, profile.port.unwrap());
    profile.via = Some(address.parse().unwrap());
    profile.host = "not-the-certificates.example.test".into();

    profile.tls.mode = TlsMode::VerifyCa;
    let mut session = ElasticDriver
        .connect(&profile, password.as_deref())
        .unwrap();
    let table = seeded(&mut session, "kagi_chain");
    let mut bulk = "POST /kagi_chain/_bulk?refresh=true\n".to_owned();
    for n in 0..2000 {
        writeln!(bulk, "{{\"index\":{{}}}}\n{{\"customer\":\"{n:0>200}\"}}").unwrap();
    }
    run(&mut session, &bulk);
    let page = session
        .browse(&Browse::default().request(None, &table, 1000))
        .unwrap();
    assert_eq!(page.rows.len(), 1000);

    profile.tls.mode = TlsMode::VerifyFull;
    let refused = ElasticDriver
        .connect(&profile, password.as_deref())
        .err()
        .unwrap();
    assert!(
        refused.to_string().contains("rustls") || refused.to_string().contains("ertificate"),
        "{refused}"
    );

    profile.tls.mode = TlsMode::VerifyCa;
    profile.tls.ca_file = Some(var("KAGI_TEST_ELASTIC_OTHER_CA"));
    assert!(
        ElasticDriver
            .connect(&profile, password.as_deref())
            .is_err()
    );
}
