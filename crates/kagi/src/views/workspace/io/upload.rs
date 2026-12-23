/*!
 * Uploading files into the folder in view (object storage): keys already there are asked
 * about before they are replaced, then the session's `Files` send them under a [`transfer`] dialog.
 */

use std::{path::PathBuf, sync::Arc};

use gpui::{App, PathPromptOptions, SharedString, Window};
use kagi_core::{Files, SafeMode, Upload, key_name};
use ui::prelude::*;

use super::transfer::{self, Then, Way, Work};
use crate::views::workspace::ddl::{Question, Warning, confirm_statement};

/// Where an upload goes: the bucket and the folder (`a/b/`, `""` for its top).
pub struct Into {
    /// The bucket.
    pub namespace: String,
    /// The folder.
    pub folder: String,
}

/// Asks for the files to upload into `into`, then uploads them, asking as `mode` says; `then` runs once it ended.
pub fn start(
    files: Arc<dyn Files>,
    into: Into,
    mode: SafeMode,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let asked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: Some("Upload".into()),
    });
    let window_handle = window.window_handle();
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = asked.await else {
            return;
        };
        let picked = items(&paths, &into.folder).and_then(|items| {
            if items.is_empty() {
                Err("None of them is a file".to_owned())
            } else {
                Ok(items)
            }
        });
        let items = match picked {
            Ok(items) => items,
            Err(why) => {
                cx.update_window(window_handle, |_, window, cx| {
                    window.push_toast(
                        cx,
                        Toast::new("Nothing was uploaded")
                            .description(why)
                            .variant(ToastVariant::Warning),
                    );
                })
                .ok();
                return;
            }
        };
        let keys: Vec<String> = items.iter().map(|item| item.key.clone()).collect();
        let found = {
            let (files, namespace) = (files.clone(), into.namespace.clone());
            cx.background_executor()
                .spawn(async move { files.existing(&namespace, &keys) })
                .await
        };
        cx.update_window(window_handle, move |_, window, cx| match found {
            Ok(found) => ask_then_send(
                Batch {
                    files,
                    namespace: into.namespace,
                    items,
                },
                &found,
                mode,
                Box::new(then),
                window,
                cx,
            ),
            Err(error) => {
                window.push_toast(
                    cx,
                    Toast::new("Could not upload")
                        .description(error.to_string())
                        .variant(ToastVariant::Destructive),
                );
            }
        })
        .ok();
    })
    .detach();
}

struct Batch {
    files: Arc<dyn Files>,
    namespace: String,
    items: Vec<Upload>,
}

/// Asks first when `found` of its keys are there already, or when `mode` asks before changes.
fn ask_then_send(
    batch: Batch,
    found: &[String],
    mode: SafeMode,
    then: Then,
    window: &mut Window,
    cx: &mut App,
) {
    let Batch {
        files,
        namespace,
        items,
    } = batch;
    let title: SharedString = match items.as_slice() {
        [one] => format!("Uploading {}", key_name(&one.key)).into(),
        items => format!("Uploading {} files", items.len()).into(),
    };
    let ask_title: SharedString = match items.as_slice() {
        [one] => format!("Upload {}?", key_name(&one.key)).into(),
        items => format!("Upload {} files?", items.len()).into(),
    };
    let send = move |window: &mut Window, cx: &mut App| {
        let work: Work =
            Box::new(move |progress, cancel, _| files.upload(&namespace, &items, progress, cancel));
        transfer::show(title, Way::Up, work, Some(then), window, cx);
    };
    let asks = if mode.asks() {
        Warning::SafeMode(mode)
    } else {
        Warning::Drop
    };
    if found.is_empty() {
        if mode.asks() {
            let question = Question {
                warning: asks,
                title: ask_title,
                description: "This connection asks before anything that changes data.".into(),
                sql: None,
                action: "Upload",
                destructive: false,
            };
            confirm_statement(question, send, window, cx);
        } else {
            send(window, cx);
        }
        return;
    }
    let names: Vec<&str> = found.iter().map(|key| key_name(key)).collect();
    let question = Question {
        warning: asks,
        title: match names.as_slice() {
            [one] => format!("Replace {one}?"),
            names => format!("Replace {} files?", names.len()),
        }
        .into(),
        description: format!(
            "{} there already; uploading replaces it with the file picked.",
            names.join(", ")
        )
        .into(),
        sql: None,
        action: "Replace",
        destructive: true,
    };
    confirm_statement(question, send, window, cx);
}

/// The first file whose name isn't text is refused (its key would not be it).
fn items(paths: &[PathBuf], folder: &str) -> Result<Vec<Upload>, String> {
    paths
        .iter()
        .filter_map(|path| path.file_name().map(|name| (path, name)))
        .map(|(path, name)| {
            let name = name
                .to_str()
                .ok_or_else(|| format!("{} has a name that isn't text", path.display()))?;
            Ok(Upload {
                from: path.clone(),
                key: format!("{folder}{name}"),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_go_into_the_folder_by_name() {
        let paths = [
            PathBuf::from("/home/me/cat.png"),
            PathBuf::from("/home/me/caf\u{e9} & co.txt"),
        ];
        let keys: Vec<String> = items(&paths, "photos/2026/")
            .unwrap()
            .into_iter()
            .map(|item| item.key)
            .collect();
        assert_eq!(
            keys,
            ["photos/2026/cat.png", "photos/2026/caf\u{e9} & co.txt"]
        );
        assert_eq!(items(&[PathBuf::from("/")], ""), Ok(Vec::new()), "no name");
    }
}
