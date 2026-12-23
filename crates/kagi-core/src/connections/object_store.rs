//! S3-compatible object storage: what a connection keeps besides its endpoint (its `host`).

use serde::{Deserialize, Serialize};

use crate::{CompareOp, Filter, ResultSet, RowChange, TlsMode, TlsOptions, Value, size_text};

/// How a connection signs and addresses requests; on Elasticsearch, kept only to sign for Amazon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectStore {
    /// The region requests are signed for (`us-east-1`; R2's `auto`).
    #[serde(default = "default_region")]
    pub region: String,
    /// Whether a bucket is a path on the endpoint (`host/bucket/key`) rather than a host of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub path_style: bool,
}

/// Amazon's first region, which `MinIO` takes too.
fn default_region() -> String {
    AMAZON_S3.region.to_owned()
}

/// Whether an `https://` endpoint's certificate is checked: unless the TLS mode is Require.
#[must_use]
pub fn checks_certificate(tls: &TlsOptions) -> bool {
    tls.mode != TlsMode::Require
}

/// Where a service's connection form starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreDefaults {
    /// The endpoint filled in; empty when it names the user's account.
    pub endpoint: &'static str,
    /// The endpoint box's placeholder.
    pub endpoint_placeholder: &'static str,
    /// The region filled in.
    pub region: &'static str,
    /// Whether path-style starts on.
    pub path_style: bool,
}

/// Where the form for database type `name` starts; anything unknown as Amazon S3.
#[must_use]
pub fn store_defaults(name: Option<&str>) -> StoreDefaults {
    match name {
        Some("Cloudflare R2") => StoreDefaults {
            endpoint: "",
            endpoint_placeholder: "https://<account id>.r2.cloudflarestorage.com",
            region: "auto",
            path_style: true,
        },
        Some("MinIO") => StoreDefaults {
            endpoint: "http://localhost:9000",
            endpoint_placeholder: "e.g. http://localhost:9000",
            region: "us-east-1",
            path_style: true,
        },
        _ => AMAZON_S3,
    }
}

/// Where Amazon S3's form starts, and any other service's.
pub const AMAZON_S3: StoreDefaults = StoreDefaults {
    endpoint: "https://s3.us-east-1.amazonaws.com",
    endpoint_placeholder: "e.g. https://s3.us-east-1.amazonaws.com",
    region: "us-east-1",
    path_style: false,
};

/// The host of `endpoint` (an IPv6 address in its brackets), when it is a bare `http(s)` URL.
#[must_use]
pub fn endpoint_host(endpoint: &str) -> Option<&str> {
    authority(endpoint).map(|(host, _)| host)
}

/**
 * The host and port an SSH tunnel forwards to: the endpoint's port, else its scheme's; IPv6 bare.
 *
 * # Errors
 * What is wrong with the endpoint, as [`endpoint_error`] says it.
 */
pub fn endpoint_address(endpoint: &str) -> Result<(String, u16), &'static str> {
    let endpoint = endpoint.trim();
    let (host, port) = authority(endpoint).ok_or_else(|| {
        endpoint_error(endpoint).unwrap_or("Use an http:// or https:// URL with no path")
    })?;
    let scheme_port = if endpoint.starts_with("https://") {
        443
    } else {
        80
    };
    let bare = host
        .strip_prefix('[')
        .and_then(|v6| v6.strip_suffix(']'))
        .unwrap_or(host);
    Ok((bare.to_owned(), port.unwrap_or(scheme_port)))
}

fn authority(endpoint: &str) -> Option<(&str, Option<u16>)> {
    let rest = endpoint
        .strip_prefix("https://")
        .or_else(|| endpoint.strip_prefix("http://"))?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.contains(['/', '?', '#', '@']) || authority.contains(char::is_whitespace) {
        return None;
    }
    let (host, port) = match authority.strip_prefix('[') {
        // An IPv6 address, its port after the bracket.
        Some(v6) => {
            let (address, after) = v6.split_once(']')?;
            if address.is_empty() {
                return None;
            }
            let port = match after {
                "" => None,
                after => Some(after.strip_prefix(':')?),
            };
            (&authority[..address.len() + 2], port)
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    if host.is_empty() {
        return None;
    }
    let port = match port {
        None => None,
        Some(port) => match port.parse::<u16>() {
            Ok(port @ 1..) => Some(port),
            _ => return None,
        },
    };
    Some((host, port))
}

/// What is wrong with `endpoint` as typed (trimmed), if anything.
#[must_use]
pub fn endpoint_error(endpoint: &str) -> Option<&'static str> {
    if endpoint.is_empty() {
        Some("Enter the endpoint")
    } else if endpoint_host(endpoint).is_none() {
        Some("Use an http:// or https:// URL with no path, e.g. https://s3.amazonaws.com")
    } else {
        None
    }
}

/// The folder `key` is in: up to its last `/` (`a/` for `a/b/`), empty at the bucket's top.
#[must_use]
pub fn key_folder(key: &str) -> &str {
    &key[..key.len() - key_name(key).len()]
}

/// `key`'s last part, a folder's with its `/` (`c.txt`, `b/`).
#[must_use]
pub fn key_name(key: &str) -> &str {
    let trimmed = key.strip_suffix('/').unwrap_or(key);
    let start = trimmed.rfind('/').map_or(0, |at| at + 1);
    &key[start..]
}

/**
 * The key of a new folder `name` in `folder` (`a/` and `b` make `a/b/`).
 *
 * # Errors
 * What is wrong with the name, to show under its box.
 */
pub fn new_folder_key(folder: &str, name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Type the folder's name".into());
    }
    if name.contains('/') {
        return Err("A name has no / in it".into());
    }
    if name == "." || name == ".." {
        return Err(format!("{name} can't be a folder's name"));
    }
    Ok(format!("{folder}{name}/"))
}

/// The `path` (an object's key) a delete of an `objects` row names; `None` for another change.
#[must_use]
pub fn deleted_path(change: &RowChange) -> Option<&str> {
    match change {
        RowChange::Delete { key } => key
            .iter()
            .find(|value| value.column == "path")?
            .value
            .as_deref(),
        _ => None,
    }
}

/// The folders (paths ending in `/`) among `changes`' deletes, which the user is asked about first.
pub fn deleted_folders(changes: &[RowChange]) -> impl Iterator<Item = &str> {
    changes
        .iter()
        .filter_map(deleted_path)
        .filter(|path| path.ends_with('/'))
}

/// The folder an `objects` table's filters show (`""` for the top); `None` when no one folder.
#[must_use]
pub fn folder_in_view(filters: &[Vec<(String, Filter)>]) -> Option<String> {
    let folder = |group: &[(String, Filter)]| -> Option<String> {
        if group.iter().any(|(column, _)| column == "path") {
            return None;
        }
        let named: Vec<&String> = group
            .iter()
            .filter_map(|(column, filter)| match filter {
                Filter::Compare(CompareOp::Eq, value) if column == "folder" => Some(value),
                _ => None,
            })
            .collect();
        match named.as_slice() {
            [] => Some(String::new()),
            [one] if one.is_empty() || one.ends_with('/') => Some((*one).clone()),
            _ => None,
        }
    };
    match filters {
        [] => Some(String::new()),
        [group] => folder(group),
        [first, rest @ ..] => {
            let first = folder(first)?;
            rest.iter()
                .all(|group| folder(group).as_ref() == Some(&first))
                .then_some(first)
        }
    }
}

/// The folder of [`folder_in_view`], or the one file a followed link shows; `None` otherwise.
#[must_use]
pub fn place_in_view(filters: &[Vec<(String, Filter)>]) -> Option<String> {
    if let Some(folder) = folder_in_view(filters) {
        return Some(folder);
    }
    match filters {
        [group] => match group.as_slice() {
            [(column, Filter::Compare(CompareOp::Eq, key))] if column == "folder" => {
                Some(key.clone())
            }
            _ => None,
        },
        _ => None,
    }
}

/// A path bar's parts for `place`: each one's name and the place it opens; none at the top.
#[must_use]
pub fn folder_crumbs(place: &str) -> Vec<(&str, &str)> {
    let mut crumbs = Vec::new();
    let mut end = 0;
    for name in place.split('/') {
        end = (end + name.len() + 1).min(place.len());
        if !name.is_empty()
            && let Some(prefix) = place.get(..end)
        {
            crumbs.push((name, prefix));
        }
    }
    crumbs
}

/// A bucket's tab title: `bucket`, or `bucket/a/b/` for a folder in it.
#[must_use]
pub fn place_title(bucket: &str, folder: Option<&str>) -> String {
    match folder.filter(|folder| !folder.is_empty()) {
        Some(folder) => format!("{bucket}/{folder}"),
        None => bucket.to_owned(),
    }
}

/// What a page of objects holds (`3 folders · 1 file · 7 B`); `None` without `kind` and `size`.
#[must_use]
pub fn listing_summary(result: &ResultSet) -> Option<String> {
    let column = |name: &str| result.columns.iter().position(|c| c.name == name);
    let (kind, size) = (column("kind")?, column("size")?);
    let (mut folders, mut files, mut bytes) = (0_usize, 0_usize, 0_u64);
    for row in &result.rows {
        match row.get(kind) {
            Some(Value::Text(kind)) if kind == "folder" => folders += 1,
            _ => {
                files += 1;
                if let Some(Value::Int(size)) = row.get(size) {
                    bytes += u64::try_from(*size).unwrap_or(0);
                }
            }
        }
    }
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut parts = Vec::new();
    if folders > 0 {
        parts.push(count(folders, "folder", "folders"));
    }
    if files > 0 || folders == 0 {
        parts.push(count(files, "file", "files"));
        parts.push(size_text(bytes));
    }
    Some(parts.join(" \u{b7} "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_s_crumbs_open_each_folder_above_it() {
        assert_eq!(folder_crumbs(""), Vec::<(&str, &str)>::new());
        assert_eq!(folder_crumbs("a/"), [("a", "a/")]);
        assert_eq!(
            folder_crumbs("photos/caf\u{e9} & co/"),
            [
                ("photos", "photos/"),
                ("caf\u{e9} & co", "photos/caf\u{e9} & co/")
            ]
        );
        assert_eq!(folder_crumbs("a//b/"), [("a", "a/"), ("b", "a//b/")]);
        assert_eq!(
            folder_crumbs("images/kagi.png"),
            [("images", "images/"), ("kagi.png", "images/kagi.png")],
            "a file ends the path"
        );
    }

    #[test]
    fn the_place_in_view_is_a_folder_or_the_one_file_shown() {
        let eq = |column: &str, value: &str| {
            (
                column.to_owned(),
                Filter::Compare(CompareOp::Eq, value.into()),
            )
        };
        assert_eq!(place_in_view(&[]).as_deref(), Some(""));
        assert_eq!(
            place_in_view(&[vec![eq("folder", "a/")]]).as_deref(),
            Some("a/")
        );
        assert_eq!(
            place_in_view(&[vec![eq("folder", "a/c.txt")]]).as_deref(),
            Some("a/c.txt")
        );
        assert_eq!(place_in_view(&[vec![eq("path", "a/c.txt")]]), None);
        assert_eq!(
            place_in_view(&[vec![eq("folder", "a/c.txt"), eq("name", "c.txt")]]),
            None,
            "a file filtered further is no place"
        );
    }

    #[test]
    fn a_tab_is_titled_by_its_bucket_and_folder() {
        assert_eq!(place_title("sandbox", Some("")), "sandbox");
        assert_eq!(place_title("sandbox", None), "sandbox");
        assert_eq!(
            place_title("sandbox", Some("2026/trips/")),
            "sandbox/2026/trips/"
        );
    }

    #[test]
    fn a_page_sums_up_as_folders_files_and_bytes() {
        use crate::Column;
        let result = |rows: Vec<(&str, Option<i64>)>| ResultSet {
            columns: ["name", "kind", "size"]
                .map(|name| Column {
                    name: name.into(),
                    data_type: None,
                })
                .into(),
            rows: rows
                .into_iter()
                .map(|(kind, size)| {
                    vec![
                        Value::Text("x".into()),
                        Value::Text(kind.into()),
                        size.map_or(Value::Null, Value::Int),
                    ]
                })
                .collect(),
            ..ResultSet::default()
        };
        assert_eq!(
            listing_summary(&result(vec![
                ("folder", None),
                ("folder", None),
                ("file", Some(7))
            ]))
            .unwrap(),
            "2 folders \u{b7} 1 file \u{b7} 7 B"
        );
        assert_eq!(
            listing_summary(&result(vec![("folder", None)])).unwrap(),
            "1 folder"
        );
        assert_eq!(
            listing_summary(&result(vec![])).unwrap(),
            "0 files \u{b7} 0 B"
        );
        assert_eq!(
            listing_summary(&result(vec![("file", Some(2048)), ("file", Some(1024))])).unwrap(),
            "2 files \u{b7} 3.0 KB"
        );
        assert!(
            listing_summary(&ResultSet::default()).is_none(),
            "not objects"
        );
    }

    #[test]
    fn an_endpoint_is_a_bare_http_url() {
        assert_eq!(endpoint_host("http://localhost:9000"), Some("localhost"));
        assert_eq!(
            endpoint_host("https://s3.us-east-1.amazonaws.com/"),
            Some("s3.us-east-1.amazonaws.com")
        );
        assert_eq!(endpoint_host("http://[::1]:9000"), Some("[::1]"));
        assert_eq!(endpoint_host("http://[::1]"), Some("[::1]"));
        for bad in [
            "",
            "localhost:9000",
            "ftp://host",
            "https://",
            "https://host/bucket",
            "https://host:0",
            "https://host:99999",
            "https://host:",
            "https://user@host",
            "https://host?x=1",
            "https://ho st",
            "http://[::1]x",
            "http://[]",
        ] {
            assert_eq!(endpoint_host(bad), None, "{bad}");
        }
        assert_eq!(endpoint_error(""), Some("Enter the endpoint"));
        assert!(endpoint_error("localhost").is_some());
        assert_eq!(endpoint_error("http://localhost:9000"), None);
    }

    #[test]
    fn each_service_starts_where_it_is() {
        let r2 = store_defaults(Some("Cloudflare R2"));
        assert_eq!((r2.endpoint, r2.region, r2.path_style), ("", "auto", true));
        let minio = store_defaults(Some("MinIO"));
        assert_eq!(minio.endpoint, "http://localhost:9000");
        assert!(minio.path_style);
        assert_eq!(store_defaults(None), store_defaults(Some("Amazon S3")));
        assert_eq!(endpoint_error(store_defaults(None).endpoint), None);
        assert_eq!(endpoint_error(minio.endpoint), None);
    }

    #[test]
    fn a_saved_store_without_a_region_signs_for_amazon_s_first() {
        let store: ObjectStore = toml::from_str("path_style = true").unwrap();
        assert_eq!(store.region, "us-east-1");
        assert!(store.path_style);
    }

    #[test]
    fn deleted_folders_are_the_paths_ending_in_a_slash() {
        let delete = |path: &str| RowChange::Delete {
            key: vec![crate::ColumnValue {
                column: "path".into(),
                data_type: "text".into(),
                value: Some(path.into()),
                binary: false,
            }],
        };
        let changes = [delete("a/"), delete("a.txt"), delete("b/c/")];
        assert_eq!(
            deleted_folders(&changes).collect::<Vec<_>>(),
            ["a/", "b/c/"]
        );
        assert_eq!(deleted_folders(&[]).count(), 0);
    }

    #[test]
    fn the_folder_in_view_is_the_one_folder_listed() {
        let eq = |column: &str, value: &str| {
            (
                column.to_owned(),
                Filter::Compare(CompareOp::Eq, value.into()),
            )
        };
        assert_eq!(folder_in_view(&[]), Some(String::new()));
        assert_eq!(
            folder_in_view(&[vec![eq("folder", "a/b/")]]),
            Some("a/b/".into())
        );
        assert_eq!(
            folder_in_view(&[vec![
                eq("folder", "a/"),
                ("name".into(), Filter::Contains("x".into()))
            ]]),
            Some("a/".into()),
            "a filter within the folder"
        );
        assert_eq!(
            folder_in_view(&[vec![("name".into(), Filter::Contains("x".into()))]]),
            Some(String::new())
        );
        assert_eq!(
            folder_in_view(&[vec![eq("folder", "a/cat.png")]]),
            None,
            "a file"
        );
        assert_eq!(
            folder_in_view(&[vec![("path".into(), Filter::StartsWith("a/".into()))]]),
            None
        );
        assert_eq!(
            folder_in_view(&[vec![eq("folder", "a/")], vec![eq("folder", "b/")]]),
            None
        );
        assert_eq!(
            folder_in_view(&[vec![eq("folder", "a/")], vec![eq("folder", "a/")]]),
            Some("a/".into())
        );
    }

    #[test]
    fn a_key_is_its_folder_then_its_name() {
        for (key, folder, name) in [
            ("a/b/c.txt", "a/b/", "c.txt"),
            ("a/b/", "a/", "b/"),
            ("c.txt", "", "c.txt"),
            ("b/", "", "b/"),
            ("", "", ""),
            (
                "caf\u{e9}/\u{e9}t\u{e9}.md",
                "caf\u{e9}/",
                "\u{e9}t\u{e9}.md",
            ),
        ] {
            assert_eq!((key_folder(key), key_name(key)), (folder, name), "{key}");
        }
    }

    #[test]
    fn a_new_folder_is_named_within_the_one_shown() {
        assert_eq!(new_folder_key("a/", " b "), Ok("a/b/".into()));
        assert_eq!(
            new_folder_key("", "caf\u{e9} & co"),
            Ok("caf\u{e9} & co/".into())
        );
        for bad in ["", "  ", "b/c", ".", ".."] {
            assert!(new_folder_key("a/", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_endpoint_is_reached_at_its_port_or_its_scheme_s() {
        assert_eq!(
            endpoint_address("http://minio.internal:9000"),
            Ok(("minio.internal".into(), 9000))
        );
        assert_eq!(
            endpoint_address("https://s3.eu-west-1.amazonaws.com/"),
            Ok(("s3.eu-west-1.amazonaws.com".into(), 443))
        );
        assert_eq!(
            endpoint_address("http://[::1]:9000"),
            Ok(("::1".into(), 9000)),
            "bare, as ssh -L takes it"
        );
        assert_eq!(endpoint_address("http://[::1]"), Ok(("::1".into(), 80)));
        assert!(endpoint_address("minio:9000").is_err());
    }
}
