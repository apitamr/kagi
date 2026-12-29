/*!
 * The workspace window: the only one, opened at start, which every session joins.
 */

use std::time::Duration;

use gpui::{AnyWindowHandle, App, Entity, Global, WeakEntity, Window, prelude::*};
use kagi_core::{ConnectionId, Profiles};
use ui::prelude::*;

use crate::{
    state::{connection_files, connections, last_session},
    theme,
    views::{
        settings::Section,
        shell::{Opened, Shell, ShellEvent},
    },
    windows::window_options,
};

const WINDOW_SIZE: (f32, f32) = (1200., 780.);
/// At the design scale: the title bar's actions, a table's toolbar and a few rows still fit.
const MIN_SIZE: (f32, f32) = (760., 480.);

/**
 * Cmd+W where the tab strip's own binding doesn't reach (focus in the sidebar, or on a page):
 * closes the page in front, else the front tab, else the front connection, else the window. Deferred, as the
 * key's window is being updated.
 */
pub fn close_if_front(cx: &mut App) {
    let Some((handle, shell)) = cx
        .try_global::<Current>()
        .map(|current| (current.0, current.1.clone()))
    else {
        return;
    };
    if Some(handle) != window_options::front(cx) {
        return;
    }
    cx.defer(move |cx| {
        handle
            .update(cx, |_, window, cx| {
                let Some(shell) = shell.upgrade() else {
                    window.remove_window();
                    return;
                };
                if shell.update(cx, |shell, cx| shell.close_page(window, cx)) {
                    // Back to what the page covered.
                } else if shell.read(cx).has_open_tab(cx) {
                    shell.update(cx, |shell, cx| shell.close_front_tab(window, cx));
                } else if !shell.update(cx, |shell, cx| shell.close_front_connection(window, cx))
                    && shell.update(cx, |shell, cx| shell.may_close_window(window, cx))
                {
                    window.remove_window();
                }
            })
            .ok();
    });
}

/// The workspace window, once opened (it may have been closed since).
///
/// Untyped: updating through a `WindowHandle<Root>` holds the root, which toasts and dialogs need.
struct Current(AnyWindowHandle, WeakEntity<Shell>);

impl Global for Current {}

/// Adds an opened session to the workspace window.
pub fn add(opened: Opened, cx: &mut App) {
    with_shell(cx, move |shell, window, cx| {
        shell.update(cx, |shell, cx| shell.add(opened, window, cx));
        window.activate_window();
    });
}

/// Whether the window still waits for connect `attempt`: not once it was cancelled, or the window closed.
pub fn awaits(attempt: u64, cx: &mut App) -> bool {
    with_shell(cx, |shell, _, cx| shell.read(cx).awaits(attempt)).unwrap_or(false)
}

/// Tells the workspace window that `attempt` ended its next step, which `took` this long.
pub fn connect_step_done(attempt: u64, took: Duration, cx: &mut App) {
    with_shell(cx, |shell, _, cx| {
        shell.update(cx, |shell, cx| shell.connect_step_done(attempt, took, cx));
    });
}

/// Tells the workspace window that a session it asked for didn't open, and `why` if not cancelled.
pub fn connect_failed(
    profile: &ConnectionId,
    database: Option<String>,
    why: Option<String>,
    cx: &mut App,
) {
    /*
     * Deferred: it is often asked from inside this window's own update (the
     * page's Cancel, a connect that fails before it starts), which can't be
     * entered again.
     */
    let profile = profile.clone();
    cx.defer(move |cx| {
        with_shell(cx, |shell, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.connect_failed(&profile, database, why, window, cx);
            });
        });
    });
}

/// Whether the app may quit now: asks first when tables have changes not yet applied, and goes on
/// through `then` if told to.
pub fn may_quit(then: impl FnOnce(&mut Window, &mut App) + 'static, cx: &mut App) -> bool {
    with_shell(cx, |shell, window, cx| {
        shell.update(cx, |shell, cx| shell.may_quit(then, window, cx))
    })
    .unwrap_or(true)
}

/// Runs `f` in the workspace window, if it is open.
pub fn with_window(cx: &mut App, f: impl FnOnce(&mut Window, &mut App)) {
    with_shell(cx, |_, window, cx| f(window, cx));
}

/// Runs `f` in the workspace window; `None` when it isn't open.
fn with_shell<R>(
    cx: &mut App,
    f: impl FnOnce(&Entity<Shell>, &mut Window, &mut App) -> R,
) -> Option<R> {
    let current = cx.try_global::<Current>()?;
    let (handle, shell) = (current.0, current.1.upgrade()?);
    handle
        .update(cx, |_, window, cx| f(&shell, window, cx))
        .ok()
}

/// Shows Settings in the workspace window, on `section` if one is given.
pub fn show_settings(section: Option<Section>, cx: &mut App) {
    // Deferred: the action comes from inside this window's own update.
    cx.defer(move |cx| {
        with_shell(cx, |shell, window, cx| {
            shell.update(cx, |shell, cx| shell.show_settings(section, window, cx));
            window.activate_window();
        });
    });
}

/// Opens the workspace window, shows `notices` in it and connects `reopen`, the last session's.
pub fn open(
    profiles: &Entity<Profiles>,
    notices: Vec<Toast>,
    reopen: Vec<ConnectionId>,
    cx: &mut App,
) {
    let profiles = profiles.clone();
    let opened = cx.open_window(
        window_options::centered("Kagi", WINDOW_SIZE, MIN_SIZE, cx),
        move |window, cx| {
            theme::follow_system(window).detach();
            let shell = cx.new(|cx| Shell::new(profiles.clone(), window, cx));
            let closing = shell.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                closing.upgrade().is_none_or(|shell| {
                    shell.update(cx, |shell, cx| shell.may_close_window(window, cx))
                })
            });
            window
                .subscribe(&shell, cx, move |shell, event: &ShellEvent, window, cx| {
                    on_shell_event(&profiles, &shell, event, window, cx);
                })
                .detach();
            cx.set_global(Current(window.window_handle(), shell.downgrade()));
            shell.update(cx, |shell, cx| {
                for id in &reopen {
                    shell.start_connecting(id, cx);
                }
            });
            cx.new(|cx| {
                let mut root = Root::new(shell, window, cx);
                // On the root itself: the window only has it once this returns.
                for notice in notices {
                    root.push_toast(notice, cx);
                }
                root
            })
        },
    );
    cx.spawn(async move |_| {
        opened.await.expect("failed to open the workspace window");
    })
    .detach();
}

fn on_shell_event(
    profiles: &Entity<Profiles>,
    shell: &Entity<Shell>,
    event: &ShellEvent,
    window: &mut Window,
    cx: &mut App,
) {
    match event {
        ShellEvent::Connect {
            profile,
            database,
            attempt,
        } => {
            connections::connect(profiles, profile, database.clone(), *attempt, cx);
        }
        ShellEvent::NewConnection(from) => {
            connections::new_connection(profiles, shell, from, window, cx);
        }
        ShellEvent::ImportConnections => connection_files::import(profiles, window, cx),
        ShellEvent::ExportConnections => connection_files::export(profiles, window, cx),
        ShellEvent::EditConnection(id) => {
            connections::edit_connection(profiles, shell, id, window, cx);
        }
        ShellEvent::DuplicateConnection(id) => {
            connections::duplicate(profiles, id, window, cx);
        }
        ShellEvent::DeleteConnection(id) => {
            let open = shell.read(cx).connected_state(id, cx);
            let (shell, closing) = (shell.downgrade(), id.clone());
            let disconnect = move |window: &mut Window, cx: &mut App| {
                shell
                    .update(cx, |shell, cx| shell.disconnect(&closing, window, cx))
                    .ok();
            };
            connections::confirm_delete(profiles, id, open, disconnect, window, cx);
        }
        ShellEvent::NewGroup(id) => {
            connections::ask_new_group(profiles, id.as_ref(), window, cx);
        }
        ShellEvent::RenameGroup(name) => {
            connections::ask_group_name(profiles, name, window, cx);
        }
        ShellEvent::DeleteGroup(name) => {
            // Through this window's shell: it is the one being updated.
            let reading = shell.clone();
            let closing = shell.downgrade();
            connections::delete_group(
                profiles,
                name,
                move |id, cx| reading.read(cx).connected_state(id, cx),
                move |id, window, cx| {
                    closing
                        .update(cx, |shell, cx| shell.disconnect(id, window, cx))
                        .ok();
                },
                window,
                cx,
            );
        }
        ShellEvent::SetSafeMode { id, mode } => {
            connections::set_safe_mode(profiles, id, *mode, window, cx);
        }
        ShellEvent::MoveToGroup { id, group } => {
            connections::move_to_group(profiles, id, group.as_deref(), window, cx);
        }
        ShellEvent::OpenConnections(open) => {
            if let Err(error) = last_session::record(open.clone(), cx) {
                window.push_toast(
                    cx,
                    Toast::new("Could not save the open connections")
                        .description(error.to_string())
                        .variant(ToastVariant::Warning),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use kagi_core::{
        ConnectionProfile, Engine, MemorySecrets, MemoryStore, ProfileDraft, Settings,
    };

    use super::*;

    /// The window opened with the `saved` connections, showing `notices` and connecting `reopen`.
    fn opened(
        saved: Vec<ConnectionProfile>,
        notices: Vec<Toast>,
        reopen: Vec<ConnectionId>,
        cx: &mut TestAppContext,
    ) -> Entity<Shell> {
        cx.update(|cx| {
            ui::init(cx);
            crate::views::workspace::init(cx);
            crate::views::shell::init(cx);
            crate::state::app_settings::init_in_memory(Settings::default(), cx);
            let profiles = cx.new(|_| {
                Profiles::open(
                    Box::new(MemoryStore::with(saved)),
                    Box::new(MemorySecrets::default()),
                )
                .unwrap()
            });
            open(&profiles, notices, reopen, cx);
        });
        cx.run_until_parked();
        cx.update(|cx| cx.global::<Current>().1.upgrade().unwrap())
    }

    #[gpui::test]
    fn the_last_sessions_connections_open_with_the_window(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shop.db");
        std::fs::write(&file, "").unwrap();
        let shop = ConnectionId("shop".into());
        let profile = ProfileDraft {
            name: "shop".into(),
            host: file.to_string_lossy().into_owned(),
            ..ProfileDraft::new(Engine::Sqlite)
        }
        .build(shop.clone())
        .unwrap();
        let shell = opened(vec![profile], Vec::new(), vec![shop.clone()], cx);
        assert!(shell.read_with(cx, |shell, _| shell.is_open(&shop)));
    }

    #[gpui::test]
    fn what_the_start_has_to_say_shows_in_the_window(cx: &mut TestAppContext) {
        opened(
            Vec::new(),
            vec![Toast::new("Settings could not be loaded")],
            Vec::new(),
            cx,
        );
        let window = cx.windows()[0].downcast::<Root>().unwrap();
        let titles: Vec<String> = window
            .update(cx, |root, _, _| {
                root.toasts()
                    .map(|(_, toast)| toast.title().to_string())
                    .collect()
            })
            .unwrap();
        assert_eq!(titles, ["Settings could not be loaded"]);
    }

    #[gpui::test]
    fn a_connect_that_fails_keeps_the_window(cx: &mut TestAppContext) {
        let shop = ConnectionId("shop".into());
        let shell = opened(Vec::new(), Vec::new(), Vec::new(), cx);
        // No such profile: the connect fails at once, nothing else is open.
        shell.update(cx, |shell, cx| shell.start_connecting(&shop, cx));
        cx.run_until_parked();
        assert!(!shell.read_with(cx, |shell, _| shell.is_connecting(&shop)));
        assert_eq!(cx.windows().len(), 1, "the same window, to pick another");

        // Failing behind another page says so in a toast, which the window's root holds.
        shell.update(cx, |shell, cx| shell.start_connecting(&shop, cx));
        let window = cx.windows()[0];
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| shell.show_settings(None, window, cx));
            })
            .unwrap();
        cx.update(|cx| connect_failed(&shop, None, Some("refused".into()), cx));
        cx.run_until_parked();
        // Cmd+W's way in as well.
        cx.update(close_if_front);
        cx.run_until_parked();
    }
}
