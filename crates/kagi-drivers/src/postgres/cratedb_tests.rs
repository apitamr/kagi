//! Integration tests of what differs on `CrateDB` (`KAGI_TEST_CRATE`).

use kagi_core::{
    AlterTarget, ColumnValue, CompareOp, DbObject, Filter, Kill, NewColumn, Planner,
    StructureChange, TableKind, Value, alter_statements, explain_sql, read_plan,
};

use super::tests::{profile_from, run};
use super::*;

/// Drops its schema's tables and views when the test ends: `CrateDB` has no `DROP SCHEMA`.
struct Scratch {
    session: Box<dyn Session>,
    schema: &'static str,
}

impl std::ops::Deref for Scratch {
    type Target = dyn Session;

    fn deref(&self) -> &Self::Target {
        &*self.session
    }
}

impl std::ops::DerefMut for Scratch {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.session
    }
}

impl Scratch {
    fn new(schema: &'static str) -> Self {
        let session = PostgresDriver
            .connect(&profile_from("KAGI_TEST_CRATE"), None)
            .expect("connects");
        let mut scratch = Self { session, schema };
        scratch.clear();
        scratch
    }

    fn clear(&mut self) {
        let listed = self.session.execute(&QueryRequest {
            text: format!(
                "SELECT table_name, table_type FROM information_schema.tables \
                 WHERE table_schema = '{}'",
                self.schema
            ),
            row_limit: None,
        });
        for row in listed.map_or_default(|r| r.rows) {
            let (Some(Value::Text(name)), Some(Value::Text(kind))) = (row.first(), row.get(1))
            else {
                continue;
            };
            let what = if kind == "VIEW" { "VIEW" } else { "TABLE" };
            let _ = self.session.execute(&QueryRequest::quiet(&format!(
                "DROP {what} IF EXISTS \"{}\".\"{name}\"",
                self.schema
            )));
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.clear();
    }
}

/// `CrateDB` reads a table as of its last refresh.
fn refresh(db: &mut Scratch, table: &str) {
    let schema = db.schema;
    run(&mut **db, &format!("REFRESH TABLE {schema}.{table}"));
}

#[test]
#[ignore = "needs a CrateDB server: see the module docs"]
fn the_catalog_has_its_schemas_tables_and_columns_but_not_its_own() {
    let mut db = Scratch::new("kagi_crate_catalog");
    run(
        &mut *db,
        "CREATE TABLE kagi_crate_catalog.users \
         (id INT PRIMARY KEY, name TEXT, address OBJECT AS (city TEXT), tags ARRAY(TEXT))",
    );
    run(
        &mut *db,
        "CREATE VIEW kagi_crate_catalog.names AS SELECT name FROM kagi_crate_catalog.users",
    );
    assert_eq!(db.database_type(), Some(kagi_core::CRATEDB));
    let catalog = db.catalog().unwrap();
    let names: Vec<&str> = catalog.namespaces.iter().map(|n| n.name.as_str()).collect();
    assert!(names.contains(&"kagi_crate_catalog"), "{names:?}");
    for own in ["sys", "information_schema", "pg_catalog", "blob"] {
        assert!(!names.contains(&own), "{names:?}");
    }
    let users = catalog
        .table("kagi_crate_catalog", "users")
        .expect("listed");
    let columns: Vec<(&str, &str)> = users
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.data_type.as_str()))
        .collect();
    assert_eq!(
        columns,
        [
            ("id", "integer"),
            ("name", "text"),
            ("address", "object"),
            ("tags", "text[]"),
        ],
        "an object's keys aren't columns of their own"
    );
    assert!(users.columns[0].primary_key && !users.columns[1].primary_key);
    let view = catalog
        .table("kagi_crate_catalog", "names")
        .expect("listed");
    assert_eq!(view.kind, TableKind::View);
    assert!(catalog.roles.iter().any(|r| r.name == "crate"));
    assert!(catalog.functions.iter().any(|f| f.name == "substr"));
    assert!(!catalog.functions.iter().any(|f| f.name.starts_with("op_")));
    assert!(db.databases().unwrap().is_none(), "one database a cluster");
    assert!(
        db.server_version()
            .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()) && v != "14.0"),
        "its own version, not the PostgreSQL one it claims"
    );
}

#[test]
#[ignore = "needs a CrateDB server: see the module docs"]
fn its_structure_has_defaults_and_the_primary_key_as_its_one_index() {
    let mut db = Scratch::new("kagi_crate_structure");
    run(
        &mut *db,
        "CREATE TABLE kagi_crate_structure.lines \
         (order_id INT, line INT, qty INT DEFAULT 1, PRIMARY KEY (order_id, line))",
    );
    let structure = db.structure(Some("kagi_crate_structure"), "lines").unwrap();
    let qty = structure.columns.iter().find(|c| c.name == "qty").unwrap();
    assert_eq!(qty.default.as_deref(), Some("1"));
    assert!(structure.columns[0].primary_key && !structure.columns[0].nullable);
    assert_eq!(structure.indexes.len(), 1);
    assert!(structure.indexes[0].primary);
    assert_eq!(structure.indexes[0].columns, ["order_id", "line"]);
    assert_eq!(structure.foreign_keys, []);

    let target = AlterTarget {
        namespace: Some("kagi_crate_structure"),
        table: "lines",
        columns: &structure.columns,
    };
    let plan = alter_statements(
        Planner::Crate,
        &target,
        &[
            StructureChange::AddColumn(NewColumn {
                name: "note".into(),
                data_type: "TEXT".into(),
                nullable: true,
                default: None,
            }),
            StructureChange::RenameColumn {
                from: "qty".into(),
                to: "quantity".into(),
            },
        ],
    )
    .unwrap();
    db.alter(&plan).unwrap();
    let names: Vec<String> = db
        .structure(Some("kagi_crate_structure"), "lines")
        .unwrap()
        .columns
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["order_id", "line", "quantity", "note"]);
}

#[test]
#[ignore = "needs a CrateDB server: see the module docs"]
fn pages_filter_and_count_with_values_bound_as_text() {
    let mut db = Scratch::new("kagi_crate_browse");
    run(
        &mut *db,
        "CREATE TABLE kagi_crate_browse.t (id INT PRIMARY KEY, amount DOUBLE, seen TIMESTAMP WITH TIME ZONE)",
    );
    run(
        &mut *db,
        "INSERT INTO kagi_crate_browse.t VALUES \
         (1, 1.5, '2026-01-01T00:00:00Z'), (2, 4.5, '2026-01-02T00:00:00Z'), (3, 9.0, NULL)",
    );
    refresh(&mut db, "t");
    let catalog = db.catalog().unwrap();
    let request = BrowseRequest {
        namespace: Some("kagi_crate_browse".into()),
        table: catalog.table("kagi_crate_browse", "t").unwrap().clone(),
        sort: Vec::new(),
        filters: vec![vec![
            ("amount".into(), Filter::Compare(CompareOp::Lt, "6".into())),
            (
                "seen".into(),
                Filter::Compare(CompareOp::Ge, "2026-01-02".into()),
            ),
        ]],
        offset: 0,
        limit: 10,
    };
    let page = db.browse(&request).unwrap();
    let ids: Vec<&Value> = page.rows.iter().map(|r| &r[0]).collect();
    assert_eq!(ids, [&Value::Int(2)]);
    assert_eq!(db.count(&request).unwrap(), 1);
}

#[test]
#[ignore = "needs a CrateDB server: see the module docs"]
fn a_save_writes_each_change_and_shows_at_once_but_keeps_what_was_done() {
    let mut db = Scratch::new("kagi_crate_apply");
    run(
        &mut *db,
        "CREATE TABLE kagi_crate_apply.t \
         (id INT PRIMARY KEY, name TEXT, tags ARRAY(TEXT), doc OBJECT, ok BOOLEAN)",
    );
    run(
        &mut *db,
        "INSERT INTO kagi_crate_apply.t VALUES (1, 'a', [], {}, false), (2, 'b', [], {}, false)",
    );
    refresh(&mut db, "t");
    let catalog = db.catalog().unwrap();
    let table = catalog.table("kagi_crate_apply", "t").unwrap();
    let loaded = run(&mut *db, "SELECT * FROM kagi_crate_apply.t ORDER BY id");
    let target = EditTarget::for_result(Some("kagi_crate_apply"), table, &loaded).unwrap();
    let cv = |column: &str, value: Option<&str>| ColumnValue {
        column: column.into(),
        data_type: table
            .columns
            .iter()
            .find(|c| c.name == column)
            .unwrap()
            .data_type
            .clone(),
        value: value.map(str::to_owned),
        binary: false,
    };

    let written = db
        .apply(
            &target,
            &[
                RowChange::Update {
                    key: vec![cv("id", Some("1"))],
                    set: vec![
                        cv("name", Some("z")),
                        cv("tags", Some("{x,y}")),
                        cv("doc", Some("{\"k\": 1}")),
                        cv("ok", Some("true")),
                    ],
                },
                RowChange::Delete {
                    key: vec![cv("id", Some("2"))],
                },
                RowChange::Insert {
                    values: vec![cv("id", Some("3")), cv("name", Some("new"))],
                },
            ],
        )
        .unwrap();
    assert_eq!(written, 3);
    // Read straight after, as a reload does: no refresh of its own.
    let rows = run(
        &mut *db,
        "SELECT id, name, tags, doc, ok FROM kagi_crate_apply.t ORDER BY id",
    )
    .rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0],
        [
            Value::Int(1),
            Value::Text("z".into()),
            Value::Text("{x,y}".into()),
            Value::Text("{\"k\":1}".into()),
            Value::Bool(true),
        ]
    );
    assert_eq!(db.in_transaction(), Some(false));

    let failed = db.apply(
        &target,
        &[
            RowChange::Update {
                key: vec![cv("id", Some("1"))],
                set: vec![cv("name", Some("kept"))],
            },
            RowChange::Delete {
                key: vec![cv("id", Some("42"))],
            },
        ],
    );
    let Err(Error::PartlySaved { done: 1, message }) = failed else {
        panic!("{failed:?}");
    };
    assert!(message.contains("0 rows matched"), "{message}");
    assert!(
        message.contains("The change before it was saved"),
        "{message}"
    );
    assert!(!message.contains("Nothing was saved"), "{message}");
    let name = &run(&mut *db, "SELECT name FROM kagi_crate_apply.t WHERE id = 1").rows[0][0];
    assert_eq!(name, &Value::Text("kept".into()));

    let failed = db.apply(
        &target,
        &[RowChange::Delete {
            key: vec![cv("id", Some("42"))],
        }],
    );
    assert!(matches!(failed, Err(Error::Query(_))), "{failed:?}");
}

#[test]
#[ignore = "needs a CrateDB server: see the module docs"]
fn a_geo_point_reads_as_wkt_and_saves_back() {
    let mut db = Scratch::new("kagi_crate_geo");
    run(
        &mut *db,
        "CREATE TABLE kagi_crate_geo.stops (id INT PRIMARY KEY, at GEO_POINT)",
    );
    run(
        &mut *db,
        "INSERT INTO kagi_crate_geo.stops VALUES (1, [106.8, -6.2])",
    );
    refresh(&mut db, "stops");
    let catalog = db.catalog().unwrap();
    let table = catalog.table("kagi_crate_geo", "stops").unwrap();
    let loaded = run(&mut *db, "SELECT * FROM kagi_crate_geo.stops");
    assert_eq!(loaded.rows[0][1], Value::Text("POINT (106.8 -6.2)".into()));
    let target = EditTarget::for_result(Some("kagi_crate_geo"), table, &loaded).unwrap();
    let cv = |column: &str, data_type: &str, value: &str| ColumnValue {
        column: column.into(),
        data_type: data_type.into(),
        value: Some(value.into()),
        binary: false,
    };
    db.apply(
        &target,
        &[RowChange::Update {
            key: vec![cv("id", "integer", "1")],
            set: vec![cv("at", "geo_point", "POINT (110.4 -7)")],
        }],
    )
    .unwrap();
    let saved = run(&mut *db, "SELECT at FROM kagi_crate_geo.stops");
    assert_eq!(saved.rows[0][0], Value::Text("POINT (110.4 -7)".into()));
}

#[test]
#[ignore = "needs a CrateDB server: see the module docs"]
fn views_and_users_open_their_create_statements() {
    let mut db = Scratch::new("kagi_crate_definition");
    run(&mut *db, "CREATE TABLE kagi_crate_definition.t (id INT)");
    run(
        &mut *db,
        "CREATE VIEW kagi_crate_definition.v AS SELECT id FROM kagi_crate_definition.t",
    );
    let view = db
        .definition(&DbObject::View {
            namespace: "kagi_crate_definition".into(),
            name: "v".into(),
        })
        .unwrap();
    assert!(
        view.starts_with("CREATE OR REPLACE VIEW \"kagi_crate_definition\".\"v\" AS"),
        "{view}"
    );
    assert!(view.contains("\"kagi_crate_definition\".\"t\""), "{view}");
    run(&mut *db, &view);
    assert_eq!(
        db.definition(&DbObject::Role("crate".into())).unwrap(),
        "CREATE USER \"crate\""
    );
}

#[test]
#[ignore = "needs a CrateDB server: see the module docs"]
fn activity_lists_its_jobs_and_stops_statements_only() {
    let mut db = Scratch::new("kagi_crate_activity");
    let jobs = db.activity().unwrap().expect("listed");
    let own = jobs.iter().find(|job| job.own).expect("the list itself");
    assert_eq!(own.user, "crate");
    assert!(matches!(
        db.kill(&own.id, Kill::Session),
        Err(Error::Query(why)) if why.contains("not connections")
    ));
    assert!(db.kill("'; DROP TABLE x; --", Kill::Query).is_err());
    db.kill(&own.id, Kill::Query).unwrap();
}

#[test]
#[ignore = "needs a CrateDB server: see the module docs"]
fn explain_reads_its_plan_and_read_only_is_left_to_kagi() {
    let mut db = Scratch::new("kagi_crate_explain");
    run(
        &mut *db,
        "CREATE TABLE kagi_crate_explain.t (id INT PRIMARY KEY, n INT)",
    );
    let plan = run(
        &mut *db,
        &explain_sql(
            Planner::Crate,
            "SELECT n, count(*) FROM kagi_crate_explain.t GROUP BY n",
        )
        .unwrap(),
    );
    let steps = read_plan(Planner::Crate, &plan).unwrap();
    assert!(!steps[0].children.is_empty(), "{steps:?}");
    // It would take the setting and go on writing, so it isn't sent.
    db.set_read_only(true).unwrap();
    db.set_read_only(false).unwrap();
}

#[test]
#[ignore = "needs a CrateDB server: see the module docs"]
fn a_cancel_stops_a_save_between_its_changes() {
    let mut db = Scratch::new("kagi_crate_stop");
    run(
        &mut *db,
        "CREATE TABLE kagi_crate_stop.t (id INT PRIMARY KEY, n INT)",
    );
    run(
        &mut *db,
        "INSERT INTO kagi_crate_stop.t SELECT g, 0 FROM generate_series(1, 2000) AS g",
    );
    refresh(&mut db, "t");
    let catalog = db.catalog().unwrap();
    let table = catalog.table("kagi_crate_stop", "t").unwrap();
    let loaded = run(&mut *db, "SELECT * FROM kagi_crate_stop.t LIMIT 1");
    let target = EditTarget::for_result(Some("kagi_crate_stop"), table, &loaded).unwrap();
    let cv = |column: &str, value: String| ColumnValue {
        column: column.into(),
        data_type: "integer".into(),
        value: Some(value),
        binary: false,
    };
    let changes: Vec<RowChange> = (1..=2000)
        .map(|id| RowChange::Update {
            key: vec![cv("id", id.to_string())],
            set: vec![cv("n", "1".into())],
        })
        .collect();
    let canceller = db.canceller();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        canceller.cancel()
    });
    let saved = db.apply(&target, &changes);
    let _ = stopper.join();
    assert!(saved.is_err(), "stopped: {saved:?}");
    let done = run(
        &mut *db,
        "SELECT count(*) FROM kagi_crate_stop.t WHERE n = 1",
    );
    let Value::Int(done) = done.rows[0][0] else {
        panic!("{:?}", done.rows);
    };
    assert!(done > 0 && done < 2000, "{done} written before the stop");
}
