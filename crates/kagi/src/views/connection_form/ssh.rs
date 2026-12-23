//! The connection form's SSH tunnel, beside the database's own fields.

use gpui::{Context, Div, Entity, Window, div, prelude::*};
use kagi_core::{DraftField, EngineForm, SshDraft, SshTunnel};
use ui::prelude::*;

use super::ConnectionForm;

/// The tunnel's text inputs.
pub(super) struct SshInputs {
    pub host: Entity<TextInput>,
    pub port: Entity<TextInput>,
    pub user: Entity<TextInput>,
    pub key: Entity<TextInput>,
    pub jump: Entity<TextInput>,
}

impl SshInputs {
    /// Empty inputs.
    pub fn new(window: &mut Window, cx: &mut Context<ConnectionForm>) -> Self {
        let mut input = |placeholder: &'static str| {
            cx.new(|cx| TextInput::new(window, cx).placeholder(placeholder).small())
        };
        Self {
            host: input("bastion.example.com"),
            port: input("22"),
            user: input("Optional"),
            key: input("Optional"),
            jump: input("Optional, e.g. ops@edge:22"),
        }
    }

    /// Each input with the error it can have.
    pub fn all(&self) -> [(&Entity<TextInput>, Option<DraftField>); 5] {
        [
            (&self.host, Some(DraftField::SshHost)),
            (&self.port, Some(DraftField::SshPort)),
            (&self.user, None),
            (&self.key, None),
            (&self.jump, Some(DraftField::SshJump)),
        ]
    }

    /// Fills the inputs from a saved tunnel.
    pub fn fill(&self, tunnel: &SshTunnel, cx: &mut Context<ConnectionForm>) {
        let set = |input: &Entity<TextInput>, text: Option<String>, cx: &mut Context<_>| {
            if let Some(text) = text {
                input.update(cx, |input, cx| input.set_text(text, cx));
            }
        };
        set(&self.host, Some(tunnel.host.clone()), cx);
        set(&self.port, tunnel.port.map(|p| p.to_string()), cx);
        set(&self.user, tunnel.user.clone(), cx);
        set(&self.key, tunnel.key_file.clone(), cx);
        set(&self.jump, tunnel.jump.clone(), cx);
    }

    /// The fields as typed.
    pub fn draft(&self, cx: &gpui::App) -> SshDraft {
        let text = |input: &Entity<TextInput>| input.read(cx).text().to_string();
        SshDraft {
            host: text(&self.host),
            port: text(&self.port),
            user: text(&self.user),
            key_file: text(&self.key),
            jump: text(&self.jump),
        }
    }
}

impl ConnectionForm {
    /// Turns the tunnel on, beside its heading.
    pub(super) fn render_ssh_switch(&self, cx: &mut Context<Self>) -> Switch {
        Switch::new("use-ssh")
            .checked(self.use_ssh)
            .on_change(cx.listener(|this, on: &bool, window, cx| {
                this.use_ssh = *on;
                this.clear_feedback(None, cx);
                if *on {
                    this.focus_input(&this.ssh.host.clone(), window, cx);
                }
                cx.notify();
            }))
    }

    /// The tunnel's fields, or while it is off what it is for.
    pub(super) fn render_ssh(&self, cx: &mut Context<Self>) -> Div {
        let fields = div().flex().flex_col().gap_3();
        if !self.use_ssh {
            return fields.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().colors.muted_foreground)
                    .child(EngineForm(self.engine).ssh_note()),
            );
        }
        let hint = self.snap_hint(
            kagi_drivers::snap::SSH_KEYS,
            "Your SSH keys can't be read",
            "SSH keys",
            cx,
        );
        let ssh = &self.ssh;
        fields
            .children(hint)
            .child(self.host_and_port(
                "SSH server",
                (&ssh.host, self.errors.ssh_host),
                (&ssh.port, self.errors.ssh_port),
                false,
            ))
            .child(self.field("User", ssh.user.clone(), None))
            .child(self.field(
                "Key file",
                self.render_pem_picker(&ssh.key, "browse-key", cx),
                None,
            ))
            .child(self.field("Jump hosts", ssh.jump.clone(), Some(DraftField::SshJump)))
            .child(Self::note(
                "Anything left blank comes from your SSH agent and ~/.ssh/config.",
                cx,
            ))
    }
}
