/*!
 * Edits made to rows shown as JSON, turned back into the grid's edits, objects matched by key.
 * Values are read as raw JSON text, never through an `f64`: numbers compare by decimal value.
 */

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};

use serde_json::value::RawValue;

use crate::row_json;
use crate::{Column, Error, ExportKind, json_keys};

/// What editing the JSON changed, as the grid's changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JsonEdits {
    /// Cells of existing rows with new values: row, column, text (`None` for NULL).
    pub cells: Vec<(usize, usize, Option<String>)>,
    /// New rows, each the columns given a value.
    pub added: Vec<Vec<(usize, Option<String>)>>,
    /// Rows whose objects are gone.
    pub removed: Vec<usize>,
}

impl JsonEdits {
    /// Whether nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.added.is_empty() && self.removed.is_empty()
    }
}

/// An object's fields in order, each value's exact JSON text.
pub(crate) type Fields = Vec<(String, Box<RawValue>)>;

/// Keeps the order and exact text that a map of `serde_json::Value`s would not.
struct Ordered(Fields);

impl<'de> Deserialize<'de> for Ordered {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Fields;
        impl<'de> Visitor<'de> for Fields {
            type Value = Ordered;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Ordered, A::Error> {
                let mut fields = Vec::new();
                while let Some(entry) = map.next_entry::<String, Box<RawValue>>()? {
                    fields.push(entry);
                }
                Ok(Ordered(fields))
            }
        }
        deserializer.deserialize_map(Fields)
    }
}

/// `raw` as an object's fields in order, `None` when it isn't an object.
pub(crate) fn object_fields(raw: &str) -> Option<Fields> {
    serde_json::from_str::<Ordered>(raw)
        .ok()
        .map(|Ordered(fields)| fields)
}

/// `name`'s value in `fields`.
pub(crate) fn field<'a>(fields: &'a Fields, name: &str) -> Option<&'a RawValue> {
    fields
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| &**value)
}

/**
 * What `edited`, the JSON shown for `rows`, changes, matched by `key`; a field left out stays.
 *
 * # Errors
 * What is wrong with `edited`, for the user to fix.
 */
pub fn json_edits(
    columns: &[Column],
    kinds: &[ExportKind],
    key: &[usize],
    rows: &[Vec<Option<&str>>],
    edited: &str,
) -> Result<JsonEdits, Error> {
    diff(columns, kinds, key, rows, edited).map_err(Error::Invalid)
}

fn diff(
    columns: &[Column],
    kinds: &[ExportKind],
    key: &[usize],
    rows: &[Vec<Option<&str>>],
    edited: &str,
) -> Result<JsonEdits, String> {
    let items: Vec<Box<RawValue>> = match serde_json::from_str(edited) {
        Ok(items) => items,
        Err(_) if serde_json::from_str::<&RawValue>(edited).is_ok() => {
            return Err("The JSON must be an array of objects, one per row".into());
        }
        Err(error) => return Err(format!("Not JSON: {error}")),
    };
    let keys = json_keys(columns);
    let column_of = |name: &str| keys.iter().position(|key| key == name);
    // Each row as the object it was shown as, to tell what changed.
    let originals: Vec<Fields> = rows
        .iter()
        .map(|cells| object_fields(&row_json(columns, kinds, cells)).unwrap_or_default())
        .collect();
    let key_of = |fields: &Fields| -> Option<String> {
        if key.is_empty() {
            return None;
        }
        /*
         * A key part that is null isn't set yet (a new row's DEFAULT): no
         * key to match by, so such a row is matched by its place.
         */
        let parts: Option<Vec<String>> = key
            .iter()
            .map(|&ix| {
                Some(canon(field(fields, keys.get(ix)?)?.get())).filter(|part| part != "null")
            })
            .collect();
        Some(parts?.join("\u{0}"))
    };
    // Built once, so matching a page of objects stays linear.
    let by_key: HashMap<String, usize> = originals
        .iter()
        .enumerate()
        .filter_map(|(row, fields)| Some((key_of(fields)?, row)))
        .collect();
    let kind = |column: usize| kinds.get(column).copied().unwrap_or(ExportKind::Text);
    let mut matched = vec![false; rows.len()];
    let mut edits = JsonEdits::default();
    for (at, item) in items.iter().enumerate() {
        let Some(object) = object_fields(item.get()) else {
            return Err(format!("Item {} isn't an object", at + 1));
        };
        let mut fields: Vec<(usize, &str, &RawValue)> = Vec::with_capacity(object.len());
        for (name, value) in &object {
            let column = column_of(name)
                .ok_or_else(|| format!("\u{201c}{name}\u{201d} isn't a column of these rows"))?;
            fields.push((column, name, value));
        }
        fields.sort_by_key(|(column, ..)| *column);
        let by_place = || {
            (!key.is_empty()
                && originals.get(at).is_some_and(|row| key_of(row).is_none())
                && !matched.get(at).copied().unwrap_or(true))
            .then_some(at)
        };
        let row = match key_of(&object) {
            Some(found) => by_key.get(&found).copied().or_else(by_place),
            None => by_place(),
        };
        match row {
            Some(row) if matched[row] => {
                return Err(format!("Two objects have the key of row {}", row + 1));
            }
            Some(row) => {
                matched[row] = true;
                for (column, name, value) in fields {
                    let was = field(&originals[row], name).map(|was| canon(was.get()));
                    if was.as_deref() != Some(canon(value.get()).as_str()) {
                        edits
                            .cells
                            .push((row, column, cell_text(kind(column), value)));
                    }
                }
            }
            None => edits.added.push(
                fields
                    .into_iter()
                    .map(|(column, _, value)| (column, cell_text(kind(column), value)))
                    .collect(),
            ),
        }
    }
    /*
     * A key changed in place: the object still where its row is, its key
     * no row's. A key changes in the grid (an update), never as a row
     * removed and another added, which would reset what the JSON leaves out.
     */
    if !key.is_empty() {
        for (at, item) in items.iter().enumerate() {
            let keyed = object_fields(item.get())
                .is_some_and(|object| key_of(&object).is_some_and(|k| !by_key.contains_key(&k)));
            if keyed && at < rows.len() && !matched[at] {
                return Err(format!(
                    "Row {}'s key changed: change a key in the table, not the JSON \
                     (to replace a row, remove it and add the new one in two steps)",
                    at + 1
                ));
            }
        }
    }
    edits.removed = (0..rows.len()).filter(|&row| !matched[row]).collect();
    Ok(edits)
}

/// A string as itself, but a JSON column's as JSON (quotes kept); anything else as its JSON text.
fn cell_text(kind: ExportKind, value: &RawValue) -> Option<String> {
    let raw = value.get().trim();
    match raw.as_bytes().first() {
        Some(b'n') if raw == "null" => None,
        Some(b'"') if kind != ExportKind::Json => {
            Some(serde_json::from_str::<String>(raw).unwrap_or_else(|_| raw.to_owned()))
        }
        _ => Some(raw.to_owned()),
    }
}

/// `raw` (one JSON value) in one form for comparing: numbers by decimal value, object keys sorted.
pub(crate) fn canon(raw: &str) -> String {
    let raw = raw.trim();
    match raw.as_bytes().first() {
        Some(b'{') => match serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(raw) {
            Ok(object) => {
                let fields: Vec<String> = object
                    .iter()
                    .map(|(key, value)| format!("{key:?}:{}", canon(value.get())))
                    .collect();
                format!("{{{}}}", fields.join(","))
            }
            Err(_) => raw.to_owned(),
        },
        Some(b'[') => match serde_json::from_str::<Vec<Box<RawValue>>>(raw) {
            Ok(items) => {
                let items: Vec<String> = items.iter().map(|item| canon(item.get())).collect();
                format!("[{}]", items.join(","))
            }
            Err(_) => raw.to_owned(),
        },
        Some(b'-' | b'0'..=b'9') => decimal(raw).unwrap_or_else(|| raw.to_owned()),
        Some(b'"') => serde_json::from_str::<String>(raw)
            .map_or_else(|_| raw.to_owned(), |text| format!("{text:?}")),
        _ => raw.to_owned(),
    }
}

/// A number as its significant digits and point place (`12.50` and `1.25e1` are `125e2`).
fn decimal(number: &str) -> Option<String> {
    let (negative, rest) = match number.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, number),
    };
    let (mantissa, exponent) = match rest.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, exponent.parse::<i64>().ok()?),
        None => (rest, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits: String = whole.chars().chain(fraction.chars()).collect();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let leading = digits.len() - digits.trim_start_matches('0').len();
    let significant = digits.trim_start_matches('0').trim_end_matches('0');
    if significant.is_empty() {
        return Some("0".into());
    }
    let point = i64::try_from(whole.len()).ok()? + exponent - i64::try_from(leading).ok()?;
    let sign = if negative { "-" } else { "" };
    Some(format!("{sign}{significant}e{point}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texts_json;

    fn columns(names: &[&str]) -> Vec<Column> {
        names
            .iter()
            .map(|name| Column {
                name: (*name).into(),
                data_type: None,
            })
            .collect()
    }

    const KINDS: [ExportKind; 3] = [ExportKind::Number, ExportKind::Text, ExportKind::Text];

    fn rows() -> Vec<Vec<Option<&'static str>>> {
        vec![
            vec![Some("1"), Some("ana"), None],
            vec![Some("2"), Some("bo"), Some(r#"{"x":1}"#)],
        ]
    }

    fn edits(edited: &str) -> Result<JsonEdits, String> {
        json_edits(
            &columns(&["id", "name", "doc"]),
            &KINDS,
            &[0],
            &rows(),
            edited,
        )
        .map_err(|error| error.to_string())
    }

    #[test]
    fn the_shown_json_unchanged_changes_nothing() {
        let shown = texts_json(&columns(&["id", "name", "doc"]), &KINDS, &rows());
        assert!(edits(&shown).unwrap().is_empty());
        let edited = r#"[ {"doc": {"x": 1.0}, "name": "bo", "id": 2.0},
                          {"id": 1e0, "name": "ana", "doc": null} ]"#;
        assert!(edits(edited).unwrap().is_empty(), "{:?}", edits(edited));
    }

    #[test]
    fn changes_additions_and_removals_become_the_grid_s() {
        let edited = r#"[{"id":2,"name":"Bo","doc":{"x":[1,2]}},{"name":"cy","id":3}]"#;
        assert_eq!(
            edits(edited).unwrap(),
            JsonEdits {
                cells: vec![
                    (1, 1, Some("Bo".into())),
                    (1, 2, Some(r#"{"x":[1,2]}"#.into())),
                ],
                added: vec![vec![(0, Some("3".into())), (1, Some("cy".into()))]],
                removed: vec![0],
            }
        );
        let nulled = edits(r#"[{"id":1,"name":null},{"id":2}]"#).unwrap();
        assert_eq!(nulled.cells, [(0, 1, None)], "a field left out stays");
    }

    #[test]
    fn exact_decimals_and_json_strings_keep_their_text() {
        let cols = columns(&["id", "amount", "doc"]);
        let kinds = [ExportKind::Number, ExportKind::Number, ExportKind::Json];
        let rows = vec![vec![
            Some("1"),
            Some("12345678901234567890.1234"),
            Some(r#""abc""#),
        ]];
        let edited = r#"[{"id":1,"amount":12345678901234567890.1235,"doc":"abd"}]"#;
        assert_eq!(
            json_edits(&cols, &kinds, &[0], &rows, edited)
                .unwrap()
                .cells,
            [
                (0, 1, Some("12345678901234567890.1235".into())),
                (0, 2, Some(r#""abd""#.into())),
            ]
        );
    }

    #[test]
    fn what_can_t_be_rows_is_refused() {
        assert!(edits("{").unwrap_err().starts_with("Not JSON"));
        assert!(edits(r#"{"id":1}"#).unwrap_err().contains("array"));
        assert!(edits("[1]").unwrap_err().contains("Item 1"));
        assert!(edits(r#"[{"id":1,"age":3}]"#).unwrap_err().contains("age"));
        assert!(
            edits(r#"[{"id":1},{"id":1.0}]"#)
                .unwrap_err()
                .contains("row 1")
        );
        assert_eq!(edits("[]").unwrap().removed, [0, 1]);
    }

    #[test]
    fn a_key_changed_in_place_is_refused_and_new_rows_still_go_in() {
        let moved = edits(r#"[{"id":1,"name":"ana"},{"id":5,"name":"bo"}]"#).unwrap_err();
        assert!(moved.starts_with("Row 2's key changed"), "{moved}");
        let added = edits(r#"[{"id":1},{"id":2},{"id":7,"name":"cy"},{"name":"dee"}]"#).unwrap();
        assert_eq!((added.added.len(), added.removed.len()), (2, 0));
        let swapped = edits(r#"[{"id":2},{"id":9}]"#).unwrap();
        assert_eq!((swapped.removed.clone(), swapped.added.len()), (vec![0], 1));
    }

    #[test]
    fn new_rows_without_a_key_yet_are_matched_by_place() {
        // Two rows added in the grid, their id still the table's DEFAULT.
        let mut pending = rows();
        pending.push(vec![None, Some("cy"), None]);
        pending.push(vec![None, Some("dee"), None]);
        let edited = r#"[{"id":1,"name":"ana"},{"id":2,"name":"bo","doc":{"x":1}},
                         {"id":null,"name":"Cy"},{"id":null,"name":"dee"}]"#;
        let found = json_edits(
            &columns(&["id", "name", "doc"]),
            &KINDS,
            &[0],
            &pending,
            edited,
        )
        .unwrap();
        assert_eq!(found.cells, [(2, 1, Some("Cy".into()))]);
        assert!(found.added.is_empty() && found.removed.is_empty());
        let keyed = r#"[{"id":1},{"id":2},{"id":8,"name":"cy"},{"id":null,"name":"dee"}]"#;
        let found = json_edits(
            &columns(&["id", "name", "doc"]),
            &KINDS,
            &[0],
            &pending,
            keyed,
        )
        .unwrap();
        assert_eq!(found.cells, [(2, 0, Some("8".into()))]);
    }

    #[test]
    fn decimals_are_one_value_however_written() {
        assert_eq!(decimal("12.50"), decimal("1.25e1"));
        assert_eq!(decimal("100"), decimal("1e2"));
        assert_eq!(decimal("-0.0"), Some("0".into()));
        assert_ne!(decimal("2"), decimal("-2"));
        assert_ne!(
            decimal("12345678901234567890.1234"),
            decimal("12345678901234567890.1235")
        );
        assert_eq!(decimal("1x"), None);
    }
}
