//! Downloading a bucket's files and folders to the disk; a stopped or failed file is removed.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gpui::{App, PathPromptOptions, SharedString, Task, Window};
use kagi_core::{Download, Error, Files, download_path};
use ui::prelude::*;

use super::transfer::{self, Then, Way, Work};
use crate::platform::quick_look;

/// What the user picked to download: each row's path and name.
pub struct Picked {
    /// The bucket.
    pub namespace: String,
    /// Each row's `path` (a folder's ends in `/`) and `name`.
    pub rows: Vec<(String, String)>,
}

/// Asks where `picked` goes (a file's name for one file, else a folder), then downloads it.
pub fn start(files: Arc<dyn Files>, picked: Picked, window: &mut Window, cx: &mut App) {
    let dir = super::save_as::save_dir();
    let chosen: Task<Option<PathBuf>> = if let Some((_, name)) = one_file(&picked.rows) {
        let asked = cx.prompt_for_new_path(&dir, Some(name));
        cx.spawn(async move |_| asked.await.ok()?.ok()?)
    } else {
        let asked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Download here".into()),
        });
        cx.spawn(async move |_| asked.await.ok()?.ok()??.into_iter().next())
    };
    let window_handle = window.window_handle();
    cx.spawn(async move |cx| {
        let Some(place) = chosen.await else {
            return;
        };
        let items = match items(&picked.rows, &place) {
            Ok(items) => items,
            Err(error) => {
                cx.update_window(window_handle, |_, window, cx| {
                    window.push_toast(
                        cx,
                        Toast::new("Could not download")
                            .description(error.to_string())
                            .variant(ToastVariant::Destructive),
                    );
                })
                .ok();
                return;
            }
        };
        let title: SharedString = match picked.rows.as_slice() {
            [(_, name)] => format!("Downloading {name}").into(),
            rows => format!("Downloading {} items", rows.len()).into(),
        };
        let work: Work = Box::new(move |progress, cancel, go_on| {
            files.download(&picked.namespace, &items, progress, cancel, go_on)
        });
        cx.update_window(window_handle, |_, window, cx| {
            transfer::show(title, Way::Down, work, None, window, cx);
        })
        .ok();
    })
    .detach();
}

/**
 * Downloads file `key` into a temporary folder of its own, then shows it in
 * Quick Look where it `previews`, else opens it in its app.
 */
pub fn open_in_app(
    files: Arc<dyn Files>,
    namespace: String,
    key: String,
    name: &str,
    previews: bool,
    window: &mut Window,
    cx: &mut App,
) {
    // Off the UI thread: the files opened before may be big.
    cx.background_executor()
        .spawn(async { sweep_opened(&opened_root(), stamp_now()) })
        .detach();
    let to = match temporary_place(name) {
        Ok(to) => to,
        Err(error) => {
            window.push_toast(
                cx,
                Toast::new(format!("Could not open {name}"))
                    .description(error.to_string())
                    .variant(ToastVariant::Destructive),
            );
            return;
        }
    };
    let items = vec![Download {
        path: key,
        to: to.clone(),
        replace: true,
    }];
    let work: Work = Box::new(move |progress, cancel, go_on| {
        files.download(&namespace, &items, progress, cancel, go_on)
    });
    let then: Then = Box::new(move |window, cx| {
        /*
         * A stopped or failed download removed its file: nothing to open,
         * and the dialog stays to say why.
         */
        if to.is_file() {
            window.close_dialog(cx);
            if !(previews && quick_look::show(&to)) {
                cx.open_with_system(&to);
            }
        }
    });
    let title: SharedString = format!("Opening {name}").into();
    transfer::show(title, Way::Down, work, Some(then), window, cx);
}

/// Its app or Quick Look may still have an opened file open a while after.
const KEPT_OPEN: Duration = Duration::from_hours(24);

fn opened_root() -> PathBuf {
    std::env::temp_dir().join("kagi")
}

fn stamp_now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or_default(|since| since.as_nanos())
}

fn temporary_place(name: &str) -> kagi_core::Result<PathBuf> {
    temporary_place_in(&opened_root(), stamp_now(), name)
}

fn temporary_place_in(root: &Path, stamp: u128, name: &str) -> kagi_core::Result<PathBuf> {
    let folder = root.join(stamp.to_string());
    std::fs::create_dir_all(&folder)
        .map_err(|error| Error::Query(format!("Could not make {}: {error}", folder.display())))?;
    download_path(&folder, "", name)
}

/// Only folders named by a stamp are looked at, so nothing else put there goes.
fn sweep_opened(root: &Path, now: u128) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let stamp = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u128>().ok());
        let old = stamp.is_some_and(|stamp| now.saturating_sub(stamp) > KEPT_OPEN.as_nanos());
        if old && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn items(rows: &[(String, String)], place: &Path) -> kagi_core::Result<Vec<Download>> {
    if let Some((path, _)) = one_file(rows) {
        // The save dialog asked before replacing a file there.
        return Ok(vec![Download {
            path: path.clone(),
            to: place.to_path_buf(),
            replace: true,
        }]);
    }
    rows.iter()
        .map(|(path, name)| {
            Ok(Download {
                path: path.clone(),
                to: download_path(place, "", name)?,
                replace: false,
            })
        })
        .collect()
}

fn one_file(rows: &[(String, String)]) -> Option<&(String, String)> {
    match rows {
        [row] if !row.0.ends_with('/') => Some(row),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_file_goes_where_asked_and_more_into_the_folder() {
        let place = Path::new("/tmp/out");
        let one = items(&[("a/cat.png".into(), "cat.png".into())], place).unwrap();
        assert_eq!(one[0].to, place);
        let many = items(
            &[
                ("a/cat.png".into(), "cat.png".into()),
                ("a/b/".into(), "b/".into()),
            ],
            place,
        )
        .unwrap();
        assert_eq!(many[0].to, place.join("cat.png"));
        assert_eq!(many[1].to, place.join("b"));
        let folder = items(&[("a/b/".into(), "b/".into())], place).unwrap();
        assert_eq!(folder[0].to, place.join("b"));
        assert!(items(&[("x/../".into(), "../".into())], place).is_err());
    }

    #[test]
    fn a_file_opened_lands_in_a_new_temporary_folder_of_its_own() {
        let one = temporary_place("film.mp4").unwrap();
        let two = temporary_place("film.mp4").unwrap();
        assert_ne!(one, two);
        assert!(one.starts_with(std::env::temp_dir().join("kagi")));
        assert_eq!(one.file_name(), Some("film.mp4".as_ref()));
        assert!(
            temporary_place("..").is_err(),
            "a name can't leave its folder"
        );
        for path in [one, two] {
            std::fs::remove_dir(path.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn files_opened_over_a_day_ago_are_swept_and_nothing_else() {
        let root = tempfile::tempdir().unwrap();
        let day = KEPT_OPEN.as_nanos();
        let now = 10 * day;
        let old = temporary_place_in(root.path(), now - day - 1, "old.pdf").unwrap();
        let recent = temporary_place_in(root.path(), now - day / 2, "new.pdf").unwrap();
        for file in [&old, &recent] {
            std::fs::write(file, b"%PDF").unwrap();
        }
        let other = root.path().join("not-a-stamp");
        std::fs::create_dir(&other).unwrap();
        sweep_opened(root.path(), now);
        assert!(!old.parent().unwrap().exists(), "a day old: gone");
        assert!(recent.exists(), "still maybe open");
        assert!(other.exists(), "not one of ours");
        sweep_opened(&root.path().join("missing"), now);
    }
}
