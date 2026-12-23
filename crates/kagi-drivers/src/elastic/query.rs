/*!
 * The filter bar and sort keys as a search's body, in filter context as scores don't matter while browsing.
 *
 * Text matches as `LIKE` where it can: `wildcard` on a `keyword` (or a `text` field's `keyword` sub-field), ignoring case from Elasticsearch 7.10.
 * A `text` field also matches by phrase; without such a sub-field that and the wildcard on its single words are all there is.
 */

use kagi_core::{CompareOp, Direction, Error, Filter, Result};
use serde_json::{Value as Json, json};

use super::catalog::Field;

const ID: &str = "_id";

struct Target<'a> {
    path: &'a str,
    analysed: bool,
    /// What matches whole: its `keyword` sub-field, else itself.
    whole: &'a str,
    kind: Option<&'a str>,
    /// Whether wildcards may ignore case: a server before 7.10 can't.
    fold_case: bool,
}

impl<'a> Target<'a> {
    /// A field only documents show isn't in the mapping, and is left to the server to read.
    fn of(name: &'a str, fields: &'a [Field], fold_case: bool) -> Self {
        let field = fields.iter().find(|field| field.path == name);
        Self {
            path: name,
            analysed: field.is_some_and(|field| field.kind == "text"),
            whole: field
                .and_then(|field| field.keyword.as_deref())
                .unwrap_or(name),
            kind: field.map(|field| field.kind.as_str()),
            fold_case,
        }
    }

    fn whole_kind(&self) -> Option<&'a str> {
        if self.whole == self.path {
            self.kind
        } else {
            Some("keyword")
        }
    }

    fn has_whole(&self) -> bool {
        !self.analysed || self.whole != self.path
    }
}

/**
 * The query for `groups`: a document passes all filters of one group.
 *
 * # Errors
 * A filter this engine can't run.
 */
pub(super) fn query(
    groups: &[Vec<(String, Filter)>],
    fields: &[Field],
    fold_case: bool,
) -> Result<Json> {
    let groups: Vec<Json> = groups
        .iter()
        .filter(|group| !group.is_empty())
        .map(|group| {
            let filters = group
                .iter()
                .map(|(name, filter)| clause(&Target::of(name, fields, fold_case), filter))
                .collect::<Result<Vec<_>>>()?;
            Ok(json!({"bool": {"filter": filters}}))
        })
        .collect::<Result<_>>()?;
    Ok(match groups.as_slice() {
        [] => json!({"match_all": {}}),
        [only] => only.clone(),
        _ => json!({"bool": {"should": groups, "minimum_should_match": 1}}),
    })
}

fn not(clause: Json) -> Json {
    json!({"bool": {"must_not": [clause]}})
}

fn clause(target: &Target<'_>, filter: &Filter) -> Result<Json> {
    if target.path == ID {
        return id_clause(filter);
    }
    // Queries on these find nothing, which would read as an answer.
    if matches!(target.kind, Some("nested" | "object")) {
        return Err(Error::Query(format!(
            "{} holds objects: filter what's in them with a request in a query tab",
            target.path
        )));
    }
    Ok(match filter {
        Filter::Contains(text) => contains(target, text),
        Filter::NotContains(text) => not(contains(target, text)),
        Filter::StartsWith(text) => like(
            target,
            &format!("{}*", escaped(text)),
            text,
            "match_phrase_prefix",
        ),
        Filter::EndsWith(text) => wildcard(target, &format!("*{}", escaped(text))),
        Filter::Compare(CompareOp::Eq, value) => equal(target, value),
        Filter::Compare(CompareOp::Ne, value) => not(equal(target, value)),
        Filter::Compare(op, value) => {
            let bound = match op {
                CompareOp::Lt => "lt",
                CompareOp::Le => "lte",
                CompareOp::Gt => "gt",
                _ => "gte",
            };
            json!({"range": {(target.whole): {(bound): value}}})
        }
        Filter::Between(low, high) => {
            json!({"range": {(target.whole): {"gte": low, "lte": high}}})
        }
        Filter::IsNull => not(json!({"exists": {"field": target.path}})),
        Filter::NotNull => json!({"exists": {"field": target.path}}),
        Filter::IsTrue => json!({"term": {(target.path): true}}),
        Filter::IsFalse => json!({"term": {(target.path): false}}),
        Filter::InArea(_) => {
            return Err(Error::Query(
                "Filtering by area works on PostGIS columns only".into(),
            ));
        }
    })
}

/// `_id` is matched whole or not at all.
fn id_clause(filter: &Filter) -> Result<Json> {
    match filter {
        Filter::Compare(CompareOp::Eq, id) => Ok(json!({"ids": {"values": [id]}})),
        Filter::Compare(CompareOp::Ne, id) => Ok(not(json!({"ids": {"values": [id]}}))),
        _ => Err(Error::Query(
            "_id can only be filtered by = and !=: the server doesn't search inside it".into(),
        )),
    }
}

fn equal(target: &Target<'_>, value: &str) -> Json {
    if target.has_whole() {
        json!({"term": {(target.whole): value}})
    } else {
        json!({"match_phrase": {(target.path): value}})
    }
}

fn contains(target: &Target<'_>, text: &str) -> Json {
    like(
        target,
        &format!("*{}*", escaped(text)),
        text,
        "match_phrase",
    )
}

/// `pattern` on what matches whole, and for analysed text `text` by `phrase` too.
fn like(target: &Target<'_>, pattern: &str, text: &str, phrase: &str) -> Json {
    let whole = wildcard(target, pattern);
    if target.analysed {
        json!({"bool": {
            "should": [whole, {(phrase): {(target.path): text}}],
            "minimum_should_match": 1,
        }})
    } else {
        whole
    }
}

fn wildcard(target: &Target<'_>, pattern: &str) -> Json {
    let mut query = json!({ "value": pattern });
    if target.fold_case {
        query["case_insensitive"] = json!(true);
    }
    json!({"wildcard": {(target.whole): query}})
}

fn escaped(text: &str) -> String {
    let mut pattern = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '*' | '?' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern
}

/**
 * The sort for `keys`. `_doc` ends it: with the session's `preference`, pages neither overlap nor skip when keys tie, as sorting by `_id` isn't allowed everywhere.
 *
 * # Errors
 * A `text` column with nothing to sort by.
 */
pub(super) fn sort(keys: &[(String, Direction)], fields: &[Field]) -> Result<Json> {
    let mut sort = Vec::with_capacity(keys.len() + 1);
    for (name, direction) in keys {
        let target = Target::of(name, fields, false);
        if !target.has_whole() {
            return Err(Error::Query(format!(
                "{name} is analysed text with no keyword field, so it can't be sorted"
            )));
        }
        let order = match direction {
            Direction::Ascending => "asc",
            Direction::Descending => "desc",
        };
        let mut key = json!({ "order": order });
        // What reads several indices may have it in only some of them.
        if let Some(kind) = target.whole_kind() {
            key["unmapped_type"] = json!(kind);
        }
        sort.push(json!({ (target.whole): key }));
    }
    sort.push(json!("_doc"));
    Ok(Json::Array(sort))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> Vec<Field> {
        vec![
            Field::new("name", "text", Some("name.keyword")),
            Field::new("body", "text", None),
            Field::new("status", "keyword", None),
            Field::new("total", "double", None),
        ]
    }

    fn one(name: &str, filter: Filter) -> Json {
        query(&[vec![(name.to_owned(), filter)]], &fields(), true).unwrap()["bool"]["filter"][0]
            .clone()
    }

    #[test]
    fn no_filter_matches_everything() {
        assert_eq!(
            query(&[], &fields(), true).unwrap(),
            json!({"match_all": {}})
        );
    }

    #[test]
    fn a_keyword_matches_by_wildcard_ignoring_case() {
        assert_eq!(
            one("status", Filter::Contains("a*d".into())),
            json!({"wildcard": {"status": {"value": "*a\\*d*", "case_insensitive": true}}})
        );
    }

    #[test]
    fn a_server_before_7_10_matches_case_as_it_is() {
        let groups = [vec![("status".to_owned(), Filter::Contains("a".into()))]];
        assert_eq!(
            query(&groups, &fields(), false).unwrap()["bool"]["filter"][0],
            json!({"wildcard": {"status": {"value": "*a*"}}})
        );
    }

    #[test]
    fn text_matches_by_its_keyword_or_as_a_phrase() {
        assert_eq!(
            one("name", Filter::Contains("ann lee".into())),
            json!({"bool": {
                "should": [
                    {"wildcard": {"name.keyword": {"value": "*ann lee*", "case_insensitive": true}}},
                    {"match_phrase": {"name": "ann lee"}},
                ],
                "minimum_should_match": 1,
            }})
        );
        assert_eq!(
            one("name", Filter::Compare(CompareOp::Eq, "Ann".into())),
            json!({"term": {"name.keyword": "Ann"}})
        );
        assert_eq!(
            one("body", Filter::Compare(CompareOp::Eq, "two words".into())),
            json!({"match_phrase": {"body": "two words"}})
        );
    }

    #[test]
    fn comparisons_are_ranges_and_terms() {
        assert_eq!(
            one("total", Filter::Compare(CompareOp::Ge, "10".into())),
            json!({"range": {"total": {"gte": "10"}}})
        );
        assert_eq!(
            one("total", Filter::Between("1".into(), "2".into())),
            json!({"range": {"total": {"gte": "1", "lte": "2"}}})
        );
        assert_eq!(
            one("status", Filter::Compare(CompareOp::Ne, "paid".into())),
            json!({"bool": {"must_not": [{"term": {"status": "paid"}}]}})
        );
    }

    #[test]
    fn missing_values_are_null() {
        assert_eq!(
            one("status", Filter::IsNull),
            json!({"bool": {"must_not": [{"exists": {"field": "status"}}]}})
        );
        assert_eq!(
            one("status", Filter::NotNull),
            json!({"exists": {"field": "status"}})
        );
    }

    #[test]
    fn groups_are_alternatives() {
        let groups = [
            vec![("status".to_owned(), Filter::NotNull)],
            vec![("total".to_owned(), Filter::IsNull)],
        ];
        let query = query(&groups, &fields(), true).unwrap();
        assert_eq!(query["bool"]["should"].as_array().unwrap().len(), 2);
        assert_eq!(query["bool"]["minimum_should_match"], 1);
    }

    #[test]
    fn an_id_is_matched_whole_or_refused() {
        assert_eq!(
            one(ID, Filter::Compare(CompareOp::Eq, "7".into())),
            json!({"ids": {"values": ["7"]}})
        );
        let groups = [vec![(ID.to_owned(), Filter::Contains("7".into()))]];
        assert!(query(&groups, &fields(), true).is_err());
    }

    #[test]
    fn sorts_by_what_matches_whole_and_ends_with_the_document_order() {
        let keys = [
            ("name".to_owned(), Direction::Descending),
            ("total".to_owned(), Direction::Ascending),
        ];
        assert_eq!(
            sort(&keys, &fields()).unwrap(),
            json!([
                {"name.keyword": {"order": "desc", "unmapped_type": "keyword"}},
                {"total": {"order": "asc", "unmapped_type": "double"}},
                "_doc",
            ])
        );
        let keys = [("body".to_owned(), Direction::Ascending)];
        assert!(sort(&keys, &fields()).is_err());
        let keys = [("_index".to_owned(), Direction::Ascending)];
        assert_eq!(
            sort(&keys, &fields()).unwrap()[0],
            json!({"_index": {"order": "asc"}})
        );
    }

    #[test]
    fn a_field_of_objects_is_refused_rather_than_matching_nothing() {
        let fields = [Field::new("lines", "nested", None)];
        let groups = [vec![("lines".to_owned(), Filter::IsNull)]];
        let error = query(&groups, &fields, true).unwrap_err();
        assert!(error.to_string().contains("holds objects"), "{error}");
    }
}
