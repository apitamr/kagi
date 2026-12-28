//! The assistant's pane beside the workspace's tabs, and what it is told about them.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, IntoElement, Subscription, Window,
};
use kagi_core::{assistant_question, assistant_rules};
use ui::prelude::*;

use super::{
    TabView, Workspace,
    panes::assistant_pane::{AssistantEvent, AssistantPane},
    tabs::query_tab::code_language,
};
use crate::state::app_settings;

/// The most of the workspace the pane takes, in percent, and what it opens with: answers hold queries, which wrap badly.
const PANE_SIZE: f32 = 60.;

/// The pane, kept with its chat while hidden.
pub(super) struct Assistant {
    pane: Entity<AssistantPane>,
    shown: bool,
    /// In percent, as last dragged.
    sizes: Vec<f32>,
    _events: Subscription,
}

impl Workspace {
    /// Shows the assistant, its question box focused, or hides it.
    pub fn toggle_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.assistant.as_ref().is_some_and(|open| open.shown);
        self.set_assistant_shown(!shown, window, cx);
    }

    /// Shows the assistant, its question box focused.
    pub fn show_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_assistant_shown(true, window, cx);
    }

    fn set_assistant_shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes_queries() {
            return;
        }
        let assistant = self.assistant.get_or_insert_with(|| {
            let language = code_language(self.profile.engine);
            let chat = std::mem::take(&mut self.kept_chat);
            let pane = cx.new(|cx| AssistantPane::new(language, chat, window, cx));
            let events = cx.subscribe_in(&pane, window, Self::on_assistant_event);
            Assistant {
                pane,
                shown: false,
                sizes: Vec::new(),
                _events: events,
            }
        });
        assistant.shown = shown;
        if shown {
            let input = assistant.pane.focus_handle(cx);
            window.focus(&input, cx);
        } else {
            self.focus(window, cx);
        }
        cx.notify();
    }

    fn on_assistant_event(
        &mut self,
        pane: &Entity<AssistantPane>,
        event: &AssistantEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            AssistantEvent::Asked(question) => self.ask_assistant(pane, question, window, cx),
            AssistantEvent::Open(sql) => self.open_query(sql, window, cx),
            AssistantEvent::Close => self.toggle_assistant(window, cx),
        }
    }

    fn ask_assistant(
        &self,
        pane: &Entity<AssistantPane>,
        question: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (query, failed) = match self.active_tab() {
            Some(TabView::Query(tab)) => tab.read(cx).asked_about(cx),
            _ => (String::new(), None),
        };
        let room = app_settings::current(cx).assistant.room();
        let catalog = self.catalog.read(cx);
        let private = [
            self.profile.username.as_deref().unwrap_or_default(),
            &self.profile.host,
            &self.profile.name,
        ];
        // The next is for a model that can't read the one before.
        let mut requests = Vec::from([room, room / 4, room / 16].map(|room| {
            let sent =
                assistant_question(question, &query, failed.as_ref(), catalog, &private, room);
            let rules = assistant_rules(
                self.profile.type_label(),
                self.profile.engine.query_grammar(),
                catalog,
                // "Now by month" is about the tables named before it.
                &format!("{sent}\n{}", pane.read(cx).said(room, cx)),
                room,
            );
            pane.read(cx).request(&sent, &rules, room, cx)
        }));
        requests.dedup();
        pane.update(cx, |pane, cx| {
            pane.ask(question.to_owned(), requests, window, cx);
        });
    }

    /// `content` with the assistant beside it, while it shows.
    pub(super) fn beside_assistant(
        &self,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(assistant) = self.assistant.as_ref().filter(|assistant| assistant.shown) else {
            return content;
        };
        ResizablePanelGroup::horizontal("assistant-split")
            .initial_sizes(&assistant.sizes)
            .on_resize(cx.listener(|this, sizes: &[f32], _, _| {
                if let Some(assistant) = &mut this.assistant {
                    assistant.sizes = sizes.to_vec();
                }
            }))
            .child(ResizablePanel::new().min_size(30.).child(content))
            .child(
                ResizablePanel::new()
                    .default_size(PANE_SIZE)
                    .min_size(20.)
                    .max_size(PANE_SIZE)
                    .child(assistant.pane.clone()),
            )
            .into_any_element()
    }

    /// The assistant's pane, once it was opened.
    #[cfg(any(test, feature = "snapshot"))]
    pub fn assistant_pane(&self) -> Option<Entity<AssistantPane>> {
        self.assistant
            .as_ref()
            .map(|assistant| assistant.pane.clone())
    }
}
