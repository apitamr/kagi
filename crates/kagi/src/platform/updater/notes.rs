//! The dialogs of release notes: a new version's, with one button for what this copy does with it,
//! and the installed one's.

use gpui::{App, AppContext as _, Entity, Window, px};
use kagi_core::Offer;
use ui::{Button, IconName, RichTextEditor, prelude::*};

use super::{Install, Updater, current, download};
use crate::windows::window_options;

/// Every version's notes, built into the app so they show offline.
pub(super) const CHANGELOG: &str = include_str!("../../../../../CHANGELOG.md");

const RELEASES_URL: &str = "https://github.com/apitamr/kagi/releases";
const NOTES_HEIGHT: f32 = 320.;
const WIDTH: f32 = 520.;

fn action(offer: &Offer, install: &Install) -> (&'static str, IconName) {
    match offer {
        Offer::Install { .. } => ("Update now", IconName::Download),
        Offer::Announce { .. } if matches!(install, Install::Snap) => {
            ("Open App Center", IconName::ExternalLink)
        }
        Offer::Announce { .. } => ("View on GitHub", IconName::ExternalLink),
    }
}

fn viewer(notes: &str, window: &mut Window, cx: &mut App) -> Entity<RichTextEditor> {
    let viewer = cx.new(|cx| {
        RichTextEditor::new(window, cx)
            .read_only(true)
            .toolbar(false)
            .max_height(px(NOTES_HEIGHT))
            .markdown(if notes.is_empty() {
                "This version came without notes."
            } else {
                notes
            })
    });
    window_options::open_web_links(&viewer, cx);
    viewer
}

/// Opens the dialog of the installed version's `notes`.
pub(super) fn show_installed(notes: &str, window: &mut Window, cx: &mut App) {
    let viewer = viewer(notes, window, cx);
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(format!("What's new in Kagi {}", current()))
            .width(px(WIDTH))
            .child(viewer.clone())
            .footer(
                Button::new("all-releases")
                    .label("All releases")
                    .icon(IconName::ExternalLink)
                    .outline()
                    .xsmall()
                    .on_click(|_, _, cx| cx.open_url(RELEASES_URL)),
            )
            .footer(
                Button::new("close-notes")
                    .label("Close")
                    .xsmall()
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
    });
}

/// Opens the dialog for `offer`, with the notes of the release it is of.
pub(super) fn show(offer: Offer, install: &'static Install, window: &mut Window, cx: &mut App) {
    let notes = cx
        .try_global::<Updater>()
        .map_or_default(|updater| updater.notes.clone());
    let viewer = viewer(&notes, window, cx);
    let version = offer.version();
    let (label, icon) = action(&offer, install);
    window.open_dialog(cx, move |dialog, _, _| {
        let offer = offer.clone();
        dialog
            .title(format!("Kagi {version} is available"))
            .description(format!("You have {}. What's new:", current()))
            .width(px(WIDTH))
            .child(viewer.clone())
            .footer(
                Button::new("update-later")
                    .label("Later")
                    .outline()
                    .xsmall()
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .footer(
                Button::new("update-now")
                    .label(label)
                    .icon(icon)
                    .xsmall()
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        match &offer {
                            Offer::Install { version, asset } => {
                                download(*version, asset.clone(), install, window, cx);
                            }
                            Offer::Announce { page, .. } => {
                                cx.open_url(&install.where_to_update(page));
                            }
                        }
                    }),
            )
    });
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use kagi_core::ReleaseAsset;

    use super::*;

    #[test]
    fn the_main_button_says_what_this_copy_does() {
        let version = "1.0.0".parse().unwrap();
        let install = Offer::Install {
            version,
            asset: ReleaseAsset {
                name: String::new(),
                url: String::new(),
                sha256: String::new(),
            },
        };
        let announce = Offer::Announce {
            version,
            page: String::new(),
        };
        assert_eq!(
            action(&install, &Install::AppImage(PathBuf::new())).0,
            "Update now"
        );
        assert_eq!(action(&announce, &Install::Snap).0, "Open App Center");
        assert_eq!(action(&announce, &Install::Managed).0, "View on GitHub");
        assert_eq!(action(&announce, &Install::Dmg).0, "View on GitHub");
    }
}
