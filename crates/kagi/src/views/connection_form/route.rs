//! The strip over the form: what the connection passes through on its way to the server.

use gpui::{Context, FontWeight, IntoElement, SharedString, div, prelude::*};
use kagi_core::EngineForm;
use ui::prelude::*;

use super::ConnectionForm;
use crate::assets::type_icon;

impl ConnectionForm {
    /// `None` for a file on this machine, which nothing lies between.
    pub(super) fn render_route(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let form = EngineForm(self.engine);
        if self.engine.is_file_based() && !self.is_on_server() {
            return None;
        }
        let c = cx.theme().colors;
        let typed = |input: &gpui::Entity<TextInput>, unset: &'static str| -> SharedString {
            match input.read(cx).text().trim() {
                "" => unset.into(),
                text => text.to_owned().into(),
            }
        };
        let place = |icon: gpui::AnyElement, label: SharedString| {
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .child(icon)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                )
        };
        let line = || div().flex_1().min_w_2().h_px().bg(c.input);
        let leg = |label: &'static str| {
            div()
                .flex()
                // Grows, never shrinks under its label: long names are cut instead.
                .flex_grow(1.)
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .child(line())
                .child(
                    div()
                        .flex_none()
                        .text_color(c.muted_foreground)
                        .child(label),
                )
                .child(line())
        };
        let icon = |name| {
            Icon::new(name)
                .xsmall()
                .color(c.muted_foreground)
                .into_any_element()
        };
        let last = form.protection(self.tls_mode, self.inputs.host.read(cx).text(), self.srv);
        let logo = SvgImage::new(
            type_icon(self.database_type(), cx),
            Size::XSmall.icon_size(),
        )
        .flex_none()
        .into_any_element();
        Some(
            div()
                .debug_selector(|| "connection-route".into())
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(Size::Medium.control_height())
                .px_3()
                .radius(Radius::Md, cx)
                .border_1()
                .border_color(c.border)
                .bg(c.panel)
                .text_xs()
                .child(place(icon(IconName::Component), "Here".into()).flex_none())
                .when(self.use_ssh, |route| {
                    route.child(leg("SSH")).child(place(
                        icon(IconName::Lock),
                        typed(&self.ssh.host, "SSH server"),
                    ))
                })
                .child(leg(last))
                .child(place(
                    logo,
                    typed(&self.inputs.host, form.column_titles().0),
                )),
        )
    }
}
