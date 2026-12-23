//! The words of Elasticsearch's requests and query DSL, each with a hint.

/// What a request line's method does, as a hint.
pub(super) fn method_hint(method: &str) -> &'static str {
    match method {
        "GET" => "read",
        "POST" => "search, add or run",
        "PUT" => "create or replace",
        "DELETE" => "remove",
        "HEAD" => "whether it exists",
        _ => "",
    }
}

/// The cluster's endpoints, at the path's start.
pub(super) const ENDPOINTS: &[(&str, &str)] = &[
    ("_search", "search every index"),
    ("_count", "count every index's documents"),
    ("_cat", "readable lists: indices, health…"),
    ("_cluster", "health, stats, settings"),
    ("_nodes", "the nodes"),
    ("_aliases", "the aliases"),
    ("_mapping", "every index's fields"),
    ("_settings", "every index's settings"),
    ("_bulk", "many writes at once"),
    ("_msearch", "many searches at once"),
    ("_sql", "SQL"),
    ("_tasks", "running tasks"),
    ("_data_stream", "the data streams"),
];

/// An index's endpoints, after its name.
pub(super) const INDEX_ENDPOINTS: &[(&str, &str)] = &[
    ("_search", "search it"),
    ("_count", "count its documents"),
    ("_doc", "a document by id, or add one"),
    ("_create", "add a document by id"),
    ("_update", "change a document by id"),
    ("_mapping", "its fields"),
    ("_settings", "its settings"),
    ("_stats", "its sizes and counts"),
    ("_refresh", "make writes searchable"),
    ("_update_by_query", "change what matches"),
    ("_delete_by_query", "delete what matches"),
    ("_alias", "its aliases"),
    ("_explain", "why a document scores"),
    ("_validate", "check a query"),
    ("_forcemerge", "merge its segments"),
];

/// The endpoints under a cluster endpoint (`_cat/indices`).
pub(super) fn sub_endpoints(endpoint: &str) -> &'static [(&'static str, &'static str)] {
    match endpoint {
        "_cat" => &[
            ("indices", "the indices"),
            ("aliases", "the aliases"),
            ("health", "the cluster's health"),
            ("nodes", "the nodes"),
            ("shards", "the shards"),
            ("count", "documents in all"),
            ("allocation", "disk by node"),
            ("templates", "the index templates"),
            ("segments", "the segments"),
        ],
        "_cluster" => &[
            ("health", "green, yellow or red"),
            ("stats", "totals"),
            ("settings", "its settings"),
            ("state", "its whole state"),
        ],
        "_nodes" => &[
            ("stats", "each node's totals"),
            ("hot_threads", "busy threads"),
        ],
        "_sql" => &[("translate", "the query it becomes")],
        _ => &[],
    }
}

/// A search body's keys.
pub(super) const SEARCH_ROOT: &[(&str, &str)] = &[
    ("query", "which documents"),
    ("aggs", "aggregations"),
    ("size", "how many hits"),
    ("from", "skip the first"),
    ("sort", "in what order"),
    ("_source", "which fields to return"),
    ("fields", "fields as their values"),
    ("track_total_hits", "count every hit"),
    ("highlight", "mark the matches"),
    ("post_filter", "filter after aggregating"),
    ("search_after", "the page after this sort value"),
    ("collapse", "one hit per value"),
    ("min_score", "leave out lower scores"),
    ("timeout", "give up after"),
    ("script", "an update's script"),
    ("max_docs", "at most this many"),
];

/// A count's body.
pub(super) const COUNT_ROOT: &[(&str, &str)] = &[("query", "which documents")];

/// An update's body.
pub(super) const UPDATE_ROOT: &[(&str, &str)] = &[
    ("doc", "the fields to change"),
    ("script", "a script to change it"),
    ("upsert", "the document if none is there"),
    ("doc_as_upsert", "add doc if none is there"),
    ("detect_noop", "skip an unchanged write"),
];

/// Queries.
pub(super) const QUERIES: &[(&str, &str)] = &[
    ("match", "full text on a field"),
    ("match_phrase", "the words in order"),
    ("match_phrase_prefix", "a phrase, its last word a prefix"),
    ("multi_match", "full text on several fields"),
    ("query_string", "Lucene's query syntax"),
    ("simple_query_string", "a forgiving query syntax"),
    ("term", "exactly this value"),
    ("terms", "one of these values"),
    ("range", "between bounds"),
    ("exists", "has the field"),
    ("prefix", "starts with"),
    ("wildcard", "* and ? patterns"),
    ("regexp", "a regular expression"),
    ("fuzzy", "close to this"),
    ("ids", "these ids"),
    ("bool", "must, should, must_not, filter"),
    ("nested", "on nested objects"),
    ("constant_score", "a filter, scored alike"),
    ("dis_max", "the best of several"),
    ("function_score", "scored by functions"),
    ("boosting", "lower some scores"),
    ("match_all", "every document"),
    ("match_none", "no document"),
];

/// A `bool`'s clauses.
pub(super) const BOOL: &[(&str, &str)] = &[
    ("must", "all match, scored"),
    ("filter", "all match, not scored"),
    ("should", "any match, scored"),
    ("must_not", "none match"),
    ("minimum_should_match", "how many should"),
    ("boost", "weight"),
];

/// A `match` query's options for its field.
pub(super) const MATCH_OPTIONS: &[(&str, &str)] = &[
    ("query", "the text"),
    ("operator", "and, or"),
    ("fuzziness", "AUTO, 0, 1, 2"),
    ("minimum_should_match", "how many words"),
    ("analyzer", "how to split the text"),
    ("boost", "weight"),
];

/// A `term`-like query's options for its field.
pub(super) const TERM_OPTIONS: &[(&str, &str)] = &[
    ("value", "the value"),
    ("case_insensitive", "any case"),
    ("boost", "weight"),
];

/// A `range` query's options for its field.
pub(super) const RANGE_OPTIONS: &[(&str, &str)] = &[
    ("gte", "at least"),
    ("gt", "more than"),
    ("lte", "at most"),
    ("lt", "less than"),
    ("format", "a date's format"),
    ("time_zone", "dates' time zone"),
    ("boost", "weight"),
];

/// `multi_match`'s and the query strings' options.
pub(super) const TEXT_SEARCH: &[(&str, &str)] = &[
    ("query", "the text"),
    ("fields", "which fields, ^ to weigh"),
    ("default_field", "the field without one"),
    ("type", "best_fields, phrase…"),
    ("operator", "and, or"),
    ("default_operator", "AND, OR"),
    ("minimum_should_match", "how many words"),
    ("fuzziness", "AUTO, 0, 1, 2"),
];

/// `multi_match`'s types.
pub(super) const MULTI_MATCH_TYPES: &[&str] = &[
    "best_fields",
    "most_fields",
    "cross_fields",
    "phrase",
    "phrase_prefix",
    "bool_prefix",
];

/// Aggregations.
pub(super) const AGG_TYPES: &[(&str, &str)] = &[
    ("terms", "a bucket per value"),
    ("date_histogram", "a bucket per time span"),
    ("histogram", "a bucket per number span"),
    ("range", "a bucket per range"),
    ("date_range", "a bucket per date range"),
    ("filter", "one bucket of matches"),
    ("filters", "a bucket per filter"),
    ("avg", "average"),
    ("sum", "total"),
    ("min", "smallest"),
    ("max", "largest"),
    ("stats", "count, min, max, avg, sum"),
    ("extended_stats", "stats and spread"),
    ("value_count", "how many values"),
    ("cardinality", "about how many distinct"),
    ("percentiles", "percentiles"),
    ("top_hits", "the best documents"),
    ("missing", "documents without it"),
    ("composite", "paged buckets"),
];

/// An aggregation's parameters.
pub(super) const AGG_PARAMS: &[(&str, &str)] = &[
    ("field", "the field"),
    ("size", "how many buckets"),
    ("order", "the buckets' order"),
    ("min_doc_count", "leave out smaller buckets"),
    ("missing", "the value where none"),
    ("calendar_interval", "day, week, month…"),
    ("fixed_interval", "30m, 1h, 7d…"),
    ("interval", "a number's span"),
    ("format", "how to show keys"),
    ("time_zone", "dates' time zone"),
    ("ranges", "[{from, to}]"),
    ("precision_threshold", "cardinality's accuracy"),
    ("percents", "which percentiles"),
    ("script", "a computed value"),
];

/// `calendar_interval`'s values.
pub(super) const CALENDAR_INTERVALS: &[&str] =
    &["minute", "hour", "day", "week", "month", "quarter", "year"];

/// A sort field's options.
pub(super) const SORT_OPTIONS: &[(&str, &str)] = &[
    ("order", "asc, desc"),
    ("missing", "_first, _last"),
    ("mode", "min, max, avg of arrays"),
    ("unmapped_type", "where an index lacks it"),
    ("format", "a date's format"),
];
