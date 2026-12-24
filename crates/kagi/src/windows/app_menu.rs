//! The macOS menu bar ([`bar`]) and quitting, which asks first.

mod bar;

pub use bar::{ReleaseNotes, Sponsor};

use crate::{
    state::{
        app_settings,
        keymap::{self, Shortcut},
    },
    windows::{confirm, window_options, workspace_window},
};
use gpui::{App, PromptLevel, Window, actions};

actions!(kagi, [Quit]);

/// Quit and the menu bar's window commands.
pub fn shortcuts() -> Vec<Shortcut> {
    let quit = Shortcut::new("quit", "Quit Kagi", "App", "secondary-q", None, || {
        Box::new(Quit)
    });
    std::iter::once(quit).chain(bar::shortcuts()).collect()
}

/// Binds Quit and the bar's commands, handles them, and sets the bar.
pub fn init(cx: &mut App) {
    keymap::bind_defaults(shortcuts(), cx);
    // Deferred: the key's window is mid-update now, and asking needs it.
    cx.on_action(|_: &Quit, cx| cx.defer(quit));
    // Only macOS draws it; elsewhere the palette has Settings and Quit.
    bar::init(cx);
}

fn quit(cx: &mut App) {
    if !workspace_window::may_quit(|_, cx| cx.quit(), cx) {
        return;
    }
    if !app_settings::confirm(cx).quit {
        cx.quit();
        return;
    }
    let shown = window_options::front(cx).and_then(|window| {
        window
            .update(cx, |_, window, cx| ask_to_quit(window, cx))
            .ok()
    });
    if shown.is_none() {
        // No window to ask in.
        cx.quit();
    }
}

fn ask_to_quit(window: &mut Window, cx: &mut App) {
    confirm::confirm(
        PromptLevel::Info,
        "Quit Kagi?",
        "Every connection closes; your tabs are kept for next time.",
        "Quit",
        |_, cx| cx.quit(),
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui::{AppContext, IntoElement, Render, TestAppContext, div};

    use super::*;

    struct Blank;

    impl Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn cmd_q_runs_quit_from_any_window(cx: &mut TestAppContext) {
        let quits = Rc::new(Cell::new(0));
        cx.update(|cx| {
            ui::init(cx);
            crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
            // The binding alone: the real handler would end the test.
            keymap::bind_defaults(shortcuts(), cx);
            keymap::init(cx);
            let quits = quits.clone();
            cx.on_action(move |_: &Quit, _| quits.set(quits.get() + 1));
        });
        let (_, cx) = cx.add_window_view(|_, _| Blank);
        cx.simulate_keystrokes("secondary-q");
        assert_eq!(quits.get(), 1);
        assert_eq!(
            cx.update(|_, cx| keymap::hint("quit", cx)).as_deref(),
            Some(if cfg!(target_os = "macos") {
                "⌘Q"
            } else {
                "Ctrl+Q"
            })
        );
    }

    #[gpui::test]
    fn cmd_q_asks_before_quitting(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ui::init(cx);
            crate::state::app_settings::init_in_memory(kagi_core::Settings::default(), cx);
            init(cx);
            keymap::init(cx);
        });
        let window = cx.add_window(|window, cx| {
            let blank = cx.new(|_| Blank);
            ui::Root::new(blank, window, cx)
        });
        let cx = gpui::VisualTestContext::from_window(window.into(), cx).into_mut();
        cx.simulate_keystrokes("secondary-q");
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "asked, not quit");
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
    }
}
