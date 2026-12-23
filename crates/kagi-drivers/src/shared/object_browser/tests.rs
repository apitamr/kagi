use std::cell::{Cell, RefCell};

use super::*;

/// A bucket in memory, listing as S3 does, counting what it was asked.
struct Fake {
    keys: RefCell<Vec<(&'static str, u64)>>,
    reads: RefCell<Vec<String>>,
    lists: Cell<usize>,
    /// Keys whose delete is refused, or (`kept`) answered but not done.
    refused: Vec<&'static str>,
    kept: bool,
}

impl Fake {
    fn new(keys: &[(&'static str, u64)]) -> Self {
        Self {
            keys: RefCell::new(keys.to_vec()),
            reads: RefCell::new(Vec::new()),
            lists: Cell::new(0),
            refused: Vec::new(),
            kept: false,
        }
    }

    fn keys(&self) -> Vec<&'static str> {
        self.keys.borrow().iter().map(|(key, _)| *key).collect()
    }
}

impl Lister for Fake {
    fn list(&self, prefix: &str, delimiter: bool, cap: usize) -> Result<Listing> {
        self.lists.set(self.lists.get() + 1);
        let mut listing = Listing::default();
        let keys = self.keys.borrow();
        for (key, size) in keys.iter().filter(|(key, _)| key.starts_with(prefix)) {
            let rest = &key[prefix.len()..];
            match rest.find('/').filter(|_| delimiter) {
                Some(at) => {
                    let folder = format!("{prefix}{}", &rest[..=at]);
                    if !listing.folders.contains(&folder) {
                        listing.folders.push(folder);
                    }
                }
                None => listing.objects.push(Object {
                    key: (*key).to_owned(),
                    size: *size,
                    modified: "2026-10-23T03:45:00.000Z".into(),
                }),
            }
        }
        if listing.folders.len() + listing.objects.len() > cap {
            listing.capped = true;
            listing
                .objects
                .truncate(cap.saturating_sub(listing.folders.len()));
        }
        Ok(listing)
    }

    fn object(&self, key: &str, limit: u64) -> Result<(Vec<u8>, Option<String>)> {
        self.reads.borrow_mut().push(key.to_owned());
        let bytes = format!("bytes of {key}").into_bytes();
        Ok((
            bytes.into_iter().take(limit as usize).collect(),
            Some("text/plain".into()),
        ))
    }

    fn delete(&self, keys: &[String]) -> Result<()> {
        if let Some(refused) = keys.iter().find(|key| self.refused.contains(&key.as_str())) {
            return Err(Error::Query(format!(
                "{refused} wasn't deleted: Access Denied"
            )));
        }
        if !self.kept {
            self.keys
                .borrow_mut()
                .retain(|(own, _)| !keys.iter().any(|key| key == own));
        }
        Ok(())
    }
}

fn browse(lister: &dyn Lister, request: &BrowseRequest) -> Result<ResultSet> {
    super::browse(lister, request, &mut None, 0)
}

fn count(lister: &dyn Lister, request: &BrowseRequest) -> Result<u64> {
    super::count(lister, request, &mut None, 0)
}

fn request(filters: Vec<Vec<(&str, Filter)>>) -> BrowseRequest {
    BrowseRequest {
        namespace: Some("photos".into()),
        table: table_named("objects"),
        sort: Vec::new(),
        filters: filters
            .into_iter()
            .map(|group| {
                group
                    .into_iter()
                    .map(|(column, filter)| (column.to_owned(), filter))
                    .collect()
            })
            .collect(),
        offset: 0,
        limit: 100,
    }
}

fn eq(value: &str) -> Filter {
    Filter::Compare(CompareOp::Eq, value.into())
}

fn column(result: &ResultSet, name: &str) -> Vec<Value> {
    let at = result.columns.iter().position(|c| c.name == name).unwrap();
    result.rows.iter().map(|row| row[at].clone()).collect()
}

fn texts(values: &[&str]) -> Vec<Value> {
    values.iter().map(|v| Value::Text((*v).into())).collect()
}

const BUCKET: [(&str, u64); 6] = [
    ("2026/", 0),
    ("2026/cat.png", 21),
    ("2026/trips/rome.jpg", 4096),
    ("README.md", 12),
    ("big.bin", CONTENT_CAP + 1),
    ("Notes/a.txt", 3),
];

#[test]
fn the_top_lists_folders_first_then_files() {
    let fake = Fake::new(&BUCKET);
    let result = browse(&fake, &request(Vec::new())).unwrap();
    assert_eq!(
        column(&result, "name"),
        texts(&["2026/", "Notes/", "README.md", "big.bin"])
    );
    assert_eq!(
        column(&result, "kind"),
        texts(&["folder", "folder", "file", "file"])
    );
    assert_eq!(column(&result, "size")[0], Value::Null);
    assert_eq!(column(&result, "size")[2], Value::Int(12));
    assert_eq!(
        column(&result, "type")[2],
        Value::Text("text/markdown".into())
    );
    assert_eq!(column(&result, "type")[3], Value::Null);
    assert_eq!(column(&result, "folder"), texts(&["", "", "", ""]));
    assert!(column(&result, "content").iter().all(|v| *v == Value::Null));
    assert!(!result.truncated);
    assert_eq!(result.scan_cap, None);
    assert!(fake.reads.borrow().is_empty(), "a listing reads no content");
}

#[test]
fn a_folder_lists_what_is_in_it_and_its_path_opens_it() {
    let fake = Fake::new(&BUCKET);
    let result = browse(&fake, &request(vec![vec![("folder", eq("2026/"))]])).unwrap();
    // The console's marker for 2026/ itself is left out.
    assert_eq!(column(&result, "name"), texts(&["trips/", "cat.png"]));
    assert_eq!(
        column(&result, "path"),
        texts(&["2026/trips/", "2026/cat.png"])
    );
    assert_eq!(column(&result, "folder"), texts(&["2026/", "2026/"]));

    let link = kagi_core::follow_key(
        &structure_named("objects").foreign_keys,
        "photos",
        &result
            .columns
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>(),
        &result.rows[0],
        6,
        |_, _| Vec::new(),
    )
    .unwrap();
    assert_eq!(link.table, "objects");
    assert_eq!(link.filters, [("folder".to_owned(), eq("2026/trips/"))]);
}

#[test]
fn a_file_s_path_opens_it_with_its_content() {
    let fake = Fake::new(&BUCKET);
    let result = browse(&fake, &request(vec![vec![("folder", eq("2026/cat.png"))]])).unwrap();
    assert_eq!(column(&result, "name"), texts(&["cat.png"]));
    assert_eq!(
        column(&result, "content"),
        [Value::Bytes(b"bytes of 2026/cat.png".to_vec())]
    );
    assert_eq!(column(&result, "type"), texts(&["text/plain"]), "as sent");

    /*
     * Replaced since it was listed (its bytes aren't the listed 12): no
     * preview.
     */
    let result = browse(&fake, &request(vec![vec![("folder", eq("README.md"))]])).unwrap();
    assert_eq!(column(&result, "content"), [Value::Null]);

    let result = browse(&fake, &request(vec![vec![("folder", eq("big.bin"))]])).unwrap();
    assert_eq!(column(&result, "content"), [Value::Null]);
    assert_eq!(*fake.reads.borrow(), ["2026/cat.png", "README.md"]);

    let result = browse(&fake, &request(vec![vec![("folder", eq("2026/ca"))]])).unwrap();
    assert_eq!(result.rows, Vec::<Vec<Value>>::new());
}

#[test]
fn a_path_prefix_lists_files_at_any_depth() {
    let fake = Fake::new(&BUCKET);
    let under = |prefix: &str| {
        let result = browse(
            &fake,
            &request(vec![vec![("path", Filter::StartsWith(prefix.into()))]]),
        )
        .unwrap();
        column(&result, "path")
    };
    assert_eq!(
        under("2026/"),
        texts(&["2026/cat.png", "2026/trips/rome.jpg"]),
        "no folders, nor the marker"
    );
    assert_eq!(under("notes/"), texts(&[]), "keys are case-sensitive");
    assert_eq!(under("Notes/"), texts(&["Notes/a.txt"]));
}

#[test]
fn other_filters_sorts_and_groups_apply_to_the_listing() {
    let fake = Fake::new(&BUCKET);
    let names = |request: &BrowseRequest| column(&browse(&fake, request).unwrap(), "name");

    let contains = request(vec![vec![("name", Filter::Contains("READ".into()))]]);
    assert_eq!(names(&contains), texts(&["README.md"]), "ignoring case");

    let big = request(vec![vec![
        ("folder", eq("2026/")),
        ("size", Filter::Compare(CompareOp::Gt, "10".into())),
    ]]);
    assert_eq!(names(&big), texts(&["cat.png"]), "folders have no size");

    let either = request(vec![
        vec![("kind", eq("folder"))],
        vec![("folder", eq("2026/"))],
        vec![("name", Filter::StartsWith("2026".into()))],
    ]);
    assert_eq!(
        names(&either),
        texts(&["2026/", "trips/", "Notes/", "cat.png"])
    );
    assert_eq!(count(&fake, &either).unwrap(), 4);

    let mut by_size = request(Vec::new());
    by_size.sort = vec![("size".into(), Direction::Descending)];
    assert_eq!(
        names(&by_size),
        texts(&["big.bin", "README.md", "2026/", "Notes/"]),
        "NULL sizes last, descending"
    );

    let mut paged = request(Vec::new());
    paged.offset = 1;
    paged.limit = 2;
    let page = browse(&fake, &paged).unwrap();
    assert_eq!(column(&page, "name"), texts(&["Notes/", "README.md"]));
    assert!(page.truncated);

    let unknown = request(vec![vec![("owner", eq("me"))]]);
    assert!(browse(&fake, &unknown).is_err());
    let mut unknown_sort = request(Vec::new());
    unknown_sort.sort = vec![("owner".into(), Direction::Ascending)];
    assert!(browse(&fake, &unknown_sort).is_err());
}

#[test]
fn a_listing_past_the_cap_says_so() {
    let keys: Vec<(&'static str, u64)> = (0..=LIST_CAP)
        .map(|n| (&*Box::leak(format!("k{n:05}").into_boxed_str()), 1))
        .collect();
    let fake = Fake::new(&keys);
    let result = browse(&fake, &request(Vec::new())).unwrap();
    assert_eq!(result.scan_cap, Some(LIST_CAP as u64));
    assert_eq!(count(&fake, &request(Vec::new())).unwrap(), LIST_CAP as u64);
}

#[test]
fn names_unicode_and_odd_keys() {
    let fake = Fake::new(&[("été/ñ.TXT", 1), ("a..b", 1), ("dir.v2/x", 1)]);
    let result = browse(&fake, &request(Vec::new())).unwrap();
    assert_eq!(column(&result, "name"), texts(&["dir.v2/", "été/", "a..b"]));
    assert_eq!(guessed_type("été/ñ.TXT"), Some("text/plain"));
    assert_eq!(guessed_type("dir.v2/x"), None);
    assert_eq!(guessed_type("noext"), None);
}

#[test]
fn values_pass_filters_as_their_kind() {
    assert!(passes(&Value::Null, &Filter::IsNull));
    assert!(passes(&Value::Null, &Filter::NotContains("x".into())));
    assert!(!passes(&Value::Null, &eq("")));
    assert!(passes(
        &Value::Int(10),
        &Filter::Between("1".into(), "10".into())
    ));
    assert!(!passes(
        &Value::Int(10),
        &Filter::Compare(CompareOp::Lt, "x".into())
    ));
    assert!(passes(&Value::Int(2048), &Filter::StartsWith("20".into())));
    assert!(passes(&Value::Bytes(vec![1]), &Filter::NotNull));
    assert!(!passes(
        &Value::Bytes(vec![1]),
        &Filter::Contains("1".into())
    ));
    assert!(passes(
        &Value::Text("2026-10-23T03:45:00.000Z".into()),
        &Filter::Compare(CompareOp::Ge, "2026-10-01".into())
    ));
}

fn deletes(paths: &[&str]) -> Vec<RowChange> {
    paths
        .iter()
        .map(|path| RowChange::Delete {
            key: vec![kagi_core::ColumnValue {
                column: "path".into(),
                data_type: "text".into(),
                value: Some((*path).into()),
                binary: false,
            }],
        })
        .collect()
}

#[test]
fn a_file_s_delete_is_its_object_and_a_folder_s_all_under_it() {
    let fake = Fake::new(&BUCKET);
    assert_eq!(
        apply(
            &fake,
            &deletes(&["README.md", "2026/"]),
            &AtomicBool::new(false)
        )
        .unwrap(),
        2
    );
    assert_eq!(
        fake.keys(),
        ["big.bin", "Notes/a.txt"],
        "the marker went too"
    );

    let many: Vec<(&'static str, u64)> = (0..2500)
        .map(|n| (&*Box::leak(format!("logs/{n:04}.txt").into_boxed_str()), 1))
        .collect();
    let fake = Fake::new(&many);
    apply(&fake, &deletes(&["logs/"]), &AtomicBool::new(false)).unwrap();
    assert_eq!(fake.keys(), Vec::<&str>::new());
}

#[test]
fn deletes_stop_at_a_refusal_and_say_how_far_they_got() {
    let fake = Fake {
        refused: vec!["Notes/a.txt"],
        ..Fake::new(&BUCKET)
    };
    let error = apply(
        &fake,
        &deletes(&["README.md", "Notes/", "big.bin"]),
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Notes/a.txt wasn't deleted: Access Denied (2 objects were deleted before it)",
        "the files first, in one batch"
    );
    assert_eq!(
        fake.keys(),
        [
            "2026/",
            "2026/cat.png",
            "2026/trips/rome.jpg",
            "Notes/a.txt"
        ]
    );

    let kept = Fake {
        kept: true,
        ..Fake::new(&BUCKET)
    };
    assert!(
        apply(&kept, &deletes(&["2026/"]), &AtomicBool::new(false)).is_err(),
        "no endless loop"
    );

    let insert = RowChange::Insert { values: Vec::new() };
    assert!(apply(&Fake::new(&BUCKET), &[insert], &AtomicBool::new(false)).is_err());
}

#[test]
fn a_page_and_its_count_share_one_listing() {
    let fake = Fake::new(&BUCKET);
    let top = request(Vec::new());
    let mut recent = None;
    super::browse(&fake, &top, &mut recent, 0).unwrap();
    assert_eq!(super::count(&fake, &top, &mut recent, 0).unwrap(), 4);
    assert_eq!(fake.lists.get(), 1, "the count took the page's listing");
    super::count(&fake, &top, &mut recent, 0).unwrap();
    assert_eq!(fake.lists.get(), 2, "once: another count lists again");

    super::browse(&fake, &top, &mut recent, 0).unwrap();
    super::count(&fake, &top, &mut recent, 1).unwrap();
    assert_eq!(fake.lists.get(), 4);
    let folder = request(vec![vec![("folder", eq("2026/"))]]);
    super::browse(&fake, &top, &mut recent, 1).unwrap();
    super::count(&fake, &folder, &mut recent, 1).unwrap();
    assert_eq!(fake.lists.get(), 6);

    let file = request(vec![vec![("folder", eq("2026/cat.png"))]]);
    super::count(&fake, &file, &mut recent, 1).unwrap();
    let page = super::browse(&fake, &file, &mut recent, 1).unwrap();
    assert_eq!(fake.lists.get(), 8);
    assert_eq!(
        column(&page, "content"),
        [Value::Bytes(b"bytes of 2026/cat.png".to_vec())]
    );
}

#[test]
fn a_kept_listing_goes_stale_and_never_holds_bytes() {
    let fake = Fake::new(&BUCKET);
    let top = request(Vec::new());
    let mut recent = None;
    super::browse(&fake, &top, &mut recent, 0).unwrap();
    // Listed six seconds ago: too old to share.
    if let Some(kept) = recent.as_mut() {
        kept.at -= RECENT_FOR + std::time::Duration::from_secs(1);
    }
    super::count(&fake, &top, &mut recent, 0).unwrap();
    assert_eq!(fake.lists.get(), 2);

    super::browse(&fake, &top, &mut recent, 0).unwrap();
    let other = BrowseRequest {
        namespace: Some("other".into()),
        ..request(Vec::new())
    };
    super::count(&fake, &other, &mut recent, 0).unwrap();
    assert_eq!(fake.lists.get(), 4);

    let file = request(vec![vec![("folder", eq("2026/cat.png"))]]);
    super::browse(&fake, &file, &mut recent, 0).unwrap();
    assert!(
        recent
            .as_ref()
            .is_some_and(|kept| kept.entries.iter().all(|e| e.content.is_none()))
    );

    super::count(&fake, &top, &mut recent, 0).unwrap();
    let mut sorted = request(Vec::new());
    sorted.sort = vec![("owner".into(), Direction::Ascending)];
    assert!(super::browse(&fake, &sorted, &mut recent, 0).is_err());
}

/**
 * A bucket that sets `stop` once its first batch is deleted, as Stop
 * pressed during a long delete.
 */
struct StopsAfterOne<'a> {
    fake: Fake,
    stop: &'a AtomicBool,
}

impl Lister for StopsAfterOne<'_> {
    fn list(&self, prefix: &str, delimiter: bool, cap: usize) -> Result<Listing> {
        self.fake.list(prefix, delimiter, cap)
    }

    fn object(&self, key: &str, limit: u64) -> Result<(Vec<u8>, Option<String>)> {
        self.fake.object(key, limit)
    }

    fn delete(&self, keys: &[String]) -> Result<()> {
        self.fake.delete(keys)?;
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
}

#[test]
fn stop_ends_a_folder_delete_between_pages() {
    let many: Vec<(&'static str, u64)> = (0..2500)
        .map(|n| (&*Box::leak(format!("logs/{n:04}.txt").into_boxed_str()), 1))
        .collect();
    let stop = AtomicBool::new(false);
    let bucket = StopsAfterOne {
        fake: Fake::new(&many),
        stop: &stop,
    };
    let stopped = apply(&bucket, &deletes(&["logs/"]), &stop);
    assert!(matches!(stopped, Err(Error::Cancelled)), "{stopped:?}");
    assert_eq!(bucket.fake.keys().len(), 2500 - PAGE, "one page went");

    let fake = Fake::new(&BUCKET);
    let before = fake.keys().len();
    let stopped = apply(&fake, &deletes(&["README.md"]), &AtomicBool::new(true));
    assert!(matches!(stopped, Err(Error::Cancelled)));
    assert_eq!(fake.keys().len(), before, "nothing sent once stopped");
}
