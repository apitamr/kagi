/*!
 * Read on files GDAL and Google Earth's format wrote
 * (`scripts/geodata_fixtures.py`).
 */

use std::path::{Path, PathBuf};

use super::*;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/geo/kml/fixtures")
        .join(name)
}

fn read(name: &str, column_type: Option<&str>) -> Records {
    let text = read_kml(&fixture(name)).expect("the file");
    kml_records(&text, "place", column_type).expect("records")
}

// A cell as `Records` holds one, so rows read like the table.
#[allow(clippy::unnecessary_wraps)]
fn cell(text: &str) -> Option<String> {
    Some(text.to_owned())
}

#[test]
fn google_earths_placemarks_in_folders_give_fields_and_shapes() {
    let records = read("earth.kml", None);
    assert_eq!(
        records.columns,
        ["name", "description", "height", "note", "place"]
    );
    assert_eq!(
        records.rows,
        [
            vec![
                cell("Summit"),
                cell("<b>Gede</b> &amp; Pangrango"),
                cell("2958"),
                cell(""),
                cell("SRID=4326;POINT(106.9832 -6.7818 2958)"),
            ],
            vec![
                cell("Trail"),
                None,
                None,
                None,
                cell(
                    "SRID=4326;LINESTRING(106.95 -6.75 1400,106.97 -6.77 2100,106.9832 -6.7818 2958)"
                ),
            ],
            vec![
                cell("Camp and path"),
                None,
                cell("2400"),
                None,
                cell(
                    "SRID=4326;GEOMETRYCOLLECTION(POINT(106.97 -6.77),LINESTRING(106.97 -6.77,106.98 -6.78))"
                ),
            ],
            vec![
                cell("Fields"),
                None,
                None,
                None,
                cell("SRID=4326;MULTIPOLYGON(((0 0,1 0,1 1,0 0)),((2 0,3 0,3 1,2 0)))"),
            ],
            vec![cell("Recorded walk"), None, None, None, None],
        ]
    );
}

#[test]
fn heights_go_only_where_the_column_takes_them() {
    let records = read("earth.kml", Some("geometry(Point,4326)"));
    assert_eq!(
        records.rows[0][4].as_deref(),
        Some("SRID=4326;POINT(106.9832 -6.7818)")
    );
    let records = read("earth.kml", Some("geometry(GeometryZ,4326)"));
    assert_eq!(
        records.rows[1][4].as_deref(),
        Some("SRID=4326;LINESTRING(106.95 -6.75 1400,106.97 -6.77 2100,106.9832 -6.7818 2958)")
    );
}

#[test]
fn a_kmz_is_read_through_its_doc_kml() {
    assert_eq!(read("earth.kmz", None), read("earth.kml", None));
}

#[test]
fn gdals_schema_data_and_polygon_holes_are_read() {
    let records = read("gdal.kml", None);
    assert_eq!(records.columns, ["name", "lanes", "place"]);
    assert_eq!(
        records.rows,
        [
            vec![cell("Gate"), None, cell("SRID=4326;POINT(106.8 -6.2)")],
            vec![
                cell("Sudirman"),
                cell("6"),
                cell("SRID=4326;LINESTRING(106.8 -6.2,106.9 -6.25)"),
            ],
            vec![
                cell("Area"),
                cell("0"),
                cell(
                    "SRID=4326;POLYGON((106 -6,107 -6,107 -7,106 -6),(106.5 -6.3,106.6 -6.3,106.6 -6.4,106.5 -6.3))"
                ),
            ],
        ]
    );
}

#[test]
fn a_field_named_like_the_spatial_column_gives_way() {
    let text = read_kml(&fixture("gdal.kml")).unwrap();
    let records = kml_records(&text, "name", None).unwrap();
    assert_eq!(records.columns, ["lanes", "name"]);
    assert_eq!(
        records.rows[0][1].as_deref(),
        Some("SRID=4326;POINT(106.8 -6.2)")
    );
}

#[test]
fn a_file_without_a_namespace_and_with_points_alone_is_read() {
    let text = "<kml><Placemark><MultiGeometry><Point><coordinates>1,2</coordinates></Point>\
                <MultiGeometry><Point><coordinates>3,4,5</coordinates></Point></MultiGeometry>\
                </MultiGeometry></Placemark><Placemark><Point><coordinates> </coordinates></Point></Placemark></kml>";
    let records = kml_records(text, "place", None).unwrap();
    assert_eq!(records.columns, ["place"]);
    assert_eq!(
        records.rows,
        [vec![cell("SRID=4326;MULTIPOINT(1 2,3 4)")], vec![None]]
    );
}

#[test]
fn other_text_and_bad_coordinates_are_errors() {
    assert!(kml_records("not xml", "place", None).is_err());
    assert!(kml_records("<gpx></gpx>", "place", None).is_err());
    let entities = "<?xml version=\"1.0\"?><!DOCTYPE kml [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;&a;&a;\">]>\
                    <kml><Placemark><name>&b;</name></Placemark></kml>";
    assert!(
        kml_records(entities, "place", None).is_err(),
        "no DTD's entities"
    );
    let bad = "<kml><Placemark><Point><coordinates>east,2</coordinates></Point></Placemark></kml>";
    let error = kml_records(bad, "place", None).unwrap_err();
    assert!(error.contains("east,2"), "{error}");
    let lonely = "<kml><Placemark><Point><coordinates>1</coordinates></Point></Placemark></kml>";
    assert!(kml_records(lonely, "place", None).is_err());
    let empty = "<kml/>";
    assert_eq!(
        kml_records(empty, "place", None).unwrap(),
        Records {
            columns: vec!["place".into()],
            rows: vec![]
        }
    );
}

#[test]
fn a_kmz_without_kml_and_files_that_arent_zips_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("empty.kmz");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    zip.start_file("pin.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.finish().unwrap();
    assert_eq!(
        read_kml(&path).unwrap_err(),
        "the KMZ file holds no KML file."
    );
    let text = dir.path().join("text.kmz");
    std::fs::write(&text, "hello").unwrap();
    assert!(read_kml(&text).is_err());
}

#[test]
fn a_kmz_entry_named_in_an_old_encoding_is_found() {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("caf@.kml", zip::write::SimpleFileOptions::default())
        .unwrap();
    std::io::Write::write_all(&mut zip, b"<kml/>").unwrap();
    let mut bytes = zip.finish().unwrap().into_inner();
    // The writer only takes UTF-8: make the name CP437's "café.kml" in both headers.
    for at in 0..bytes.len() - 4 {
        if bytes[at..].starts_with(b"caf@") {
            bytes[at + 3] = 0x82;
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.kmz");
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(read_kml(&path).unwrap(), "<kml/>");
}

#[test]
fn extensions_mark_kml() {
    assert!(is_kml(Path::new("trip.KMZ")));
    assert!(is_kml(Path::new("trip.kml")));
    assert!(!is_kml(Path::new("trip.gpx")));
}
