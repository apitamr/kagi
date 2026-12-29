//! kagi: a fast, lightweight database client.

/*
 * A GUI app on Windows: no console window behind it (debug builds keep one
 * for their logs).
 */
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod assets;
mod dev;
mod licenses;
mod platform;
mod state;
mod theme;
mod views;
mod windows;

use dev::demo;
#[cfg(feature = "snapshot")]
use dev::snapshot;
use gpui::{App, AppContext as _};
use kagi_core::{Error, MemorySecrets, MemoryStore, Profiles, TomlFileStore};
use platform::{mongo_tools, storage, updater};
use state::{app_settings, assistant, backups, keymap, last_session, snippets};
use ui::{Toast, ToastVariant};
use views::{engine_picker, settings, shell, workspace};
use windows::{app_menu, window_options, workspace_window};

fn main() {
    #[cfg(feature = "snapshot")]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let rendered = match args.first().map(String::as_str) {
            Some("--snapshot") => Some(snapshot::run(&args[1..])),
            Some("--screenshots") => Some(snapshot::showcase::run()),
            _ => None,
        };
        if let Some(rendered) = rendered {
            if let Err(error) = rendered {
                eprintln!("snapshot failed: {error}");
                std::process::exit(1);
            }
            return;
        }
    }
    gpui_platform::application()
        .with_assets(ui::Assets::chain(assets::Assets))
        .run(|cx: &mut App| {
            cx.set_app_identity(window_options::APP_ID, "Kagi");
            ui::init(cx);
            mongo_tools::register();
            let mut notices = Vec::new();
            // The theme reads the appearance from the settings.
            if let Some(error) = app_settings::init(cx) {
                notices.push(load_failure("Settings could not be loaded", &error));
            }
            if let Some(error) = snippets::init(cx) {
                notices.push(load_failure("Snippets could not be loaded", &error));
            }
            theme::apply(cx);
            theme::watch_omarchy(cx);
            engine_picker::init(cx);
            workspace::init(cx);
            shell::init(cx);
            settings::init(cx);
            app_menu::init(cx);
            cx.on_action(|_: &shell::CloseWindow, cx| workspace_window::close_if_front(cx));
            cx.on_action(|_: &settings::OpenSettings, cx| {
                workspace_window::show_settings(None, cx);
            });
            cx.on_action(|_: &settings::OpenAbout, cx| {
                workspace_window::show_settings(Some(settings::Section::About), cx);
            });
            cx.on_action(|_: &settings::OpenAssistantSettings, cx| {
                workspace_window::show_settings(Some(settings::Section::Assistant), cx);
            });
            // The user's shortcuts over the defaults the views just bound.
            keymap::init(cx);
            updater::init(cx);
            let (profiles, load_error) = load_profiles();
            // Connections kept in memory this once, as unreadable, leave the AI service's key in the keychain.
            let keys = if load_error.is_some() {
                storage::keychain().into()
            } else {
                profiles.secrets()
            };
            assistant::init(keys, cx);
            if let Some(error) = load_error {
                notices.push(load_failure(
                    "Saved connections could not be loaded",
                    &error,
                ));
            }
            let (last, session_error) = last_session::init(cx);
            if let Some(error) = session_error {
                notices.push(load_failure("The last session could not be loaded", &error));
            }
            // First, so it's what goes when the window has no room for every notice.
            if let Some(updated) = updater::whats_new(cx) {
                notices.insert(0, updated);
            }
            // The last session's connections open again if asked to; otherwise the home page.
            let reopen = if app_settings::current(cx).startup.open_last_session {
                last.to_reopen(|id| profiles.get(id).is_some())
            } else {
                Vec::new()
            };
            /*
             * The keychain asks, when it does, now rather than at the first
             * connect; a refusal is said again by the connect that needs it.
             */
            if profiles
                .list()
                .iter()
                .any(|profile| profile.password.is_some())
            {
                let secrets = profiles.secrets();
                cx.background_executor()
                    .spawn(async move { secrets.preload() })
                    .detach();
            }
            let profiles = cx.new(|_| profiles);
            if let Some(error) = backups::init(&profiles, cx) {
                notices.push(load_failure("Backup schedules could not be loaded", &error));
            }
            workspace_window::open(&profiles, notices, reopen, cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}

fn load_failure(title: &str, error: &Error) -> Toast {
    Toast::new(title.to_owned())
        .description(format!(
            "{error}. Nothing will be saved over it this session."
        ))
        .variant(ToastVariant::Destructive)
}

/// On unreadable saved data the session runs in memory, so nothing overwrites the file.
fn load_profiles() -> (Profiles, Option<Error>) {
    let in_memory = |connections| {
        Profiles::open(
            Box::new(MemoryStore::with(connections)),
            Box::new(MemorySecrets::default()),
        )
        .expect("an in-memory store always loads")
    };
    if demo::enabled() {
        let mut connections = demo::connections();
        match demo::places() {
            Ok(places) => connections.push(places),
            Err(error) => eprintln!("demo places.db not written: {error}"),
        }
        return (in_memory(connections), None);
    }
    let opened = storage::profiles_path()
        .and_then(|path| Profiles::open(Box::new(TomlFileStore::new(path)), storage::keychain()));
    match opened {
        Ok(profiles) => (profiles, None),
        Err(error) => (in_memory(Vec::new()), Some(error)),
    }
}
