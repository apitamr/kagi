//! Completion for MongoDB's query tab, whose commands are JSON objects.

mod words;

use super::Completions;
use super::{
    json::{Read, read, roles},
    offer::Offer,
};
use crate::{Catalog, CompletionKind, TableKind};
use words::{
    ACCUMULATORS, COMMANDS, DELETE_ITEM, FIELD_OPERATORS, INDEX_ITEM, LOGICAL, LOOKUP, STAGES,
    UPDATE_ITEM, UPDATE_OPERATORS, options_of, takes_collection,
};

/// Completions at the end of `before`, the command's text up to the cursor.
#[must_use]
pub fn complete_mongo(catalog: &Catalog, before: &str) -> Completions {
    let read = read(before);
    let Some(top) = read.stack.last() else {
        return Completions::default();
    };
    let fields = || fields_of(catalog, read.collection.as_deref());
    let offers: Vec<Offer> = if top.wants_key {
        match role(&read) {
            Role::Root if top.keys == 0 => keywords(COMMANDS),
            Role::Root => keywords(read.command.as_deref().map_or_default(options_of)),
            Role::Filter => fields().into_iter().chain(operators(LOGICAL)).collect(),
            Role::FieldOps => operators(FIELD_OPERATORS),
            Role::Fields => fields(),
            Role::Stage => operators(STAGES),
            Role::Update => operators(UPDATE_OPERATORS),
            Role::Group => vec![Offer::word(
                "_id",
                "what the groups are by",
                CompletionKind::Keyword,
            )],
            Role::Accumulator => operators(ACCUMULATORS),
            Role::UpdateItem => keywords(UPDATE_ITEM),
            Role::DeleteItem => keywords(DELETE_ITEM),
            Role::IndexItem => keywords(INDEX_ITEM),
            Role::Lookup => keywords(LOOKUP),
            Role::Other => Vec::new(),
        }
    } else {
        value_offers(catalog, &read)
    };
    Completions {
        items: offers
            .into_iter()
            .map(|offer| offer.in_json(read.in_string))
            .collect(),
        from: read.string_from,
    }
}

fn value_offers(catalog: &Catalog, read: &Read) -> Vec<Offer> {
    let key = read.stack.last().and_then(|top| top.key.as_deref());
    let at_root = read.stack.len() == 1;
    match (at_root, key, role(read)) {
        (true, Some(key), _) if read.command.as_deref() == Some(key) && takes_collection(key) => {
            collections(catalog)
        }
        (true, Some("key"), _) if read.command.as_deref() == Some("distinct") => {
            fields_of(catalog, read.collection.as_deref())
        }
        (_, Some("from"), Role::Lookup) => collections(catalog),
        (_, Some("localField" | "foreignField"), Role::Lookup) => {
            fields_of(catalog, read.collection.as_deref())
        }
        _ => Vec::new(),
    }
}

fn keywords(list: &[(&str, &str)]) -> Vec<Offer> {
    Offer::words(list, CompletionKind::Keyword)
}

fn operators(list: &[(&str, &str)]) -> Vec<Offer> {
    Offer::words(list, CompletionKind::Function)
}

fn collections(catalog: &Catalog) -> Vec<Offer> {
    let mut seen = std::collections::HashSet::new();
    catalog
        .namespaces
        .iter()
        .flat_map(|ns| &ns.tables)
        .filter(|table| matches!(table.kind, TableKind::Collection | TableKind::View))
        .filter(|table| seen.insert(table.name.as_str()))
        .map(|table| Offer::name(&table.name, Some("collection"), CompletionKind::Table))
        .collect()
}

fn fields_of(catalog: &Catalog, collection: Option<&str>) -> Vec<Offer> {
    let Some(collection) = collection else {
        return Vec::new();
    };
    catalog
        .namespaces
        .iter()
        .flat_map(|ns| &ns.tables)
        .find(|table| table.name == collection)
        .map_or_default(|table| {
            table
                .columns
                .iter()
                .map(|column| {
                    Offer::name(
                        &column.name,
                        Some(&column.data_type),
                        CompletionKind::Column,
                    )
                })
                .collect()
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Root,
    Filter,
    FieldOps,
    Fields,
    Stage,
    Update,
    Group,
    Accumulator,
    UpdateItem,
    DeleteItem,
    IndexItem,
    Lookup,
    Other,
}

fn role(read: &Read) -> Role {
    roles(read, Role::Root, Role::Other, step, elements)
        .last()
        .copied()
        .unwrap_or(Role::Root)
}

fn step(role: Role, key: &str) -> Role {
    match (role, key) {
        (Role::Root, "filter" | "query" | "partialFilterExpression")
        | (Role::FieldOps, "$elemMatch")
        | (Role::Stage, "$match")
        | (Role::UpdateItem | Role::DeleteItem, "q")
        | (Role::IndexItem, "partialFilterExpression") => Role::Filter,
        (Role::Root, "projection" | "sort" | "fields")
        | (Role::Stage, "$project" | "$sort" | "$addFields" | "$set" | "$unset")
        | (Role::Update, _)
        | (Role::IndexItem, "key") => Role::Fields,
        (Role::Root, "update") | (Role::UpdateItem, "u") => Role::Update,
        (Role::Filter, key) if !key.starts_with('$') => Role::FieldOps,
        (Role::FieldOps, "$not") => Role::FieldOps,
        (Role::Stage, "$group") => Role::Group,
        (Role::Group, key) if key != "_id" => Role::Accumulator,
        (Role::Stage, "$lookup") => Role::Lookup,
        _ => Role::Other,
    }
}

fn elements(role: Role, key: &str) -> Role {
    match (role, key) {
        // A pipeline, also as an update.
        (Role::Root | Role::Lookup, "pipeline")
        | (Role::Root, "update")
        | (Role::UpdateItem, "u") => Role::Stage,
        (Role::Root, "updates") => Role::UpdateItem,
        (Role::Root, "deletes") => Role::DeleteItem,
        (Role::Root, "indexes") => Role::IndexItem,
        (Role::Root, "documents") => Role::Fields,
        (Role::Filter, "$and" | "$or" | "$nor") => Role::Filter,
        _ => Role::Other,
    }
}

#[cfg(test)]
mod tests;
