/*!
 * Updates: the app looks for a newer release at start and every few hours, or when asked, and
 * offers it in a toast and the title bar's button. Copies that can install it do, then restart
 * into it; any other is only told. The first start of a new version says what it changed.
 */

mod flatpak;
mod install;
mod mac;
mod notes;

use std::time::Duration;

use gpui::{AnyWindowHandle, App, Global, SharedString, Window, actions, div};
use kagi_core::{Offer, Release, ReleaseAsset, Result, Version};
use ui::{Toast, ToastId, ToastVariant, prelude::*};

use crate::{
    state::{app_settings, last_session},
    windows::{window_options, workspace_window},
};

use install::{Install, Staged};

actions!(
    kagi,
    [
        /// Looks for a newer release now, saying what it found.
        CheckForUpdates
    ]
);

/// Lets the app start before the first look.
const FIRST_CHECK: Duration = Duration::from_secs(10);
const EVERY: Duration = Duration::from_hours(6);

/// What updating is up to; the title bar observes it.
#[derive(Default)]
pub struct Updater {
    checking: bool,
    /// The newest version offered, so a timed check doesn't offer it again.
    offered: Option<Version>,
    pending: Option<Pending>,
    notes: String,
}

impl Global for Updater {}

#[derive(Clone)]
enum Pending {
    Offered(Offer),
    Downloading(Version),
    Ready(Version, Staged),
}

/// What the title bar's update button shows while an update waits.
pub struct UpdateButton {
    /// Its label.
    pub label: SharedString,
    /// What pressing it does.
    pub tooltip: SharedString,
    /// The update is downloading: the button spins and does nothing.
    pub busy: bool,
}

/// The title bar's update button, while an update waits.
pub fn button(cx: &App) -> Option<UpdateButton> {
    let pending = cx.try_global::<Updater>()?.pending.as_ref()?;
    let (label, tooltip, busy) = match pending {
        Pending::Offered(Offer::Install { version, .. }) => (
            "Update".to_owned(),
            format!("Download Kagi {version} (you have {})", current()),
            false,
        ),
        Pending::Offered(Offer::Announce { version, .. }) => (
            "Update".to_owned(),
            if matches!(install::installed(), Install::Snap) {
                format!("Kagi {version} is out: update it in the App Center")
            } else {
                format!("Kagi {version} is out: see what's new")
            },
            false,
        ),
        Pending::Downloading(version) => (
            "Updating\u{2026}".to_owned(),
            format!("Getting Kagi {version} ready"),
            true,
        ),
        Pending::Ready(version, _) => (
            "Restart to update".to_owned(),
            format!("Restart into Kagi {version}"),
            false,
        ),
    };
    Some(UpdateButton {
        label: label.into(),
        tooltip: tooltip.into(),
        busy,
    })
}

/// The title bar's Update button element, in every window with a title bar.
pub fn title_button(cx: &App) -> Option<impl IntoElement + use<>> {
    let update = button(cx)?;
    Some(
        div().debug_selector(|| "title-update".into()).child(
            Button::new("title-update")
                .label(update.label)
                .icon(IconName::Download)
                .xsmall()
                .loading(update.busy)
                .disabled(update.busy)
                .tooltip(update.tooltip)
                .on_click(|_, window, cx| press(window, cx)),
        ),
    )
}

/// The update button pressed: shows what's new, or restarts into a downloaded update.
pub fn press(window: &mut Window, cx: &mut App) {
    let install = install::installed();
    let pending = cx.try_global::<Updater>().and_then(|u| u.pending.clone());
    match pending {
        Some(Pending::Offered(offer)) => notes::show(offer, install, window, cx),
        Some(Pending::Ready(_, staged)) => restart(staged, cx),
        Some(Pending::Downloading(_)) | None => {}
    }
}

/// Says that Kagi was updated since it last ran, with what changed, unless the settings say not to.
pub fn whats_new(cx: &mut App) -> Option<Toast> {
    let before = last_session::updated_from(current(), cx)?;
    app_settings::current(cx)
        .updates
        .whats_new
        .then(|| updated(before))
}

/// The toast of an update from `before`.
fn updated(before: Version) -> Toast {
    let notes = kagi_core::release_notes(notes::CHANGELOG, |v| v > before && v <= current());
    Toast::new(format!("Kagi was updated to {}", current()))
        .variant(ToastVariant::Success)
        .persistent()
        .action("What's new", move |window, cx| {
            notes::show_installed(&notes, window, cx);
        })
}

/// Shows this version's release notes in the front window.
pub fn show_release_notes(cx: &mut App) {
    // Deferred: the action may come from inside the window's own update.
    cx.defer(|cx| {
        if let Some(window) = window_options::front(cx) {
            let notes = kagi_core::release_notes(notes::CHANGELOG, |v| v == current());
            window
                .update(cx, |_, window, cx| {
                    notes::show_installed(&notes, window, cx);
                })
                .ok();
        }
    });
}

fn set_pending(pending: Pending, cx: &mut App) {
    cx.default_global::<Updater>().pending = Some(pending);
}

fn current() -> Version {
    env!("CARGO_PKG_VERSION")
        .parse()
        .expect("the package version is major.minor.patch")
}

/// Handles [`CheckForUpdates`] and looks for updates every few hours, while the settings say to.
pub fn init(cx: &mut App) {
    cx.on_action(|_: &CheckForUpdates, cx| check(true, cx));
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST_CHECK).await;
        loop {
            cx.update(|cx| {
                if app_settings::current(cx).updates.check {
                    check(false, cx);
                }
            });
            cx.background_executor().timer(EVERY).await;
        }
    })
    .detach();
}

/// `asked` says so in a toast when there's none or the check fails.
fn check(asked: bool, cx: &mut App) {
    let install = install::installed();
    let updater = cx.default_global::<Updater>();
    if updater.checking {
        return;
    }
    updater.checking = true;
    let latest = cx.background_executor().spawn(async { install::latest() });
    cx.spawn(async move |cx| {
        let latest = latest.await;
        cx.update(|cx| {
            cx.default_global::<Updater>().checking = false;
            checked(latest, install, asked, cx);
        });
    })
    .detach();
}

fn checked(latest: Result<Release>, install: &'static Install, asked: bool, cx: &mut App) {
    let release = match latest {
        Ok(release) => release,
        Err(error) => {
            if asked {
                say(
                    "Couldn't check for updates",
                    error,
                    ToastVariant::Warning,
                    cx,
                );
            }
            return;
        }
    };
    // A processor releases aren't built for is only told (`installed`).
    let cpu = kagi_core::Cpu::current().unwrap_or(kagi_core::Cpu::X86_64);
    let Some(offer) = kagi_core::offer(current(), &release, install.package(), cpu) else {
        /*
         * An offer the latest release no longer makes (it was withdrawn)
         * leaves the title bar.
         */
        let updater = cx.default_global::<Updater>();
        if matches!(updater.pending, Some(Pending::Offered(_))) {
            updater.pending = None;
        }
        if asked {
            let latest = format!("{} is the latest version.", current());
            say("Kagi is up to date", latest, ToastVariant::Success, cx);
        }
        return;
    };
    /*
     * What waits is replaced, except a download under way (its end sets
     * what waits) or a downloaded version as new as this one.
     */
    let updater = cx.default_global::<Updater>();
    let replace = match &updater.pending {
        None | Some(Pending::Offered(_)) => true,
        Some(Pending::Downloading(_)) => false,
        Some(Pending::Ready(version, _)) => *version < offer.version(),
    };
    if replace {
        updater.pending = Some(Pending::Offered(offer.clone()));
        updater.notes = release.notes;
    }
    if !asked && updater.offered == Some(offer.version()) {
        return;
    }
    updater.offered = Some(offer.version());
    let title = format!("Kagi {} is out", offer.version());
    let description = match offer {
        Offer::Install { .. } => format!("You have {}.", current()),
        Offer::Announce { .. } => format!("You have {}; {}.", current(), install.brings_it()),
    };
    let toast =
        Toast::new(title)
            .description(description)
            .action("What's new", move |window, cx| {
                notes::show(offer.clone(), install, window, cx);
            });
    window_options::toast_in_front(toast.persistent(), cx);
}

fn say(title: &'static str, description: impl ToString, variant: ToastVariant, cx: &mut App) {
    let toast = Toast::new(title)
        .description(description.to_string())
        .variant(variant);
    window_options::toast_in_front(toast, cx);
}

fn download(
    version: Version,
    asset: ReleaseAsset,
    install: &'static Install,
    window: &mut Window,
    cx: &mut App,
) {
    let updater = cx.default_global::<Updater>();
    if matches!(updater.pending, Some(Pending::Downloading(_))) {
        return;
    }
    updater.pending = Some(Pending::Downloading(version));
    let offer = Offer::Install {
        version,
        asset: asset.clone(),
    };
    let Some(toast) = window.push_toast(
        cx,
        Toast::new(format!("Downloading Kagi {version}\u{2026}"))
            .variant(ToastVariant::Loading)
            .persistent(),
    ) else {
        return;
    };
    let shown_on = window.window_handle();
    let staged = cx
        .background_executor()
        .spawn(async move { install::download(&asset, install) });
    cx.spawn(async move |cx| {
        let staged = staged.await;
        cx.update(|cx| {
            set_pending(
                match &staged {
                    Ok(staged) => Pending::Ready(version, staged.clone()),
                    Err(_) => Pending::Offered(offer),
                },
                cx,
            );
            let next = match staged {
                Ok(staged) => Toast::new(format!("Kagi {version} is ready"))
                    .description("Restart to use it.")
                    .variant(ToastVariant::Success)
                    .persistent()
                    .action("Restart", move |_, cx| restart(staged.clone(), cx)),
                Err(error) => Toast::new("The update failed")
                    .description(error.to_string())
                    .variant(ToastVariant::Destructive),
            };
            update_toast(shown_on, toast, next, cx);
        });
    })
    .detach();
}

fn restart(staged: Staged, cx: &mut App) {
    // Deferred: the clicked window is mid-update, and asking needs it.
    cx.defer(move |cx| {
        let confirmed = staged.clone();
        // Deferred again: the alert's window is mid-update.
        let then = move |_: &mut Window, cx: &mut App| cx.defer(move |cx| relaunch(&confirmed, cx));
        if workspace_window::may_quit(then, cx) {
            relaunch(&staged, cx);
        }
    });
}

fn relaunch(staged: &Staged, cx: &mut App) {
    match staged.launch() {
        Ok(()) => cx.quit(),
        Err(error) => say("Couldn't restart", error, ToastVariant::Destructive, cx),
    }
}

/// Shown in the front window if `window` closed.
fn update_toast(window: AnyWindowHandle, id: ToastId, toast: Toast, cx: &mut App) {
    let updated = window
        .update(cx, |_, window, cx| {
            window.update_toast(cx, id, toast.clone())
        })
        .unwrap_or(false);
    if !updated {
        window_options::toast_in_front(toast, cx);
    }
}

#[cfg(any(test, feature = "snapshot"))]
static PREVIEW_INSTALL: Install = Install::AppImage(std::path::PathBuf::new());

#[cfg(any(test, feature = "snapshot"))]
fn preview_release(version: &str) -> Release {
    Release {
        version: version.parse().expect("a version"),
        page: "https://example.com/release".into(),
        notes: "### Fixed\n- **The title bar's Update**, now with notes.".into(),
        assets: vec![ReleaseAsset {
            name: format!("kagi-{version}-x86_64.AppImage"),
            url: "https://example.com/a".into(),
            sha256: "00".into(),
        }],
    }
}

/// Shows the notes of the offer [`preview_offer`] made, for snapshots.
#[cfg(feature = "snapshot")]
pub fn preview_notes(window: &mut Window, cx: &mut App) {
    let pending = cx.try_global::<Updater>().and_then(|u| u.pending.clone());
    if let Some(Pending::Offered(offer)) = pending {
        notes::show(offer, &PREVIEW_INSTALL, window, cx);
    }
}

/// Says Kagi was updated from 0.15.0, for snapshots.
#[cfg(feature = "snapshot")]
pub fn preview_updated(cx: &mut App) {
    let before = "0.15.0".parse().expect("a version");
    window_options::toast_in_front(updated(before), cx);
}

/// Finds a newer version (99.0.0) without asking GitHub, for tests and snapshots.
#[cfg(any(test, feature = "snapshot"))]
pub fn preview_offer(cx: &mut App) {
    checked(Ok(preview_release("99.0.0")), &PREVIEW_INSTALL, false, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, div};

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
        }
    }

    use super::{PREVIEW_INSTALL as APPIMAGE, preview_release as release};

    #[gpui::test]
    fn a_new_version_is_offered_once_unless_asked(cx: &mut TestAppContext) {
        cx.update(ui::init);
        let window = cx.add_window(|window, cx| {
            let blank = cx.new(|_| Blank);
            ui::Root::new(blank, window, cx)
        });
        let titles = |cx: &mut TestAppContext| {
            window
                .update(cx, |root, _, _| {
                    root.toasts()
                        .map(|(_, toast)| toast.title().to_string())
                        .collect::<Vec<_>>()
                })
                .unwrap()
        };
        let newer = |cx: &mut TestAppContext, asked| {
            cx.update(|cx| checked(Ok(release("99.0.0")), &APPIMAGE, asked, cx));
        };
        newer(cx, false);
        newer(cx, false);
        assert_eq!(
            titles(cx),
            ["Kagi 99.0.0 is out"],
            "a timed check repeats nothing"
        );
        newer(cx, true);
        assert_eq!(titles(cx).len(), 2, "asking shows it again");

        cx.update(|cx| checked(Ok(release("0.0.1")), &APPIMAGE, false, cx));
        assert_eq!(titles(cx).len(), 2);
        cx.update(|cx| checked(Ok(release("0.0.1")), &APPIMAGE, true, cx));
        assert_eq!(titles(cx).last().unwrap(), "Kagi is up to date");
    }

    #[test]
    fn this_version_has_notes_to_show() {
        assert!(
            !kagi_core::release_notes(notes::CHANGELOG, |v| v == current()).is_empty(),
            "CHANGELOG.md has no section named {}",
            current()
        );
    }

    #[gpui::test]
    fn the_first_start_after_an_update_says_so_unless_turned_off(cx: &mut TestAppContext) {
        let started = |whats_new: bool, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let mut settings = kagi_core::Settings::default();
                settings.updates.whats_new = whats_new;
                app_settings::init_in_memory(settings, cx);
                let session = kagi_core::LastSession {
                    ran: Some("0.1.0".parse().unwrap()),
                    ..kagi_core::LastSession::default()
                };
                last_session::init_in_memory(session, cx);
                [super::whats_new(cx), super::whats_new(cx)]
                    .map(|toast| toast.map(|toast| toast.title().to_string()))
            })
        };
        let said = format!("Kagi was updated to {}", current());
        assert_eq!(started(true, cx), [Some(said), None], "once");
        assert_eq!(started(false, cx), [None, None]);
    }

    #[gpui::test]
    fn release_notes_open_in_the_app(cx: &mut TestAppContext) {
        cx.update(ui::init);
        let window = cx.add_window(|window, cx| {
            let blank = cx.new(|_| Blank);
            ui::Root::new(blank, window, cx)
        });
        cx.update(show_release_notes);
        cx.run_until_parked();
        let open = window.update(cx, |root, _, _| root.dialog_count()).unwrap();
        assert_eq!(open, 1);
    }

    #[gpui::test]
    fn the_update_button_follows_the_update(cx: &mut TestAppContext) {
        cx.update(ui::init);
        let label = |cx: &mut TestAppContext| cx.update(|cx| button(cx).map(|b| b.label));
        assert_eq!(label(cx), None, "nothing waits");
        cx.update(|cx| checked(Ok(release("99.0.0")), &APPIMAGE, false, cx));
        assert_eq!(label(cx).as_deref(), Some("Update"));

        let version = "99.0.0".parse().unwrap();
        cx.update(|cx| set_pending(Pending::Downloading(version), cx));
        assert!(cx.update(|cx| button(cx).is_some_and(|b| b.busy)));
        cx.update(|cx| checked(Ok(release("100.0.0")), &APPIMAGE, false, cx));
        assert!(cx.update(|cx| button(cx).is_some_and(|b| b.busy)));

        let staged = Staged::AppImage(std::path::PathBuf::new());
        cx.update(|cx| set_pending(Pending::Ready(version, staged), cx));
        assert_eq!(label(cx).as_deref(), Some("Restart to update"));
        cx.update(|cx| checked(Ok(release("100.0.0")), &APPIMAGE, false, cx));
        assert_eq!(label(cx).as_deref(), Some("Update"));
        cx.update(|cx| checked(Ok(release("0.0.1")), &APPIMAGE, false, cx));
        assert_eq!(label(cx), None);
    }
}
