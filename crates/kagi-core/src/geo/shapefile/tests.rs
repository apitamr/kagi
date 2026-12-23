//! Read against files pyshp wrote (`scripts/shapefile_fixtures.py`).

use std::path::PathBuf;

use serde_json::Value as Json;

use super::*;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/geo/shapefile/fixtures")
        .join(name)
}

fn records(name: &str) -> Vec<Json> {
    let files = ShapefileFiles::read(&fixture(name)).expect("read");
    let records = shapefile_records(&files, "geom", None).expect("records");
    records
        .rows
        .into_iter()
        .map(|row| {
            let object = records
                .columns
                .iter()
                .cloned()
                .zip(row.into_iter().map(|v| v.map_or(Json::Null, Json::String)))
                .collect();
            Json::Object(object)
        })
        .collect()
}

#[test]
fn points_carry_every_kind_of_attribute_and_the_srid() {
    let rows = records("places.shp");
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0],
        serde_json::json!({
            "name": "Jakarta",
            "pop": "10562088",
            "area": "661.500",
            "capital": "true",
            "founded": "1527-06-22",
            "geom": "SRID=4326;POINT(106.8456 -6.2088)",
        })
    );
    assert_eq!(rows[1]["name"], "São Paulo | SP", "UTF-8, as its .cpg says");
    assert_eq!(rows[1]["pop"], Json::Null, "an empty number is NULL");
    assert_eq!(rows[1]["capital"], "false");
    assert_eq!(rows[2]["geom"], Json::Null, "a record with no shape");
    assert_eq!(rows[2]["founded"], Json::Null);
    let keys: Vec<&String> = rows[0].as_object().expect("object").keys().collect();
    assert_eq!(keys, ["name", "pop", "area", "capital", "founded", "geom"]);
}

#[test]
fn lines_in_a_utm_zone_keep_its_srid_and_their_parts() {
    let rows = records("roads.shp");
    assert_eq!(
        rows[0]["geom"],
        "SRID=32648;LINESTRING(700000 9300000,701000 9301000)"
    );
    assert_eq!(
        rows[1]["geom"],
        "SRID=32648;MULTILINESTRING((700000 9300000,700500 9300000),\
         (702000 9302000,702000 9303000,703000 9303000))"
    );
}

#[test]
fn polygons_keep_their_holes_and_parts_and_latin1_text_reads() {
    let rows = records("parks.shp");
    assert_eq!(rows[0]["name"], "Zürich Park", "Latin-1 without a .cpg");
    assert_eq!(
        rows[0]["geom"], "POLYGON((0 0,0 10,10 10,10 0,0 0),(2 2,4 2,4 4,2 4,2 2))",
        "no .prj: no SRID"
    );
    assert_eq!(
        rows[1]["geom"],
        "MULTIPOLYGON(((20 0,20 5,25 5,25 0,20 0)),((30 0,30 5,35 5,35 0,30 0)))"
    );
    let hills = records("hills.shp");
    assert_eq!(
        hills[0]["geom"], "POLYGON((0 0 5,0 1 6,1 1 7,0 0 5))",
        "a PolygonZ keeps its heights; it has no measures"
    );
}

#[test]
fn heights_and_measures_are_kept_and_still_read() {
    let stations = records("stations.shp");
    assert_eq!(stations[0]["geom"], "POINT(106.8 -6.2 12.5 3)", "z and m");
    let tracks = records("tracks.shp");
    assert_eq!(
        tracks[0]["geom"], "LINESTRINGM(0 0 0,10 0 10,10 5 15)",
        "measures without heights"
    );
    for (rows, x, y) in [(&stations, 106.8, -6.2), (&tracks, 0., 0.)] {
        let text = rows[0]["geom"].as_str().expect("text");
        let shape = crate::parse_shape(text).expect(text);
        let first = match &shape.parts[0] {
            crate::ShapePart::Point(c) => *c,
            crate::ShapePart::Line(line) => line[0],
            crate::ShapePart::Polygon(rings) => rings[0][0],
        };
        assert_eq!(first, (x, y), "{text}");
    }
}

#[test]
fn a_multipatch_becomes_polygons() {
    let roofs = records("roofs.shp");
    assert_eq!(
        roofs[0]["geom"],
        "MULTIPOLYGON(((0 0 3,0 1 3,1 0 4,0 0 3)),((0 1 3,1 0 4,1 1 4,0 1 3)))"
    );
    assert_eq!(
        roofs[1]["geom"],
        "POLYGON((0 0 1,0 10 1,10 10 1,10 0 1,0 0 1),(2 2 1,4 2 1,4 4 1,2 4 1,2 2 1))"
    );
    for row in &roofs {
        let text = row["geom"].as_str().expect("text");
        assert!(crate::parse_shape(text).is_some(), "{text} reads");
    }
}

#[test]
fn a_zip_reads_like_the_files_in_it() {
    let zipped = ShapefileFiles::read(&fixture("places.zip")).expect("zip");
    let loose = ShapefileFiles::read(&fixture("places.shp")).expect("files");
    assert_eq!(zipped, loose);
    assert!(is_shapefile(&fixture("places.zip")) && is_shapefile(&fixture("PLACES.SHP")));
    assert!(!is_shapefile(&fixture("places.dbf")));
    assert!(ShapefileFiles::from_zip(b"not a zip").is_err());
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, ext) in [("Places.SHP", "shp"), ("places.dbf", "dbf")] {
        archive
            .start_file(name, zip::write::SimpleFileOptions::default())
            .expect("entry");
        let bytes = std::fs::read(fixture(&format!("places.{ext}"))).expect("fixture");
        std::io::Write::write_all(&mut archive, &bytes).expect("write");
    }
    let bytes = archive.finish().expect("zip").into_inner();
    let mixed = ShapefileFiles::from_zip(&bytes).expect("read");
    assert!(mixed.dbf.is_some(), "its attributes found");
}

#[test]
fn an_attribute_named_like_the_column_gives_way() {
    let files = ShapefileFiles::read(&fixture("roads.shp")).expect("read");
    let records = shapefile_records(&files, "ref", None).expect("records");
    assert_eq!(records.columns, ["ref"], "the attribute gave way");
    let shape = records.rows[0][0].as_deref().unwrap_or_default();
    assert!(shape.starts_with("SRID=32648;LINESTRING"), "{shape}");
}

#[test]
fn damaged_files_are_errors_not_panics() {
    let mut files = ShapefileFiles::read(&fixture("parks.shp")).expect("read");
    let whole = files.shp.clone();
    for cut in [0, 50, 100, 110, whole.len() - 3] {
        files.shp = whole[..cut].to_vec();
        if cut > 0 {
            assert!(
                shapefile_records(&files, "g", None).is_err(),
                "cut at {cut}"
            );
        }
    }
    files.shp = whole;
    files.dbf = files.dbf.map(|dbf| dbf[..40].to_vec());
    assert!(shapefile_records(&files, "g", None).is_err());
}

#[test]
fn prj_files_name_their_srid_when_kagi_knows_it() {
    use super::prj::srid_of;
    assert_eq!(srid_of(r#"GEOGCS["WGS 84",DATUM["WGS_1984"]]"#), Some(4326));
    assert_eq!(
        srid_of(r#"PROJCS["WGS 84 / UTM zone 33S",GEOGCS["WGS 84"]]"#),
        Some(32733)
    );
    assert_eq!(
        srid_of(r#"PROJCS["WGS_84_Pseudo_Mercator",GEOGCS["GCS_WGS_1984"]]"#),
        Some(3857)
    );
    assert_eq!(
        srid_of(r#"PROJCS["x",GEOGCS["y",AUTHORITY["EPSG","4326"]],AUTHORITY["EPSG","2154"]]"#),
        Some(2154),
        "the outermost code"
    );
    assert_eq!(
        srid_of(r#"PROJCS["x",GEOGCS["y",AUTHORITY["EPSG","4326"]]]"#),
        None,
        "its GEOGCS's code isn't the projection's"
    );
    assert_eq!(
        srid_of(r#"PROJCS["NAD83 / UTM zone 10N",GEOGCS["NAD83"]]"#),
        Some(26910)
    );
    assert_eq!(
        srid_of(r#"PROJCS["Tokyo / UTM zone 54N",GEOGCS["Tokyo"]]"#),
        None,
        "a datum Kagi doesn't convert"
    );
    assert_eq!(
        srid_of(r#"PROJCS["WGS 84 / UTM zone 61N",GEOGCS["WGS 84"]]"#),
        None
    );
    assert_eq!(
        srid_of(r#"PROJCS["NAD_1983_UTM_Zone_10N",GEOGCS["GCS_North_American_1983"]]"#),
        Some(26910)
    );
    assert_eq!(
        srid_of(r#"PROJCS["ETRS89 / UTM zone 32N",GEOGCS["ETRS89"]]"#),
        Some(25832)
    );
    assert_eq!(
        srid_of(r#"GEOGCS["GCS_North_American_1983",DATUM["D_North_American_1983"]]"#),
        Some(4269)
    );
    assert_eq!(
        srid_of(r#"GEOGCS["GCS_ETRS_1989",DATUM["D_ETRS_1989"]]"#),
        Some(4258)
    );
    assert_eq!(
        srid_of(r#"PROJCS["WGS_1984_World_Mercator",GEOGCS["GCS_WGS_1984"]]"#),
        Some(3395)
    );
    assert_eq!(srid_of(""), None);
}

#[test]
fn heights_and_measures_go_only_where_the_column_takes_them() {
    let files = ShapefileFiles::read(&fixture("stations.shp")).expect("read");
    let shape = |column: Option<&str>| {
        let records = shapefile_records(&files, "geom", column).expect("records");
        records.rows[0].last().cloned().flatten().expect("a shape")
    };
    assert_eq!(shape(None), "POINT(106.8 -6.2 12.5 3)", "any type");
    assert_eq!(shape(Some("geometry")), "POINT(106.8 -6.2 12.5 3)");
    assert_eq!(
        shape(Some("geometry(Point,4326)")),
        "POINT(106.8 -6.2)",
        "2D"
    );
    assert_eq!(
        shape(Some("geometry(PointZ,4326)")),
        "POINT(106.8 -6.2 12.5)"
    );
    assert_eq!(shape(Some("geometry(PointM,4326)")), "POINTM(106.8 -6.2 3)");
    assert_eq!(
        shape(Some("geometry(PointZM,4326)")),
        "POINT(106.8 -6.2 12.5 3)"
    );
    assert_eq!(shape(Some("geography(Polygon,4326)")), "POINT(106.8 -6.2)");
    assert_eq!(shape(Some("TEXT")), "POINT(106.8 -6.2 12.5 3)");
}

#[test]
fn an_empty_multipatch_part_keeps_the_others_types() {
    /*
     * A MultiPatch of three parts, the first empty: a strip (type 0) that
     * has no points, then an outer ring (2) and its hole (3).
     */
    let ring = |points: &[(f64, f64)]| -> Vec<u8> {
        points
            .iter()
            .flat_map(|(x, y)| [x.to_le_bytes(), y.to_le_bytes()].concat())
            .collect()
    };
    let outer = [(0., 0.), (0., 10.), (10., 10.), (10., 0.), (0., 0.)];
    let hole = [(2., 2.), (4., 2.), (4., 4.), (2., 4.), (2., 2.)];
    let mut content = Vec::new();
    content.extend(31_i32.to_le_bytes());
    content.extend([0_u8; 32]);
    content.extend(3_i32.to_le_bytes());
    content.extend(10_i32.to_le_bytes());
    for start in [0_i32, 0, 5] {
        content.extend(start.to_le_bytes());
    }
    for kind in [0_i32, 2, 3] {
        content.extend(kind.to_le_bytes());
    }
    content.extend(ring(&outer));
    content.extend(ring(&hole));
    content.extend([0_u8; 16]);
    content.extend([0_u8; 80]);
    let mut shp = Vec::new();
    shp.extend(9994_i32.to_be_bytes());
    shp.extend([0_u8; 20]);
    let length = i32::try_from((100 + 8 + content.len()) / 2).expect("small");
    shp.extend(length.to_be_bytes());
    shp.extend([0_u8; 72]);
    shp.extend(1_i32.to_be_bytes());
    shp.extend(
        i32::try_from(content.len() / 2)
            .expect("small")
            .to_be_bytes(),
    );
    shp.extend(content);
    let files = ShapefileFiles {
        shp,
        ..ShapefileFiles::default()
    };
    let records = shapefile_records(&files, "geom", None).expect("records");
    assert_eq!(
        records.rows[0][0].as_deref(),
        Some("POLYGON((0 0 0,0 10 0,10 10 0,10 0 0,0 0 0),(2 2 0,4 2 0,4 4 0,2 4 0,2 2 0))")
    );
}
