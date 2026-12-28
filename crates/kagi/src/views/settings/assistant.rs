//! The Assistant section: the AI service's address and model, saved as typed, and its key, kept in the keychain.

use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, SharedString, Subscription, Task,
    WeakEntity, Window, div, prelude::*, px,
};
use kagi_core::{AssistantService, SecretRef, key_hint};
use ui::prelude::*;

use super::SettingsView;
use crate::{
    platform::storage::KEYCHAIN,
    state::{app_settings, assistant},
};

const INPUT_WIDTH: f32 = 300.;

/// The section's inputs, and what tells the key saved for the service at the address.
pub(super) struct AssistantInputs {
    /// Whether Other was picked, whatever the address is so far.
    other: bool,
    url: Entity<TextInput>,
    key: Entity<TextInput>,
    /// The key `saved` is about; `None` without a usable address.
    entry: Option<SecretRef>,
    /// The saved key's [`key_hint`], if one is known to be saved.
    saved: Option<String>,
    /// Whether the key's eye is open.
    revealed: bool,
    /// Whether the field holds the saved key, there to be seen, rather than one typed.
    shows_saved: bool,
    models: Models,
    /// Looks for the key; replacing it ignores the old one's result.
    task: Option<Task<()>>,
    view: WeakEntity<SettingsView>,
    _subscriptions: [Subscription; 3],
}

/// The names of the models at the address, asked for once a visit.
enum Models {
    NotAsked,
    /// Replacing it drops the answer, which another address's would be.
    Asked(#[expect(dead_code, reason = "held, as dropping it cancels")] Task<()>),
    Listed(Vec<SharedString>),
    Failed(String),
}

impl AssistantInputs {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let set = app_settings::current(cx).assistant.clone();
        let mut input = |text: String, placeholder: &'static str, masked: bool| {
            cx.new(|cx| {
                TextInput::new(window, cx)
                    .placeholder(placeholder)
                    .default_text(text)
                    .masked(masked)
                    .revealable(masked)
                    .small()
            })
        };
        let url = input(set.url, "https://api.openai.com/v1", false);
        let key = input(String::new(), "", true);
        let subscriptions = [
            cx.subscribe_in(&url, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::Change(text) = event {
                    let text = text.to_string();
                    this.assistant.models = Models::NotAsked;
                    app_settings::change(|set| set.assistant.url = text, window, cx);
                }
            }),
            cx.subscribe_in(
                &key,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Submit(_) => this.save_key(window, cx),
                    // Save is off while it is empty.
                    InputEvent::Change(_) => {
                        this.assistant.shows_saved = false;
                        cx.notify();
                    }
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            ),
            cx.observe_in(&key, window, |this, key, window, cx| {
                let revealed = !key.read(cx).is_masked();
                if revealed == this.assistant.revealed {
                    return;
                }
                if revealed {
                    this.reveal_key(window, cx);
                } else {
                    this.assistant.conceal(cx);
                }
            }),
        ];
        Self {
            other: false,
            url,
            key,
            entry: None,
            saved: None,
            revealed: false,
            shows_saved: false,
            models: Models::NotAsked,
            task: None,
            view: cx.weak_entity(),
            _subscriptions: subscriptions,
        }
    }

    /// `form` with the section's fields: only those the service picked needs.
    pub(super) fn section(&self, form: Form, cx: &App) -> Form {
        let set = &app_settings::current(cx).assistant;
        let service = self.service(cx);
        let mut group = FormGroup::new().field(self.service_field(service));
        if service == AssistantService::Other {
            let wrong = (!set.url.trim().is_empty())
                .then(|| set.origin().err())
                .flatten();
            group = group.field(
                boxed(&self.url)
                    .label("Address")
                    .description(if set.is_exposed() {
                        "Not encrypted: others on the network could read what you send."
                    } else {
                        "Any service with OpenAI's API."
                    })
                    .error(wrong.map(|error| error.to_string())),
            );
        }
        if service != AssistantService::Off {
            let model = self.model_field(&set.model);
            group = group.field(if set.is_local() {
                model.description("Start Ollama with OLLAMA_CONTEXT_LENGTH=32768 for big schemas.")
            } else {
                model
            });
        }
        // Ollama takes none, but one saved can be removed.
        let keyless = matches!(service, AssistantService::Off | AssistantService::Ollama);
        if !keyless || (self.saved.is_some() && service == AssistantService::Ollama) {
            group = group.field(self.key_field(cx));
        }
        form.group(group)
    }

    /// The service picked, or the one at the address.
    pub(super) fn service(&self, cx: &App) -> AssistantService {
        if self.other {
            AssistantService::Other
        } else {
            AssistantService::at(&app_settings::current(cx).assistant.url)
        }
    }

    fn service_field(&self, service: AssistantService) -> Field {
        let view = self.view.clone();
        let field = Field::new(
            Select::new("assistant-service")
                .items(
                    AssistantService::ALL
                        .map(|service| SelectItem::new(service.label(), service.label())),
                )
                .value(Some(service.label()))
                .width(px(INPUT_WIDTH))
                .small()
                .on_change(move |label: &SharedString, window, cx| {
                    let picked = AssistantService::ALL
                        .into_iter()
                        .find(|service| service.label() == label.as_ref());
                    if let Some(service) = picked {
                        view.update(cx, |view, cx| view.pick_service(service, window, cx))
                            .ok();
                    }
                }),
        )
        .label("Service");
        if service == AssistantService::Off {
            field.description("Needs a key, or a local model.")
        } else {
            field
        }
    }

    /// The models the service lists, asked for as the list opens; any other can be typed.
    fn model_field(&self, model: &str) -> Field {
        let listed: &[SharedString] = match &self.models {
            Models::Listed(models) => models,
            _ => &[],
        };
        let picked = SharedString::from(model.trim().to_owned());
        let unlisted = !picked.is_empty() && !listed.contains(&picked);
        let items = unlisted
            .then(|| picked.clone())
            .into_iter()
            .chain(listed.iter().cloned())
            .map(|model| SelectItem::new(model.clone(), model));
        let view = self.view.clone();
        Field::new(
            div().debug_selector(|| "assistant-model".into()).child(
                Select::new("assistant-model")
                    .items(items)
                    .value((!picked.is_empty()).then_some(picked))
                    .placeholder("Pick or type one")
                    .width(px(INPUT_WIDTH))
                    .small()
                    .searchable(true)
                    .search_placeholder("Search, or type a name")
                    .accepts_typed(true)
                    .note(match &self.models {
                        Models::NotAsked | Models::Asked(_) => Some("Loading the list…".into()),
                        Models::Failed(why) => Some(format!("{why}. Type a name instead.").into()),
                        Models::Listed(_) => None,
                    })
                    .on_open(move |_, cx| {
                        view.update(cx, SettingsView::load_models).ok();
                    })
                    .on_change(|model: &SharedString, window, cx| {
                        let model = model.to_string();
                        app_settings::change(|set| set.assistant.model = model, window, cx);
                    }),
            ),
        )
        .label("Model")
    }

    fn key_field(&self, cx: &App) -> Field {
        let act = |act: fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>)| {
            let view = self.view.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                view.update(cx, |view, cx| act(view, window, cx)).ok();
            }
        };
        let typed = !self.shows_saved && !self.key.read(cx).text().trim().is_empty();
        // Before the box, so it stays in line with the others whichever shows.
        let button = if typed {
            Some(
                Button::new("save-assistant-key")
                    .label("Save")
                    .outline()
                    .disabled(self.entry.is_none())
                    .on_click(act(SettingsView::save_key)),
            )
        } else {
            self.saved.is_some().then(|| {
                Button::new("remove-assistant-key")
                    .icon(IconName::Trash)
                    .destructive()
                    .tooltip("Remove the saved key")
                    .on_click(act(SettingsView::remove_key))
            })
        };
        Field::new(
            div()
                .flex()
                .items_center()
                .gap_2()
                .children(button)
                .child(div().w(px(INPUT_WIDTH)).child(self.key.clone())),
        )
        .label("API key")
        .description(if self.entry.is_some() {
            format!("Kept in {KEYCHAIN}.")
        } else {
            "Give the address first.".to_owned()
        })
    }

    /// What is shown of the saved key, for tests.
    #[cfg(test)]
    pub(super) fn saved_key(&self) -> Option<String> {
        self.saved.clone()
    }

    /// Puts `key` in its field, not saved, for tests.
    #[cfg(test)]
    pub(super) fn type_key(&self, key: &'static str, cx: &mut Context<SettingsView>) {
        self.key.update(cx, |input, cx| input.set_text(key, cx));
    }

    /// The key field's text, and whether it is masked, for tests.
    #[cfg(test)]
    pub(super) fn key_field_text(&self, cx: &App) -> (String, bool) {
        let key = self.key.read(cx);
        (key.text().to_string(), key.is_masked())
    }

    /// Notes the key saved, whose `hint` stands in the empty field, or that there is none.
    fn set_saved(&mut self, hint: Option<String>, cx: &mut Context<SettingsView>) {
        self.key.update(cx, |input, cx| {
            input.set_stand_in(hint.clone().map(Into::into), cx);
        });
        self.saved = hint;
        cx.notify();
    }

    /// Whether the cursor is in one of the fields, or a key is shown: what Escape ends first.
    pub(super) fn is_in_use(&self, window: &Window, cx: &App) -> bool {
        self.revealed
            || [&self.url, &self.key]
                .iter()
                .any(|input| input.focus_handle(cx).is_focused(window))
    }

    /// Closes the key's eye, and takes the saved key out of the field: one typed stays.
    pub(super) fn conceal(&mut self, cx: &mut Context<SettingsView>) {
        self.revealed = false;
        let shows_saved = std::mem::take(&mut self.shows_saved);
        self.key.update(cx, |input, cx| {
            if shows_saved {
                input.set_text("", cx);
            }
            input.set_masked(true, cx);
        });
        cx.notify();
    }
}

fn boxed(input: &Entity<TextInput>) -> Field {
    Field::new(div().w(px(INPUT_WIDTH)).child(input.clone()))
}

impl SettingsView {
    /// Sets up `service`: its address, or the box to give one.
    pub(super) fn pick_service(
        &mut self,
        service: AssistantService,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.assistant.other = service == AssistantService::Other;
        // One typed and not saved was for the service before.
        self.assistant
            .key
            .update(cx, |input, cx| input.set_text("", cx));
        self.assistant.conceal(cx);
        if let Some(url) = service.url() {
            app_settings::change(|settings| settings.assistant.url = url.into(), window, cx);
        }
    }

    /// Follows a change of the settings made elsewhere, as Reset's, and looks for the key of an address just given.
    pub(super) fn sync_assistant(&mut self, cx: &mut Context<Self>) {
        let set = app_settings::current(cx).assistant.clone();
        let entry = set.key_entry();
        let url = &self.assistant.url;
        if url.read(cx).text().as_ref() != set.url {
            url.update(cx, |url, cx| url.set_text(set.url, cx));
            self.assistant.models = Models::NotAsked;
        }
        if self.assistant.entry == entry {
            return;
        }
        self.assistant.entry.clone_from(&entry);
        // Left in the field, it could be saved for the new address.
        self.assistant.conceal(cx);
        self.assistant.set_saved(None, cx);
        self.assistant.task = entry.map(|entry| {
            let looked = assistant::saved_key(entry, cx);
            cx.spawn(async move |this, cx| {
                // One that can't be read is said by the question that needs it.
                let hint = looked.await.unwrap_or_default().as_deref().map(key_hint);
                this.update(cx, |this, cx| this.assistant.set_saved(hint, cx))
                    .ok();
            })
        });
    }

    /// Asks the service for its models, unless they are known or on their way.
    fn load_models(&mut self, cx: &mut Context<Self>) {
        if matches!(self.assistant.models, Models::Asked(_) | Models::Listed(_)) {
            return;
        }
        let asked = assistant::models(cx);
        self.assistant.models = Models::Asked(cx.spawn(async move |this, cx| {
            let models = match asked.await {
                Ok(models) => Models::Listed(models.into_iter().map(Into::into).collect()),
                Err(error) => Models::Failed(error.to_string()),
            };
            this.update(cx, |this, cx| {
                this.assistant.models = models;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Opens the key's eye: with nothing typed, the saved key is fetched to be seen.
    fn reveal_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.assistant.revealed = true;
        let typed = !self.assistant.key.read(cx).text().is_empty();
        let Some(entry) = self.assistant.entry.clone() else {
            return;
        };
        if typed || self.assistant.saved.is_none() {
            return;
        }
        let looked = assistant::saved_key(entry.clone(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let looked = looked.await;
            this.update_in(cx, |this, window, cx| {
                let inputs = &mut this.assistant;
                // Since then the eye may have closed, the address changed or a key been typed.
                if !inputs.revealed
                    || inputs.entry.as_ref() != Some(&entry)
                    || !inputs.key.read(cx).text().is_empty()
                {
                    return;
                }
                match looked {
                    Ok(Some(key)) => {
                        inputs.shows_saved = true;
                        inputs.key.update(cx, |input, cx| input.set_text(key, cx));
                    }
                    // Removed elsewhere.
                    Ok(None) => inputs.set_saved(None, cx),
                    Err(error) => {
                        inputs.conceal(cx);
                        window.push_toast(
                            cx,
                            Toast::new("Could not read the API key")
                                .description(error.to_string())
                                .variant(ToastVariant::Destructive),
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.assistant.key.read(cx).text().trim().to_owned();
        if !key.is_empty() && !self.assistant.shows_saved {
            self.change_key(Some(key), window, cx);
        }
    }

    fn remove_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change_key(None, window, cx);
    }

    fn change_key(&mut self, key: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.assistant.entry.clone() else {
            return;
        };
        let changed = assistant::set_key(entry.clone(), key.clone(), cx);
        // Detached: leaving Settings or changing the address must not lose the key, nor why it wasn't saved.
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = changed.await {
                cx.update(|window, cx| {
                    window.push_toast(
                        cx,
                        Toast::new(if key.is_some() {
                            "Could not save the API key"
                        } else {
                            "Could not remove the API key"
                        })
                        .description(error.to_string())
                        .variant(ToastVariant::Destructive),
                    );
                })
                .ok();
                return;
            }
            this.update(cx, |this, cx| {
                let inputs = &mut this.assistant;
                if inputs.entry.as_ref() == Some(&entry) {
                    // The list may depend on the key.
                    inputs.models = Models::NotAsked;
                    inputs.set_saved(key.as_deref().map(key_hint), cx);
                    // A look begun before would say what was there then.
                    inputs.task = None;
                    inputs.conceal(cx);
                }
                if key.is_some_and(|key| inputs.key.read(cx).text().trim() == key) {
                    inputs.key.update(cx, |input, cx| input.set_text("", cx));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
