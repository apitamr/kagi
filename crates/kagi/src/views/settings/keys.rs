//! Settings' Keymap section: a table of every shortcut, a Custom cell recording new keys.

use std::collections::BTreeMap;

use gpui::{
    AnyElement, Context, Entity, Focusable, IntoElement, Keystroke, OperatingSystem, SharedString,
    WeakEntity, Window, div, prelude::*, px,
};
use kagi_core::keymap;
use ui::{DISABLED_OPACITY, prelude::*};

use super::{Section, SettingsView};
use crate::state::{
    app_settings,
    keymap::{Shortcut, all},
};

const KEYS_WIDTH: f32 = 96.;
/// How many found shortcuts Settings' search names.
const NAMED: usize = 3;
/// Words of the section's own name, which every shortcut answers to.
const SECTION_WORDS: [&str; 4] = ["keymap", "keyboard", "shortcut", "shortcuts"];

/// What a keystroke pressed while recording asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Recorded {
    /// Escape: leave the shortcut as it was.
    Cancel,
    /// Backspace or Delete: no shortcut.
    Clear,
    /// These keys.
    Keys(String),
}

/// What `keystroke` asks for; its keys as [`keymap::canonical`] writes them.
pub(super) fn recorded(keystroke: &Keystroke, os: OperatingSystem) -> Recorded {
    let bare = !keystroke.modifiers.modified();
    match keystroke.key.as_str() {
        "escape" if bare => Recorded::Cancel,
        "backspace" | "delete" if bare => Recorded::Clear,
        _ => Recorded::Keys(keymap::canonical(&keystroke.unparse(os))),
    }
}

impl SettingsView {
    /// Starts recording shortcut `id`: the next keystroke, in any window, goes to it.
    pub(super) fn start_recording(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.recording = Some(id);
        self.recording_search = false;
        self.keymap_note = None;
        self.shortcuts.update(cx, |_, cx| cx.notify());
        let view = cx.weak_entity();
        self.intercept = Some(cx.intercept_keystrokes(move |event, window, cx| {
            // Nothing else sees it: not the bindings, not the focused input.
            cx.stop_propagation();
            let outcome = recorded(&event.keystroke, cx.platform_info().os);
            view.update(cx, |view, cx| view.finish_recording(outcome, window, cx))
                .ok();
        }));
        cx.notify();
    }

    /// Starts recording keys to search by; pressing the button again stops.
    pub(super) fn toggle_search_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording_search {
            self.stop_recording();
            cx.notify();
            return;
        }
        self.recording = None;
        self.recording_search = true;
        let view = cx.weak_entity();
        self.intercept = Some(cx.intercept_keystrokes(move |event, _, cx| {
            cx.stop_propagation();
            let outcome = recorded(&event.keystroke, cx.platform_info().os);
            view.update(cx, |view, cx| view.finish_search_recording(outcome, cx))
                .ok();
        }));
        cx.notify();
    }

    fn finish_search_recording(&mut self, outcome: Recorded, cx: &mut Context<Self>) {
        self.stop_recording();
        let text = match outcome {
            Recorded::Cancel => {
                cx.notify();
                return;
            }
            Recorded::Clear => {
                self.search_keys = None;
                String::new()
            }
            Recorded::Keys(keys) => {
                let label = keymap::label(&keys);
                self.search_keys = Some(keys);
                label
            }
        };
        // Setting the box's text reports no change: search here.
        self.keymap_search
            .update(cx, |input, cx| input.set_text(text.clone(), cx));
        self.search_shortcuts(&text, cx);
        cx.notify();
    }

    /// Narrows the table by the search box's text, or to exactly the keys just recorded.
    pub(super) fn search_shortcuts(&mut self, text: &str, cx: &mut Context<Self>) {
        let filter = match &self.search_keys {
            Some(keys) if keymap::label(keys) == text => key_token(keys),
            _ => {
                self.search_keys = None;
                text.to_owned()
            }
        };
        self.shortcuts
            .update(cx, |table, cx| table.set_filter(&filter, cx));
    }

    fn finish_recording(&mut self, outcome: Recorded, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.recording.take() else {
            return;
        };
        self.intercept = None;
        self.shortcuts.update(cx, |_, cx| cx.notify());
        let shortcuts = all();
        let Some(shortcut) = shortcuts.iter().find(|s| s.id == id) else {
            return;
        };
        match outcome {
            Recorded::Cancel => {}
            Recorded::Clear => save(shortcut, String::new(), window, cx),
            Recorded::Keys(keys) if !shortcut.accepts(&keys) => {
                let or = if shortcut.plain_keys {
                    "or use a function key or a key that types nothing (Enter, Tab)"
                } else {
                    "or use a function key"
                };
                self.keymap_note = Some(
                    format!(
                        "{} can't be a shortcut: hold {}, {or}",
                        keymap::label(&keys),
                        keymap::Keyboard::CURRENT.modifier_names()
                    )
                    .into(),
                );
            }
            Recorded::Keys(keys) => {
                // A field's shortcuts only meet each other while typing in it.
                let commands: Vec<(&str, &str)> = shortcuts
                    .iter()
                    .filter(|s| s.field == shortcut.field)
                    .map(|s| (s.id, s.default.as_str()))
                    .collect();
                let changes = app_settings::keymap(cx);
                match keymap::taken_by(id, &keys, &commands, &changes) {
                    Some(other) => {
                        let other = shortcuts
                            .iter()
                            .find(|s| s.id == other)
                            .map_or(other, |s| s.label);
                        self.keymap_note = Some(
                            format!(
                                "{} is already \u{201c}{other}\u{201d}",
                                keymap::label(&keys)
                            )
                            .into(),
                        );
                    }
                    None => save(shortcut, keys, window, cx),
                }
            }
        }
        cx.notify();
    }

    /// The hint (or why the last keys were refused) over the table of shortcuts.
    pub(super) fn render_keymap(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let note = match &self.keymap_note {
            Some(note) => div().text_color(c.destructive).child(note.clone()),
            None => div().text_color(c.muted_foreground).child(
                "Click a Custom cell, then press the new keys: they replace the default. Esc cancels, \u{232b} sets none.",
            ),
        };
        let search = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().child(self.keymap_search.clone()))
            .child(
                Toggle::new("record-keys")
                    .icon(IconName::Command)
                    .label(if self.recording_search {
                        "Press keys\u{2026}"
                    } else {
                        "Record keys"
                    })
                    .outline()
                    .small()
                    .pressed(self.recording_search)
                    .tooltip("Find the shortcuts on the keys you press next")
                    .on_change(cx.listener(|this, _, _, cx| this.toggle_search_recording(cx))),
            );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .child(note.text_xs())
            .child(search)
            .child(div().flex_1().min_h_0().child(self.shortcuts.clone()))
    }

    /// The row Settings' search shows for the shortcuts it finds; all of them by the section's name.
    pub(super) fn found_shortcuts(query: &str, cx: &mut Context<Self>) -> Option<Field> {
        let shortcuts = all();
        let query = query.to_lowercase();
        let words: Vec<&str> = query
            .split_whitespace()
            .filter(|word| !SECTION_WORDS.contains(word))
            .collect();
        let found: Vec<&str> = shortcuts
            .iter()
            .filter(|s| {
                let text = format!("{} {}", s.group, s.label).to_lowercase();
                words.iter().all(|word| text.contains(word))
            })
            .map(|s| s.label)
            .collect();
        // The table finds one phrase within a cell: the words as typed, else the longest of them.
        let phrase = words.join(" ");
        let filter = if shortcuts.iter().any(|s| {
            s.label.to_lowercase().contains(&phrase) || s.group.to_lowercase().contains(&phrase)
        }) {
            phrase
        } else {
            words
                .iter()
                .max_by_key(|word| word.len())
                .map_or_default(|word| (*word).to_owned())
        };
        let named = found.iter().take(NAMED).copied().collect::<Vec<_>>();
        let more = match found.len().checked_sub(NAMED) {
            None | Some(0) => String::new(),
            Some(more) => format!(" and {more} more"),
        };
        let filter = SharedString::from(filter);
        (!found.is_empty()).then(|| {
            Field::new(
                div().debug_selector(|| "show-shortcuts".into()).child(
                    Button::new("show-shortcuts")
                        .label("Show")
                        .outline()
                        .xsmall()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.keymap_search
                                .update(cx, |input, cx| input.set_text(filter.clone(), cx));
                            this.search_shortcuts(&filter, cx);
                            this.show(Section::Keymap, cx);
                            // This button goes with the search.
                            window.focus(&this.keymap_search.focus_handle(cx), cx);
                        })),
                ),
            )
            .label("Keyboard shortcuts")
            .description(format!("{}{more}", named.join(", ")))
        })
    }

    /// Puts the shortcuts' keys, and which one records, in the table.
    pub(super) fn refresh_shortcuts(&self, cx: &mut Context<Self>) {
        let rows = table_rows(&app_settings::keymap(cx));
        self.shortcuts
            .update(cx, |table, cx| table.set_rows(rows, cx));
    }
}

/// A Custom cell's text for a shortcut set to none.
const CLEARED: &str = "none";

/// The table of shortcuts; a Custom cell records new keys when clicked.
pub(super) fn shortcut_table(
    view: WeakEntity<SettingsView>,
    cx: &mut Context<SettingsView>,
) -> Entity<Table> {
    let rows = table_rows(&app_settings::keymap(cx));
    cx.new(|cx| {
        let mut table = Table::new(
            vec![
                Column::new("Action"),
                Column::new("Group").width(px(GROUP_WIDTH)),
                Column::new("Default")
                    .width(px(KEYS_WIDTH))
                    .render(|cell, _, cx| default_cell(cell, cx)),
                Column::new("Custom")
                    .width(px(CUSTOM_WIDTH))
                    .render(move |cell, _, cx| custom_cell(&view, cell, cx)),
                // Hidden: the keys as searched (see `key_token`).
                Column::new("Keys"),
            ],
            cx,
        )
        .rows(rows)
        .small();
        table.set_column_visible(KEYS_COLUMN, false, cx);
        table
    })
}

const KEYS_COLUMN: usize = 4;

/// The keys' label in guillemets, so an exact search for `⌘S` doesn't find `⇧⌘S`.
fn key_token(keys: &str) -> String {
    format!("\u{ab}{}\u{bb}", keymap::label(&keymap::canonical(keys)))
}

const GROUP_WIDTH: f32 = 116.;
const CUSTOM_WIDTH: f32 = 132.;

/// The user's keys are empty when unchanged, [`CLEARED`] when set to none.
fn table_rows(changes: &BTreeMap<String, String>) -> Vec<Vec<SharedString>> {
    all()
        .iter()
        .map(|shortcut| {
            let custom = match changes.get(shortcut.id).map(String::as_str) {
                None => SharedString::default(),
                Some("") => CLEARED.into(),
                Some(keys) => keys.to_owned().into(),
            };
            let tokens: String = [
                Some(shortcut.default.as_str()),
                changes.get(shortcut.id).map(String::as_str),
            ]
            .into_iter()
            .flatten()
            .filter(|keys| !keys.is_empty())
            .map(key_token)
            .collect();
            vec![
                shortcut.label.into(),
                shortcut.group.into(),
                shortcut.default.clone().into(),
                custom,
                tokens.into(),
            ]
        })
        .collect()
}

fn default_cell(cell: &CellContext, cx: &mut gpui::App) -> AnyElement {
    let c = cx.theme().colors;
    let replaced = all()
        .get(cell.row)
        .is_some_and(|shortcut| app_settings::keymap(cx).contains_key(shortcut.id));
    let keys: AnyElement = if cell.value.is_empty() {
        div()
            .text_color(c.muted_foreground)
            .child("None")
            .into_any_element()
    } else {
        Kbd::new(keymap::label(&cell.value)).into_any_element()
    };
    div()
        .flex()
        .items_center()
        .when(replaced, |this| this.opacity(DISABLED_OPACITY))
        .child(keys)
        .into_any_element()
}

fn custom_cell(
    view: &WeakEntity<SettingsView>,
    cell: &CellContext,
    cx: &mut gpui::App,
) -> AnyElement {
    let Some(shortcut) = all().get(cell.row) else {
        return gpui::Empty.into_any_element();
    };
    let c = cx.theme().colors;
    let id = shortcut.id;
    let recording = view
        .upgrade()
        .is_some_and(|view| view.read(cx).recording == Some(id));
    let content: AnyElement = match (recording, cell.value.as_ref()) {
        (true, _) => div().child("Press keys\u{2026}").into_any_element(),
        (false, "") => div()
            .text_color(c.muted_foreground)
            .child("Set\u{2026}")
            .into_any_element(),
        (false, CLEARED) => div()
            .text_color(c.muted_foreground)
            .child("None")
            .into_any_element(),
        (false, keys) => Kbd::new(keymap::label(keys)).into_any_element(),
    };
    let record = view.clone();
    div()
        .id(("custom", cell.row))
        .debug_selector(move || format!("shortcut-{id}"))
        .flex()
        .items_center()
        .justify_between()
        .gap_1()
        .w_full()
        .h(Size::XSmall.control_height())
        .px_1()
        .radius(Radius::Md, cx)
        .border_1()
        .border_color(if recording {
            c.ring
        } else {
            gpui::transparent_black()
        })
        .text_xs()
        .cursor_pointer()
        .hover(|this| this.bg(c.element_hover))
        // The cell takes the click, not the row.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            record
                .update(cx, |view, cx| view.start_recording(id, cx))
                .ok();
        })
        .child(content)
        .when(!cell.value.is_empty() && !recording, |this| {
            let back = if shortcut.default.is_empty() {
                "Back to none".to_owned()
            } else {
                format!("Back to {}", keymap::label(&shortcut.default))
            };
            this.child(
                Button::new(("reset", cell.row))
                    .icon(IconName::X)
                    .ghost()
                    .xsmall()
                    .tooltip(SharedString::from(back))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        app_settings::change(
                            |settings| {
                                settings.keymap.remove(id);
                            },
                            window,
                            cx,
                        );
                    }),
            )
        })
        .into_any_element()
}

/// Keys equal to the default drop the change instead.
fn save(shortcut: &Shortcut, keys: String, window: &mut Window, cx: &mut gpui::App) {
    let (id, default) = (shortcut.id, shortcut.default.clone());
    app_settings::change(
        |settings| {
            if keys == default {
                settings.keymap.remove(id);
            } else {
                settings.keymap.insert(id.to_owned(), keys);
            }
        },
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_cancels_backspace_clears_and_the_rest_are_keys() {
        let key =
            |text: &'static str| recorded(&Keystroke::parse(text).unwrap(), OperatingSystem::Mac);
        assert_eq!(key("escape"), Recorded::Cancel);
        assert_eq!(key("backspace"), Recorded::Clear);
        assert_eq!(key("delete"), Recorded::Clear);
        assert_eq!(key("cmd-backspace"), Recorded::Keys("cmd-backspace".into()));
        assert_eq!(key("shift-cmd-t"), Recorded::Keys("cmd-shift-t".into()));
        assert_eq!(key("f5"), Recorded::Keys("f5".into()));
    }
}
