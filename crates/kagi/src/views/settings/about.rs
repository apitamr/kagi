//! The About section: the version, updates, sponsoring and the licences.

use gpui::{App, FontWeight, div, prelude::*, px};
use ui::prelude::*;

use super::fields::{resettable, toggle};
use crate::assets::app_icon;
use crate::state::app_settings;

const ICON_SIZE: f32 = 56.;

/// `form` with the section: the app's name and version, then its groups.
pub(super) fn about(form: Form, cx: &App) -> Form {
    form.child(header(cx)).group(updates(cx)).group(sponsor())
}

fn header(cx: &App) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .child(SvgImage::new(app_icon(cx), px(ICON_SIZE)).flex_none())
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Kagi"))
                .child(
                    div()
                        .text_size(cx.theme().metrics.font_size_sm)
                        .text_color(cx.theme().colors.muted_foreground)
                        .child(concat!("Version ", env!("CARGO_PKG_VERSION")))
                        .child(div().child("Not affiliated with Kagi Search.")),
                )
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            Button::new("release-notes")
                                .label("Release notes")
                                .link()
                                .xsmall()
                                .on_click(|_, window, cx| {
                                    window.dispatch_action(
                                        Box::new(crate::windows::app_menu::ReleaseNotes),
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            Button::new("view-licenses")
                                .label("Licenses")
                                .link()
                                .xsmall()
                                .on_click(|_, window, cx| crate::licenses::open(window, cx)),
                        ),
                ),
        )
}

fn updates(cx: &App) -> FormGroup {
    let check = Field::new(toggle(
        "check-updates",
        app_settings::current(cx).updates.check,
        |s, on| s.updates.check = on,
    ))
    .label("Check automatically")
    .description("Look for a new version at start and every few hours, and say when one is out.");
    let now = Field::new(
        Button::new("check-updates-now")
            .label("Check now")
            .outline()
            .xsmall()
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(crate::platform::updater::CheckForUpdates), cx);
            }),
    )
    .label("Check for updates")
    .description("Look for a newer version now.");
    let whats_new = Field::new(toggle(
        "whats-new",
        app_settings::current(cx).updates.whats_new,
        |s, on| s.updates.whats_new = on,
    ))
    .label("Say what's new")
    .description("After an update, offer the release notes once.");
    FormGroup::new()
        .title("Updates")
        .field(resettable(
            check,
            "reset-updates",
            |s, d| s.updates.check = d.updates.check,
            cx,
        ))
        .field(now)
        .field(resettable(
            whats_new,
            "reset-whats-new",
            |s, d| s.updates.whats_new = d.updates.whats_new,
            cx,
        ))
}

fn sponsor() -> FormGroup {
    FormGroup::new().title("Support Kagi").field(
        Field::new(
            Button::new("sponsor")
                .icon(IconName::Heart)
                .label("Sponsor")
                .outline()
                .xsmall()
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::windows::app_menu::Sponsor), cx);
                }),
        )
        .label("Sponsor on GitHub")
        .description(
            "Kagi is free. Sponsors pay for Apple's notarization, and for Windows code \
             signing next, so installing it there stops warning too.",
        ),
    )
}
