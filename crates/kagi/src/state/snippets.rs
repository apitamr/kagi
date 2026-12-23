//! The user's SQL snippets as a GPUI global, which query tabs observe.

use gpui::{App, Global, Window};
use kagi_core::{Dialect, Error, Result, SnippetsFile, SqlSnippet, snippets_for};
use ui::{Toast, ToastVariant, WindowExt as _};

use crate::{dev::demo, platform::storage};

/// The user's snippets and where to save them.
#[derive(Default)]
pub struct UserSnippets {
    snippets: Vec<SqlSnippet>,
    store: Store,
}

#[derive(Default)]
enum Store {
    File(SnippetsFile),
    #[default]
    Memory,
    /// The file couldn't be read, so it is never overwritten: each change says so.
    Unreadable,
}

impl Global for UserSnippets {}

/// Loads the user's snippets into the global; returns why they could not be read, if so.
pub fn init(cx: &mut App) -> Option<Error> {
    let (snippets, store, error) = if demo::enabled() {
        (Vec::new(), Store::Memory, None)
    } else {
        let loaded = storage::snippets_path()
            .map(SnippetsFile::new)
            .and_then(|file| Ok((file.load()?, file)));
        match loaded {
            Ok((snippets, file)) => (snippets, Store::File(file), None),
            Err(error) => (Vec::new(), Store::Unreadable, Some(error)),
        }
    };
    cx.set_global(UserSnippets { snippets, store });
    error
}

/// The user's own snippets; none before [`init`] (tests, snapshots).
pub fn own(cx: &App) -> &[SqlSnippet] {
    cx.try_global::<UserSnippets>()
        .map_or(&[], |user| &user.snippets)
}

/// Every snippet of `dialect`: the user's, then the built-in ones.
pub fn for_dialect(dialect: Dialect, cx: &App) -> Vec<SqlSnippet> {
    snippets_for(dialect, own(cx))
}

/// The editor's form of `snippet`.
pub fn to_editor(snippet: &SqlSnippet) -> ui::Snippet {
    ui::Snippet::new(snippet.trigger.clone(), snippet.body.clone()).label(snippet.label.clone())
}

/// Keeps `snippet`, in place of the user's one of its trigger.
pub fn save(snippet: SqlSnippet, cx: &mut App) -> Result<()> {
    change(cx, |snippets| {
        match snippets.iter_mut().find(|s| s.takes(&snippet.trigger)) {
            Some(mine) => *mine = snippet,
            None => snippets.push(snippet),
        }
    })
}

/// Deletes the user's snippet of `trigger`.
pub fn delete(trigger: &str, cx: &mut App) -> Result<()> {
    change(cx, |snippets| snippets.retain(|s| !s.takes(trigger)))
}

fn change(cx: &mut App, edit: impl FnOnce(&mut Vec<SqlSnippet>)) -> Result<()> {
    let user = cx.default_global::<UserSnippets>();
    edit(&mut user.snippets);
    match &user.store {
        Store::File(file) => file.save(&user.snippets),
        Store::Memory => Ok(()),
        Store::Unreadable => Err(Error::Storage(
            "The snippets file couldn't be read at start, so nothing is saved over it".into(),
        )),
    }
}

/// Keeps a snippet a dialog made in place of the one triggered by `was`, or says why it won't do.
pub fn keep(
    snippet: std::result::Result<SqlSnippet, String>,
    was: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) {
    let snippet = match snippet {
        Ok(snippet) => snippet,
        Err(why) => {
            window.push_toast(
                cx,
                Toast::new("The snippet can't be saved")
                    .description(why)
                    .variant(ToastVariant::Warning),
            );
            return;
        }
    };
    let word = snippet.trigger.clone();
    let renamed = was.filter(|old| !snippet.takes(old));
    let saved = renamed
        .map_or(Ok(()), |old| delete(old, cx))
        .and_then(|()| save(snippet, cx));
    window.close_dialog(cx);
    let toast = match saved {
        Ok(()) => Toast::new(format!("Saved \u{201c}{word}\u{201d}"))
            .description("Type it, then Tab, to insert it."),
        Err(error) => Toast::new("Could not save the snippet")
            .description(format!("{error}. It works until you quit."))
            .variant(ToastVariant::Warning),
    };
    window.push_toast(cx, toast);
}
