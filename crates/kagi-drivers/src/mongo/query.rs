//! A table tab's filters and sort as a MongoDB query.

use bson::{Bson, Document, doc, oid::ObjectId};
use kagi_core::{CompareOp, Direction, Filter};

/**
 * The filter bar's conditions as a query: a document passes every condition of one group.
 * "Contains", `=` and `!=` match the text or the value it reads as (a number, an `ObjectId` on
 * `_id`), so `= 02134` finds a number or a zip code; `null` also matches a missing field.
 */
pub fn filter(groups: &[Vec<(String, Filter)>]) -> Document {
    let alternatives: Vec<Document> = groups
        .iter()
        .filter(|group| !group.is_empty())
        .map(|group| all(group))
        .collect();
    match alternatives.len() {
        0 => Document::new(),
        1 => alternatives.into_iter().next().unwrap_or_default(),
        _ => doc! { "$or": alternatives },
    }
}

fn all(group: &[(String, Filter)]) -> Document {
    let conditions: Vec<Document> = group
        .iter()
        .map(|(field, filter)| condition(field, filter))
        .collect();
    if conditions.len() == 1 {
        conditions.into_iter().next().unwrap_or_default()
    } else {
        doc! { "$and": conditions }
    }
}

fn condition(field: &str, filter: &Filter) -> Document {
    let on = |condition: Bson| {
        let mut one = Document::new();
        one.insert(field.to_owned(), condition);
        one
    };
    match filter {
        Filter::Contains(text) => {
            let regex = on(doc! { "$regex": escape(text), "$options": "i" }.into());
            match typed(field, text) {
                Bson::String(_) => regex,
                value => doc! { "$or": [regex, on(value)] },
            }
        }
        Filter::Compare(op @ (CompareOp::Eq | CompareOp::Ne), text) => {
            let candidates = match typed(field, text) {
                Bson::String(text) => vec![Bson::String(text)],
                value => vec![value, Bson::String(text.clone())],
            };
            let set = if *op == CompareOp::Eq { "$in" } else { "$nin" };
            let mut within = Document::new();
            within.insert(set, candidates);
            on(within.into())
        }
        Filter::Compare(op, text) => {
            let mut compare = Document::new();
            compare.insert(operator(*op), typed(field, text));
            on(compare.into())
        }
        Filter::NotContains(text) => on(doc! {
            "$not": { "$regex": escape(text), "$options": "i" }
        }
        .into()),
        Filter::StartsWith(text) => {
            on(doc! { "$regex": format!("^{}", escape(text)), "$options": "i" }.into())
        }
        Filter::EndsWith(text) => {
            on(doc! { "$regex": format!("{}$", escape(text)), "$options": "i" }.into())
        }
        Filter::Between(low, high) => {
            on(doc! { "$gte": typed(field, low), "$lte": typed(field, high) }.into())
        }
        Filter::IsNull => on(Bson::Null),
        Filter::NotNull => on(doc! { "$ne": Bson::Null }.into()),
        Filter::IsTrue => on(Bson::Boolean(true)),
        Filter::IsFalse => on(Bson::Boolean(false)),
        // Offered for PostGIS columns only, so never here: matches nothing.
        Filter::InArea(_) => on(doc! { "$in": [] }.into()),
    }
}

/// The sort keys, `_id` last so pages are stable.
pub fn sort(keys: &[(String, Direction)]) -> Document {
    let mut sort = Document::new();
    for (field, direction) in keys {
        let order = match direction {
            Direction::Ascending => 1,
            Direction::Descending => -1,
        };
        sort.insert(field.clone(), order);
    }
    if !sort.contains_key("_id") {
        sort.insert("_id", 1);
    }
    sort
}

fn operator(op: CompareOp) -> &'static str {
    match op {
        CompareOp::Eq => "$eq",
        CompareOp::Ne => "$ne",
        CompareOp::Lt => "$lt",
        CompareOp::Le => "$lte",
        CompareOp::Gt => "$gt",
        CompareOp::Ge => "$gte",
    }
}

fn typed(field: &str, text: &str) -> Bson {
    if field == "_id"
        && let Ok(id) = ObjectId::parse_str(text)
    {
        return Bson::ObjectId(id);
    }
    if let Ok(int) = text.parse::<i64>() {
        return Bson::Int64(int);
    }
    if let Ok(float) = text.parse::<f64>()
        && float.is_finite()
    {
        return Bson::Double(float);
    }
    match text {
        "true" => Bson::Boolean(true),
        "false" => Bson::Boolean(false),
        _ => Bson::String(text.to_owned()),
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter_all(filters: &[(String, Filter)]) -> Document {
        filter(&[filters.to_vec()])
    }

    #[test]
    fn the_other_conditions_and_any() {
        let any = filter(
            &filters(&[
                ("name", Filter::StartsWith("a.".into())),
                ("name", Filter::EndsWith("z".into())),
                ("note", Filter::NotContains("x".into())),
                ("age", Filter::Between("18".into(), "30".into())),
                ("ok", Filter::IsTrue),
            ])
            .into_iter()
            .map(|one| vec![one])
            .collect::<Vec<_>>(),
        );
        assert_eq!(
            any,
            doc! { "$or": [
                { "name": { "$regex": "^a\\.", "$options": "i" } },
                { "name": { "$regex": "z$", "$options": "i" } },
                { "note": { "$not": { "$regex": "x", "$options": "i" } } },
                { "age": { "$gte": 18_i64, "$lte": 30_i64 } },
                { "ok": true },
            ] }
        );
    }

    fn filters(items: &[(&str, Filter)]) -> Vec<(String, Filter)> {
        items
            .iter()
            .map(|(field, filter)| ((*field).to_owned(), filter.clone()))
            .collect()
    }

    #[test]
    fn one_box_is_one_condition_typed_by_how_it_reads() {
        assert_eq!(filter(&[]), Document::new());
        assert_eq!(
            filter_all(&filters(&[(
                "age",
                Filter::Compare(CompareOp::Ge, "18".into())
            )])),
            doc! { "age": { "$gte": 18_i64 } }
        );
        assert_eq!(
            filter_all(&filters(&[(
                "price",
                Filter::Compare(CompareOp::Lt, "9.5".into())
            )])),
            doc! { "price": { "$lt": 9.5 } }
        );
        assert_eq!(
            filter_all(&filters(&[(
                "ok",
                Filter::Compare(CompareOp::Eq, "true".into())
            )])),
            doc! { "ok": { "$in": [true, "true"] } }
        );
        assert_eq!(
            filter_all(&filters(&[(
                "zip",
                Filter::Compare(CompareOp::Ne, "02134".into())
            )])),
            doc! { "zip": { "$nin": [2134_i64, "02134"] } },
            "the number or the text"
        );
        let id = "65f000000000000000000001";
        assert_eq!(
            filter_all(&filters(&[(
                "_id",
                Filter::Compare(CompareOp::Eq, id.into())
            )])),
            doc! { "_id": { "$in": [ObjectId::parse_str(id).unwrap(), id] } }
        );
        assert_eq!(
            filter_all(&filters(&[(
                "code",
                Filter::Compare(CompareOp::Eq, id.into())
            )])),
            doc! { "code": { "$in": [id] } },
            "only _id reads hex as an ObjectId"
        );
    }

    #[test]
    fn contains_is_a_literal_case_insensitive_regex_and_nulls_cover_missing() {
        assert_eq!(
            filter_all(&filters(&[("name", Filter::Contains("a.b (c)".into()))])),
            doc! { "name": { "$regex": r"a\.b \(c\)", "$options": "i" } }
        );
        assert_eq!(
            filter_all(&filters(&[("age", Filter::Contains("30".into()))])),
            doc! { "$or": [ { "age": { "$regex": "30", "$options": "i" } }, { "age": 30_i64 } ] },
            "a number field matches by value too"
        );
        assert_eq!(
            filter_all(&filters(&[
                ("note", Filter::IsNull),
                ("city", Filter::NotNull)
            ])),
            doc! { "$and": [ { "note": Bson::Null }, { "city": { "$ne": Bson::Null } } ] }
        );
    }

    #[test]
    fn sort_ends_on_the_id() {
        assert_eq!(
            sort(&[("name".into(), Direction::Descending)]),
            doc! { "name": -1, "_id": 1 }
        );
        assert_eq!(
            sort(&[("_id".into(), Direction::Descending)]),
            doc! { "_id": -1 }
        );
    }
}
