//! A store's file actions in a table tab: New folder, Upload and Download, through `Files`.

use std::borrow::Cow;

use gpui::{App, Context, Div, WeakEntity, Window, div, prelude::*};
use kagi_core::{Value, folder_in_view, new_folder_key};
use ui::prelude::*;

use super::TableTab;
use crate::state::session::READ_ONLY;
use crate::views::workspace::{
    ddl,
    io::{download, export::selected_rows, upload},
};

impl TableTab {
    /// New folder, Upload and Download, where its rows are a store's files.
    pub(super) fn render_object_actions(&self, busy: bool, cx: &mut Context<Self>) -> Option<Div> {
        let folders = self.store.as_ref()?.folders;
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                .children(folders.then(|| {
                    Button::new("new-folder")
                        .icon(IconName::FolderOpen)
                        .label("New folder")
                        .outline()
                        .xsmall()
                        .disabled(busy)
                        .tooltip("Make a folder in the folder shown")
                        .on_click(cx.listener(|this, _, window, cx| this.new_folder(window, cx)))
                }))
                .child(
                    Button::new("upload")
                        .icon(IconName::Upload)
                        .label("Upload")
                        .outline()
                        .xsmall()
                        .disabled(busy)
                        .tooltip("Put files from the disk into the folder shown")
                        .on_click(cx.listener(|this, _, window, cx| this.upload(window, cx))),
                )
                .child(
                    Button::new("download")
                        .icon(IconName::Save)
                        .label("Download")
                        .outline()
                        .xsmall()
                        .disabled(self.shown.is_none())
                        .tooltip("Save the selected files and folders to the disk")
                        .on_click(cx.listener(|this, _, window, cx| this.download(window, cx))),
                ),
        )
    }

    /// Uploads picked files into the folder in view, reading the rows again once it ended.
    pub(super) fn upload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.session.files() else {
            return;
        };
        if self.refuses_files("Nothing was uploaded", window, cx) {
            return;
        }
        let Some(folder) = self.folder_shown("upload into", window, cx) else {
            return;
        };
        let into = upload::Into {
            namespace: self.store_name(),
            folder,
        };
        let tab = cx.weak_entity();
        upload::start(
            files,
            into,
            self.session.safe_mode(),
            move |window, cx| reload(&tab, window, cx),
            window,
            cx,
        );
    }

    /// The folder the rows show, to `act` in; `None`, said in a toast, when edits wait or none shows.
    fn folder_shown(
        &mut self,
        act: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if self.refuse_while_pending(cx) {
            return None;
        }
        let folder = folder_in_view(&self.browse.filters);
        if folder.is_none() {
            window.push_toast(
                cx,
                Toast::new(format!("Open one folder to {act}"))
                    .description("The rows show a file, or objects across folders.")
                    .variant(ToastVariant::Warning),
            );
        }
        folder
    }

    /// Asks for a new folder's name and makes it in the folder in view.
    pub(super) fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.session.files() else {
            return;
        };
        if self.refuses_files("No folder was made", window, cx) {
            return;
        }
        let Some(folder) = self.folder_shown("make a folder in", window, cx) else {
            return;
        };
        let namespace = self.store_name();
        let place = if folder.is_empty() {
            &namespace
        } else {
            &folder
        };
        let title = format!("New folder in {place}").into();
        let tab = cx.weak_entity();
        ddl::ask_name(
            title,
            "folder",
            ddl::Made::Key,
            move |name| new_folder_key(&folder, name),
            move |key, _, window, cx| {
                let (files, namespace, tab) = (files.clone(), namespace.clone(), tab.clone());
                let made = cx
                    .background_executor()
                    .spawn(async move { files.make_folder(&namespace, &key) });
                window
                    .spawn(cx, async move |cx| {
                        let made = made.await;
                        cx.update(|window, cx| match made {
                            Ok(()) => reload(&tab, window, cx),
                            Err(error) => {
                                window.push_toast(
                                    cx,
                                    Toast::new("Could not make the folder")
                                        .description(error.to_string())
                                        .variant(ToastVariant::Destructive),
                                );
                            }
                        })
                        .ok();
                    })
                    .detach();
            },
            window,
            cx,
        );
    }

    /// Says `title` on a read-only connection, before anything is picked.
    fn refuses_files(&self, title: &'static str, window: &mut Window, cx: &mut App) -> bool {
        let refuses = self.session.refuses_changes();
        if refuses {
            window.push_toast(cx, Toast::new(title).description(READ_ONLY));
        }
        refuses
    }

    fn download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = selected_rows(self.grid.as_ref(), cx);
        self.download_rows(&rows, window, cx);
    }

    /// Downloads loaded rows `rows`' files and folders.
    pub(super) fn download_rows(
        &mut self,
        rows: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(files), Some(shown)) = (self.session.files(), self.shown.clone()) else {
            return;
        };
        if rows.is_empty() {
            window.push_toast(cx, Toast::new("Select the files or folders to download"));
            return;
        }
        let column = |name: &str| shown.columns.iter().position(|c| c.name == name);
        let text = |row: &[Value], at: usize| row.get(at)?.cell_text().map(Cow::into_owned);
        let picked = match (column("path"), column("name")) {
            (Some(path), Some(name)) => rows
                .iter()
                .map(|ix| {
                    let row = shown.rows.get(*ix)?;
                    Some((text(row, path)?, text(row, name)?))
                })
                .collect::<Option<Vec<_>>>(),
            _ => None,
        };
        let Some(rows) = picked else {
            window.push_toast(
                cx,
                Toast::new("These rows name no files to download").variant(ToastVariant::Warning),
            );
            return;
        };
        let picked = download::Picked {
            namespace: self.store_name(),
            rows,
        };
        download::start(files, picked, window, cx);
    }
}

fn reload(tab: &WeakEntity<TableTab>, window: &mut Window, cx: &mut App) {
    tab.update(cx, |tab, cx| {
        tab.forget_total();
        tab.load(window, cx);
    })
    .ok();
}
