//! The connection form's TLS section.

use gpui::{
    App, Context, Entity, IntoElement, PathPromptOptions, SharedString, Window, div, prelude::*,
};
use kagi_core::{DraftField, EngineForm, TlsMode, TlsOptions};
use ui::prelude::*;

use super::ConnectionForm;

/// The TLS section's file inputs.
pub(super) struct TlsInputs {
    pub ca: Entity<TextInput>,
    pub cert: Entity<TextInput>,
    pub key: Entity<TextInput>,
}

impl TlsInputs {
    /// Empty inputs.
    pub fn new(window: &mut Window, cx: &mut Context<ConnectionForm>) -> Self {
        let mut input = |placeholder: &'static str| {
            cx.new(|cx| TextInput::new(window, cx).placeholder(placeholder).small())
        };
        Self {
            ca: input("The system's authorities"),
            cert: input("Optional (PEM)"),
            key: input("Optional (PEM, PKCS#8)"),
        }
    }

    /// Each input with the error it can have.
    pub fn all(&self) -> [(&Entity<TextInput>, Option<DraftField>); 3] {
        [
            (&self.ca, None),
            (&self.cert, Some(DraftField::TlsClient)),
            (&self.key, Some(DraftField::TlsClient)),
        ]
    }

    /// Fills the inputs from `options`.
    pub fn fill(&self, options: &TlsOptions, cx: &mut Context<ConnectionForm>) {
        for (input, text) in [
            (&self.ca, &options.ca_file),
            (&self.cert, &options.client_cert),
            (&self.key, &options.client_key),
        ] {
            let text = text.clone().unwrap_or_default();
            input.update(cx, |input, cx| input.set_text(text, cx));
        }
    }

    /// The options as chosen, with `mode`.
    pub fn draft(&self, mode: TlsMode, cx: &App) -> TlsOptions {
        let text = |input: &Entity<TextInput>| {
            Some(input.read(cx).text().to_string()).filter(|t| !t.trim().is_empty())
        };
        TlsOptions {
            mode,
            ca_file: text(&self.ca),
            client_cert: text(&self.cert),
            client_key: text(&self.key),
        }
    }
}

impl ConnectionForm {
    /// Moves the port to `mode`'s where the engine's port follows TLS and still holds the old one.
    pub(super) fn follow_tls_port(&self, mode: TlsMode, cx: &mut Context<Self>) {
        let port = self.inputs.port.read(cx).text().to_string();
        if let Some(new) = EngineForm(self.engine).followed_port(&port, self.tls_mode, mode) {
            self.inputs
                .port
                .update(cx, |input, cx| input.set_text(new.to_string(), cx));
        }
    }

    /// The mode, then the CA and the client certificate and key.
    pub(super) fn render_tls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let form = EngineForm(self.engine);
        let shown = form.shown_tls(self.tls_mode);
        let mode =
            Select::new("tls-mode")
                .items(form.tls_modes().iter().map(|mode| {
                    SelectItem::new(mode.key(), mode.label()).description(mode.describe())
                }))
                .value(Some(shown.key()))
                .small()
                .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                    if let Some(mode) = TlsMode::from_key(value) {
                        this.follow_tls_port(mode, cx);
                        this.tls_mode = mode;
                        this.clear_feedback(None, cx);
                        cx.notify();
                    }
                }));
        let tls = &self.tls;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.field("Mode", mode, None))
            .child(Self::note(shown.describe(), cx))
            .children(form.tls_note().map(|note| Self::note(note, cx)))
            .child(self.field(
                "CA file",
                self.render_pem_picker(&tls.ca, "browse-ca", cx),
                None,
            ))
            .child(self.field(
                "Client cert",
                self.render_pem_picker(&tls.cert, "browse-cert", cx),
                None,
            ))
            .child(self.field(
                "Client key",
                self.render_pem_picker(&tls.key, "browse-key-file", cx),
                Some(DraftField::TlsClient),
            ))
    }

    /// `input` with a Browse button that fills it with a chosen file.
    pub(super) fn render_pem_picker(
        &self,
        input: &Entity<TextInput>,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let target = input.clone();
        InputGroup::new(input).trailing_button(
            Button::new(id)
                .label("Browse\u{2026}")
                .outline()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.browse_into(target.clone(), window, cx);
                })),
        )
    }

    /// Asks for a file and puts its path in `input`.
    pub(super) fn browse_into(
        &mut self,
        input: Entity<TextInput>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use".into()),
        });
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            input.update(cx, |input, cx| {
                input.set_text(path.to_string_lossy().into_owned(), cx);
            });
        })
        .detach();
    }
}
