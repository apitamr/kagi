/*!
 * The app's keyboard shortcuts, which Settings can change: binds each module's [`Shortcut`]s
 * with the user's changes applied. A shortcut that moves leaves `NoAction` on its old keys: GPUI
 * lets the binding added last win, so nothing is ever cleared.
 */

use std::{collections::HashMap, rc::Rc, sync::OnceLock};

use gpui::{
    Action, App, DummyKeyboardMapper, Global, KeyBinding, KeyBindingContextPredicate, NoAction,
};
use kagi_core::keymap;

use crate::state::app_settings;
use crate::views;

/// A command the keyboard can run.
pub struct Shortcut {
    /// Stable id, the key of a change in `settings.toml`.
    pub id: &'static str,
    /// Its name in Settings.
    pub label: &'static str,
    /// Its group in Settings.
    pub group: &'static str,
    /// The keys it has unless changed, as this platform writes them.
    pub default: String,
    /// Where it works and what it does there.
    pub targets: Vec<Target>,
    /// The text field it only works in, if any: it can only clash with that field's others.
    pub field: Option<&'static str>,
    /// Whether keys that type nothing (Enter, Shift+Enter, Tab) can run it.
    pub plain_keys: bool,
}

impl Shortcut {
    /**
     * A command working in one key context (`None` anywhere). `default`
     * names the command key `secondary` (Cmd on a Mac, Ctrl elsewhere).
     */
    pub fn new(
        id: &'static str,
        label: &'static str,
        group: &'static str,
        default: &'static str,
        context: Option<&'static str>,
        action: fn() -> Box<dyn Action>,
    ) -> Self {
        Self {
            id,
            label,
            group,
            default: keymap::canonical(default),
            targets: vec![Target::new(context, action)],
            field: None,
            plain_keys: false,
        }
    }

    /// Works only while typing in the text field `name`.
    #[must_use]
    pub fn in_field(mut self, name: &'static str) -> Self {
        self.field = Some(name);
        self
    }

    /// Lets keys that type nothing run it, for a field whose own Enter is a shortcut too.
    #[must_use]
    pub fn plain_keys(mut self) -> Self {
        self.plain_keys = true;
        self
    }

    /// Whether `keys` can run it.
    pub fn accepts(&self, keys: &str) -> bool {
        if self.plain_keys {
            keymap::usable_in_field(keys)
        } else {
            keymap::usable(keys)
        }
    }

    /// Default keys off a Mac, where the Mac's are taken by the editor.
    #[must_use]
    pub fn elsewhere(mut self, keys: &'static str) -> Self {
        if keymap::Keyboard::CURRENT != keymap::Keyboard::Mac {
            self.default = keymap::canonical(keys);
        }
        self
    }
}

/// A command's action in one key context.
pub struct Target {
    /// The key context it works in; `None` anywhere.
    pub context: Option<&'static str>,
    /// Makes the action to dispatch.
    pub action: fn() -> Box<dyn Action>,
}

impl Target {
    /// `action` in `context`.
    pub fn new(context: Option<&'static str>, action: fn() -> Box<dyn Action>) -> Self {
        Self { context, action }
    }
}

/**
 * Every shortcut, by group in the order Settings lists them; a command two modules list is one
 * shortcut with both targets.
 */
pub fn all() -> &'static [Shortcut] {
    static ALL: OnceLock<Vec<Shortcut>> = OnceLock::new();
    ALL.get_or_init(collect)
}

fn collect() -> Vec<Shortcut> {
    let mut all: Vec<Shortcut> = Vec::new();
    let listed = [
        views::shell::shortcuts(),
        views::workspace::shortcuts(),
        views::settings::shortcuts(),
        crate::windows::app_menu::shortcuts(),
    ];
    for shortcut in listed.into_iter().flatten() {
        match all.iter_mut().find(|known| known.id == shortcut.id) {
            Some(known) => known.targets.extend(shortcut.targets),
            None => all.push(shortcut),
        }
    }
    /*
     * Each group together, in this order; a stable sort keeps each
     * module's own order within it.
     */
    all.sort_by_key(|shortcut| GROUPS.iter().position(|group| *group == shortcut.group));
    all
}

const GROUPS: [&str; 6] = ["Connections", "Tabs", "Tables", "Queries", "Sidebar", "App"];

#[derive(Default)]
struct Bound(HashMap<&'static str, Option<String>>);

impl Global for Bound {}

/// Binds `shortcuts` to their default keys: what a module's `init` does with its own.
pub fn bind_defaults(shortcuts: Vec<Shortcut>, cx: &mut App) {
    let bindings: Vec<KeyBinding> = shortcuts
        .iter()
        .filter(|shortcut| !shortcut.default.is_empty())
        .flat_map(|shortcut| {
            shortcut
                .targets
                .iter()
                .filter_map(|target| binding(&shortcut.default, (target.action)(), target.context))
        })
        .collect();
    cx.bind_keys(bindings);
}

/**
 * Applies the user's changes over the defaults, and again whenever the settings change. Call
 * after `app_settings::init` and the modules' `init`.
 */
pub fn init(cx: &mut App) {
    let defaults = all()
        .iter()
        .map(|shortcut| {
            let keys = (!shortcut.default.is_empty()).then(|| shortcut.default.clone());
            (shortcut.id, keys)
        })
        .collect();
    cx.set_global(Bound(defaults));
    apply(cx);
    cx.observe_global::<app_settings::AppSettings>(apply)
        .detach();
}

fn apply(cx: &mut App) {
    let changes = app_settings::keymap(cx);
    let mut bound = std::mem::take(&mut cx.default_global::<Bound>().0);
    let (mut freed, mut taken) = (Vec::new(), Vec::new());
    for shortcut in all() {
        let keys = keymap::effective(shortcut.id, &shortcut.default, &changes).map(str::to_owned);
        let before = bound.get(shortcut.id);
        if before == Some(&keys) {
            continue;
        }
        for target in &shortcut.targets {
            if let Some(old) = before.cloned().flatten() {
                freed.extend(binding(&old, Box::new(NoAction), target.context));
            }
            if let Some(new) = &keys {
                taken.extend(binding(new, (target.action)(), target.context));
            }
        }
        bound.insert(shortcut.id, keys);
    }
    // Old keys first, so keys swapped between two commands end up bound.
    cx.bind_keys(freed);
    cx.bind_keys(taken);
    cx.default_global::<Bound>().0 = bound;
}

/// `None` for keys GPUI can't read (a hand-edited settings file), which are left unbound.
fn binding(keys: &str, action: Box<dyn Action>, context: Option<&str>) -> Option<KeyBinding> {
    let predicate = match context {
        Some(context) => Some(Rc::new(KeyBindingContextPredicate::parse(context).ok()?)),
        None => None,
    };
    KeyBinding::load(keys, action, predicate, false, None, &DummyKeyboardMapper).ok()
}

/// The keys shortcut `id` runs on now, if any.
pub fn keys(id: &str, cx: &App) -> Option<String> {
    let changes = app_settings::keymap(cx);
    let shortcut = all().iter().find(|shortcut| shortcut.id == id)?;
    keymap::effective(id, &shortcut.default, &changes).map(str::to_owned)
}

/// How shortcut `id`'s keys read (`⇧⌘E`), for tooltips and menus.
pub fn hint(id: &str, cx: &App) -> Option<String> {
    keys(id, cx).map(|keys| keymap::label(&keys))
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui::{TestAppContext, div, prelude::*};

    use super::*;
    use crate::views::settings::OpenSettings;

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
    fn a_changed_shortcut_moves_its_command_to_the_new_keys(cx: &mut TestAppContext) {
        let opened = Rc::new(Cell::new(0));
        cx.update(|cx| {
            ui::init(cx);
            app_settings::init_in_memory(kagi_core::Settings::default(), cx);
            views::settings::init(cx);
            init(cx);
            let opened = opened.clone();
            cx.on_action(move |_: &OpenSettings, _| opened.set(opened.get() + 1));
        });
        let (_, cx) = cx.add_window_view(|_, _| Blank);
        cx.simulate_keystrokes("secondary-,");
        assert_eq!(opened.get(), 1, "the default");

        cx.update(|_, cx| {
            app_settings::update(
                |settings| {
                    settings
                        .keymap
                        .insert("settings".into(), "secondary-shift-,".into());
                },
                cx,
            )
            .unwrap();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("secondary-,");
        assert_eq!(opened.get(), 1, "the old keys do nothing now");
        cx.simulate_keystrokes("secondary-shift-,");
        assert_eq!(opened.get(), 2, "the new ones open it");

        cx.update(|_, cx| {
            app_settings::update(|settings| settings.keymap.clear(), cx).unwrap();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("secondary-,");
        assert_eq!(opened.get(), 3);
    }
}
