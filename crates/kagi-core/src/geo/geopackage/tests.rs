//! Read on `transit.gpkg`, which GDAL wrote (`scripts/geodata_fixtures.py`).

use std::path::{Path, PathBuf};

use super::*;
use crate::geo::geometry::Dims;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/geo/geopackage/fixtures/transit.gpkg")
}

fn read(prefer: &str, column_type: Option<&str>) -> GeoPackageLayer {
    geopackage_records(&fixture(), prefer, "place", column_type).expect("a layer")
}

// A cell as `Records` holds one, so rows read like the table.
#[allow(clippy::unnecessary_wraps)]
fn cell(text: &str) -> Option<String> {
    Some(text.to_owned())
}

#[test]
fn the_first_layer_gives_its_columns_then_its_shapes_in_wgs_84() {
    let layer = read("nothing like it", None);
    assert_eq!(layer.name, "stops");
    let records = layer.records;
    assert_eq!(
        records.columns,
        ["fid", "name", "riders", "score", "opened", "place"]
    );
    assert_eq!(
        records.rows,
        [
            vec![
                cell("1"),
                cell("Monas"),
                cell("1200"),
                cell("4.5"),
                cell("1975-07-12"),
                cell("SRID=4326;POINT(106.8227 -6.1754)"),
            ],
            vec![
                cell("2"),
                cell("Pasar Rumput 市場"),
                None,
                cell("3.25"),
                None,
                cell("SRID=4326;POINT(106.8456 -6.2088)"),
            ],
            vec![cell("3"), cell("Unplaced"), cell("0"), None, None, None],
        ]
    );
}

#[test]
fn the_layer_named_like_the_table_is_read_and_keeps_heights_where_taken() {
    let layer = read("ROUTES", Some("geometry(LineStringZ,32748)"));
    assert_eq!(layer.name, "routes");
    assert_eq!(layer.records.columns, ["fid", "code", "place"]);
    assert_eq!(
        layer.records.rows,
        [vec![
            cell("1"),
            cell("1A"),
            cell("SRID=32748;LINESTRING(701000 9317000 12.5,702500 9318250 30)"),
        ]]
    );
    let flat = read("routes", Some("geometry(LineString,32748)"));
    assert_eq!(
        flat.records.rows[0][2].as_deref(),
        Some("SRID=32748;LINESTRING(701000 9317000,702500 9318250)")
    );
}

#[test]
fn polygons_keep_their_holes_and_multipolygons_their_parts() {
    let shapes: Vec<_> = read("zones", None)
        .records
        .rows
        .into_iter()
        .map(|row| row.last().cloned().flatten())
        .collect();
    assert_eq!(
        shapes,
        [
            cell(
                "SRID=3857;POLYGON((0 0,100 0,100 100,0 100,0 0),(10 10,10 20,20 20,20 10,10 10))"
            ),
            cell(
                "SRID=3857;MULTIPOLYGON(((200 0,300 0,300 50,200 0)),((400 0,500 0,500 50,400 0)))"
            ),
        ]
    );
}

#[test]
fn a_system_that_isnt_epsgs_gives_no_srid() {
    let layer = read("notes", None);
    assert_eq!(layer.records.columns, ["fid", "note", "place"]);
    assert_eq!(
        layer.records.rows,
        [vec![cell("1"), cell("no shapes here"), None]]
    );
}

#[test]
fn a_column_named_like_the_spatial_one_gives_way() {
    let layer = geopackage_records(&fixture(), "stops", "name", None).unwrap();
    assert_eq!(
        layer.records.columns,
        ["fid", "riders", "score", "opened", "name"]
    );
    assert_eq!(
        layer.records.rows[0][4].as_deref(),
        Some("SRID=4326;POINT(106.8227 -6.1754)")
    );
}

#[test]
fn other_files_are_refused_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("plain.gpkg");
    let db = Connection::open(&plain).unwrap();
    db.execute_batch("CREATE TABLE t (x INTEGER)").unwrap();
    drop(db);
    let error = geopackage_records(&plain, "", "place", None).unwrap_err();
    assert!(error.starts_with("this isn't a GeoPackage"), "{error}");

    let text = dir.path().join("text.gpkg");
    std::fs::write(&text, "not a database at all, just some words").unwrap();
    assert!(geopackage_records(&text, "", "place", None).is_err());

    let missing = dir.path().join("missing.gpkg");
    assert!(geopackage_records(&missing, "", "place", None).is_err());
}

#[test]
fn extensions_mark_geopackages() {
    assert!(is_geopackage(Path::new("a/b.GPKG")));
    assert!(!is_geopackage(Path::new("b.sqlite")));
}

fn blob(flags: u8, envelope: usize) -> Vec<u8> {
    let mut out = vec![b'G', b'P', 0, flags];
    out.extend(4326_i32.to_be_bytes());
    out.extend(std::iter::repeat_n(0, envelope));
    out.push(1);
    out.extend(1_u32.to_le_bytes());
    out.extend(1_f64.to_le_bytes());
    out.extend(2_f64.to_le_bytes());
    out
}

#[test]
fn headers_of_each_envelope_are_skipped() {
    for (code, size) in [(0, 0), (1, 32), (2, 48), (3, 48), (4, 64)] {
        assert_eq!(
            blob::ewkt(&blob(code << 1, size), Dims::ALL).as_deref(),
            Ok("POINT(1 2)"),
            "envelope {code}"
        );
    }
}

#[test]
fn damaged_or_extended_shapes_are_errors_not_panics() {
    assert!(blob::ewkt(b"", Dims::ALL).is_err());
    assert!(blob::ewkt(b"GP", Dims::ALL).is_err());
    assert!(blob::ewkt(&blob(5 << 1, 0), Dims::ALL).is_err());
    assert!(blob::ewkt(&blob(0b10_0000, 0), Dims::ALL).is_err());
    let mut cut = blob(4 << 1, 64);
    cut.truncate(40);
    assert!(blob::ewkt(&cut, Dims::ALL).is_err());
    let mut tail = blob(0, 0);
    tail.push(0);
    assert!(blob::ewkt(&tail, Dims::ALL).is_err());
}
