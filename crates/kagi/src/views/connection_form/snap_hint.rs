//! In Kagi's snap, a line under what can't work while a permission is off.

use gpui::{AnyElement, ClipboardItem, Context, IntoElement, Task, div, prelude::*};
use kagi_drivers::snap::{connect_command, missing_plugs};
use ui::{Button, IconName, prelude::*};

use super::{ConnectionForm, FIELD_LABEL_GAP, LABEL_WIDTH, wide};

/// The snap's permissions that are off, once asked.
#[derive(Default)]
pub(super) struct SnapPermissions {
    missing: Vec<&'static str>,
    _asking: Option<Task<()>>,
}

impl SnapPermissions {
    /// Asks the snap which permissions are off, off the UI thread (it runs `snapctl`).
    pub fn ask(cx: &mut Context<ConnectionForm>) -> Self {
        let asking = cx.spawn(async move |this, cx| {
            let missing = cx
                .background_executor()
                .spawn(async { missing_plugs() })
                .await;
            if missing.is_empty() {
                return;
            }
            this.update(cx, |this, cx| {
                this.snap.missing = missing;
                cx.notify();
            })
            .ok();
        });
        Self {
            missing: Vec::new(),
            _asking: Some(asking),
        }
    }
}

impl ConnectionForm {
    /// Under a field, while `plug` is off: that `what` can't work yet, and where its switch is.
    pub(super) fn snap_hint(
        &self,
        plug: &'static str,
        what: &'static str,
        setting: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.snap.missing.contains(&plug) {
            return None;
        }
        let command = connect_command(plug);
        Some(
            div()
                .debug_selector(move || format!("snap-hint-{plug}"))
                .pl(wide(LABEL_WIDTH + FIELD_LABEL_GAP))
                .flex()
                .flex_col()
                .items_start()
                .gap_1()
                .text_xs()
                .text_color(cx.theme().colors.muted_foreground)
                .child(div().w_full().child(format!(
                    "{what} yet: turn on {setting} in Settings \u{203a} Apps \u{203a} Kagi."
                )))
                .child(
                    Button::new(plug)
                        .label("Copy command")
                        .icon(IconName::Copy)
                        .ghost()
                        .xsmall()
                        .tooltip(command.clone())
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                        }),
                )
                .into_any_element(),
        )
    }
}

/// The form as the snap shows it with both permissions off, for the snapshots.
#[cfg(feature = "snapshot")]
impl ConnectionForm {
    pub fn preview_snap_hints(&mut self, cx: &mut Context<Self>) {
        self.snap.missing = vec![kagi_drivers::snap::PASSWORDS, kagi_drivers::snap::SSH_KEYS];
        cx.notify();
    }
}
