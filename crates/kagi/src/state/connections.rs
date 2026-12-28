//! Saved connections: connecting with one, and the dialogs that edit, move and delete them.

use std::sync::Arc;

use gpui::{App, Entity, Focusable, PromptLevel, Window, prelude::*, px};
use kagi_core::{
    ConnectionId, ConnectionProfile, Engine, Error, History, OpenTabs, Profiles, SafeMode,
    SecretStore, Session, password_of, registry_secret_of, service_of,
};
use ui::prelude::*;

use crate::views::{
    connection_dialog::{ConnectionDialog, FORM_WIDTH},
    connection_form::{ConnectionForm, ConnectionFormEvent},
    shell::{NewFrom, Opened, Shell},
    workspace::Kept,
};
use crate::{
    platform::{approval, storage},
    state::{
        app_settings, last_session,
        session::{LiveSession, Reopen, ToolRunner},
    },
    windows::{confirm, workspace_window},
};

/// Shows the connection form on saved profile `id` in `shell`.
pub fn edit_connection(
    profiles: &Entity<Profiles>,
    shell: &Entity<Shell>,
    id: &ConnectionId,
    window: &mut Window,
    cx: &mut App,
) {
    if shell.update(cx, |shell, cx| shell.resume_form(id, window, cx)) {
        return;
    }
    let original = profiles.read(cx).get(id).cloned();
    if let Some(dialog) = edit_dialog(profiles, id, window, cx) {
        show_form(profiles, shell, original, dialog, window, cx);
    }
}

/// `None` when the profile is gone.
fn edit_dialog(
    profiles: &Entity<Profiles>,
    id: &ConnectionId,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<ConnectionDialog>> {
    let profile = profiles.read(cx).get(id).cloned()?;
    let saved_password = match profiles.read(cx).password(id) {
        Ok(password) => password,
        Err(error) => {
            show_error(window, cx, "Could not read the saved password", &error);
            None
        }
    };
    let groups = profiles.read(cx).groups().to_vec();
    let registry_secret = match profiles.read(cx).registry_secret(id) {
        Ok(secret) => secret,
        Err(error) => {
            show_error(
                window,
                cx,
                "Could not read the saved registry secret",
                &error,
            );
            None
        }
    };
    let form = cx.new(|cx| {
        ConnectionForm::edit(&profile, saved_password, window, cx)
            .with_groups(groups)
            .with_registry_secret(registry_secret, cx)
    });
    Some(cx.new(|cx| ConnectionDialog::with_form(form, window, cx)))
}

/**
 * Deletes group `name`. One with connections asks first whether they go with it or stay, in no
 * group; going, each is disconnected first through `disconnect` (`state` says whether it is open,
 * so the question warns of unapplied edits).
 */
pub fn delete_group(
    profiles: &Entity<Profiles>,
    name: &str,
    state: impl Fn(&ConnectionId, &mut App) -> Connected,
    disconnect: impl Fn(&ConnectionId, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let members: Vec<ConnectionId> = profiles
        .read(cx)
        .in_group(name)
        .into_iter()
        .map(|profile| profile.id.clone())
        .collect();
    if members.is_empty() {
        remove_group(profiles, name, window, cx);
        return;
    }
    let (count, them, their) = match members.len() {
        1 => ("1 connection".to_owned(), "it", "its"),
        n => (format!("{n} connections"), "them", "their"),
    };
    let open = members.iter().map(|id| state(id, cx)).collect::<Vec<_>>();
    let closing = if open.contains(&Connected::WithEdits) {
        " Open ones are disconnected first, discarding changes that were not applied or committed."
    } else if open.contains(&Connected::Yes) {
        " Open ones are disconnected first."
    } else {
        ""
    };
    let (profiles, name) = (profiles.clone(), name.to_owned());
    confirm::choose(
        PromptLevel::Warning,
        &format!("Delete the group \u{201c}{name}\u{201d}?"),
        &format!(
            "It holds {count}. Keep {them} out of any group, or delete {them} too with \
             {their} saved passwords; your data is not touched.{closing}"
        ),
        &["Keep connections", &format!("Delete {count} too")],
        move |choice, window, cx| {
            if choice == 1 {
                for id in &members {
                    delete(
                        &profiles,
                        id,
                        &|window: &mut Window, cx: &mut App| disconnect(id, window, cx),
                        window,
                        cx,
                    );
                }
            }
            remove_group(&profiles, &name, window, cx);
        },
        window,
        cx,
    );
}

fn remove_group(profiles: &Entity<Profiles>, name: &str, window: &mut Window, cx: &mut App) {
    let removed = change(profiles, cx, |profiles| profiles.delete_group(name));
    match removed {
        Ok(()) => {
            window.push_toast(
                cx,
                Toast::new(format!("Deleted the group \u{201c}{name}\u{201d}"))
                    .variant(ToastVariant::Success),
            );
        }
        Err(error) => show_error(window, cx, "Could not delete the group", &error),
    }
}

/// Shows the new connection form in `shell`, and connects with the profile once it is saved.
pub fn new_connection(
    profiles: &Entity<Profiles>,
    shell: &Entity<Shell>,
    from: &NewFrom,
    window: &mut Window,
    cx: &mut App,
) {
    let groups = profiles.read(cx).groups().to_vec();
    let dialog = cx.new(|cx| {
        let mut dialog =
            ConnectionDialog::choose_engine(Engine::Postgres, window, cx).with_groups(groups);
        match from {
            NewFrom::Picker => {}
            NewFrom::Type(database) => dialog.fill(database, window, cx),
            NewFrom::Url(url) => dialog.fill_from_url(url, window, cx),
        }
        dialog
    });
    show_form(profiles, shell, None, dialog, window, cx);
}

/**
 * Opens a session with a saved profile, on another `database` of its server or its own, on a
 * background thread and adds it to the workspace window, unless the window no longer waits for
 * `attempt` by then.
 */
pub fn connect(
    profiles: &Entity<Profiles>,
    id: &ConnectionId,
    database: Option<String>,
    attempt: u64,
    cx: &mut App,
) {
    let Some(profile) = profiles.read(cx).get(id).cloned() else {
        workspace_window::connect_failed(id, database, None, cx);
        return;
    };
    let (password, registry_secret) = match saved_secrets(profiles, id, cx) {
        Ok(secrets) => secrets,
        Err(error) => {
            workspace_window::connect_failed(id, database, Some(error.to_string()), cx);
            return;
        }
    };

    let opening = ConnectionProfile {
        database: database.clone().or_else(|| profile.database.clone()),
        ..profile.clone()
    };
    // Another database's session keeps its tabs and history apart.
    let kept_as = profile.id.kept_as(database.as_deref());
    // Another database's session never lists them; its connection's does.
    let list_databases = database.is_none() && profile.lists_databases();
    let reopen = reopener(opening.clone(), profiles.read(cx).secrets());
    let tools_for = opening.clone();
    let started = std::time::Instant::now();
    let (tunnel_up, tunnelled) = futures::channel::oneshot::channel();
    let dialled = cx.background_executor().spawn(async move {
        kagi_drivers::connect_telling(
            &opening,
            password.as_deref(),
            registry_secret.as_deref(),
            || {
                // Nobody waits for it once the attempt is given up.
                tunnel_up.send(started.elapsed()).ok();
            },
        )
    });
    let read = move |mut session: Box<dyn Session>| {
        let catalog = session.catalog()?;
        /*
         * A server that won't list its databases still opens; the sidebar
         * then shows the connected one's schemas only.
         */
        let databases = if list_databases {
            session.databases().ok().flatten()
        } else {
            None
        };
        let (history, history_error) = History::open(storage::history_store(&kept_as));
        let (tabs, tabs_error) = OpenTabs::open(storage::tabs_store(&kept_as));
        let (chat, chat_error) = storage::saved_chat(&kept_as);
        let errors = [history_error, tabs_error, chat_error];
        let errors: Vec<Error> = errors.into_iter().flatten().collect();
        let kept = Kept::new(history, tabs, chat);
        Ok::<_, Error>((session, catalog, databases, kept, errors))
    };
    let profiles = profiles.clone();
    cx.spawn(async move |cx| {
        // Dropped unsent when there is no tunnel, or it failed.
        let tunnel = tunnelled.await.ok();
        if let Some(took) = tunnel {
            cx.update(|cx| workspace_window::connect_step_done(attempt, took, cx));
        }
        let result = match dialled.await {
            Ok(session) => {
                let took = started.elapsed().saturating_sub(tunnel.unwrap_or_default());
                cx.update(|cx| workspace_window::connect_step_done(attempt, took, cx));
                cx.background_executor()
                    .spawn(async move { read(session) })
                    .await
            }
            Err(error) => Err(error),
        };
        cx.update(|cx| {
            if !workspace_window::awaits(attempt, cx) {
                /*
                 * Dropping the session closes it (and its tunnel), which can
                 * wait on the network: not here, on the UI thread.
                 */
                cx.background_executor()
                    .spawn(async move { drop(result) })
                    .detach();
                return;
            }
            match result {
                Ok((session, catalog, databases, kept, errors)) => {
                    // Its own database, not another: the home page lists it first.
                    let own = database.is_none().then(|| profile.id.clone());
                    let profile = note_database_type(&profiles, profile, &*session, cx);
                    let opened = Opened {
                        profile,
                        database,
                        session: live(session, reopen, tools_for, &profiles, cx),
                        catalog,
                        databases,
                        kept,
                    };
                    workspace_window::add(opened, cx);
                    report_unloaded(errors, cx);
                    if let Some(id) = own {
                        note_opened(&id, cx);
                    }
                }
                Err(error) => {
                    let why = Some(error.to_string());
                    workspace_window::connect_failed(&profile.id, database, why, cx);
                }
            }
        });
    })
    .detach();
}

/**
 * Marks `profile` as the database type its server says it is, and saves it so. The saved profile
 * as it is now is marked, not the copy taken when connecting began, so an edit made meanwhile
 * stays and a deleted one stays gone.
 */
fn note_database_type(
    profiles: &Entity<Profiles>,
    profile: ConnectionProfile,
    session: &dyn Session,
    cx: &mut App,
) -> ConnectionProfile {
    let Some(found) = session
        .database_type()
        .and_then(|name| service_of(profile.engine, Some(name)))
    else {
        return profile;
    };
    let Some(current) = profiles
        .read(cx)
        .get(&profile.id)
        .filter(|current| current.database_type.is_none() && current.engine == profile.engine)
        .cloned()
    else {
        return profile;
    };
    let marked = ConnectionProfile {
        database_type: Some(found.name.to_owned()),
        ..current
    };
    let saved = change(profiles, cx, |profiles| profiles.save(marked.clone(), None));
    match saved {
        Ok(_) => marked,
        Err(error) => {
            workspace_window::with_window(cx, |window, cx| {
                show_error(window, cx, "Could not save the connection", &error);
            });
            profile
        }
    }
}

fn note_opened(id: &ConnectionId, cx: &mut App) {
    if let Err(error) = last_session::opened(id, cx) {
        workspace_window::with_window(cx, |window, cx| {
            show_error(window, cx, "Could not save the recent connections", &error);
        });
    }
}

fn saved_secrets(
    profiles: &Entity<Profiles>,
    id: &ConnectionId,
    cx: &App,
) -> kagi_core::Result<(Option<String>, Option<String>)> {
    let profiles = profiles.read(cx);
    Ok((profiles.password(id)?, profiles.registry_secret(id)?))
}

/// The password is read from `secrets` then, never held meanwhile.
fn reopener(opening: ConnectionProfile, secrets: Arc<dyn SecretStore>) -> Reopen {
    Arc::new(move || {
        let password = password_of(&opening, &*secrets)?;
        let registry_secret = registry_secret_of(&opening, &*secrets)?;
        kagi_drivers::connect_secrets(&opening, password.as_deref(), registry_secret.as_deref())
    })
}

/**
 * The tools are built once the session opened, as its server says it is: a `CockroachDB` one
 * answering as PostgreSQL has no dumps.
 */
fn live(
    session: Box<dyn Session>,
    reopen: Reopen,
    opening: ConnectionProfile,
    profiles: &Entity<Profiles>,
    cx: &App,
) -> LiveSession {
    let found = session.database_type().map(str::to_owned);
    let opening = ConnectionProfile {
        database_type: opening.database_type.clone().or(found),
        ..opening
    };
    let tools = tool_runner(opening, profiles.read(cx).secrets());
    LiveSession::new(session)
        .reopening(reopen)
        .with_tools(tools)
}

/**
 * Dumps or restores `opening`'s database with its engine's tools; the password is read from
 * `secrets` then, never held meanwhile.
 */
pub(crate) fn tool_runner(opening: ConnectionProfile, secrets: Arc<dyn SecretStore>) -> ToolRunner {
    Arc::new(move |task, path, on_line, cancel| {
        let password = password_of(&opening, &*secrets)?;
        kagi_drivers::run_task(&opening, password.as_deref(), task, path, on_line, cancel)
    })
}

fn report_unloaded(errors: Vec<Error>, cx: &mut App) {
    workspace_window::with_window(cx, |window, cx| {
        for error in errors {
            window.push_toast(
                cx,
                Toast::new("Saved tabs or history could not be loaded")
                    .description(format!(
                        "{error}. Nothing will be saved over it this session."
                    ))
                    .variant(ToastVariant::Warning),
            );
        }
    });
}

fn save_profile(
    profiles: &Entity<Profiles>,
    profile: &ConnectionProfile,
    (password, registry_secret): (Option<&str>, Option<&str>),
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let saved = change(profiles, cx, |profiles| {
        profiles.save_with_registry(profile.clone(), password, registry_secret)
    });
    match saved {
        Err(error) => {
            show_error(window, cx, "Could not save the connection", &error);
            false
        }
        Ok(warning) => {
            window.push_toast(
                cx,
                Toast::new(format!("Saved \u{201c}{}\u{201d}", profile.name))
                    .variant(ToastVariant::Success),
            );
            show_leftover(window, cx, warning);
            true
        }
    }
}

/// Saves a copy of connection `id`, password included; the copy's id, if it was saved.
pub fn duplicate(
    profiles: &Entity<Profiles>,
    id: &ConnectionId,
    window: &mut Window,
    cx: &mut App,
) -> Option<ConnectionId> {
    let original = profiles.read(cx).get(id).cloned()?;
    let (password, registry_secret) = match saved_secrets(profiles, id, cx) {
        Ok(secrets) => secrets,
        Err(error) => {
            show_error(window, cx, "Could not read the saved password", &error);
            return None;
        }
    };
    let copy = ConnectionProfile {
        id: ConnectionId(uuid::Uuid::new_v4().to_string()),
        name: format!("{} copy", original.name),
        password: None,
        ..original
    };
    let secrets = (password.as_deref(), registry_secret.as_deref());
    let saved = save_profile(profiles, &copy, secrets, window, cx);
    saved.then_some(copy.id)
}

/// `edited` with what the sidebar and title bar changed on `current` since the form opened on `original`, where the form left it alone.
fn keeping_outside_changes(
    edited: &ConnectionProfile,
    original: &ConnectionProfile,
    current: &ConnectionProfile,
) -> ConnectionProfile {
    let mut kept = edited.clone();
    if edited.group == original.group {
        kept.group.clone_from(&current.group);
    }
    if edited.safe_mode == original.safe_mode {
        kept.safe_mode = current.safe_mode;
    }
    kept
}

/// A new connection (`original`, the one edited, none) connects once saved; a failed save keeps the form.
fn show_form(
    profiles: &Entity<Profiles>,
    shell: &Entity<Shell>,
    original: Option<ConnectionProfile>,
    content: Entity<ConnectionDialog>,
    window: &mut Window,
    cx: &mut App,
) {
    // Weak: the shell holds the form.
    let (profiles, shown) = (profiles.clone(), shell.downgrade());
    let connects = original.is_none();
    window
        .subscribe(
            &content,
            cx,
            move |_, event: &ConnectionFormEvent, window, cx| {
                let ConnectionFormEvent::Saved {
                    profile,
                    password,
                    registry_secret,
                } = event
                else {
                    shown
                        .update(cx, |shell, cx| shell.give_up_form(window, cx))
                        .ok();
                    return;
                };
                let secrets = (password.as_deref(), registry_secret.as_deref());
                let current = profiles.read(cx).get(&profile.id);
                let profile = &match (&original, current) {
                    (Some(original), Some(current)) => {
                        keeping_outside_changes(profile, original, current)
                    }
                    _ => (**profile).clone(),
                };
                if save_profile(&profiles, profile, secrets, window, cx) {
                    shown
                        .update(cx, |shell, cx| {
                            shell.close_form(window, cx);
                            if connects {
                                shell.start_connecting(&profile.id, cx);
                            }
                        })
                        .ok();
                }
            },
        )
        .detach();
    shell.update(cx, |shell, cx| shell.show_form(content, window, cx));
}

/**
 * Asks before deleting a profile and its saved password, unless that warning is turned off (and
 * no unapplied edits would go with it while their own warning is on).
 */
pub fn confirm_delete(
    profiles: &Entity<Profiles>,
    id: &ConnectionId,
    open: Connected,
    disconnect: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(name) = profiles.read(cx).get(id).map(|p| p.name.clone()) else {
        return;
    };
    let asks = app_settings::current(cx).confirm;
    let ask = asks.delete_connection || (open == Connected::WithEdits && asks.discard_edits);
    if !ask {
        delete(profiles, id, &disconnect, window, cx);
        return;
    }
    let profiles = profiles.clone();
    let id = id.clone();
    let description = match open {
        Connected::No => "",
        Connected::Yes => " It is disconnected first.",
        Connected::WithEdits => {
            " It is disconnected first, discarding changes that were not applied or committed."
        }
    };
    let description = format!(
        "The connection and its saved password are removed. Your data is not touched.{description}"
    );
    confirm::confirm(
        PromptLevel::Warning,
        &format!("Delete \u{201c}{name}\u{201d}?"),
        &description,
        "Delete",
        move |window, cx| delete(&profiles, &id, &disconnect, window, cx),
        window,
        cx,
    );
}

fn delete(
    profiles: &Entity<Profiles>,
    id: &ConnectionId,
    disconnect: &dyn Fn(&mut Window, &mut App),
    window: &mut Window,
    cx: &mut App,
) {
    /*
     * Its sessions end before it goes, so none outlives the connection it
     * belongs to.
     */
    disconnect(window, cx);
    let removed = change(profiles, cx, |profiles| profiles.remove(id));
    match removed {
        Err(error) => show_error(window, cx, "Could not delete the connection", &error),
        Ok(warning) => {
            // Its backups' schedule and log go with it; their files stay.
            if let Some(backups) = crate::state::backups::current(cx) {
                backups.update(cx, |backups, cx| backups.forget(id, cx));
            }
            show_leftover(window, cx, warning);
        }
    }
}

/// Whether a connection being deleted is open, and with what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connected {
    /// Not connected.
    No,
    /// Connected, with nothing to lose.
    Yes,
    /// Connected, with table changes not yet applied.
    WithEdits,
}

/// Asks for a new name for the group `name`, then renames it.
pub fn ask_group_name(profiles: &Entity<Profiles>, name: &str, window: &mut Window, cx: &mut App) {
    let input = cx.new(|cx| {
        let mut input = TextInput::new(window, cx).placeholder("Group name").small();
        input.set_text(name.to_owned(), cx);
        input
    });
    let rename = {
        let (profiles, input, from) = (profiles.clone(), input.clone(), name.to_owned());
        move |window: &mut Window, cx: &mut App| {
            let to = input.read(cx).text().trim().to_owned();
            // A blank name would delete the group without asking.
            if !to.is_empty() && regroup(&profiles, &from, &to, window, cx) {
                window.close_dialog(cx);
            }
        }
    };
    let on_submit = rename.clone();
    window
        .subscribe(&input, cx, move |_, event: &InputEvent, window, cx| {
            if let InputEvent::Submit(_) = event {
                on_submit(window, cx);
            }
        })
        .detach();
    let (shown, name) = (input.clone(), name.to_owned());
    window.open_dialog(cx, move |dialog, _, _| {
        let rename = rename.clone();
        dialog
            .title(format!("Rename \u{201c}{name}\u{201d}"))
            .description("Its connections move with it. A name already in use merges the groups.")
            .width(px(FORM_WIDTH))
            .child(shown.clone())
            .footer(
                Button::new("cancel-rename")
                    .label("Cancel")
                    .outline()
                    .xsmall()
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .footer(
                Button::new("confirm-rename")
                    .label("Rename")
                    .xsmall()
                    .on_click(move |_, window, cx| rename(window, cx)),
            )
    });
    let focus = input.read(cx).focus_handle(cx);
    focus.focus(window, cx);
}

/// Puts connection `id` in `group` (none when `None` or blank); whether it moved.
pub fn move_to_group(
    profiles: &Entity<Profiles>,
    id: &ConnectionId,
    group: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(profile) = profiles.read(cx).get(id).cloned() else {
        return false;
    };
    let group = group.map(str::trim).filter(|group| !group.is_empty());
    let moved = ConnectionProfile {
        group: group.map(str::to_owned),
        ..profile
    };
    // No password given: the saved one stays.
    let saved = change(profiles, cx, |profiles| profiles.save(moved.clone(), None));
    match saved {
        Ok(warning) => {
            let said = match group {
                Some(group) => format!(
                    "Moved \u{201c}{}\u{201d} to \u{201c}{group}\u{201d}",
                    moved.name
                ),
                None => format!("Took \u{201c}{}\u{201d} out of its group", moved.name),
            };
            window.push_toast(cx, Toast::new(said).variant(ToastVariant::Success));
            show_leftover(window, cx, warning);
            true
        }
        Err(error) => {
            show_error(window, cx, "Could not change the group", &error);
            false
        }
    }
}

/**
 * Puts connection `id` in safe mode `mode`, once the system checked it's the user when that
 * guards less than an approving mode.
 */
pub fn set_safe_mode(
    profiles: &Entity<Profiles>,
    id: &ConnectionId,
    mode: SafeMode,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(profile) = profiles.read(cx).get(id).cloned() else {
        return;
    };
    if profile.safe_mode == mode {
        return;
    }
    if !profile.safe_mode.approval_to_leave(mode) {
        save_safe_mode(profiles, profile, mode, window, cx);
        return;
    }
    let (profiles, handle) = (profiles.clone(), window.window_handle());
    let approval = approval::approve(cx);
    cx.spawn(async move |cx| {
        let approved = approval.await;
        handle
            .update(cx, move |_, window, cx| match approved {
                Ok(()) => save_safe_mode(&profiles, profile, mode, window, cx),
                Err(refusal) => {
                    window.push_toast(
                        cx,
                        Toast::new("The safe mode stays")
                            .description(refusal)
                            .variant(ToastVariant::Warning),
                    );
                }
            })
            .ok();
    })
    .detach();
}

fn save_safe_mode(
    profiles: &Entity<Profiles>,
    profile: ConnectionProfile,
    mode: SafeMode,
    window: &mut Window,
    cx: &mut App,
) {
    let changed = ConnectionProfile {
        safe_mode: mode,
        ..profile
    };
    // No password given: the saved one stays.
    let saved = change(profiles, cx, |profiles| {
        profiles.save(changed.clone(), None)
    });
    match saved {
        Ok(warning) => {
            let said = format!(
                "\u{201c}{}\u{201d}: safe mode {}",
                changed.name,
                mode.label().to_lowercase()
            );
            window.push_toast(cx, Toast::new(said).variant(ToastVariant::Success));
            show_leftover(window, cx, warning);
        }
        Err(error) => show_error(window, cx, "Could not change the safe mode", &error),
    }
}

/// Asks for a new group's name, then makes it and puts connection `id` in it if one is given.
pub fn ask_new_group(
    profiles: &Entity<Profiles>,
    id: Option<&ConnectionId>,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, description) = match id {
        Some(id) => {
            let Some(name) = profiles.read(cx).get(id).map(|p| p.name.clone()) else {
                return;
            };
            (
                format!("New group for \u{201c}{name}\u{201d}"),
                "Other connections join it when dragged onto it, or from their menu.",
            )
        }
        None => (
            "New group".to_owned(),
            "Connections join it when dragged onto it, or from their menu.",
        ),
    };
    let input = cx.new(|cx| TextInput::new(window, cx).placeholder("Group name").small());
    let create = {
        let (profiles, input, id) = (profiles.clone(), input.clone(), id.cloned());
        move |window: &mut Window, cx: &mut App| {
            let group = input.read(cx).text().trim().to_owned();
            if group.is_empty() {
                return;
            }
            let exists = profiles.read(cx).groups().contains(&group);
            let made = match &id {
                Some(id) => move_to_group(&profiles, id, Some(&group), window, cx),
                None if exists => {
                    window.push_toast(
                        cx,
                        Toast::new(format!("\u{201c}{group}\u{201d} is already a group"))
                            .description("Pick another name.")
                            .variant(ToastVariant::Warning),
                    );
                    false
                }
                None => add_group(&profiles, &group, window, cx),
            };
            if made {
                window.close_dialog(cx);
            }
        }
    };
    let on_submit = create.clone();
    window
        .subscribe(&input, cx, move |_, event: &InputEvent, window, cx| {
            if let InputEvent::Submit(_) = event {
                on_submit(window, cx);
            }
        })
        .detach();
    let shown = input.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let create = create.clone();
        dialog
            .title(title.clone())
            .description(description)
            .width(px(FORM_WIDTH))
            .child(shown.clone())
            .footer(
                Button::new("cancel-new-group")
                    .label("Cancel")
                    .outline()
                    .xsmall()
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .footer(
                Button::new("confirm-new-group")
                    .label("Create")
                    .xsmall()
                    .on_click(move |_, window, cx| create(window, cx)),
            )
    });
    let focus = input.read(cx).focus_handle(cx);
    focus.focus(window, cx);
}

fn add_group(profiles: &Entity<Profiles>, name: &str, window: &mut Window, cx: &mut App) -> bool {
    let added = change(profiles, cx, |profiles| profiles.add_group(name));
    match added {
        Ok(()) => true,
        Err(error) => {
            show_error(window, cx, "Could not make the group", &error);
            false
        }
    }
}

fn regroup(
    profiles: &Entity<Profiles>,
    from: &str,
    to: &str,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let renamed = change(profiles, cx, |profiles| profiles.rename_group(from, to));
    match renamed {
        Ok(()) => true,
        Err(error) => {
            show_error(window, cx, "Could not change the group", &error);
            false
        }
    }
}

fn show_leftover(window: &mut Window, cx: &mut App, warning: Option<Error>) {
    if let Some(error) = warning {
        window.push_toast(
            cx,
            Toast::new(format!("An old password is still in {}", storage::KEYCHAIN))
                .description(format!(
                    "{error}. Remove the \u{201c}kagi\u{201d} entry in {} if you no longer need it.",
                    storage::KEYCHAIN_APP
                ))
                .variant(ToastVariant::Warning),
        );
    }
}

/// Changes the saved profiles and tells their observers, whatever came of it.
pub(crate) fn change<T>(
    profiles: &Entity<Profiles>,
    cx: &mut App,
    change: impl FnOnce(&mut Profiles) -> T,
) -> T {
    profiles.update(cx, |profiles, cx| {
        let result = change(profiles);
        cx.notify();
        result
    })
}

fn show_error(window: &mut Window, cx: &mut App, title: &str, error: &Error) {
    window.push_toast(
        cx,
        Toast::new(title.to_owned())
            .description(error.to_string())
            .variant(ToastVariant::Destructive),
    );
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;
    use crate::state::session::testing::Empty;

    #[test]
    fn saving_a_form_keeps_what_changed_outside_it_meanwhile() {
        let original = kagi_core::ProfileDraft {
            host: "db".into(),
            port: "5432".into(),
            username: "app".into(),
            ..kagi_core::ProfileDraft::new(Engine::Postgres)
        }
        .build(ConnectionId("shop".into()))
        .unwrap();
        let current = ConnectionProfile {
            group: Some("Prod".into()),
            safe_mode: SafeMode::ReadOnly,
            ..original.clone()
        };
        let renamed = ConnectionProfile {
            name: "Shop".into(),
            ..original.clone()
        };
        let saved = keeping_outside_changes(&renamed, &original, &current);
        assert_eq!(saved.name, "Shop");
        assert_eq!(saved.group, current.group);
        assert_eq!(saved.safe_mode, SafeMode::ReadOnly);

        let moved = ConnectionProfile {
            group: Some("Old".into()),
            ..original.clone()
        };
        let saved = keeping_outside_changes(&moved, &original, &current);
        assert_eq!(saved.group, moved.group, "the form's own change wins");
    }

    #[gpui::test]
    fn a_connection_found_to_be_cockroachdb_is_saved_as_one(cx: &mut TestAppContext) {
        let original = crate::dev::demo::connections()
            .into_iter()
            .find(|profile| profile.engine == Engine::Postgres)
            .expect("a PostgreSQL connection");
        let profiles = cx.new(|_| {
            kagi_core::Profiles::open(
                Box::new(kagi_core::MemoryStore::default()),
                Box::new(kagi_core::MemorySecrets::default()),
            )
            .unwrap()
        });
        profiles.update(cx, |profiles, _| {
            profiles.save(original.clone(), Some("s3cret")).unwrap();
        });

        let plain =
            cx.update(|cx| note_database_type(&profiles, original.clone(), &Empty::default(), cx));
        assert_eq!(plain.database_type, None, "a PostgreSQL server stays one");

        let marked = cx.update(|cx| {
            note_database_type(
                &profiles,
                original.clone(),
                &Empty {
                    database_type: Some(kagi_core::COCKROACH),
                },
                cx,
            )
        });
        assert_eq!(marked.database_type.as_deref(), Some("CockroachDB"));
        assert_eq!(marked.name, original.name);
        profiles.read_with(cx, |profiles, _| {
            let saved = profiles.get(&original.id).expect("saved");
            assert_eq!(saved.type_label(), "CockroachDB");
            assert_eq!(
                profiles.password(&original.id).unwrap().as_deref(),
                Some("s3cret"),
                "its password stays"
            );
        });

        let renamed = ConnectionProfile {
            name: "renamed".into(),
            database_type: None,
            ..original.clone()
        };
        profiles.update(cx, |profiles, _| {
            profiles.save(renamed, None).unwrap();
        });
        let marked = cx.update(|cx| {
            note_database_type(
                &profiles,
                original.clone(),
                &Empty {
                    database_type: Some(kagi_core::COCKROACH),
                },
                cx,
            )
        });
        assert_eq!(marked.name, "renamed");
        profiles.update(cx, |profiles, _| {
            profiles.remove(&original.id).unwrap();
        });
        cx.update(|cx| {
            note_database_type(
                &profiles,
                original.clone(),
                &Empty {
                    database_type: Some(kagi_core::COCKROACH),
                },
                cx,
            )
        });
        assert!(profiles.read_with(cx, |p, _| p.get(&original.id).is_none()));
    }

    #[gpui::test]
    fn duplicate_saves_a_copy_with_a_new_id_and_the_password(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ui::init(cx);
            crate::views::shell::init(cx);
            crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
        });
        let original = crate::dev::demo::connections()
            .into_iter()
            .find(|profile| !profile.engine.is_file_based())
            .expect("a server connection");
        let profiles = cx.new(|_| {
            kagi_core::Profiles::open(
                Box::new(kagi_core::MemoryStore::default()),
                Box::new(kagi_core::MemorySecrets::default()),
            )
            .unwrap()
        });
        profiles.update(cx, |profiles, _| {
            profiles.save(original.clone(), Some("s3cret")).unwrap();
        });
        let window = cx.add_window(|window, cx| {
            let shell = cx.new(|cx| Shell::new(profiles.clone(), window, cx));
            Root::new(shell, window, cx)
        });
        let window: gpui::AnyWindowHandle = window.into();
        let copy = cx
            .update_window(window, |_, window, cx| {
                duplicate(&profiles, &original.id, window, cx)
            })
            .unwrap()
            .expect("the copy was saved");
        profiles.read_with(cx, |profiles, _| {
            assert_ne!(copy, original.id);
            assert_eq!(profiles.list().len(), 2);
            let saved = profiles.get(&copy).expect("the copy is saved");
            assert_eq!(saved.name, format!("{} copy", original.name));
            assert_eq!(saved.host, original.host);
            assert_eq!(profiles.password(&copy).unwrap().as_deref(), Some("s3cret"));
        });
    }

    #[gpui::test]
    fn the_safe_mode_changes_and_leaving_an_approving_one_takes_the_check(cx: &mut TestAppContext) {
        use crate::platform::approval::{Approver, Refusal};

        cx.update(|cx| {
            ui::init(cx);
            crate::views::shell::init(cx);
            crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
        });
        let original = crate::dev::demo::connections()
            .into_iter()
            .next()
            .expect("a connection");
        let profiles = cx.new(|_| {
            kagi_core::Profiles::open(
                Box::new(kagi_core::MemoryStore::default()),
                Box::new(kagi_core::MemorySecrets::default()),
            )
            .unwrap()
        });
        profiles.update(cx, |profiles, _| {
            let off = ConnectionProfile {
                safe_mode: SafeMode::Off,
                ..original.clone()
            };
            profiles.save(off, Some("s3cret")).unwrap();
        });
        let window = cx.add_window(|window, cx| {
            let shell = cx.new(|cx| Shell::new(profiles.clone(), window, cx));
            Root::new(shell, window, cx)
        });
        let window: gpui::AnyWindowHandle = window.into();
        let set = |mode, cx: &mut TestAppContext| {
            cx.update_window(window, |_, window, cx| {
                set_safe_mode(&profiles, &original.id, mode, window, cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        let saved = |cx: &mut TestAppContext| {
            profiles.read_with(cx, |profiles, _| {
                profiles.get(&original.id).unwrap().safe_mode
            })
        };

        set(SafeMode::Approve, cx);
        assert_eq!(saved(cx), SafeMode::Approve, "guarding more needs nothing");
        let approver =
            |answer: Result<(), Refusal>| Approver(std::rc::Rc::new(move || answer.clone()));
        cx.update(|cx| cx.set_global(approver(Err("The check was cancelled.".into()))));
        set(SafeMode::Off, cx);
        let kept = if kagi_core::SYSTEM_APPROVAL {
            SafeMode::Approve
        } else {
            SafeMode::Off
        };
        assert_eq!(saved(cx), kept, "not approved, it stays");
        cx.update(|cx| cx.set_global(approver(Ok(()))));
        set(SafeMode::Ask, cx);
        assert_eq!(saved(cx), SafeMode::Ask, "approved, it changes");
        profiles.read_with(cx, |profiles, _| {
            assert_eq!(
                profiles.password(&original.id).unwrap().as_deref(),
                Some("s3cret")
            );
        });
    }

    #[gpui::test]
    fn moving_to_a_group_keeps_the_password_and_no_group_takes_it_out(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ui::init(cx);
            crate::views::shell::init(cx);
            crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
        });
        let original = crate::dev::demo::connections()
            .into_iter()
            .find(|profile| !profile.engine.is_file_based())
            .expect("a server connection");
        let id = original.id.clone();
        let profiles = cx.new(|_| {
            kagi_core::Profiles::open(
                Box::new(kagi_core::MemoryStore::default()),
                Box::new(kagi_core::MemorySecrets::default()),
            )
            .unwrap()
        });
        profiles.update(cx, |profiles, _| {
            profiles.save(original, Some("s3cret")).unwrap();
        });
        let window = cx.add_window(|window, cx| {
            let shell = cx.new(|cx| Shell::new(profiles.clone(), window, cx));
            Root::new(shell, window, cx)
        });
        let window: gpui::AnyWindowHandle = window.into();
        let group = |cx: &mut TestAppContext| {
            profiles.read_with(cx, |profiles, _| {
                profiles.get(&id).and_then(|p| p.group.clone())
            })
        };

        cx.update_window(window, |_, window, cx| {
            assert!(move_to_group(&profiles, &id, Some(" Work "), window, cx));
        })
        .unwrap();
        assert_eq!(group(cx).as_deref(), Some("Work"), "trimmed");
        assert_eq!(
            profiles.read_with(cx, |profiles, _| profiles.password(&id).unwrap()),
            Some("s3cret".to_owned())
        );

        cx.update_window(window, |_, window, cx| {
            assert!(move_to_group(&profiles, &id, None, window, cx));
        })
        .unwrap();
        assert_eq!(group(cx), None);
        assert_eq!(
            profiles.read_with(cx, |profiles, _| profiles.groups().to_vec()),
            ["Work"],
            "the group stays without its last connection"
        );
    }

    #[gpui::test]
    fn deleting_a_group_asks_whether_its_connections_go_too(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ui::init(cx);
            crate::views::shell::init(cx);
            crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
        });
        let servers: Vec<ConnectionProfile> = crate::dev::demo::connections()
            .into_iter()
            .filter(|profile| !profile.engine.is_file_based())
            .take(2)
            .collect();
        let (kept, gone) = (servers[0].id.clone(), servers[1].id.clone());
        let profiles = cx.new(|_| {
            kagi_core::Profiles::open(
                Box::new(kagi_core::MemoryStore::default()),
                Box::new(kagi_core::MemorySecrets::default()),
            )
            .unwrap()
        });
        profiles.update(cx, |profiles, _| {
            let mut first = servers[0].clone();
            first.group = Some("Work".into());
            profiles.save(first, None).unwrap();
            let mut second = servers[1].clone();
            second.group = Some("Old".into());
            profiles.save(second, Some("s3cret")).unwrap();
        });
        let window = cx.add_window(|window, cx| {
            let shell = cx.new(|cx| Shell::new(profiles.clone(), window, cx));
            Root::new(shell, window, cx)
        });
        let window: gpui::AnyWindowHandle = window.into();
        let delete = |name: &str, answer: &str, cx: &mut TestAppContext| {
            cx.update_window(window, |_, window, cx| {
                delete_group(
                    &profiles,
                    name,
                    |_, _| Connected::No,
                    |_, _, _| {},
                    window,
                    cx,
                );
            })
            .unwrap();
            cx.run_until_parked();
            assert!(cx.has_pending_prompt(), "it asks");
            cx.simulate_prompt_answer(answer);
            cx.run_until_parked();
        };

        delete("Work", "Keep connections", cx);
        profiles.read_with(cx, |profiles, _| {
            assert_eq!(profiles.groups(), ["Old"]);
            assert_eq!(profiles.get(&kept).and_then(|p| p.group.clone()), None);
        });

        delete("Old", "Delete 1 connection too", cx);
        profiles.read_with(cx, |profiles, _| {
            assert_eq!(profiles.groups(), Vec::<String>::new());
            assert!(profiles.get(&gone).is_none(), "its connection went too");
            assert!(profiles.get(&kept).is_some());
        });
    }
}
