//! The dialog of a new version's release notes, with one button for what this copy does with it.

use gpui::{App, AppContext as _, Window, px};
use kagi_core::Offer;
use ui::{Button, IconName, RichTextEditor, prelude::*};

use super::{Install, Updater, current, download};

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

/// Opens the dialog for `offer`, with the notes of the release it is of.
pub(super) fn show(offer: Offer, install: &'static Install, window: &mut Window, cx: &mut App) {
    let notes = cx
        .try_global::<Updater>()
        .map_or_default(|updater| updater.notes.clone());
    let viewer = cx.new(|cx| {
        RichTextEditor::new(window, cx)
            .read_only(true)
            .toolbar(false)
            .max_height(px(NOTES_HEIGHT))
            .markdown(if notes.is_empty() {
                "This version came without notes."
            } else {
                &notes
            })
    });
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
