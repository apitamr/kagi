//! KML placemarks to import: a `.kml` or `.kmz` read into [`Records`], shapes as EWKT. No GPUI.

mod shape;

use std::{collections::HashMap, path::Path};

use roxmltree::{Document, Node};

use crate::Records;
use crate::{
    data::import::{MAX_SOURCE_BYTES, has_extension, read_capped, too_large},
    geo::geometry::column_dims,
};

const WGS84: u32 = 4326;

/// Whether `path` is KML to read with [`read_kml`]: a `.kml`, or a `.kmz`.
#[must_use]
pub fn is_kml(path: &Path) -> bool {
    has_extension(path, "kml") || has_extension(path, "kmz")
}

/**
 * The KML text at `path`: a `.kml` file's, or a `.kmz`'s `doc.kml` (else its topmost `.kml`).
 *
 * # Errors
 * The file can't be read, is too large or isn't UTF-8, or a `.kmz` holds no KML.
 */
pub fn read_kml(path: &Path) -> Result<String, String> {
    let name = path.display().to_string();
    let file = std::fs::File::open(path).map_err(|e| format!("{name} couldn't be read ({e})."))?;
    let bytes = if has_extension(path, "kmz") {
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| format!("this isn't a KMZ file ({e})."))?;
        let names = archive
            .file_names()
            .map(|name| name.map(std::borrow::Cow::into_owned))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let entry = names
            .into_iter()
            .filter(|name| has_extension(name, "kml"))
            .min_by_key(|name| {
                (
                    !name.eq_ignore_ascii_case("doc.kml"),
                    name.matches('/').count(),
                )
            })
            .ok_or("the KMZ file holds no KML file.")?;
        let file = archive.by_name(&entry).map_err(|e| e.to_string())?;
        read_capped(file, &entry)?
    } else {
        read_capped(file, &name)?
    };
    String::from_utf8(bytes).map_err(|_| format!("{name} isn't UTF-8 text."))
}

/**
 * `text`'s placemarks as records: their fields, then the shape as EWKT under `geometry_key`.
 *
 * # Errors
 * Not XML, not KML, or a coordinate that isn't a number.
 */
pub fn kml_records(
    text: &str,
    geometry_key: &str,
    column_type: Option<&str>,
) -> Result<Records, String> {
    if text.len() as u64 > MAX_SOURCE_BYTES {
        return Err(too_large("the KML file"));
    }
    /*
     * DTDs stay refused (roxmltree's default): KML has none, and their
     * entities could swell a small file far past the size checked above.
     */
    let doc = Document::parse(text).map_err(|e| format!("this isn't KML ({e})."))?;
    if !is(doc.root_element(), "kml") {
        return Err("this isn't KML: its root isn't <kml>.".into());
    }
    let heights = column_dims(column_type).z;
    let mut names: Vec<String> = Vec::new();
    let mut rows = Vec::new();
    for placemark in doc.descendants().filter(|n| is(*n, "Placemark")) {
        let fields = fields(placemark);
        for (name, _) in &fields {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        let shape = placemark
            .children()
            .find_map(|child| shape::read(child).transpose())
            .transpose()?
            .map(|shape| format!("SRID={WGS84};{}", shape.ewkt(heights)));
        rows.push((fields, shape));
    }
    names.sort_by_key(|name| match name.as_str() {
        "name" => 0,
        "description" => 1,
        _ => 2,
    });
    let rows = rows.into_iter().map(|(fields, shape)| {
        let mut fields: HashMap<String, String> = fields.into_iter().collect();
        let values = names.iter().map(|name| fields.remove(name)).collect();
        (values, shape)
    });
    Ok(Records::with_shapes(&names, geometry_key, rows))
}

fn fields(placemark: Node) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut put = |name: &str, value: String| match out.iter_mut().find(|(n, _)| n == name) {
        Some(field) => field.1 = value,
        None => out.push((name.to_owned(), value)),
    };
    for child in placemark.children().filter(Node::is_element) {
        if is(child, "name") || is(child, "description") {
            put(child.tag_name().name(), text_of(child));
        } else if is(child, "ExtendedData") {
            for data in child.descendants() {
                let Some(name) = data.attribute("name") else {
                    continue;
                };
                if is(data, "Data") {
                    let value = data.children().find(|n| is(*n, "value"));
                    put(name, value.map_or_default(text_of));
                } else if is(data, "SimpleData") {
                    put(name, text_of(data));
                }
            }
        }
    }
    out
}

fn text_of(node: Node) -> String {
    let text: String = node
        .descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect();
    text.trim().to_owned()
}

/// Whether `node` is the element `name`, in KML's namespace (any version) or none.
pub(crate) fn is(node: Node, name: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == name
        && node
            .tag_name()
            .namespace()
            .is_none_or(|ns| ns.contains("kml") && !ns.contains("google.com/kml/ext"))
}

#[cfg(test)]
mod tests;
