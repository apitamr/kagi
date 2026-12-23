//! The words MongoDB's commands are written in, each with a hint.

/// Commands, as a command object's first key.
pub(super) const COMMANDS: &[(&str, &str)] = &[
    ("find", "read documents"),
    ("aggregate", "run a pipeline"),
    ("count", "count documents"),
    ("distinct", "a field's values"),
    ("insert", "add documents"),
    ("update", "change documents"),
    ("delete", "remove documents"),
    ("findAndModify", "change one and return it"),
    ("create", "make a collection or view"),
    ("drop", "drop a collection"),
    ("dropDatabase", "drop this database"),
    ("createIndexes", "add indexes"),
    ("dropIndexes", "remove an index"),
    ("listCollections", "this database's collections"),
    ("listIndexes", "a collection's indexes"),
    ("renameCollection", "rename a collection"),
    ("collStats", "a collection's sizes"),
    ("dbStats", "this database's sizes"),
    ("validate", "check a collection"),
    ("ping", "check the connection"),
    ("buildInfo", "the server's version"),
    ("serverStatus", "the server's state"),
];

const ON_A_COLLECTION: &[&str] = &[
    "find",
    "aggregate",
    "count",
    "distinct",
    "insert",
    "update",
    "delete",
    "findAndModify",
    "drop",
    "createIndexes",
    "dropIndexes",
    "listIndexes",
    "collStats",
    "validate",
];

/// Whether `command`'s value names a collection.
pub(super) fn takes_collection(command: &str) -> bool {
    ON_A_COLLECTION.contains(&command)
}

/// The options `command` takes after its first key.
pub(super) fn options_of(command: &str) -> &'static [(&'static str, &'static str)] {
    match command {
        "find" => &[
            ("filter", "which documents"),
            ("projection", "which fields"),
            ("sort", "in what order"),
            ("limit", "at most this many"),
            ("skip", "leave out the first"),
            ("batchSize", "documents a batch"),
            ("hint", "the index to use"),
            ("collation", "how text compares"),
        ],
        "aggregate" => &[
            ("pipeline", "the stages"),
            ("cursor", "{} for a cursor"),
            ("allowDiskUse", "spill to disk"),
            ("hint", "the index to use"),
            ("collation", "how text compares"),
        ],
        "count" => &[
            ("query", "which documents"),
            ("limit", "count at most"),
            ("skip", "leave out the first"),
            ("hint", "the index to use"),
        ],
        "distinct" => &[("key", "the field"), ("query", "which documents")],
        "insert" => &[
            ("documents", "the documents"),
            ("ordered", "stop at the first error"),
        ],
        "update" => &[
            ("updates", "[{q, u, upsert, multi}]"),
            ("ordered", "stop at the first error"),
        ],
        "delete" => &[
            ("deletes", "[{q, limit}]: limit 0 for all"),
            ("ordered", "stop at the first error"),
        ],
        "findAndModify" => &[
            ("query", "which document"),
            ("sort", "the first in this order"),
            ("update", "the change"),
            ("remove", "delete it instead"),
            ("new", "return it as changed"),
            ("fields", "which fields"),
            ("upsert", "add it if none matches"),
        ],
        "create" => &[
            ("viewOn", "a view's collection"),
            ("pipeline", "a view's stages"),
            ("capped", "a fixed-size collection"),
            ("size", "a capped one's bytes"),
            ("max", "a capped one's documents"),
            ("validator", "rules documents must meet"),
            ("timeseries", "a time series' fields"),
        ],
        "createIndexes" => &[("indexes", "[{key, name, unique}]")],
        "dropIndexes" => &[("index", "its name, or \"*\" for all")],
        "listCollections" => &[("filter", "which collections"), ("nameOnly", "names alone")],
        "renameCollection" => &[
            ("to", "\"database.new_name\""),
            ("dropTarget", "replace one of that name"),
        ],
        "collStats" | "dbStats" => &[("scale", "bytes per unit")],
        "validate" => &[("full", "check thoroughly")],
        _ => &[],
    }
}

/// A filter's own operators, beside its fields.
pub(super) const LOGICAL: &[(&str, &str)] = &[
    ("$and", "all of these"),
    ("$or", "any of these"),
    ("$nor", "none of these"),
    ("$expr", "an aggregation expression"),
    ("$text", "a text search"),
];

/// What a field's condition is made of.
pub(super) const FIELD_OPERATORS: &[(&str, &str)] = &[
    ("$eq", "equals"),
    ("$ne", "differs from"),
    ("$gt", "greater than"),
    ("$gte", "at least"),
    ("$lt", "less than"),
    ("$lte", "at most"),
    ("$in", "one of these"),
    ("$nin", "none of these"),
    ("$exists", "is there, or not"),
    ("$type", "is of this BSON type"),
    ("$regex", "matches a pattern"),
    ("$options", "the pattern's flags"),
    ("$not", "doesn't match this"),
    ("$elemMatch", "an element matches"),
    ("$size", "an array this long"),
    ("$all", "holds all of these"),
];

/// An update's operators.
pub(super) const UPDATE_OPERATORS: &[(&str, &str)] = &[
    ("$set", "set fields"),
    ("$unset", "remove fields"),
    ("$inc", "add to numbers"),
    ("$mul", "multiply numbers"),
    ("$rename", "rename fields"),
    ("$min", "keep the smaller"),
    ("$max", "keep the larger"),
    ("$push", "append to arrays"),
    ("$addToSet", "append if missing"),
    ("$pull", "remove from arrays"),
    ("$pop", "remove the first or last"),
    ("$currentDate", "set to now"),
    ("$setOnInsert", "set when inserting"),
];

/// A pipeline's stages.
pub(super) const STAGES: &[(&str, &str)] = &[
    ("$match", "keep documents that match"),
    ("$project", "shape the fields"),
    ("$group", "group and total"),
    ("$sort", "order"),
    ("$limit", "keep the first"),
    ("$skip", "leave out the first"),
    ("$unwind", "a document per array element"),
    ("$lookup", "join another collection"),
    ("$addFields", "add fields"),
    ("$set", "add or change fields"),
    ("$unset", "remove fields"),
    ("$count", "count them"),
    ("$sortByCount", "group, count, sort"),
    ("$facet", "several pipelines at once"),
    ("$replaceRoot", "a field as the document"),
    ("$sample", "random documents"),
    ("$bucket", "group into ranges"),
    ("$out", "write to a collection"),
    ("$merge", "merge into a collection"),
];

/// A `$group`'s totals.
pub(super) const ACCUMULATORS: &[(&str, &str)] = &[
    ("$sum", "total"),
    ("$avg", "average"),
    ("$min", "smallest"),
    ("$max", "largest"),
    ("$first", "the first"),
    ("$last", "the last"),
    ("$push", "all, as an array"),
    ("$addToSet", "the distinct, as an array"),
    ("$count", "how many"),
];

/// An `update` command's update.
pub(super) const UPDATE_ITEM: &[(&str, &str)] = &[
    ("q", "which documents"),
    ("u", "the change"),
    ("upsert", "add one if none matches"),
    ("multi", "all that match, not one"),
    ("arrayFilters", "which array elements"),
    ("hint", "the index to use"),
];

/// A `delete` command's delete.
pub(super) const DELETE_ITEM: &[(&str, &str)] = &[
    ("q", "which documents"),
    ("limit", "0 for all, 1 for one"),
    ("hint", "the index to use"),
];

/// A `createIndexes` command's index.
pub(super) const INDEX_ITEM: &[(&str, &str)] = &[
    ("key", "{field: 1 or -1}"),
    ("name", "its name"),
    ("unique", "no two alike"),
    ("sparse", "only documents with it"),
    ("expireAfterSeconds", "delete documents after"),
    ("partialFilterExpression", "only documents matching"),
];

/// A `$lookup` stage's options.
pub(super) const LOOKUP: &[(&str, &str)] = &[
    ("from", "the other collection"),
    ("localField", "this side's field"),
    ("foreignField", "the other side's field"),
    ("as", "the new array field"),
    ("let", "variables for its pipeline"),
    ("pipeline", "stages on the other side"),
];
