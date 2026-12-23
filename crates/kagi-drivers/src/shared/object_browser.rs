/*!
 * The object browser: a table of an object store's files, one folder a page;
 * S3's buckets and NATS's object stores list through it, each behind a [`Lister`].
 *
 * `folder = a/b/` lists that folder (a file's key lists that file with its
 * `content`), `path` starting with a prefix lists every object under it; other
 * filters and sorting are applied here to what was listed, up to [`LIST_CAP`].
 * Rows are only deleted; a store has no transactions, so a failure stops and
 * says what was deleted.
 */

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering as Atomic},
    time::{Duration, Instant},
};

use kagi_core::{
    BrowseRequest, Column, ColumnDef, CompareOp, Direction, Error, Filter, ForeignKeyDef,
    ONLY_DELETED, Result, ResultSet, RowChange, TableDef, TableKind, TableStructure, Value,
    deleted_path, key_folder, key_name,
};

use crate::shared::filter::{number_passes, text_passes};

#[cfg(feature = "s3")]
/// The object browser's table name.
pub(crate) const TABLE: &str = "objects";
/// Most entries one listing reads.
pub(crate) const LIST_CAP: usize = 10_000;
/// How long a listing is kept for its page's count; another client's changes show that much later.
const RECENT_FOR: Duration = Duration::from_secs(5);
/// Keys a folder's delete lists at a time.
const PAGE: usize = 1000;
/// Largest object whose bytes are read to show: what the value panel shows.
pub(crate) const CONTENT_CAP: u64 = kagi_core::PREVIEW_CAP;

/// Name, SQL-ish type (for the filter bar's operators) and whether it may be NULL.
const COLUMNS: [(&str, &str, bool); 8] = [
    ("name", "text", false),
    ("kind", "text", false),
    ("size", "bigint", true),
    ("modified", "timestamp", true),
    ("type", "text", true),
    ("content", "bytea", true),
    ("path", "text", false),
    ("folder", "text", false),
];

/// What a browse lists from S3.
pub(crate) trait Lister {
    /// What is under `prefix`, the folders right under it too with `delimiter`, at most `cap` entries.
    fn list(&self, prefix: &str, delimiter: bool, cap: usize) -> Result<Listing>;
    /// Object `key`'s first `limit` bytes, and the type the store gives.
    fn object(&self, key: &str, limit: u64) -> Result<(Vec<u8>, Option<String>)>;
    /// Deletes the objects `keys`.
    fn delete(&self, keys: &[String]) -> Result<()>;
}

/// One object a listing found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Object {
    pub key: String,
    pub size: u64,
    /// As S3 writes it: `2026-10-23T03:45:00.000Z`.
    pub modified: String,
}

/// What a listing found under a prefix.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Listing {
    /// The folders right under the prefix (`a/b/`), with a delimiter.
    pub folders: Vec<String>,
    pub objects: Vec<Object>,
    /// Whether it stopped at the cap with more left.
    pub capped: bool,
}

#[cfg(feature = "s3")]
/// The `objects` table as the catalog lists it, keyed by `path`.
pub(crate) fn table() -> TableDef {
    table_named(TABLE)
}

/// A store's table named `name`, keyed by `path`.
pub(crate) fn table_named(name: &str) -> TableDef {
    TableDef {
        name: name.into(),
        kind: TableKind::Table,
        columns: COLUMNS
            .iter()
            .map(|(name, data_type, nullable)| ColumnDef {
                name: (*name).into(),
                data_type: (*data_type).into(),
                nullable: *nullable,
                primary_key: *name == "path",
            })
            .collect(),
        publish: None,
        caution: None,
    }
}

#[cfg(feature = "s3")]
/// Its structure: `path` links to `folder`, so a folder's path opens it.
pub(crate) fn structure() -> TableStructure {
    structure_named(TABLE)
}

/// [`structure`] of the table named `name`.
pub(crate) fn structure_named(name: &str) -> TableStructure {
    TableStructure::virtual_table(
        table_named(name),
        vec![ForeignKeyDef::link("open", "path", name, "folder")],
    )
}

#[derive(Debug, Clone, PartialEq)]
enum Place {
    Folder(String),
    File(Object),
}

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    place: Place,
    content: Option<Vec<u8>>,
    /// The type S3 sent with the content, over the guessed one.
    sent_type: Option<String>,
}

impl Entry {
    fn new(place: Place) -> Self {
        Self {
            place,
            content: None,
            sent_type: None,
        }
    }

    /// Its whole key, a folder's ending in `/`.
    fn path(&self) -> &str {
        match &self.place {
            Place::Folder(path) => path,
            Place::File(object) => &object.key,
        }
    }

    fn object(&self) -> Option<&Object> {
        match &self.place {
            Place::Folder(_) => None,
            Place::File(object) => Some(object),
        }
    }

    fn value(&self, name: &str) -> Value {
        let text = |text: &str| Value::Text(text.to_owned());
        match (name, self.object()) {
            ("name", _) => text(key_name(self.path())),
            ("kind", None) => text("folder"),
            ("kind", Some(_)) => text("file"),
            ("size", Some(object)) => Value::Int(i64::try_from(object.size).unwrap_or(i64::MAX)),
            ("modified", Some(object)) => text(&object.modified),
            ("type", Some(object)) => self
                .sent_type
                .as_deref()
                .or_else(|| guessed_type(&object.key))
                .map_or(Value::Null, text),
            ("path", _) => text(self.path()),
            ("folder", _) => text(key_folder(self.path())),
            ("content", Some(_)) => self.content.clone().map_or(Value::Null, Value::Bytes),
            _ => Value::Null,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Plan {
    /// A folder's folders and objects (`""`: the bucket's top).
    Folder(String),
    /// One object, its content read.
    File(String),
    /// Every object under a prefix, at any depth.
    Under(String),
}

/// What `group` lists and its filters left to check; a file's key as its folder picks the file, which is in another.
fn plan(group: &[(String, Filter)]) -> (Plan, Vec<&(String, Filter)>) {
    let folder = group
        .iter()
        .enumerate()
        .find_map(|(at, (column, filter))| match filter {
            Filter::Compare(CompareOp::Eq, value) if column == "folder" => Some((at, value)),
            _ => None,
        });
    match folder {
        Some((_, folder)) if folder.is_empty() || folder.ends_with('/') => {
            (Plan::Folder(folder.clone()), group.iter().collect())
        }
        Some((picked, key)) => {
            let rest = group
                .iter()
                .enumerate()
                .filter(|(at, _)| *at != picked)
                .map(|(_, filter)| filter)
                .collect();
            (Plan::File(key.clone()), rest)
        }
        None => {
            let prefix = group.iter().find_map(|(column, filter)| match filter {
                Filter::StartsWith(prefix) | Filter::Compare(CompareOp::Eq, prefix)
                    if column == "path" =>
                {
                    Some(Plan::Under(prefix.clone()))
                }
                _ => None,
            });
            (
                prefix.unwrap_or(Plan::Folder(String::new())),
                group.iter().collect(),
            )
        }
    }
}

fn listed(lister: &dyn Lister, plan: &Plan, content: bool) -> Result<(Vec<Entry>, bool)> {
    let files = |objects: Vec<Object>| objects.into_iter().map(|o| Entry::new(Place::File(o)));
    match plan {
        Plan::Folder(prefix) => {
            let mut listing = lister.list(prefix, true, LIST_CAP)?;
            // A console's empty marker object for the folder itself.
            listing.objects.retain(|object| object.key != *prefix);
            let folders = listing
                .folders
                .into_iter()
                .map(Place::Folder)
                .map(Entry::new);
            Ok((
                folders.chain(files(listing.objects)).collect(),
                listing.capped,
            ))
        }
        Plan::Under(prefix) => {
            let mut listing = lister.list(prefix, false, LIST_CAP)?;
            listing.objects.retain(|object| !object.key.ends_with('/'));
            Ok((files(listing.objects).collect(), listing.capped))
        }
        Plan::File(key) => {
            // Its own key as the prefix lists it first, before longer keys.
            let listing = lister.list(key, true, 1)?;
            let Some(object) = listing
                .objects
                .into_iter()
                .find(|object| object.key == *key)
            else {
                return Ok((Vec::new(), false));
            };
            let size = object.size;
            let mut entry = Entry::new(Place::File(object));
            if content && size == 0 {
                // A range of nothing is refused; there is nothing to read.
                entry.content = Some(Vec::new());
            } else if content && size <= CONTENT_CAP {
                let (bytes, sent_type) = lister.object(key, CONTENT_CAP)?;
                /*
                 * Replaced since it was listed (bigger, cut at the cap):
                 * listed as it was, no preview.
                 */
                if bytes.len() as u64 == size {
                    entry.content = Some(bytes);
                }
                entry.sent_type = sent_type.filter(|kind| !kind.is_empty());
            }
            Ok((vec![entry], false))
        }
    }
}

fn matching(
    lister: &dyn Lister,
    request: &BrowseRequest,
    content: bool,
) -> Result<(Vec<Entry>, bool)> {
    let no_filters = [Vec::new()];
    let groups = if request.filters.is_empty() {
        &no_filters[..]
    } else {
        &request.filters[..]
    };
    // Groups that list the same place list it once.
    let mut listings: HashMap<Plan, (Vec<Entry>, bool)> = HashMap::new();
    let mut found = BTreeMap::new();
    for group in groups {
        let (plan, checks) = plan(group);
        if !listings.contains_key(&plan) {
            let listing = listed(lister, &plan, content)?;
            listings.insert(plan.clone(), listing);
        }
        let Some((entries, _)) = listings.get(&plan) else {
            continue;
        };
        for entry in entries {
            if checks
                .iter()
                .all(|(column, filter)| passes(&entry.value(column), filter))
            {
                found
                    .entry(entry.path().to_owned())
                    .or_insert_with(|| entry.clone());
            }
        }
    }
    let capped = listings.values().any(|(_, capped)| *capped);
    Ok((found.into_values().collect(), capped))
}

/// What a browse or a count listed, kept for the other of the pair to take instead of listing again.
pub(crate) struct Recent {
    namespace: Option<String>,
    table: String,
    filters: Vec<Vec<(String, Filter)>>,
    /// Whether a file's bytes were read (a browse's; a count's weren't).
    content: bool,
    /// The client's writes when it was listed: any since make it stale.
    writes: u64,
    at: Instant,
    entries: Vec<Entry>,
    capped: bool,
}

/// [`matching`], or what `recent` kept of the same request while fresh ([`RECENT_FOR`], no write since).
fn matching_once(
    lister: &dyn Lister,
    request: &BrowseRequest,
    content: bool,
    recent: &mut Option<Recent>,
    writes: u64,
) -> Result<(Vec<Entry>, bool)> {
    check_columns(request)?;
    if let Some(kept) = recent.take()
        && kept.namespace == request.namespace
        && kept.table == request.table.name
        && kept.filters == request.filters
        && (kept.content || !content)
        && kept.writes == writes
        && kept.at.elapsed() < RECENT_FOR
    {
        return Ok((kept.entries, kept.capped));
    }
    let (entries, capped) = matching(lister, request, content)?;
    /*
     * Kept without a file's bytes, which only its page shows: a count
     * needs none, and a page asking for them lists again.
     */
    let read_bytes = entries.iter().any(|entry| entry.content.is_some());
    let kept = entries
        .iter()
        .map(|entry| Entry {
            content: None,
            ..entry.clone()
        })
        .collect();
    *recent = Some(Recent {
        table: request.table.name.clone(),
        namespace: request.namespace.clone(),
        filters: request.filters.clone(),
        content: content && !read_bytes,
        writes,
        at: Instant::now(),
        entries: kept,
        capped,
    });
    Ok((entries, capped))
}

fn check_columns(request: &BrowseRequest) -> Result<()> {
    let named = request
        .filters
        .iter()
        .flatten()
        .map(|(column, _)| column)
        .chain(request.sort.iter().map(|(column, _)| column));
    for column in named {
        if !COLUMNS.iter().any(|(name, ..)| name == column) {
            return Err(Error::Query(format!(
                "{} has no column {column}",
                request.table.name
            )));
        }
    }
    Ok(())
}

/// One page of objects, its listing taken from `recent` when the count before it just made it.
pub(crate) fn browse(
    lister: &dyn Lister,
    request: &BrowseRequest,
    recent: &mut Option<Recent>,
    writes: u64,
) -> Result<ResultSet> {
    let (entries, capped) = matching_once(lister, request, true, recent, writes)?;
    let entries = sort(entries, &request.sort);
    let (entries, more) = crate::shared::filter::page(entries, request.offset, request.limit);
    let rows = entries
        .iter()
        .map(|entry| COLUMNS.iter().map(|(name, ..)| entry.value(name)).collect())
        .collect();
    Ok(ResultSet {
        hits_left_out: None,
        columns: COLUMNS
            .iter()
            .map(|(name, data_type, _)| Column {
                name: (*name).into(),
                data_type: Some((*data_type).into()),
            })
            .collect(),
        rows,
        truncated: more,
        rows_affected: None,
        scan_cap: capped.then_some(LIST_CAP as u64),
        documents: None,
    })
}

/// How many entries pass the filters, as [`browse`] lists them.
pub(crate) fn count(
    lister: &dyn Lister,
    request: &BrowseRequest,
    recent: &mut Option<Recent>,
    writes: u64,
) -> Result<u64> {
    Ok(matching_once(lister, request, false, recent, writes)?
        .0
        .len() as u64)
}

/**
 * Deletes the objects `changes` name by `path`, files in batches then each folder's, until `stop` is set.
 *
 * # Errors
 * [`Error::Query`] for a change that isn't a delete, [`Error::Cancelled`] when stopped, else the failure saying how many went before it.
 */
pub(crate) fn apply(lister: &dyn Lister, changes: &[RowChange], stop: &AtomicBool) -> Result<u64> {
    let paths = changes
        .iter()
        .map(|change| deleted_path(change).ok_or_else(|| Error::Query(ONLY_DELETED.into())))
        .collect::<Result<Vec<&str>>>()?;
    let (folders, files): (Vec<&str>, Vec<&str>) =
        paths.into_iter().partition(|path| path.ends_with('/'));
    let mut objects = 0;
    for batch in files.chunks(PAGE) {
        let keys: Vec<String> = batch.iter().map(|path| (*path).to_owned()).collect();
        stopped(stop)?;
        lister
            .delete(&keys)
            .map_err(|error| progress(error, objects))?;
        objects += keys.len();
    }
    for folder in folders {
        delete_folder(lister, folder, stop, &mut objects)
            .map_err(|error| progress(error, objects))?;
    }
    Ok(changes.len() as u64)
}

fn progress(error: Error, objects: usize) -> Error {
    if objects == 0 {
        return error;
    }
    let noun = if objects == 1 {
        "object was"
    } else {
        "objects were"
    };
    let said = |message: String| format!("{message} ({objects} {noun} deleted before it)");
    match error {
        Error::Query(message) => Error::Query(said(message)),
        Error::Connection(message) => Error::Connection(said(message)),
        Error::Lost(message) => Error::Lost(said(message)),
        other => other,
    }
}

fn stopped(stop: &AtomicBool) -> Result<()> {
    if stop.load(Atomic::Relaxed) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

fn delete_folder(
    lister: &dyn Lister,
    path: &str,
    stop: &AtomicBool,
    objects: &mut usize,
) -> Result<()> {
    /*
     * The page before: a key listed again after its delete was kept (a
     * locked object), and listing on would never end.
     */
    let mut last: HashSet<String> = HashSet::new();
    loop {
        stopped(stop)?;
        let keys: Vec<String> = lister
            .list(path, false, PAGE)?
            .objects
            .into_iter()
            .map(|object| object.key)
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        if let Some(kept) = keys.iter().find(|key| last.contains(*key)) {
            return Err(Error::Query(format!("{kept} was not deleted")));
        }
        lister.delete(&keys)?;
        *objects += keys.len();
        last = keys.into_iter().collect();
    }
}

/// Sorts by `keys`, then folders before files, then by path.
fn sort(entries: Vec<Entry>, keys: &[(String, Direction)]) -> Vec<Entry> {
    let directions: Vec<Direction> = keys.iter().map(|(_, direction)| *direction).collect();
    crate::shared::filter::sorted(
        entries,
        &directions,
        |entry| keys.iter().map(|(column, _)| entry.value(column)).collect(),
        crate::shared::filter::compare,
        |a, b| {
            a.object()
                .is_some()
                .cmp(&b.object().is_some())
                .then_with(|| a.path().cmp(b.path()))
        },
    )
}

/// NULL passes only `IS NULL` (and doesn't contain anything); content by whether there is any.
fn passes(value: &Value, filter: &Filter) -> bool {
    match value {
        Value::Null => matches!(filter, Filter::IsNull | Filter::NotContains(_)),
        Value::Int(number) => number_passes(Some(*number), filter),
        Value::Text(text) => text_passes(text, filter),
        _ => matches!(filter, Filter::NotNull),
    }
}

fn guessed_type(key: &str) -> Option<&'static str> {
    let extension = key.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" => "text/javascript",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "sql" => "application/sql",
        "parquet" => "application/vnd.apache.parquet",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "tar" => "application/x-tar",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
