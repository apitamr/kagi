/*!
 * Importing saved connections from a file and exporting them to one: asks for the file, shows
 * what will be imported, and saves it.
 */

use std::{cell::Cell, path::Path, rc::Rc};

use gpui::{App, Entity, PathPromptOptions, SharedString, Window, div, prelude::*, px};
use kagi_core::{
    ConnectionId, ConnectionImport, ConnectionProfile, ImportNote, Profiles, export_connections,
    read_connections,
};
use ui::prelude::*;

use crate::views::workspace::ddl::statements_block;

/**
 * The largest file read: connection files are small, so a bigger one is
 * the wrong file.
 */
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const WIDTH: f32 = 520.;
const EXPORT_NAME: &str = "kagi-connections.toml";

/// Asks for a file, shows the connections in it, and saves them once the user agrees.
pub fn import(profiles: &Entity<Profiles>, window: &mut Window, cx: &mut App) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Import".into()),
    });
    let profiles = profiles.clone();
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read = cx
                .background_executor()
                .spawn(async move { read(&path) })
                .await;
            cx.update(|window, cx| offer(&profiles, read, window, cx))
                .ok();
        })
        .detach();
}

/// Asks where to save, then writes every saved connection there, without passwords.
pub fn export(profiles: &Entity<Profiles>, window: &mut Window, cx: &mut App) {
    let saved = profiles.read(cx).list().to_vec();
    if saved.is_empty() {
        window.push_toast(cx, Toast::new("There are no connections to export"));
        return;
    }
    let dir = dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default();
    let chosen = cx.prompt_for_new_path(&dir, Some(EXPORT_NAME));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let count = saved.len();
            let shown = path.display().to_string();
            let written = cx
                .background_executor()
                .spawn(async move { export_connections(&path, &saved) })
                .await;
            cx.update(|window, cx| {
                let toast = match written {
                    Ok(()) => Toast::new(format!("Exported {}", connections(count)))
                        .description(format!("To {shown}, without passwords."))
                        .variant(ToastVariant::Success),
                    Err(error) => Toast::new("Could not export connections")
                        .description(error.to_string())
                        .variant(ToastVariant::Destructive),
                };
                window.push_toast(cx, toast);
            })
            .ok();
        })
        .detach();
}

/// The review of the connections in `bytes`, for snapshots, which can't drive the file picker.
#[cfg(feature = "snapshot")]
pub fn preview(profiles: &Entity<Profiles>, bytes: &[u8], window: &mut Window, cx: &mut App) {
    offer(profiles, read_connections(bytes), window, cx);
}

fn offer(
    profiles: &Entity<Profiles>,
    read: Result<ConnectionImport, String>,
    window: &mut Window,
    cx: &mut App,
) {
    match read {
        Ok(import) => {
            let import = import.without_saved(profiles.read(cx).list());
            review(profiles, import, window, cx);
        }
        Err(message) => {
            window.push_toast(
                cx,
                Toast::new("Could not import connections")
                    .description(message)
                    .variant(ToastVariant::Destructive),
            );
        }
    }
}

fn read(path: &Path) -> Result<ConnectionImport, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err(format!(
            "{} is {} MB: that is no file of connections",
            path.display(),
            size / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    read_connections(&bytes)
}

fn review(
    profiles: &Entity<Profiles>,
    import: ConnectionImport,
    window: &mut Window,
    cx: &mut App,
) {
    let source = import.source.label();
    if import.connections.is_empty() {
        window.push_toast(
            cx,
            Toast::new(format!("Nothing new to import from {source}"))
                .description(notes_text(&import.skipped))
                .variant(ToastVariant::Warning),
        );
        return;
    }
    let count = import.connections.len();
    let title: SharedString = format!("Import {} from {source}?", connections(count)).into();
    let found: Vec<SharedString> = import
        .connections
        .iter()
        .map(|profile| format!("{} \u{2014} {}", profile.name, profile.endpoint()).into())
        .collect();
    let skipped: Vec<SharedString> = import.skipped.iter().map(note_line).collect();
    let notes: Vec<SharedString> = import.notes.iter().map(note_line).collect();
    let action: SharedString = format!("Import {}", connections(count)).into();
    let once = Rc::new(Cell::new(Some(import)));
    let profiles = profiles.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let (once, profiles) = (once.clone(), profiles.clone());
        dialog
            .title(title.clone())
            .description("Passwords stay behind: add each one in Edit.")
            .width(px(WIDTH))
            .child(statements_block("import-found", found.clone(), cx))
            .children(section("To check after:", "import-notes", &notes, cx))
            .children(section("Left out:", "import-skipped", &skipped, cx))
            .footer(
                Button::new("cancel-import")
                    .label("Cancel")
                    .outline()
                    .xsmall()
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .footer(
                Button::new("confirm-import")
                    .label(action.clone())
                    .xsmall()
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        if let Some(import) = once.take() {
                            save(&profiles, import, window, cx);
                        }
                    }),
            )
    });
}

fn save(profiles: &Entity<Profiles>, import: ConnectionImport, window: &mut Window, cx: &mut App) {
    let saved = import.connections.len();
    let fresh = import
        .connections
        .into_iter()
        .map(|profile| ConnectionProfile {
            id: ConnectionId(uuid::Uuid::new_v4().to_string()),
            ..profile
        })
        .collect();
    let added = crate::state::connections::change(profiles, cx, |profiles| profiles.add_all(fresh));
    if let Err(error) = added {
        window.push_toast(
            cx,
            Toast::new("Could not import connections")
                .description(error.to_string())
                .variant(ToastVariant::Destructive),
        );
        return;
    }
    window.push_toast(
        cx,
        Toast::new(format!(
            "Imported {} from {}",
            connections(saved),
            import.source.label()
        ))
        .variant(ToastVariant::Success),
    );
    if !import.notes.is_empty() {
        window.push_toast(
            cx,
            Toast::new("Check these connections")
                .description(notes_text(&import.notes))
                .variant(ToastVariant::Warning),
        );
    }
}

fn section(
    heading: &'static str,
    id: &'static str,
    lines: &[SharedString],
    cx: &App,
) -> Option<impl IntoElement + use<>> {
    (!lines.is_empty()).then(|| {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().colors.muted_foreground)
                    .child(heading),
            )
            .child(statements_block(id, lines.to_vec(), cx))
    })
}

fn note_line(note: &ImportNote) -> SharedString {
    format!("{}: {}", note.name, note.text).into()
}

fn notes_text(notes: &[ImportNote]) -> String {
    notes.iter().map(note_line).collect::<Vec<_>>().join("\n")
}

fn connections(count: usize) -> String {
    match count {
        1 => "1 connection".into(),
        count => format!("{count} connections"),
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use kagi_core::{MemorySecrets, MemoryStore};

    use super::*;

    const URLS: &str = "postgres://app@db:5432/shop\nredis://cache:6379/0\nftp://nope\n";

    fn window(cx: &mut TestAppContext) -> (Entity<Profiles>, &mut gpui::VisualTestContext) {
        cx.update(ui::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let blank = cx.new(|_| gpui::Empty);
            ui::Root::new(blank, window, cx)
        });
        let profiles = Profiles::open(
            Box::new(MemoryStore::default()),
            Box::new(MemorySecrets::default()),
        )
        .unwrap();
        let profiles = cx.update(|_, cx| cx.new(|_| profiles));
        (profiles, cx)
    }

    fn dialogs(cx: &mut gpui::VisualTestContext) -> usize {
        cx.update(|window, cx| {
            window
                .root::<ui::Root>()
                .flatten()
                .map_or(0, |root| root.read(cx).dialog_count())
        })
    }

    #[gpui::test]
    fn an_import_is_reviewed_then_saved_with_new_ids(cx: &mut TestAppContext) {
        let (profiles, cx) = window(cx);
        let import = read_connections(URLS.as_bytes()).unwrap();
        cx.update(|window, cx| review(&profiles, import.clone(), window, cx));
        cx.run_until_parked();
        assert_eq!(dialogs(cx), 1, "asked first");
        assert_eq!(profiles.read_with(cx, |p, _| p.list().len()), 0);

        cx.update(|window, cx| save(&profiles, import.clone(), window, cx));
        let saved = profiles.read_with(cx, |p, _| p.list().to_vec());
        let names: Vec<&str> = saved.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["shop \u{b7} PostgreSQL", "cache \u{b7} Redis"]);
        assert!(saved.iter().all(|p| !p.id.0.is_empty()));
        assert_ne!(saved[0].id, saved[1].id);

        cx.update(Window::close_dialog);
        let again =
            import.without_saved(profiles.read_with(cx, |p, _| p.list().to_vec()).as_slice());
        assert_eq!(again.connections, []);
        cx.update(|window, cx| review(&profiles, again, window, cx));
        cx.run_until_parked();
        assert_eq!(dialogs(cx), 0);
    }
}
