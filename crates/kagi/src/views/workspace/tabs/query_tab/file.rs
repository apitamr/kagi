//! A query tab's `.sql` file: opening, saving, and whether the text still matches it.

use std::path::{Path, PathBuf};

use gpui::{App, Context, Window};
use ui::prelude::*;

use super::{QueryTab, QueryTabEvent};

/// Files larger than this are not opened: the whole text goes in the editor.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

/**
 * The text of the `.sql` file at `path`.
 *
 * # Errors
 * Why it could not be read, worded for the user.
 */
pub fn read_sql(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err(format!(
            "{} is {} MB; files up to {} MB open in the editor",
            path.display(),
            size / (1024 * 1024),
            MAX_BYTES / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|_| format!("{} isn't UTF-8 text", path.display()))
}

impl QueryTab {
    /// The editor's text.
    pub fn text(&self, cx: &App) -> String {
        self.editor.read(cx).text().to_owned()
    }

    /// The `.sql` file this tab was opened from or saved to.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// The file's name, for the tab's label; `None` for an untitled tab.
    pub fn title(&self) -> Option<String> {
        let file = self.file.as_ref()?;
        Some(file.file_name().map_or_else(
            || file.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        ))
    }

    /// Whether the text differs from its file's; an untitled tab never is.
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.saved_text
            .as_ref()
            .is_some_and(|saved| *saved != self.editor.read(cx).text())
    }

    /// Shows `text`, read from `file`, as unchanged.
    pub fn open_file(&mut self, file: PathBuf, text: &str, cx: &mut Context<Self>) {
        self.set_sql(text, cx);
        self.file = Some(file);
        self.saved_text = Some(text.to_owned());
        cx.emit(QueryTabEvent::Changed);
    }

    /// Puts back a tab kept from the last run; its file is read again to tell whether the text matches.
    pub fn restore(
        &mut self,
        text: &str,
        file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_sql(text, cx);
        let Some(file) = file else {
            return;
        };
        self.file = Some(file.clone());
        let read = cx
            .background_executor()
            .spawn(async move { read_sql(&file) });
        cx.spawn_in(window, async move |this, cx| {
            // A file gone since reads as empty, so any text shows unsaved.
            let saved = read.await.unwrap_or_default();
            this.update(cx, |this, cx| {
                this.saved_text = Some(saved);
                cx.emit(QueryTabEvent::Changed);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Saves the text to the tab's file, asking where first for an untitled tab or with `save_as`.
    pub fn save(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text(cx);
        let known = self.file.clone().filter(|_| !save_as);
        let asked = known.is_none().then(|| {
            let dir = self
                .file
                .as_ref()
                .and_then(|f| f.parent().map(Path::to_path_buf))
                .or_else(dirs::document_dir)
                .or_else(dirs::home_dir)
                .unwrap_or_default();
            let name = self.title().unwrap_or_else(|| "query.sql".into());
            cx.prompt_for_new_path(&dir, Some(&name))
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match (known, asked) {
                (Some(path), _) => path,
                (None, Some(chosen)) => match chosen.await {
                    Ok(Ok(Some(path))) => path,
                    // The save panel was closed without a file.
                    _ => return,
                },
                (None, None) => return,
            };
            let (write_path, write_text) = (path.clone(), text.clone());
            let written = cx
                .background_executor()
                .spawn(async move { std::fs::write(&write_path, write_text) })
                .await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(()) => {
                    this.file = Some(path);
                    this.saved_text = Some(text);
                    cx.emit(QueryTabEvent::Changed);
                    cx.notify();
                }
                Err(error) => {
                    window.push_toast(
                        cx,
                        Toast::new(format!("Could not save {}", path.display()))
                            .description(error.to_string())
                            .variant(ToastVariant::Destructive),
                    );
                }
            })
            .ok();
        })
        .detach();
    }
}
