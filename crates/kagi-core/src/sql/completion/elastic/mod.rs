/*!
 * Completion for Elasticsearch's and `OpenSearch`'s query tab: methods, then index names and endpoints
 * in the path, then the JSON body's query DSL and the index's fields where a field is named.
 */

mod words;

use super::Completions;
use super::{
    json::{Read, read, roles},
    offer::Offer,
};
use crate::sql::elastic::METHODS;
use crate::{Catalog, Completion, CompletionKind};
use words::{
    AGG_PARAMS, AGG_TYPES, BOOL, CALENDAR_INTERVALS, COUNT_ROOT, ENDPOINTS, INDEX_ENDPOINTS,
    MATCH_OPTIONS, MULTI_MATCH_TYPES, QUERIES, RANGE_OPTIONS, SEARCH_ROOT, SORT_OPTIONS,
    TERM_OPTIONS, TEXT_SEARCH, UPDATE_ROOT, method_hint, sub_endpoints,
};

/// Completions at the end of `before`, the tab's text up to the cursor.
#[must_use]
pub fn complete_elastic(catalog: &Catalog, before: &str) -> Completions {
    let Some((line_start, method_line)) = request_line(before) else {
        // No request yet: the first line is one.
        let line = before.rsplit('\n').next().unwrap_or_default();
        if line.contains(char::is_whitespace) {
            return Completions::default();
        }
        return Completions::replacing(methods(), before, line);
    };
    let path = method_line.split_whitespace().nth(1).unwrap_or_default();
    let on_line = !before[line_start..].contains('\n');
    if on_line {
        let (items, typing) = complete_request_line(catalog, method_line);
        return Completions::replacing(items, before, typing);
    }
    let body = before[line_start..]
        .split_once('\n')
        .map_or("", |(_, body)| body);
    let (items, string_from) = complete_body(catalog, path, body);
    Completions {
        items,
        from: string_from.map(|at| before.len() - body.len() + at),
    }
}

/// Where the last request's line starts in `before`, and that line.
fn request_line(before: &str) -> Option<(usize, &str)> {
    let mut end = before.len();
    loop {
        let start = before[..end].rfind('\n').map_or(0, |at| at + 1);
        let line = &before[start..end];
        let first = line.split_whitespace().next().unwrap_or_default();
        if METHODS
            .iter()
            .any(|method| method.eq_ignore_ascii_case(first))
        {
            let whole = before[start..].split('\n').next().unwrap_or(line);
            return Some((start, whole));
        }
        if start == 0 {
            return None;
        }
        end = start - 1;
    }
}

/// The line's completions and the text they replace, which ends `line`.
fn complete_request_line<'a>(catalog: &Catalog, line: &'a str) -> (Vec<Completion>, &'a str) {
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let path = parts.next();
    let typing_method = path.is_none() && !line.ends_with(char::is_whitespace);
    if typing_method {
        return (methods(), method);
    }
    if parts.next().is_some() || (path.is_some() && line.ends_with(char::is_whitespace)) {
        return (Vec::new(), "");
    }
    let path = path.unwrap_or_default().trim_start_matches('/');
    let mut segments: Vec<&str> = path.split('/').collect();
    let typing = segments.pop().unwrap_or_default();
    let offers: Vec<Offer> = match segments.as_slice() {
        [] => indices(catalog)
            .into_iter()
            .chain(offers_of(ENDPOINTS, CompletionKind::Function))
            .collect(),
        [first] if first.starts_with('_') => {
            offers_of(sub_endpoints(first), CompletionKind::Function)
        }
        [_index] => offers_of(INDEX_ENDPOINTS, CompletionKind::Function),
        _ => Vec::new(),
    };
    (offers.into_iter().map(Offer::completion).collect(), typing)
}

/// The body's completions and where the string they go in starts in `body`, if the cursor is in one.
fn complete_body(catalog: &Catalog, path: &str, body: &str) -> (Vec<Completion>, Option<usize>) {
    let read = read(body);
    let Some(top) = read.stack.last() else {
        return (Vec::new(), None);
    };
    let target = Target::of(path);
    let fields = || fields_of(catalog, target.index);
    let roles = roles(
        &read,
        Role::Root(target.root()),
        Role::Other,
        step,
        elements_of,
    );
    let role = roles.last().copied().unwrap_or(Role::Other);
    let offers: Vec<Offer> = if top.wants_key {
        match role {
            // A document's keys are the index's fields.
            Role::Root(Root::Document) | Role::LeafFields(_) | Role::Sort | Role::Fields => {
                fields()
            }
            Role::Root(root) => keywords(root.keys()),
            Role::Query => offers_of(QUERIES, CompletionKind::Function),
            Role::Bool => keywords(BOOL),
            Role::LeafOptions(leaf) => keywords(leaf.options()),
            Role::TextSearch => keywords(TEXT_SEARCH),
            Role::Exists => keywords(&[("field", "the field")]),
            Role::Nested => keywords(&[
                ("path", "the nested field"),
                ("query", "on its objects"),
                ("score_mode", "avg, max, min, sum, none"),
            ]),
            Role::Wrapper => keywords(&[
                ("filter", "the query"),
                ("query", "the query"),
                ("queries", "the queries"),
                ("boost", "weight"),
            ]),
            Role::AggBody => offers_of(AGG_TYPES, CompletionKind::Function)
                .into_iter()
                .chain(keywords(&[("aggs", "aggregations under it")]))
                .collect(),
            Role::AggParams => keywords(AGG_PARAMS),
            Role::SortOptions => keywords(SORT_OPTIONS),
            Role::Highlight => keywords(&[
                ("fields", "which fields"),
                ("pre_tags", "before a hit"),
                ("post_tags", "after a hit"),
            ]),
            Role::Aggs | Role::Other => Vec::new(),
        }
    } else {
        value_offers(&read, &roles, &fields)
    };
    let items = offers
        .into_iter()
        .map(|offer| offer.in_json(read.in_string))
        .collect();
    (items, read.string_from)
}

fn value_offers(read: &Read, roles: &[Role], fields: &dyn Fn() -> Vec<Offer>) -> Vec<Offer> {
    let Some(top) = read.stack.last() else {
        return Vec::new();
    };
    let at = read.stack.len() - 1;
    let (role, key) = if top.array {
        // An element: what the array is the value of.
        let Some(parent) = at.checked_sub(1).and_then(|at| read.stack.get(at)) else {
            return Vec::new();
        };
        let role = roles.get(at - 1).copied().unwrap_or(Role::Other);
        (role, parent.key.as_deref().unwrap_or_default())
    } else {
        (
            roles.get(at).copied().unwrap_or(Role::Other),
            top.key.as_deref().unwrap_or_default(),
        )
    };
    let pick = |list: &[&str]| -> Vec<Offer> {
        list.iter()
            .map(|word| Offer::name(word, None, CompletionKind::Keyword))
            .collect()
    };
    match (role, key) {
        (Role::AggParams | Role::Exists, "field")
        | (Role::Nested, "path")
        | (Role::TextSearch, "default_field" | "fields")
        | (Role::Root(_), "_source" | "fields" | "sort") => fields(),
        (Role::SortOptions | Role::AggParams, "order") => pick(&["asc", "desc"]),
        (Role::LeafOptions(Leaf::Match) | Role::TextSearch, "operator") => pick(&["and", "or"]),
        (Role::TextSearch, "type") => pick(MULTI_MATCH_TYPES),
        (Role::AggParams, "calendar_interval") => pick(CALENDAR_INTERVALS),
        _ => Vec::new(),
    }
}

struct Target<'a> {
    index: Option<&'a str>,
    endpoint: Option<&'a str>,
}

impl<'a> Target<'a> {
    fn of(path: &'a str) -> Self {
        let path = path
            .split('?')
            .next()
            .unwrap_or_default()
            .trim_start_matches('/');
        let mut segments = path.split('/').filter(|s| !s.is_empty());
        let first = segments.next();
        let index = first.filter(|s| !s.starts_with('_'));
        let endpoint = first
            .into_iter()
            .chain(segments)
            .find(|s| s.starts_with('_'));
        Self { index, endpoint }
    }

    fn root(&self) -> Root {
        match self.endpoint {
            Some("_count") => Root::Count,
            Some("_doc" | "_create") => Root::Document,
            Some("_update") => Root::Update,
            _ => Root::Search,
        }
    }
}

/// What a body's outer object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
    Search,
    Count,
    Document,
    Update,
}

impl Root {
    fn keys(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Search => SEARCH_ROOT,
            Self::Count => COUNT_ROOT,
            Self::Document => &[],
            Self::Update => UPDATE_ROOT,
        }
    }
}

/// A query on one field, whose options differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf {
    Match,
    Term,
    Range,
    Other,
}

impl Leaf {
    fn of(query: &str) -> Option<Self> {
        Some(match query {
            "match" | "match_phrase" | "match_phrase_prefix" | "match_bool_prefix" => Self::Match,
            "term" => Self::Term,
            "range" => Self::Range,
            "terms" | "prefix" | "wildcard" | "regexp" | "fuzzy" => Self::Other,
            _ => return None,
        })
    }

    fn options(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Match => MATCH_OPTIONS,
            Self::Range => RANGE_OPTIONS,
            Self::Term | Self::Other => TERM_OPTIONS,
        }
    }
}

/// What an open object of the body is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Root(Root),
    Query,
    Bool,
    LeafFields(Leaf),
    LeafOptions(Leaf),
    TextSearch,
    Exists,
    Nested,
    Wrapper,
    Aggs,
    AggBody,
    AggParams,
    Sort,
    SortOptions,
    Highlight,
    Fields,
    Other,
}

/// The role of an object that is `key`'s value in one of `role`.
fn step(role: Role, key: &str) -> Role {
    match (role, key) {
        (Role::Root(_), "query" | "post_filter")
        | (Role::Bool, "must" | "should" | "must_not" | "filter")
        | (Role::Nested | Role::Wrapper, "query" | "filter")
        | (Role::AggBody, "filter") => Role::Query,
        (Role::Query, "bool") => Role::Bool,
        (Role::Query, "multi_match" | "query_string" | "simple_query_string") => Role::TextSearch,
        (Role::Query, "exists") => Role::Exists,
        (Role::Query, "nested") => Role::Nested,
        (Role::Query, "constant_score" | "dis_max" | "function_score" | "boosting") => {
            Role::Wrapper
        }
        (Role::Query, query) => Leaf::of(query).map_or(Role::Other, Role::LeafFields),
        (Role::LeafFields(leaf), _) => Role::LeafOptions(leaf),
        (Role::Root(_) | Role::AggBody, "aggs" | "aggregations") => Role::Aggs,
        (Role::Aggs, _) => Role::AggBody,
        (Role::AggBody, _) => Role::AggParams,
        (Role::Root(_), "sort") => Role::Sort,
        (Role::Sort, _) => Role::SortOptions,
        (Role::Root(_), "highlight") => Role::Highlight,
        (Role::Highlight, "fields") | (Role::Root(Root::Update), "doc" | "upsert") => Role::Fields,
        _ => Role::Other,
    }
}

/// What the elements are of an array that is `key`'s value in one of `role`.
fn elements_of(role: Role, key: &str) -> Role {
    match (role, key) {
        (Role::Bool, "must" | "should" | "must_not" | "filter") | (Role::Wrapper, "queries") => {
            Role::Query
        }
        (Role::Root(_), "sort") => Role::Sort,
        _ => Role::Other,
    }
}

fn indices(catalog: &Catalog) -> Vec<Offer> {
    catalog
        .namespaces
        .iter()
        .flat_map(|ns| &ns.tables)
        .map(|table| Offer::name(&table.name, Some("index"), CompletionKind::Table))
        .collect()
}

/// The fields of the indices `pattern` names (`orders`, `logs-*`, `a,b`), each once.
fn fields_of(catalog: &Catalog, pattern: Option<&str>) -> Vec<Offer> {
    let Some(pattern) = pattern else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    catalog
        .namespaces
        .iter()
        .flat_map(|ns| &ns.tables)
        .filter(|table| pattern.split(',').any(|one| glob(one.trim(), &table.name)))
        .flat_map(|table| &table.columns)
        .filter(|column| seen.insert(column.name.as_str()))
        .map(|column| {
            Offer::name(
                &column.name,
                Some(&column.data_type),
                CompletionKind::Column,
            )
        })
        .collect()
}

/// Whether `name` matches `pattern`, `*` any run of characters.
fn glob(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

fn offers_of(list: &[(&str, &str)], kind: CompletionKind) -> Vec<Offer> {
    Offer::words(list, kind)
}

fn keywords(list: &[(&str, &str)]) -> Vec<Offer> {
    Offer::words(list, CompletionKind::Keyword)
}

fn methods() -> Vec<Completion> {
    METHODS
        .iter()
        .map(|method| {
            Offer::word(method, method_hint(method), CompletionKind::Keyword).completion()
        })
        .collect()
}

#[cfg(test)]
mod tests;
