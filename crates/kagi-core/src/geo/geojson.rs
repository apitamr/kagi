/*!
 * Shapes to and from GeoJSON (RFC 7946): EWKT written as a geometry for an
 * export, features read as rows for an import. Nothing is reprojected.
 */

use std::{collections::HashSet, fmt::Write as _};

use serde_json::{Map, Value as Json};

use crate::Records;
use crate::geo::{
    geometry::MAX_DEPTH,
    shapes::{Coord, ShapePart, parse_shape},
};

/**
 * `ewkt` as a GeoJSON geometry object's text; `None` for text that isn't a shape, or an empty one.
 *
 * # Errors
 * A shape in an SRID other than 4326: GeoJSON's coordinates are WGS 84.
 */
pub fn geojson_geometry(ewkt: &str) -> Result<Option<String>, String> {
    let Some(shape) = parse_shape(ewkt) else {
        return Ok(None);
    };
    if let Some(srid) = shape.srid.filter(|srid| *srid != crate::geo::shapes::WGS84) {
        return Err(format!(
            "A shape in SRID {srid}: GeoJSON is in WGS 84 (SRID 4326), and Kagi doesn't reproject. \
             Export ST_Transform(column, 4326) from a query instead."
        ));
    }
    let mut text = String::new();
    match shape.parts.as_slice() {
        [] => return Ok(None),
        [only] => write_part(&mut text, only),
        parts if parts.iter().all(|p| matches!(p, ShapePart::Point(_))) => {
            write_multi(&mut text, "MultiPoint", parts, |text, part| {
                if let ShapePart::Point(c) = part {
                    write_coord(text, *c);
                }
            });
        }
        parts if parts.iter().all(|p| matches!(p, ShapePart::Line(_))) => {
            write_multi(&mut text, "MultiLineString", parts, |text, part| {
                if let ShapePart::Line(coords) = part {
                    write_coords(text, coords);
                }
            });
        }
        parts if parts.iter().all(|p| matches!(p, ShapePart::Polygon(_))) => {
            write_multi(&mut text, "MultiPolygon", parts, |text, part| {
                if let ShapePart::Polygon(rings) = part {
                    write_rings(text, rings);
                }
            });
        }
        parts => {
            text.push_str(r#"{"type":"GeometryCollection","geometries":["#);
            join(&mut text, parts, write_part);
            text.push_str("]}");
        }
    }
    Ok(Some(text))
}

fn write_multi(
    text: &mut String,
    kind: &str,
    parts: &[ShapePart],
    write: impl FnMut(&mut String, &ShapePart),
) {
    let _ = write!(text, r#"{{"type":"{kind}","coordinates":["#);
    join(text, parts, write);
    text.push_str("]}");
}

fn join(text: &mut String, parts: &[ShapePart], mut write: impl FnMut(&mut String, &ShapePart)) {
    for (n, part) in parts.iter().enumerate() {
        if n > 0 {
            text.push(',');
        }
        write(text, part);
    }
}

fn write_part(text: &mut String, part: &ShapePart) {
    match part {
        ShapePart::Point(c) => {
            text.push_str(r#"{"type":"Point","coordinates":"#);
            write_coord(text, *c);
        }
        ShapePart::Line(coords) => {
            text.push_str(r#"{"type":"LineString","coordinates":"#);
            write_coords(text, coords);
        }
        ShapePart::Polygon(rings) => {
            text.push_str(r#"{"type":"Polygon","coordinates":"#);
            write_rings(text, rings);
        }
    }
    text.push('}');
}

fn write_coord(text: &mut String, (x, y): Coord) {
    let _ = write!(text, "[{x},{y}]");
}

fn write_coords(text: &mut String, coords: &[Coord]) {
    text.push('[');
    for (n, c) in coords.iter().enumerate() {
        if n > 0 {
            text.push(',');
        }
        write_coord(text, *c);
    }
    text.push(']');
}

fn write_rings(text: &mut String, rings: &[Vec<Coord>]) {
    text.push('[');
    for (n, ring) in rings.iter().enumerate() {
        if n > 0 {
            text.push(',');
        }
        write_coords(text, ring);
    }
    text.push(']');
}

/// A GeoJSON file read as rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeoJsonRows {
    /// The properties' names, in the order first met.
    pub properties: Vec<String>,
    /// A row per feature: its properties' text, then its geometry's EWKT.
    pub rows: Vec<GeoJsonRow>,
}

/// One feature as a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeoJsonRow {
    /// Its properties' text, in [`GeoJsonRows::properties`]'s order.
    pub properties: Vec<Option<String>>,
    /// Its geometry as EWKT, SRID 4326 as GeoJSON's coordinates are.
    pub geometry: Option<String>,
}

/**
 * Reads `text`, a `FeatureCollection` (or one Feature, or a bare geometry).
 *
 * # Errors
 * Text that isn't JSON, or JSON that isn't GeoJSON, with why.
 */
pub fn read_geojson(text: &str) -> Result<GeoJsonRows, String> {
    let json: Json = serde_json::from_str(text).map_err(|error| format!("Not JSON: {error}"))?;
    read_json(&json)
}

fn read_json(json: &Json) -> Result<GeoJsonRows, String> {
    let features: Vec<&Json> = match kind(json) {
        Some("FeatureCollection") => json
            .get("features")
            .and_then(Json::as_array)
            .ok_or("A FeatureCollection without a features list.")?
            .iter()
            .collect(),
        Some("Feature") => vec![json],
        Some(_) => {
            let geometry = ewkt_of(json).map_err(|why| format!("The geometry: {why}"))?;
            return Ok(GeoJsonRows {
                properties: Vec::new(),
                rows: vec![GeoJsonRow {
                    properties: Vec::new(),
                    geometry: Some(geometry),
                }],
            });
        }
        None => return Err("Not GeoJSON: it has no \"type\".".into()),
    };
    let mut properties: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for feature in &features {
        if let Some(map) = feature.get("properties").and_then(Json::as_object) {
            for name in map.keys() {
                if seen.insert(name.as_str()) {
                    properties.push(name.clone());
                }
            }
        }
    }
    let empty = Map::new();
    let rows = features
        .iter()
        .enumerate()
        .map(|(n, feature)| {
            let map = feature
                .get("properties")
                .and_then(Json::as_object)
                .unwrap_or(&empty);
            let geometry = match feature.get("geometry") {
                None | Some(Json::Null) => None,
                Some(geometry) => {
                    Some(ewkt_of(geometry).map_err(|why| format!("Feature {}: {why}", n + 1))?)
                }
            };
            Ok(GeoJsonRow {
                properties: properties
                    .iter()
                    .map(|name| map.get(name).and_then(property_text))
                    .collect(),
                geometry,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(GeoJsonRows { properties, rows })
}

/**
 * `text`'s features as records to import, each shape's EWKT under
 * `geometry_key`; `None` when it isn't a `FeatureCollection` or Feature.
 */
#[must_use]
pub fn geojson_as_records(text: &str, geometry_key: &str) -> Option<Result<Records, String>> {
    // Cheap first: most files to import aren't GeoJSON.
    if !text.trim_start().starts_with('{') || !text.contains("Feature") {
        return None;
    }
    let json: Json = serde_json::from_str(text).ok()?;
    if !matches!(kind(&json), Some("FeatureCollection" | "Feature")) {
        return None;
    }
    Some(read_json(&json).map(|read| {
        let rows = read
            .rows
            .into_iter()
            .map(|row| (row.properties, row.geometry));
        Records::with_shapes(&read.properties, geometry_key, rows)
    }))
}

fn kind(json: &Json) -> Option<&str> {
    json.get("type").and_then(Json::as_str)
}

fn property_text(value: &Json) -> Option<String> {
    match value {
        Json::Null => None,
        Json::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

fn ewkt_of(geometry: &Json) -> Result<String, String> {
    let mut text = String::from("SRID=4326;");
    write_wkt(&mut text, geometry, 0)?;
    Ok(text)
}

fn write_wkt(text: &mut String, geometry: &Json, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("geometry collections nest too deep.".into());
    }
    let coordinates = || {
        geometry
            .get("coordinates")
            .ok_or_else(|| "a geometry without coordinates.".to_owned())
    };
    match kind(geometry) {
        Some("Point") => {
            text.push_str("POINT(");
            position(text, coordinates()?)?;
            text.push(')');
        }
        Some("MultiPoint") => {
            text.push_str("MULTIPOINT");
            list(text, coordinates()?, position)?;
        }
        Some("LineString") => {
            text.push_str("LINESTRING");
            list(text, coordinates()?, position)?;
        }
        Some("MultiLineString") => {
            text.push_str("MULTILINESTRING");
            list(text, coordinates()?, |t, line| list(t, line, position))?;
        }
        Some("Polygon") => {
            text.push_str("POLYGON");
            list(text, coordinates()?, |t, ring| list(t, ring, position))?;
        }
        Some("MultiPolygon") => {
            text.push_str("MULTIPOLYGON");
            list(text, coordinates()?, |t, polygon| {
                list(t, polygon, |t, ring| list(t, ring, position))
            })?;
        }
        Some("GeometryCollection") => {
            text.push_str("GEOMETRYCOLLECTION");
            let members = geometry
                .get("geometries")
                .ok_or("a collection without geometries.")?;
            list(text, members, |t, member| write_wkt(t, member, depth + 1))?;
        }
        Some(other) => return Err(format!("\u{201c}{other}\u{201d} isn't a geometry.")),
        None => return Err("a geometry without a type.".into()),
    }
    Ok(())
}

fn list(
    text: &mut String,
    items: &Json,
    mut write: impl FnMut(&mut String, &Json) -> Result<(), String>,
) -> Result<(), String> {
    let items = items.as_array().ok_or("coordinates that aren't a list.")?;
    if items.is_empty() {
        text.push_str(" EMPTY");
        return Ok(());
    }
    text.push('(');
    for (n, item) in items.iter().enumerate() {
        if n > 0 {
            text.push(',');
        }
        write(text, item)?;
    }
    text.push(')');
    Ok(())
}

fn position(text: &mut String, position: &Json) -> Result<(), String> {
    let numbers: Vec<f64> = position
        .as_array()
        .ok_or("a position that isn't a list of numbers.")?
        .iter()
        .map(|n| n.as_f64().filter(|n| n.is_finite()))
        .collect::<Option<_>>()
        .ok_or("a position that isn't a list of numbers.")?;
    match numbers.as_slice() {
        [x, y] => {
            let _ = write!(text, "{x} {y}");
        }
        [x, y, z, ..] => {
            let _ = write!(text, "{x} {y} {z}");
        }
        _ => return Err("a position needs at least two numbers.".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_become_geometries_of_their_kind() {
        let cases = [
            (
                "SRID=4326;POINT(106.8 -6.2)",
                r#"{"type":"Point","coordinates":[106.8,-6.2]}"#,
            ),
            (
                "LINESTRING(0 0,1 1)",
                r#"{"type":"LineString","coordinates":[[0,0],[1,1]]}"#,
            ),
            (
                "POLYGON((0 0,4 0,4 4,0 0),(1 1,2 1,2 2,1 1))",
                r#"{"type":"Polygon","coordinates":[[[0,0],[4,0],[4,4],[0,0]],[[1,1],[2,1],[2,2],[1,1]]]}"#,
            ),
            (
                "MULTIPOINT(1 2,3 4)",
                r#"{"type":"MultiPoint","coordinates":[[1,2],[3,4]]}"#,
            ),
            (
                "MULTILINESTRING((0 0,1 1),(2 2,3 3))",
                r#"{"type":"MultiLineString","coordinates":[[[0,0],[1,1]],[[2,2],[3,3]]]}"#,
            ),
            (
                "MULTIPOLYGON(((0 0,1 0,1 1,0 0)),((5 5,6 5,6 6,5 5)))",
                r#"{"type":"MultiPolygon","coordinates":[[[[0,0],[1,0],[1,1],[0,0]]],[[[5,5],[6,5],[6,6],[5,5]]]]}"#,
            ),
            (
                "GEOMETRYCOLLECTION(POINT(1 2),LINESTRING(0 0,1 1))",
                r#"{"type":"GeometryCollection","geometries":[{"type":"Point","coordinates":[1,2]},{"type":"LineString","coordinates":[[0,0],[1,1]]}]}"#,
            ),
        ];
        for (ewkt, geojson) in cases {
            let written = geojson_geometry(ewkt)
                .unwrap()
                .unwrap_or_else(|| panic!("{ewkt}"));
            assert_eq!(written, geojson, "{ewkt}");
            assert!(serde_json::from_str::<Json>(&written).is_ok(), "valid JSON");
        }
        assert_eq!(geojson_geometry("POINT EMPTY"), Ok(None));
        assert_eq!(geojson_geometry("not a shape"), Ok(None));
        let metres = geojson_geometry("SRID=3857;POINT(11880000 -690000)").unwrap_err();
        assert!(metres.contains("SRID 3857"), "{metres}");
    }

    #[test]
    fn a_feature_collection_reads_as_rows() {
        let text = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{"name":"Monas","height":132},
             "geometry":{"type":"Point","coordinates":[106.8272,-6.1754]}},
            {"type":"Feature","properties":{"name":"Zone","open":true,"height":null},
             "geometry":{"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,0]]]}},
            {"type":"Feature","properties":null,"geometry":null}
        ]}"#;
        let read = read_geojson(text).unwrap();
        assert_eq!(read.properties, ["name", "height", "open"]);
        assert_eq!(
            read.rows[0],
            GeoJsonRow {
                properties: vec![Some("Monas".into()), Some("132".into()), None],
                geometry: Some("SRID=4326;POINT(106.8272 -6.1754)".into()),
            }
        );
        assert_eq!(
            read.rows[1].geometry.as_deref(),
            Some("SRID=4326;POLYGON((0 0,1 0,1 1,0 0))")
        );
        assert_eq!(read.rows[1].properties[2].as_deref(), Some("true"));
        assert_eq!(
            read.rows[2],
            GeoJsonRow {
                properties: vec![None, None, None],
                geometry: None
            }
        );
        // What it wrote reads back as the shape it was.
        let ewkt = read.rows[1].geometry.clone().unwrap();
        assert_eq!(
            parse_shape(&ewkt).unwrap().parts,
            parse_shape("POLYGON((0 0,1 0,1 1,0 0))").unwrap().parts
        );
    }

    #[test]
    fn every_kind_reads_including_z_and_empty_ones() {
        let read = |geometry: &str| {
            let text = format!(r#"{{"type":"Feature","properties":{{}},"geometry":{geometry}}}"#);
            read_geojson(&text).map(|rows| rows.rows[0].geometry.clone().unwrap())
        };
        assert_eq!(
            read(r#"{"type":"Point","coordinates":[1,2,3]}"#).unwrap(),
            "SRID=4326;POINT(1 2 3)"
        );
        assert_eq!(
            read(r#"{"type":"MultiPolygon","coordinates":[[[[0,0],[1,0],[1,1],[0,0]]]]}"#).unwrap(),
            "SRID=4326;MULTIPOLYGON(((0 0,1 0,1 1,0 0)))"
        );
        assert_eq!(
            read(r#"{"type":"GeometryCollection","geometries":[{"type":"Point","coordinates":[1,2]}]}"#)
                .unwrap(),
            "SRID=4326;GEOMETRYCOLLECTION(POINT(1 2))"
        );
        assert_eq!(
            read(r#"{"type":"LineString","coordinates":[]}"#).unwrap(),
            "SRID=4326;LINESTRING EMPTY"
        );
        // Each reads back through the shape parser.
        for ewkt in [
            read(r#"{"type":"MultiLineString","coordinates":[[[0,0],[1,1]]]}"#).unwrap(),
            read(r#"{"type":"MultiPoint","coordinates":[[0,0],[1,1]]}"#).unwrap(),
        ] {
            assert!(parse_shape(&ewkt).is_some(), "{ewkt}");
        }
    }

    #[test]
    fn what_isnt_geojson_is_refused_with_why() {
        assert!(read_geojson("nope").unwrap_err().starts_with("Not JSON"));
        assert!(read_geojson("{}").unwrap_err().contains("no \"type\""));
        assert!(
            read_geojson(r#"{"type":"FeatureCollection"}"#)
                .unwrap_err()
                .contains("features")
        );
        let bad = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","geometry":{"type":"Point","coordinates":[1,2]}},
            {"type":"Feature","geometry":{"type":"Point","coordinates":["a",2]}}]}"#;
        assert!(read_geojson(bad).unwrap_err().starts_with("Feature 2:"));
        let circle = r#"{"type":"Feature","geometry":{"type":"Circle","coordinates":[1,2]}}"#;
        assert!(read_geojson(circle).unwrap_err().contains("Circle"));
        let deep = format!(
            r#"{{"type":"Feature","geometry":{}{{"type":"Point","coordinates":[1,2]}}{}}}"#,
            r#"{"type":"GeometryCollection","geometries":["#.repeat(MAX_DEPTH + 2),
            "]}".repeat(MAX_DEPTH + 2)
        );
        assert!(read_geojson(&deep).unwrap_err().contains("too deep"));
    }

    #[test]
    fn features_become_records_for_an_import() {
        let text = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{"name":"Monas","place":"x"},
             "geometry":{"type":"Point","coordinates":[1,2]}},
            {"type":"Feature","properties":{"name":"Nowhere"},"geometry":null}]}"#;
        let records = geojson_as_records(text, "place").unwrap().unwrap();
        assert_eq!(
            records.columns,
            ["name", "place"],
            "the shape last, in place's stead"
        );
        assert_eq!(
            records.rows,
            [
                vec![
                    Some("Monas".to_owned()),
                    Some("SRID=4326;POINT(1 2)".to_owned())
                ],
                vec![Some("Nowhere".to_owned()), None],
            ]
        );
        assert_eq!(geojson_as_records("id,name\n1,a", "geom"), None, "CSV");
        assert_eq!(
            geojson_as_records(r#"[{"a":1}]"#, "geom"),
            None,
            "plain JSON"
        );
        assert_eq!(
            geojson_as_records(r#"{"note":"Feature"}"#, "geom"),
            None,
            "an object that isn't GeoJSON"
        );
        let broken = r#"{"type":"Feature","geometry":{"type":"Point"}}"#;
        assert!(geojson_as_records(broken, "geom").unwrap().is_err());
    }

    #[test]
    fn a_bare_geometry_is_one_row() {
        let read = read_geojson(r#"{"type":"Point","coordinates":[1,2]}"#).unwrap();
        assert_eq!(read.properties, Vec::<String>::new());
        assert_eq!(
            read.rows[0].geometry.as_deref(),
            Some("SRID=4326;POINT(1 2)")
        );
    }
}
