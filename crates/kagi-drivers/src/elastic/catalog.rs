//! The cluster's indices, aliases and data streams, their columns from their mappings: each leaf field by its dotted path, a `nested` one whole.

use std::collections::{BTreeMap, HashSet};

use kagi_core::{
    Catalog, ColumnDef, Error, Namespace, Result, TableDef, TableKind, TableStructure,
};
use serde_json::{Value as Json, json};

use super::{
    ElasticSession, MAX_WINDOW,
    http::{encoded, encoded_pattern},
};

/// The one namespace: a cluster has no level above its indices.
pub(super) const NAMESPACE: &str = "indices";
/// Every index but the system's and other hidden ones.
const ALL_INDICES: &str = "*,-.*";

/// A field of an index's mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Field {
    /// Its dotted path.
    pub path: String,
    /// Its mapping type.
    pub kind: String,
    /// Its `keyword` sub-field's path, which sorts and matches whole.
    pub keyword: Option<String>,
}

#[cfg(test)]
impl Field {
    /// A field for a test.
    pub(super) fn new(path: &str, kind: &str, keyword: Option<&str>) -> Self {
        Self {
            path: path.into(),
            kind: kind.into(),
            keyword: keyword.map(str::to_owned),
        }
    }
}

/// The fields of `mapping` (an index's `mappings`), in its order.
pub(super) fn fields_of(mapping: &Json) -> Vec<Field> {
    let mut fields = Vec::new();
    if let Some(properties) = mapping.get("properties") {
        walk(properties, "", &mut fields);
    }
    fields
}

fn walk(properties: &Json, prefix: &str, fields: &mut Vec<Field>) {
    let Some(properties) = properties.as_object() else {
        return;
    };
    for (name, definition) in properties {
        let path = format!("{prefix}{name}");
        let kind = definition
            .get("type")
            .and_then(Json::as_str)
            .unwrap_or("object");
        // A field alias holds nothing of its own in a document.
        if kind == "alias" {
            continue;
        }
        if let (true, Some(inner)) = (kind == "object", definition.get("properties")) {
            walk(inner, &format!("{path}."), fields);
            continue;
        }
        let keyword = definition
            .get("fields")
            .and_then(Json::as_object)
            .and_then(|fields| {
                fields
                    .iter()
                    .find(|(_, field)| field.get("type").and_then(Json::as_str) == Some("keyword"))
            })
            .map(|(name, _)| format!("{path}.{name}"));
        fields.push(Field {
            path,
            kind: kind.to_owned(),
            keyword,
        });
    }
}

fn fields_by_index(mappings: &Json) -> BTreeMap<String, Vec<Field>> {
    mappings
        .as_object()
        .into_iter()
        .flatten()
        .map(|(index, entry)| {
            let fields = entry.get("mappings").map_or_default(fields_of);
            (index.clone(), fields)
        })
        .collect()
}

/// The first index's type of a field wins.
fn union<'a>(lists: impl IntoIterator<Item = &'a Vec<Field>>) -> Vec<Field> {
    let mut seen = HashSet::new();
    lists
        .into_iter()
        .flatten()
        .filter(|field| seen.insert(field.path.as_str()))
        .cloned()
        .collect()
}

/// `_id` first, and `_index` for what reads several indices, as an `_id` is only unique within one.
fn table(name: &str, kind: TableKind, fields: &[Field]) -> TableDef {
    let meta = |name: &str, primary_key| ColumnDef {
        name: name.to_owned(),
        data_type: "keyword".into(),
        nullable: false,
        primary_key,
    };
    let mut columns = vec![meta("_id", true)];
    if kind == TableKind::View {
        columns.push(meta("_index", false));
    }
    columns.extend(fields.iter().map(|field| ColumnDef {
        name: field.path.clone(),
        data_type: field.kind.clone(),
        nullable: true,
        primary_key: false,
    }));
    TableDef {
        name: name.to_owned(),
        kind,
        columns,
        publish: None,
        caution: None,
    }
}

/// A data stream's backing index isn't listed, as its stream stands for it; nor the system's unless `pattern` names them.
fn listed(name: &str, pattern: Option<&str>) -> bool {
    !name.starts_with(".ds-") && (pattern.is_some() || !name.starts_with('.'))
}

impl ElasticSession {
    fn listing(&self) -> String {
        self.pattern
            .as_deref()
            .map_or_else(|| ALL_INDICES.to_owned(), encoded_pattern)
    }

    /// Forgets what was learned of indices, which may have changed.
    pub(super) fn forget(&mut self) {
        self.fields.clear();
        self.windows.clear();
    }

    /// `None` where the user has no right to it or nothing matches, leaving the catalog without those objects.
    fn optional(&self, path: &str) -> Result<Option<Json>> {
        match self.http.json("GET", path, &Json::Null) {
            Ok(json) => Ok(Some(json)),
            Err(Error::Query(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(super) fn read_catalog(&mut self) -> Result<Catalog> {
        self.forget();
        let listing = self.listing();
        let mappings = self
            .http
            .send(
                "GET",
                &format!("/{listing}/_mapping?expand_wildcards=open"),
                "",
                super::http::Body::Json,
            )
            .and_then(|reply| match reply.status {
                404 => Ok(json!({})),
                _ => super::http::checked(&reply),
            })?;
        let indices = fields_by_index(&mappings);
        let mut tables: Vec<TableDef> = indices
            .iter()
            .filter(|(name, _)| listed(name, self.pattern.as_deref()))
            .map(|(name, fields)| table(name, TableKind::Collection, fields))
            .collect();
        let mut aliases: BTreeMap<String, Vec<&Vec<Field>>> = BTreeMap::new();
        let found = self.optional(&format!("/{listing}/_alias?expand_wildcards=open"))?;
        for (index, entry) in found.iter().filter_map(Json::as_object).flatten() {
            let names = entry.get("aliases").and_then(Json::as_object);
            for name in names.into_iter().flatten().map(|(name, _)| name) {
                if let (true, Some(fields)) =
                    (listed(name, self.pattern.as_deref()), indices.get(index))
                {
                    aliases.entry(name.clone()).or_default().push(fields);
                }
            }
        }
        let mut known: Vec<(String, Vec<Field>)> = Vec::with_capacity(aliases.len());
        for (name, fields) in aliases {
            let fields = union(fields);
            tables.push(table(&name, TableKind::View, &fields));
            known.push((name, fields));
        }
        tables.extend(self.data_streams()?);
        // Read already, so opening a table needn't ask again.
        self.fields.extend(known);
        self.fields.extend(indices);
        tables.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Catalog {
            namespaces: vec![Namespace {
                name: NAMESPACE.into(),
                tables,
                ..Namespace::default()
            }],
            ..Catalog::default()
        })
    }

    /// Columns from their backing indices' mappings, which the listing's pattern leaves out as hidden.
    fn data_streams(&self) -> Result<Vec<TableDef>> {
        let pattern = self
            .pattern
            .as_deref()
            .map_or_else(|| "*".to_owned(), encoded_pattern);
        let reply = self.optional(&format!("/_data_stream/{pattern}"))?;
        let streams: Vec<(&str, &Json)> = reply
            .as_ref()
            .and_then(|json| json.get("data_streams")?.as_array())
            .into_iter()
            .flatten()
            .filter_map(|stream| Some((stream.get("name")?.as_str()?, stream)))
            .filter(|(name, _)| listed(name, self.pattern.as_deref()))
            .collect();
        if streams.is_empty() {
            return Ok(Vec::new());
        }
        let names: Vec<&str> = streams.iter().map(|(name, _)| *name).collect();
        let mappings = self.optional(&format!("/{}/_mapping", names.join(",")))?;
        let by_index = mappings.as_ref().map_or_default(fields_by_index);
        Ok(streams
            .iter()
            .map(|(name, stream)| {
                let backing = stream
                    .get("indices")
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|index| by_index.get(index.get("index_name")?.as_str()?));
                table(name, TableKind::View, &union(backing))
            })
            .collect())
    }

    /// The fields of index, alias or data stream `name`, read once.
    pub(super) fn fields_of(&mut self, name: &str) -> Result<&[Field]> {
        if !self.fields.contains_key(name) {
            let mappings =
                self.http
                    .json("GET", &format!("/{}/_mapping", encoded(name)), &Json::Null)?;
            let fields = union(fields_by_index(&mappings).values());
            self.fields.insert(name.to_owned(), fields);
        }
        Ok(self.fields.get(name).map_or(&[], Vec::as_slice))
    }

    /**
     * How deep `from` and `size` reach in `name`, read once: an index may lower it, never raise it.
     * Also the most one scroll may fetch.
     */
    pub(super) fn window_of(&mut self, name: &str) -> usize {
        if let Some(window) = self.windows.get(name) {
            return *window;
        }
        let path = format!("/{}/_settings/index.max_result_window", encoded(name));
        // Not kept when unread: the next page asks again.
        let Ok(reply) = self.http.json("GET", &path, &Json::Null) else {
            return MAX_WINDOW;
        };
        let window = reply
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, index)| {
                let setting = index.pointer("/settings/index/max_result_window")?;
                setting.as_str()?.parse::<usize>().ok()
            })
            .min()
            .map_or(MAX_WINDOW, |window| window.clamp(1, MAX_WINDOW));
        self.windows.insert(name.to_owned(), window);
        window
    }

    pub(super) fn read_structure(&mut self, name: &str) -> Result<TableStructure> {
        let fields = self.fields_of(name)?;
        let def = table(name, TableKind::Collection, fields);
        Ok(TableStructure::virtual_table(def, Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_flatten_to_their_leaves() {
        let mapping = json!({"properties": {
            "name": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
            "address": {"properties": {"city": {"type": "keyword"}}},
            "lines": {"type": "nested", "properties": {"sku": {"type": "keyword"}}},
            "labels": {"type": "flattened"},
            "opaque": {"type": "object", "enabled": false},
            "nick": {"type": "alias", "path": "name"},
        }});
        assert_eq!(
            fields_of(&mapping),
            [
                Field::new("name", "text", Some("name.raw")),
                Field::new("address.city", "keyword", None),
                Field::new("lines", "nested", None),
                Field::new("labels", "flattened", None),
                Field::new("opaque", "object", None),
            ]
        );
    }

    #[test]
    fn an_index_with_no_fields_has_none() {
        assert_eq!(fields_of(&json!({})), []);
    }

    #[test]
    fn a_union_keeps_the_first_type_of_a_field() {
        let a = vec![Field::new("x", "long", None)];
        let b = vec![
            Field::new("x", "keyword", None),
            Field::new("y", "date", None),
        ];
        assert_eq!(
            union([&a, &b]),
            [Field::new("x", "long", None), Field::new("y", "date", None)]
        );
    }

    #[test]
    fn hidden_indices_show_only_when_a_pattern_asks() {
        assert!(listed("orders", None));
        assert!(!listed(".kibana", None));
        assert!(listed(".kibana", Some(".kib*")));
        assert!(!listed(".ds-logs-000001", Some("logs*")));
    }

    #[test]
    fn only_what_reads_several_indices_has_an_index_column() {
        let fields = [Field::new("x", "long", None)];
        let names = |kind| -> Vec<String> {
            table("t", kind, &fields)
                .columns
                .into_iter()
                .map(|c| c.name)
                .collect()
        };
        assert_eq!(names(TableKind::Collection), ["_id", "x"]);
        assert_eq!(names(TableKind::View), ["_id", "_index", "x"]);
        assert!(table("t", TableKind::Collection, &fields).columns[0].primary_key);
    }
}
