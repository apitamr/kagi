//! Integration tests of PostGIS's shapes (`KAGI_TEST_POSTGIS`).

use kagi_core::{BrowseRequest, Changeset, CompareOp, Filter, Value};

use super::tests::{Scratch, profile_from, run, scratch};

fn session_with_schema(schema: &'static str) -> Scratch {
    /*
     * Tests run at once, and two `CREATE EXTENSION`s on a fresh server
     * race to the same catalog row: one at a time.
     */
    static CREATING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let mut db = scratch(&profile_from("KAGI_TEST_POSTGIS"), schema);
    let one = CREATING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    run(&mut *db, "CREATE EXTENSION IF NOT EXISTS postgis");
    drop(one);
    db
}

#[test]
#[ignore = "needs a PostGIS server: see the module docs"]
fn shapes_read_edit_and_filter_as_ewkt() {
    let mut db = session_with_schema("kagi_postgis");
    run(
        &mut *db,
        "CREATE TABLE kagi_postgis.stops (id int PRIMARY KEY, place geometry(Point,4326), \
         area geography(Polygon,4326), route geometry)",
    );
    run(
        &mut *db,
        "INSERT INTO kagi_postgis.stops VALUES (1, 'SRID=4326;POINT(106.82 -6.17)', \
         'SRID=4326;POLYGON((0 0,1 0,1 1,0 0))', 'LINESTRING(0 0,1 1)'), (2, NULL, NULL, NULL)",
    );
    let catalog = db.catalog().unwrap();
    let table = catalog.table("kagi_postgis", "stops").unwrap().clone();
    let types: Vec<&str> = table.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(
        types,
        [
            "integer",
            "geometry(Point,4326)",
            "geography(Polygon,4326)",
            "geometry"
        ]
    );

    let loaded = run(&mut *db, "SELECT * FROM kagi_postgis.stops ORDER BY id");
    assert_eq!(
        &loaded.rows[0][1..],
        [
            Value::Text("SRID=4326;POINT(106.82 -6.17)".into()),
            Value::Text("SRID=4326;POLYGON((0 0,1 0,1 1,0 0))".into()),
            Value::Text("LINESTRING(0 0,1 1)".into()),
        ]
    );

    let target = kagi_core::EditTarget::for_result(Some("kagi_postgis"), &table, &loaded).unwrap();
    let mut changes = Changeset::new(loaded.rows.len());
    changes
        .set_cell(
            0,
            1,
            Some("SRID=4326;POINT(106.9 -6.2)".into()),
            loaded.rows[0].get(1),
        )
        .unwrap();
    let statements = changes.changes(&target, &loaded).unwrap();
    db.apply(&target, &statements).unwrap();
    let stored = run(
        &mut *db,
        "SELECT ST_AsEWKT(place) FROM kagi_postgis.stops WHERE id = 1",
    );
    assert_eq!(
        stored.rows[0][0],
        Value::Text("SRID=4326;POINT(106.9 -6.2)".into())
    );

    let mut request = BrowseRequest {
        namespace: Some("kagi_postgis".into()),
        table,
        sort: Vec::new(),
        filters: vec![vec![("place".into(), Filter::Contains("106.9".into()))]],
        offset: 0,
        limit: 10,
    };
    assert_eq!(db.browse(&request).unwrap().rows.len(), 1);
    request.filters = vec![vec![(
        "place".into(),
        Filter::Compare(CompareOp::Eq, "SRID=4326;POINT(106.9 -6.2)".into()),
    )]];
    assert_eq!(db.count(&request).unwrap(), 1);
}

#[test]
#[ignore = "needs a PostGIS server: see the module docs"]
fn shapes_are_filtered_by_the_area_they_touch() {
    let mut db = session_with_schema("kagi_postgis_area");
    run(
        &mut *db,
        "CREATE TABLE kagi_postgis_area.places (id int PRIMARY KEY, \
         place geometry(Point,4326), zone geography(Polygon,4326), route geometry)",
    );
    run(
        &mut *db,
        "INSERT INTO kagi_postgis_area.places VALUES \
         (1, 'SRID=4326;POINT(1 1)', 'SRID=4326;POLYGON((0 0,2 0,2 2,0 0))', 'SRID=4326;LINESTRING(0 0,2 2)'), \
         (2, 'SRID=4326;POINT(10 10)', 'SRID=4326;POLYGON((9 9,11 9,11 11,9 9))', 'SRID=4326;LINESTRING(9 9,11 11)'), \
         (3, NULL, NULL, NULL)",
    );
    let catalog = db.catalog().unwrap();
    let table = catalog
        .table("kagi_postgis_area", "places")
        .unwrap()
        .clone();
    for column in ["place", "zone", "route"] {
        let request = BrowseRequest {
            namespace: Some("kagi_postgis_area".into()),
            table: table.clone(),
            sort: Vec::new(),
            filters: vec![vec![(column.into(), Filter::InArea("0.5 0.5, 3 3".into()))]],
            offset: 0,
            limit: 10,
        };
        let rows = db.browse(&request).unwrap().rows;
        assert_eq!(rows.len(), 1, "{column}");
        assert_eq!(rows[0][0], Value::Int(1), "{column}");
    }
}

#[test]
#[ignore = "needs a PostGIS server: see the module docs"]
fn an_imported_features_shape_goes_in_as_its_type() {
    let mut db = session_with_schema("kagi_postgis_import");
    run(
        &mut *db,
        "CREATE TABLE kagi_postgis_import.stops (id serial PRIMARY KEY, name text, \
         place geometry(Point,4326), zone geography(Polygon,4326))",
    );
    let catalog = db.catalog().unwrap();
    let table = catalog
        .table("kagi_postgis_import", "stops")
        .unwrap()
        .clone();
    let target = kagi_core::EditTarget {
        namespace: Some("kagi_postgis_import".into()),
        table: table.name.clone(),
        columns: table.columns.clone(),
    };
    let rows = vec![vec![
        Some("Monas".to_owned()),
        Some("SRID=4326;POINT(106.8272 -6.1754)".to_owned()),
        Some("SRID=4326;POLYGON((0 0,1 0,1 1,0 0))".to_owned()),
    ]];
    let changes = kagi_core::insert_changes(&target, &[Some(1), Some(2), Some(3)], &rows);
    db.apply(&target, &changes).unwrap();
    let stored = run(
        &mut *db,
        "SELECT name, ST_AsEWKT(place), ST_AsEWKT(zone) FROM kagi_postgis_import.stops",
    );
    assert_eq!(
        stored.rows[0],
        [
            Value::Text("Monas".into()),
            Value::Text("SRID=4326;POINT(106.8272 -6.1754)".into()),
            Value::Text("SRID=4326;POLYGON((0 0,1 0,1 1,0 0))".into()),
        ]
    );
}

fn imported(
    db: &mut Scratch,
    (schema, table): (&str, &str),
    records: &kagi_core::Records,
    select: &str,
) -> Vec<Vec<Value>> {
    let catalog = db.catalog().unwrap();
    let def = catalog.table(schema, table).unwrap().clone();
    let target = kagi_core::EditTarget {
        namespace: Some(schema.into()),
        table: def.name.clone(),
        columns: def.columns.clone(),
    };
    let mapping: Vec<Option<usize>> = records
        .columns
        .iter()
        .map(|name| target.columns.iter().position(|c| &c.name == name))
        .collect();
    let changes = kagi_core::insert_changes(&target, &mapping, &records.rows);
    db.apply(&target, &changes).unwrap();
    run(&mut **db, select).rows
}

fn fixture(path: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kagi-core/src/geo")
        .join(path)
}

#[test]
#[ignore = "needs a PostGIS server: see the module docs"]
fn geopackage_layers_and_kml_placemarks_go_in_as_their_types() {
    let mut db = session_with_schema("kagi_postgis_geodata");
    run(
        &mut *db,
        "CREATE TABLE kagi_postgis_geodata.routes (id serial PRIMARY KEY, code text, \
         line geometry(LineStringZ,32748))",
    );
    run(
        &mut *db,
        "CREATE TABLE kagi_postgis_geodata.zones (id serial PRIMARY KEY, zone text, \
         area geometry(Geometry,3857))",
    );
    run(
        &mut *db,
        "CREATE TABLE kagi_postgis_geodata.trip (id serial PRIMARY KEY, name text, \
         height integer, spot geometry)",
    );
    let gpkg = fixture("geopackage/fixtures/transit.gpkg");

    let routes =
        kagi_core::geopackage_records(&gpkg, "routes", "line", Some("geometry(LineStringZ,32748)"))
            .unwrap();
    assert_eq!(
        imported(
            &mut db,
            ("kagi_postgis_geodata", "routes"),
            &routes.records,
            "SELECT code, ST_AsEWKT(line) FROM kagi_postgis_geodata.routes",
        ),
        [[
            Value::Text("1A".into()),
            Value::Text("SRID=32748;LINESTRING(701000 9317000 12.5,702500 9318250 30)".into()),
        ]]
    );

    let zones =
        kagi_core::geopackage_records(&gpkg, "zones", "area", Some("geometry(Geometry,3857)"))
            .unwrap();
    let stored = imported(
        &mut db,
        ("kagi_postgis_geodata", "zones"),
        &zones.records,
        "SELECT GeometryType(area), ST_SRID(area) FROM kagi_postgis_geodata.zones ORDER BY id",
    );
    assert_eq!(
        stored,
        [
            [Value::Text("POLYGON".into()), Value::Int(3857)],
            [Value::Text("MULTIPOLYGON".into()), Value::Int(3857)],
        ]
    );

    let kml = kagi_core::read_kml(&fixture("kml/fixtures/earth.kmz")).unwrap();
    let trip = kagi_core::kml_records(&kml, "spot", Some("geometry")).unwrap();
    let stored = imported(
        &mut db,
        ("kagi_postgis_geodata", "trip"),
        &trip,
        "SELECT name, height, ST_AsEWKT(spot) FROM kagi_postgis_geodata.trip ORDER BY id",
    );
    assert_eq!(stored.len(), 5);
    assert_eq!(
        stored[0],
        [
            Value::Text("Summit".into()),
            Value::Int(2958),
            Value::Text("SRID=4326;POINT(106.9832 -6.7818 2958)".into()),
        ]
    );
    assert_eq!(
        stored[2][2],
        Value::Text(
            "SRID=4326;GEOMETRYCOLLECTION(POINT(106.97 -6.77),LINESTRING(106.97 -6.77,106.98 -6.78))"
                .into()
        )
    );
    assert_eq!(stored[4][2], Value::Null, "a track has no shape here");
}
