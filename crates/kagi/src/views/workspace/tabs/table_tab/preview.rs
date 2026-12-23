//! A file's preview: the value viewer shows the picked file's bytes, read on their own if need be.

use std::time::Duration;

use gpui::{Context, Task, Window};
use kagi_core::{Browse, CompareOp, FileKind, Filter, PREVIEW_CAP, Value, file_kind, size_text};
use ui::IconName;

use super::{TableTab, file_card::FileCard};
use crate::platform::quick_look;
use crate::views::workspace::{io::download, panes::files_look};

/// The pick rests this long before the file is read, so arrowing down a folder reads none on the way.
const SETTLE: Duration = Duration::from_millis(150);

/// The file the viewer shows or is reading.
#[derive(Default)]
pub(super) struct Preview {
    key: Option<String>,
    /// Reading it; dropped when another is picked.
    task: Option<Task<()>>,
    /// Shown in the viewer's place: what it can't show.
    pub card: Option<FileCard>,
}

impl Preview {
    /// Forgets the file shown, so the next pick reads it again.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

enum Picked {
    Folder(String),
    /// A file whose bytes came with its row (its own listing's).
    Loaded(String),
    File(String),
    /// A file the viewer can't show: media, or past [`PREVIEW_CAP`].
    InApp(Elsewhere),
}

/// A file that opens in Quick Look or its app.
struct Elsewhere {
    key: String,
    /// What it is (`MP3 sound`), or why it isn't shown here.
    what: String,
    icon: IconName,
    /// Whether a previewer shows it (Quick Look), rather than its app.
    previews: bool,
}

impl TableTab {
    /// A loaded value of `row` by its column's name.
    pub(super) fn row_value(&self, row: usize, column: &str) -> Option<&Value> {
        let ix = self.grid_columns.iter().position(|c| c == column)?;
        self.shown.as_ref()?.rows.get(row)?.get(ix)
    }

    fn picked(&self, row: usize) -> Option<Picked> {
        let Some(Value::Text(key)) = self.row_value(row, "path") else {
            return None;
        };
        if key.ends_with('/') {
            return Some(Picked::Folder(key.clone()));
        }
        let name = self.name_of(row, key);
        let content_type = match self.row_value(row, "type") {
            Some(Value::Text(content_type)) => Some(content_type.as_str()),
            _ => None,
        };
        let kind = file_kind(&name, content_type);
        if let FileKind::InApp(what) = kind {
            let (word, icon) = match what {
                "video" => ("video", IconName::FilePlay),
                "sound" => ("sound", IconName::FileMusic),
                "archive" => ("archive", IconName::FileArchive),
                "picture" => ("picture", IconName::Image),
                _ => ("document", IconName::FileText),
            };
            let extension = name
                .rsplit_once('.')
                .map(|(_, extension)| extension.to_ascii_uppercase());
            let what = match extension {
                Some(extension) => format!("{extension} {word}"),
                None => format!("A {word}"),
            };
            return Some(Picked::InApp(Elsewhere {
                key: key.clone(),
                what,
                icon,
                previews: kind.previews_elsewhere(),
            }));
        }
        let size = match self.row_value(row, "size") {
            Some(Value::Int(size)) => u64::try_from(*size).ok(),
            _ => None,
        };
        if size.is_some_and(|size| size > PREVIEW_CAP) {
            return Some(Picked::InApp(Elsewhere {
                key: key.clone(),
                what: format!("Too big to preview here (over {})", size_text(PREVIEW_CAP)),
                icon: IconName::File,
                previews: true,
            }));
        }
        Some(match self.row_value(row, "content") {
            Some(Value::Null) | None => Picked::File(key.clone()),
            Some(_) => Picked::Loaded(key.clone()),
        })
    }

    fn name_of(&self, row: usize, key: &str) -> String {
        match self.row_value(row, "name") {
            Some(Value::Text(name)) => name.clone(),
            _ => key.rsplit('/').next().unwrap_or_default().to_owned(),
        }
    }

    /// Opens loaded row `row`'s file: previewed in the value viewer, or in its app when it can't show it.
    pub(super) fn open_file(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Picked::InApp(file)) = self.picked(row) {
            let name = self.name_of(row, &file.key);
            if let Some(files) = self.session.files() {
                let namespace = self.store_name();
                download::open_in_app(files, namespace, file.key, &name, file.previews, window, cx);
            }
            return;
        }
        if self.values.is_shown() {
            self.follow_values(cx);
        } else {
            self.toggle_values(cx);
        }
        cx.notify();
    }

    /// Whether loaded row `row` is a folder, which a double-click opens.
    pub(super) fn is_folder(&self, row: usize) -> bool {
        matches!(self.picked(row), Some(Picked::Folder(_)) | None)
    }

    /// Shows the picked file in the value viewer, reading it first when its row came without its bytes.
    pub(super) fn follow_preview(&mut self, cx: &mut Context<Self>) {
        if !self.values.is_shown() {
            return;
        }
        let row = self
            .grid
            .as_ref()
            .and_then(|grid| grid.read(cx).cursor_cell())
            .map(|(row, _)| row);
        let Some((row, picked)) = row.and_then(|row| Some((row, self.picked(row)?))) else {
            self.preview.forget();
            self.preview.card = Some(FileCard {
                row: None,
                icon: IconName::File,
                title: "No file picked".into(),
                what: "Pick a file to preview it here.".into(),
                action: None,
                facts: Vec::new(),
            });
            cx.notify();
            return;
        };
        let (Picked::Folder(key)
        | Picked::File(key)
        | Picked::Loaded(key)
        | Picked::InApp(Elsewhere { key, .. })) = &picked;
        if self.preview.key.as_ref() == Some(key) {
            return;
        }
        self.preview.forget();
        self.preview.key = Some(key.clone());
        match picked {
            Picked::Folder(key) => {
                let name = key.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                self.preview.card = Some(FileCard {
                    row: Some(row),
                    icon: IconName::Folder,
                    title: name.to_owned(),
                    what: "Folder".into(),
                    action: Some(("Open folder", IconName::FolderOpen)),
                    facts: vec![("path", key)],
                });
            }
            Picked::Loaded(_) => {
                if let Some(content) = self.row_value(row, "content").cloned() {
                    self.values.show_file(&content, cx);
                }
            }
            Picked::File(key) => self.read_preview(key, cx),
            Picked::InApp(file) => {
                let action = if file.previews && quick_look::AVAILABLE {
                    ("Open in Quick Look", IconName::Eye)
                } else {
                    ("Open", IconName::ExternalLink)
                };
                self.preview.card = Some(FileCard {
                    row: Some(row),
                    icon: file.icon,
                    title: self.name_of(row, &file.key),
                    what: file.what,
                    action: Some(action),
                    facts: self.facts(row, file.key),
                });
            }
        }
        cx.notify();
    }

    fn facts(&self, row: usize, key: String) -> Vec<(&'static str, String)> {
        let text = |column: &str| match self.row_value(row, column) {
            Some(Value::Text(text)) => Some(text.clone()),
            _ => None,
        };
        let size = match self.row_value(row, "size") {
            Some(Value::Int(size)) => u64::try_from(*size).ok().map(size_text),
            _ => None,
        };
        let modified = text("modified").map(|time| files_look::time_text(&time).unwrap_or(time));
        [
            ("path", Some(key)),
            ("size", size),
            ("modified", modified),
            ("type", text("type")),
        ]
        .into_iter()
        .filter_map(|(label, value)| Some((label, value?)))
        .collect()
    }

    /// Reads file `key`'s bytes once the pick settles, and shows them unless another was picked.
    fn read_preview(&mut self, key: String, cx: &mut Context<Self>) {
        self.values.show_text("Reading…", cx);
        // A file's key as the folder lists the file with its bytes.
        let request = Browse {
            filters: vec![vec![(
                "folder".into(),
                Filter::Compare(CompareOp::Eq, key.clone()),
            )]],
            ..Browse::default()
        }
        .request(Some(&self.source.namespace), &self.source.table, 1);
        self.preview.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let Ok(read) = this.update(cx, |this, cx| this.session.browse(request, cx)) else {
                return;
            };
            let outcome = read.await;
            this.update(cx, |this, cx| {
                if this.preview.key.as_ref() != Some(&key) {
                    return;
                }
                this.preview.task = None;
                match outcome {
                    Ok((result, _)) => {
                        let content = result.columns.iter().position(|c| c.name == "content");
                        match result.rows.first() {
                            None => this
                                .values
                                .show_text(format!("{key} is no longer there."), cx),
                            Some(row) => match content.and_then(|ix| row.get(ix)) {
                                Some(Value::Null) | None => this
                                    .values
                                    .show_text("This file is too big to preview (over 8 MiB).", cx),
                                Some(value) => this.values.show_file(value, cx),
                            },
                        }
                    }
                    Err(error) => this
                        .values
                        .show_text(format!("Could not read {key}: {error}"), cx),
                }
                cx.notify();
            })
            .ok();
        }));
    }
}
